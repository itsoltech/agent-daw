//! Strict offline rendering. Cadenza can continue after bypassing a failed
//! device. Only a complete, warning-free pass may leave the staging directory.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use cadenza_analysis::{Analyzer, LevelStats};
use cadenza_audio_io::{
    self as audio, AudioCache, CacheKey, Dither, ExportOptions, Metadata, WavSampleFormat,
};
use cadenza_core::{Tick, TrackId};
use cadenza_engine::{self as engine, ExportSpec, MixReport, Normalize, RenderOptions, StemSet};
use cadenza_model::{ClipContent, DeviceKind, Project, TrackKind, files::sanitize_file_name};
use cadenza_plugin_host::{self as plugins, FileStamp};
use serde_json::{Value, json};
use symphonia::core::{
    codecs::audio::{AudioDecoderOptions, well_known::CODEC_ID_FLAC},
    formats::{FormatOptions, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

use crate::{args::Args, error};

const AUDIO: u8 = 20;
const PLUGIN: u8 = 21;
const CRASH: u8 = 22;
const INCOMPLETE: u8 = 30;

pub(crate) fn incomplete(err: impl std::fmt::Display) -> anyhow::Error {
    error(INCOMPLETE, format!("incomplete render: {err:#}"))
}

// Win32 treats these as device names even with an extension, e.g. NUL.wav.
fn windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn stem_base(name: &str) -> String {
    if cfg!(windows) {
        let cleaned = sanitize_file_name(name);
        if windows_device_name(&cleaned) {
            return format!("_{cleaned}");
        }
    }
    name.to_owned()
}

pub(crate) fn validate_destination(dest: &Path) -> Result<()> {
    ensure!(dest.file_name().is_some(), "specify a new output path");
    #[cfg(windows)]
    for part in dest.components() {
        use std::path::{Component, Prefix};
        match part {
            Component::Prefix(prefix) => ensure!(
                !matches!(prefix.kind(), Prefix::DeviceNS(_) | Prefix::Verbatim(_)),
                "expected a file system path"
            ),
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                // Reject alternate data streams and names Win32 silently trims.
                ensure!(
                    !windows_device_name(&name)
                        && !name.ends_with(['.', ' '])
                        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
                        && !name.chars().any(|c| c < ' '),
                    "invalid Windows output name '{name}'"
                );
            }
            _ => {}
        }
    }
    Ok(())
}

fn output_parent(dest: &Path) -> &Path {
    dest.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(crate) fn staging_dir(dest: &Path, prefix: &str) -> Result<tempfile::TempDir> {
    // Early diagnostic only. The exclusive rename is what protects against races.
    match fs::symlink_metadata(dest) {
        Ok(_) => {
            return Err(incomplete(format!(
                "destination '{}' exists, choose a new path",
                dest.display()
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(incomplete(e)),
    }
    let parent = output_parent(dest);
    fs::create_dir_all(parent).map_err(incomplete)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    // Ordinary files in a temporary directory keep normal attributes when
    // moved on Windows. Do not mark the finished files FILE_ATTRIBUTE_TEMPORARY.
    builder
        .prefix(prefix)
        .tempdir_in(parent)
        .map_err(incomplete)
}

pub(crate) fn sync_output(path: &Path) -> io::Result<()> {
    // FlushFileBuffers requires a writable handle. Close it before publication.
    #[cfg(any(windows, target_os = "macos"))]
    let file = File::options().write(true).open(path)?;
    #[cfg(not(any(windows, target_os = "macos")))]
    let file = File::open(path)?;
    file.sync_all()
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    // Windows has no equivalent directory flush. Use a write-through move below.
    #[cfg(windows)]
    let _ = path;
    // On macOS File::sync_all uses F_FULLFSYNC, which is for regular files.
    #[cfg(target_os = "macos")]
    rustix::fs::fsync(File::open(path)?)?;
    #[cfg(not(any(windows, target_os = "macos")))]
    File::open(path)?.sync_all()?;
    Ok(())
}

/// Cadenza's playback decoder intentionally skips corrupt packets. Check each
/// packet independently here, including declared lengths and available checksums.
/// For final files also measure the decoded, quantized samples.
pub(crate) fn verify_audio(
    path: &Path,
    output: Option<(u32, u32, u64)>,
) -> Result<(f64, Option<LevelStats>)> {
    ensure!(path.is_file(), "missing or not a regular file");
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|x| x.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut reader = symphonia::default::get_probe().probe(
        &hint,
        stream,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let track = reader
        .default_track(TrackType::Audio)
        .context("no audio track")?;
    let id = track.id;
    let declared = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .context("no audio codec")?;
    let rate = params.sample_rate.context("missing sample rate")?;
    let channels = params
        .channels
        .as_ref()
        .context("missing channel layout")?
        .count();
    ensure!(rate > 0 && channels > 0, "invalid audio stream");
    let require_checksum = output.is_some() && params.codec == CODEC_ID_FLAC;
    if let Some((hz, bits, _)) = output {
        ensure!(channels == 2 && rate == hz, "expected stereo at {hz} Hz");
        ensure!(
            params.bits_per_sample == Some(bits),
            "expected {bits}-bit audio"
        );
    }
    let mut meter = output.map(|_| Analyzer::new(rate));
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))?;
    let mut frames = 0u64;
    let mut planes = Vec::new();
    while let Some(packet) = reader.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let block = decoder.decode(&packet)?;
        ensure!(
            block.spec().rate() == rate,
            "sample rate changed mid-stream"
        );
        block.copy_to_vecs_planar::<f32>(&mut planes);
        ensure!(
            planes.len() == channels && planes.iter().all(|p| p.len() == block.frames()),
            "incomplete audio channels"
        );
        ensure!(
            planes.iter().flatten().all(|x| x.is_finite()),
            "non-finite sample"
        );
        if let Some(meter) = &mut meter {
            meter.push(&planes[0], &planes[1]);
        }
        frames += block.frames() as u64;
    }
    let checksum = decoder.finalize().verify_ok;
    ensure!(checksum != Some(false), "audio checksum mismatch");
    ensure!(
        !require_checksum || checksum == Some(true),
        "missing FLAC checksum"
    );
    ensure!(frames > 0, "empty audio stream");
    // Some compressed containers include trailing padding beyond the playable length.
    if let Some(expected) = declared {
        ensure!(
            frames >= expected,
            "truncated audio: decoded {frames} of {expected} frames"
        );
    }
    if let Some((_, _, expected)) = output {
        ensure!(
            frames == expected && declared == Some(expected),
            "expected {expected} frames, decoded {frames}, header {declared:?}"
        );
    }
    let stats = meter.map(|mut a| {
        let mut stats = a.finish();
        // Flush the 16-sample interpolator history so inter-sample peaks
        // at the very end count, without changing duration, RMS or LUFS.
        a.push(&[0.0; 16], &[0.0; 16]);
        stats.true_peak_db = a.finish().true_peak_db;
        stats
    });
    let playable = declared.filter(|n| *n > 0).unwrap_or(frames).min(frames);
    Ok((playable as f64 / rate as f64, stats))
}

// flacenc 0.5.1 can select Rice parameters that expand a 4096-sample
// block to hundreds of MB. Its frame writer reserves count_bits() for
// the CRC buffer, so compare against verbatim *before* serialization.
fn write_flac24(
    path: &Path,
    buffer: &audio::AudioBuffer,
    dither: Dither,
    tags: &Metadata,
) -> Result<()> {
    use flacenc::{
        bitsink::ByteSink,
        component::{BitRepr, Stream},
        config::Encoder,
        error::Verify,
        source::{Context as PcmContext, Fill, FrameBuf},
    };

    ensure!(buffer.num_channels() == 2, "expected stereo FLAC input");
    let mut config = Encoder::default();
    let mut verbatim = config.clone();
    verbatim.subframe_coding.use_fixed = false;
    verbatim.subframe_coding.use_lpc = false;
    // The encoder sums up to 4096 u32 Rice quotients per channel in
    // usize. Avoid its predictor arithmetic on narrow targets.
    if usize::BITS < 64 {
        config = verbatim.clone();
    }
    let config = config.into_verified().map_err(|(_, e)| e)?;
    let verbatim = verbatim.into_verified().map_err(|(_, e)| e)?;
    let block = config.block_size;
    let mut stream = Stream::new(buffer.sample_rate() as usize, 2, 24)?;
    let mut input = FrameBuf::with_size(2, block)?;
    let mut context = PcmContext::new(24, 2);
    let mut sink = ByteSink::new();

    // Stream each frame directly to staging. Reserve space for STREAMINFO
    // and comments, then fill in the frame sizes and PCM digest at EOF.
    stream.write(&mut sink)?;
    let mut header = sink.as_slice().to_vec();
    if !tags.is_empty() {
        audio::tags::flac_insert_comments(&mut header, tags)?;
    }
    let mut out = File::create_new(path)?;
    out.write_all(&header)?;
    let samples = audio::export::quantize(buffer, 24, dither);
    for (number, pcm) in samples.chunks(2 * block).enumerate() {
        (&mut input, &mut context)
            .fill_interleaved(pcm)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let encode = |cfg| {
            flacenc::encode_fixed_size_frame(cfg, &input, number, stream.stream_info())
                .map_err(|e| anyhow::anyhow!("{e}"))
        };
        let mut frame = encode(&config)?;
        // Two independent 8-bit subframe headers and a 16-bit frame CRC.
        let limit = frame.header().count_bits() + 2 * 8 + pcm.len() * 24 + 16;
        if frame.count_bits() > limit {
            frame = encode(&verbatim)?;
        }
        ensure!(frame.count_bits() <= limit, "oversized FLAC frame {number}");
        sink.clear();
        frame.write(&mut sink)?;
        ensure!(
            sink.len() == frame.count_bits(),
            "incorrect FLAC frame size"
        );
        out.write_all(sink.as_slice())?;
        stream.stream_info_mut().update_frame_info(&frame);
    }

    // Fixed-block streams exclude the final short block from the minimum.
    let info = stream.stream_info_mut();
    info.set_block_sizes(block, block)?;
    info.set_md5_digest(&context.md5_digest());
    sink.clear();
    info.write(&mut sink)?;
    // Skip the FLAC marker and metadata block header, preserving the
    // last-block flag and any Vorbis comments inserted by Cadenza.
    out.seek(SeekFrom::Start(8))?;
    out.write_all(sink.as_slice())?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct Inputs {
    audio: BTreeMap<PathBuf, CacheKey>,
    plugins: BTreeMap<PathBuf, FileStamp>,
}

impl Inputs {
    fn check(&self) -> Result<()> {
        for (path, old) in &self.audio {
            if CacheKey::for_file(path, old.sample_rate).as_ref().ok() != Some(old) {
                return Err(error(
                    AUDIO,
                    format!("audio changed during render: {}", path.display()),
                ));
            }
        }
        for (path, old) in &self.plugins {
            if FileStamp::of(path).as_ref() != Some(old) {
                return Err(error(
                    PLUGIN,
                    format!("plugin changed during render: {}", path.display()),
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn inspect_inputs(project: &Project, opts: &RenderOptions) -> Result<Inputs> {
    project.validate().map_err(incomplete)?;
    let mut inputs = Inputs::default();
    let mut paths = BTreeMap::<PathBuf, f64>::new();
    // Clip lengths follow tempo and can intentionally extend into silence.
    // A clip whose source offset is past EOF cannot play any material.
    let mut require = |path: &Path, offset: f64| {
        let last = paths.entry(path.to_owned()).or_default();
        *last = last.max(offset);
    };
    for track in &project.tracks {
        if let Some(freeze) = &track.freeze {
            if project.freeze_is_stale(track.id) {
                return Err(incomplete(format!("stale freeze on '{}'", track.name)));
            }
            require(&freeze.file, 0.0);
        }
        for clip in &track.clips {
            if let ClipContent::Audio {
                file,
                offset_seconds,
                notes,
                ..
            } = &clip.content
            {
                require(file, *offset_seconds);
                if let Some(edits) = notes.as_deref().filter(|e| e.is_edited())
                    && let Some(cache) = engine::note_render::ready(file, edits)
                {
                    require(&cache, *offset_seconds);
                }
            }
        }
    }
    let devices = || {
        project
            .tracks
            .iter()
            .flat_map(|t| t.devices())
            .chain(&project.master.inserts)
    };
    for device in devices() {
        for zone in &device.zones {
            require(&zone.sample.path, zone.start);
        }
    }
    for (path, offset) in paths {
        let bad = |e: anyhow::Error| {
            error(
                AUDIO,
                format!("missing or corrupt audio '{}': {e:#}", path.display()),
            )
        };
        let key = CacheKey::for_file(&path, opts.sample_rate).map_err(|e| bad(e.into()))?;
        let (duration, _) = verify_audio(&path, None).map_err(bad)?;
        if offset >= duration {
            return Err(bad(anyhow::anyhow!(
                "source offset {offset} s exceeds available audio ({duration} s)"
            )));
        }
        AudioCache::global().invalidate(&path);
        inputs.audio.insert(path, key);
    }
    for device in devices() {
        let path = match &device.kind {
            DeviceKind::Builtin { id } => {
                if cadenza_dsp::device_info(id).is_none() {
                    return Err(error(PLUGIN, format!("unknown built-in device '{id}'")));
                }
                continue;
            }
            DeviceKind::Clap { path, .. } | DeviceKind::Vst3 { path, .. } => path,
        };
        // The engine can fall back to another copy with the same ID. Strict
        // exports require the exact scanned device used by this project.
        let desc = opts
            .plugins
            .as_deref()
            .and_then(|catalog| cadenza_mcp::convert::plugin_ref_of(device, catalog))
            .filter(|desc| desc.path == *path);
        let missing = || {
            error(
                PLUGIN,
                format!(
                    "missing or unscanned plugin '{}' at '{}', run plugin scan",
                    device.name,
                    path.display()
                ),
            )
        };
        let desc = desc.ok_or_else(missing)?;
        let stamp = FileStamp::of(path).ok_or_else(missing)?;
        inputs.plugins.insert(path.clone(), stamp);
        if let Some(state) = device.state.as_deref() {
            plugins::decode_state(&desc.id, state).map_err(incomplete)?;
        }
    }
    if !inputs.plugins.is_empty() {
        if !plugins::SANDBOX_SUPPORTED || opts.hosting.mode != engine::HostingMode::Sandboxed {
            return Err(error(
                PLUGIN,
                "strict plugin rendering requires sandboxed hosting",
            ));
        }
        match &opts.hosting.sandbox.executable {
            Some(p) if !p.is_file() => {
                return Err(error(
                    PLUGIN,
                    format!("missing plugin sandbox '{}'", p.display()),
                ));
            }
            None => {
                plugins::sandbox_path().map_err(|e| error(PLUGIN, e.to_string()))?;
            }
            _ => {}
        }
    }
    Ok(inputs)
}

// The pinned engine returns string warnings even for a sandbox death. Classify
// the known messages for the CLI and fail closed on every other warning too.
fn warning_code(w: &str) -> u8 {
    if [
        "it was bypassed from then on",
        "crashed while loading",
        "sandbox process exited",
        "timed out",
        "stopped working",
        "exited unexpectedly",
        "hung (",
        "crashed (",
    ]
    .iter()
    .any(|phrase| w.contains(phrase))
    {
        CRASH
    } else if w.contains("clips are silent")
        || w.contains("zone is silent")
        || w.contains("cannot be read")
    {
        AUDIO
    } else if w.contains("failed to load")
        || w.contains("not installed")
        || w.contains("unknown built-in")
    {
        PLUGIN
    } else {
        INCOMPLETE
    }
}

pub(crate) fn check_report(report: &MixReport) -> Result<()> {
    if !report.warnings.is_empty() {
        let code = report
            .warnings
            .iter()
            .map(|w| warning_code(w))
            .min_by_key(|code| match *code {
                CRASH => 0,
                AUDIO => 1,
                PLUGIN => 2,
                _ => 3,
            })
            .unwrap_or(INCOMPLETE);
        return Err(error(
            code,
            format!("render rejected: {}", report.warnings.join(" | ")),
        ));
    }
    if std::iter::once(&report.master)
        .chain(report.tracks.iter().map(|t| &t.stats))
        .any(|s| !s.peak_db.is_finite() || !s.rms_db.is_finite() || !s.true_peak_db.is_finite())
    {
        return Err(incomplete("non-finite levels in the engine report"));
    }
    Ok(())
}

pub(crate) fn options(ctx: &mut crate::Context, sample_rate: u32) -> RenderOptions {
    RenderOptions {
        sample_rate,
        plugins: ctx.session.plugins_for_project(),
        hosting: ctx.session.plugin_hosting().clone(),
        ..Default::default()
    }
}

/// Strict preflight for other commands. Exercise device loading and the first
/// processing block offline without running a second full mix analysis.
pub fn validate(ctx: &mut crate::Context) -> Result<()> {
    let mut opts = options(ctx, 48_000);
    let inputs = inspect_inputs(ctx.project(), &opts)?;
    opts.end = Some(Tick(1));
    check_report(&engine::analyze_mix(ctx.project(), &opts).map_err(incomplete)?)?;
    inputs.check()
}

fn number<T: std::str::FromStr>(a: &Args<'_>, key: &str) -> Result<Option<T>> {
    a.get(key)
        .map(|s| s.parse().map_err(|_| anyhow::anyhow!("invalid {key}: {s}")))
        .transpose()
}

fn rate(a: &Args<'_>, key: &str, default: u32) -> Result<u32> {
    let hz = number(a, key)?.unwrap_or(default);
    ensure!(
        (8_000..=384_000).contains(&hz),
        "{key} must be 8000..384000 Hz"
    );
    Ok(hz)
}

fn normalize(a: &Args<'_>) -> Result<Normalize> {
    let peak = number::<f32>(a, "--peak-db")?;
    let lufs = number::<f32>(a, "--target-lufs")?;
    ensure!(
        !a.has("--true-peak") || !a.has("--true-peak-db"),
        "duplicate true-peak ceiling"
    );
    let ceiling = number::<f32>(a, "--true-peak-db")?.or(number(a, "--true-peak")?);
    let loudness = lufs.is_some() || ceiling.is_some();
    let implied = if loudness {
        "loudness"
    } else if peak.is_some() {
        "peak"
    } else {
        "off"
    };
    match a.get("--normalize").unwrap_or(implied) {
        "off" if !loudness && peak.is_none() => Ok(Normalize::Off),
        "peak" if !loudness => {
            let peak_db = peak.unwrap_or(-1.0);
            ensure!(
                (-60.0..=0.0).contains(&peak_db),
                "--peak-db must be -60..0 dBFS"
            );
            Ok(Normalize::Peak { peak_db })
        }
        "loudness" | "lufs" if peak.is_none() => {
            let lufs = lufs.unwrap_or(-14.0);
            let true_peak_db = ceiling.unwrap_or(-1.0);
            ensure!(
                (-60.0..=0.0).contains(&lufs),
                "--target-lufs must be -60..0 LUFS"
            );
            ensure!(
                (-20.0..=0.0).contains(&true_peak_db),
                "--true-peak-db must be -20..0 dBTP"
            );
            Ok(Normalize::Loudness { lufs, true_peak_db })
        }
        _ => bail!(
            "use --normalize off, peak [--peak-db N] or loudness [--target-lufs N --true-peak-db N]"
        ),
    }
}

struct Job {
    dest: PathBuf,
    spec: ExportSpec,
    encoding: ExportOptions,
    bits: u32,
    normalize: Normalize,
    tags: Metadata,
    include_mix: bool,
    allow_overs: bool,
    render_rate: u32,
    range_frames: u64,
}

impl Job {
    fn parse(
        project: &Project,
        args: &[String],
        stems: bool,
        resolve: impl Fn(&str) -> Result<TrackId>,
    ) -> Result<Self> {
        let a = Args::parse(
            args,
            &[
                "--strict",
                "--allow-overs",
                "--tail",
                "--no-tail",
                "--include-mixdown",
                "--pre-fader",
                "--normalize-individually",
            ],
        )?;
        let mut allowed = vec![
            "--strict",
            "--allow-overs",
            "--sample-rate",
            "--output-sample-rate",
            "--format",
            "--bit-depth",
            "--dither",
            "--start",
            "--end",
            "--start-bar",
            "--end-bar",
            "--tail",
            "--no-tail",
            "--normalize",
            "--target-lufs",
            "--true-peak-db",
            "--true-peak",
            "--peak-db",
            "--artist",
            "--album",
            "--title",
            "--date",
            "--genre",
            "--track-number",
            "--comment",
        ];
        if stems {
            allowed.extend([
                "--stems",
                "--track",
                "--include-mixdown",
                "--pre-fader",
                "--normalize-individually",
                "--name",
            ]);
        }
        a.check(1, &allowed)?;
        for key in allowed {
            ensure!(key == "--track" || a.all(key).len() <= 1, "duplicate {key}");
        }
        let requested = a.pos(0)?;
        let dest = PathBuf::from(requested);
        validate_destination(&dest)?;
        let extension = if stems {
            "wav"
        } else {
            dest.extension()
                .and_then(|s| s.to_str())
                // Path::extension ignores a trailing separator or "/.".
                .filter(|ext| requested.ends_with(*ext))
                .context("render expects a .wav or .flac path")?
        };
        let format = a.get("--format").unwrap_or(extension).to_ascii_lowercase();
        ensure!(matches!(format.as_str(), "wav" | "flac"), "use wav or flac");
        ensure!(
            stems || extension.eq_ignore_ascii_case(&format),
            "--format must match the file extension"
        );
        let bits = number(&a, "--bit-depth")?.unwrap_or(if format == "wav" { 32 } else { 24 });
        let mut encoding =
            engine::export_options_for_path(Path::new(&format!("out.{format}")), Some(bits), None)?;
        encoding.dither =
            match a
                .get("--dither")
                .unwrap_or(if bits == 32 { "none" } else { "tpdf" })
            {
                "tpdf" if bits != 32 => Dither::Tpdf,
                "none" | "off" => Dither::None,
                _ => bail!("use --dither none or, for 16/24-bit audio, --dither tpdf"),
            };
        let render_rate = rate(&a, "--sample-rate", 48_000)?;
        let output_rate = rate(&a, "--output-sample-rate", render_rate)?;
        let beat = |key| -> Result<Option<f64>> {
            let n = number::<f64>(&a, key)?;
            ensure!(
                n.is_none_or(|b| b.is_finite() && b >= 0.0),
                "{key} must be a non-negative beat"
            );
            Ok(n)
        };
        let (start, end) = cadenza_mcp::tools::render::resolve_range(
            project,
            beat("--start")?,
            beat("--end")?,
            number(&a, "--start-bar")?,
            number(&a, "--end-bar")?,
        )?;
        ensure!(
            !a.has("--tail") || !a.has("--no-tail"),
            "choose --tail or --no-tail"
        );
        let tail = a.has("--tail") || (!a.has("--no-tail") && end.is_none());
        let end_tick = end.unwrap_or_else(|| project.end_tick());
        if end.is_none() && end_tick == Tick::ZERO {
            return Err(error(
                AUDIO,
                "nothing to render, the project has no timeline material",
            ));
        }
        ensure!(end_tick > start, "end must be after start");
        let first = project.tempo.tick_to_sample(start, render_rate.into());
        let last = project.tempo.tick_to_sample(end_tick, render_rate.into());
        ensure!(
            last > first && last < i64::MAX as u64 / 2,
            "invalid render range"
        );
        // The engine stages stereo 32-bit RIFF files at both rates.
        let seconds = (last - first) as f64 / render_rate as f64
            + if tail {
                engine::MAX_TAIL_SECONDS as f64
            } else {
                0.0
            };
        ensure!(
            seconds * render_rate.max(output_rate) as f64 * 8.0 < (u32::MAX - 128) as f64,
            "render exceeds the 4 GiB WAV limit, choose a shorter range"
        );
        let normalize = normalize(&a)?;
        let individually = a.has("--normalize-individually");
        ensure!(
            !individually || normalize != Normalize::Off,
            "--normalize-individually requires normalization"
        );
        let include_mix = !stems || a.has("--include-mixdown");
        let allow_overs = a.has("--allow-overs");
        ensure!(
            !allow_overs || (bits == 32 && include_mix),
            "--allow-overs requires a 32-bit float WAV mixdown"
        );
        let selected = a
            .all("--track")
            .into_iter()
            .map(resolve)
            .collect::<Result<Vec<_>>>()?;
        let set = if !stems {
            StemSet::None
        } else if !selected.is_empty() {
            ensure!(!a.has("--stems"), "choose --stems or --track");
            for id in &selected {
                ensure!(
                    project
                        .track(*id)
                        .is_some_and(|t| t.kind != TrackKind::Folder),
                    "no audio channel for {id}"
                );
            }
            StemSet::Selected(selected)
        } else {
            match a.get("--stems").unwrap_or("tracks") {
                "tracks" => StemSet::Tracks,
                "buses" => StemSet::Buses,
                _ => bail!("--stems must be tracks or buses"),
            }
        };
        let tag = |key| a.get(key).unwrap_or_default().to_owned();
        let tags = Metadata {
            title: tag("--title"),
            artist: tag("--artist"),
            album: tag("--album"),
            date: tag("--date"),
            genre: tag("--genre"),
            track_number: tag("--track-number"),
            comment: tag("--comment"),
        };
        // The engine's optional per-stem master replay suppresses plugin
        // warnings. Keep one analyzed pass and tap channel outputs directly.
        let spec = ExportSpec {
            start,
            end,
            tail,
            stems: set,
            stems_pre_fader: a.has("--pre-fader"),
            mixdown: include_mix || (normalize != Normalize::Off && !individually),
            format: ExportOptions::wav(WavSampleFormat::Float32),
            sample_rate: Some(output_rate),
            normalize_stems_individually: individually,
            name: if stems {
                stem_base(a.get("--name").unwrap_or(&project.name))
            } else {
                "Mix".into()
            },
            ..Default::default()
        };
        Ok(Self {
            dest,
            spec,
            encoding,
            bits,
            normalize,
            tags,
            include_mix,
            allow_overs,
            render_rate,
            range_frames: last - first,
        })
    }

    fn stage(mut self, mut project: Project, opts: &RenderOptions) -> Result<Staged> {
        let inputs = inspect_inputs(&project, opts)?;
        let stems = self.spec.stems != StemSet::None;
        let mut wanted = engine::stem_tracks(&project, &self.spec.stems)
            .map_err(incomplete)?
            .into_iter()
            .filter(|(id, _)| {
                project
                    .track(*id)
                    .is_some_and(|t| t.kind != TrackKind::Folder)
            })
            .collect::<BTreeMap<_, _>>();
        if stems && wanted.is_empty() {
            return Err(incomplete("no audio channels to export"));
        }
        let temp = staging_dir(&self.dest, ".agent-daw-export-")?;
        self.spec.folder = temp.path().join("float");
        if stems {
            self.reserve_stems(&mut project, &wanted)
                .map_err(incomplete)?;
        }
        let mut report = engine::export_project(&project, opts, &self.spec, &mut |_| true)
            .map_err(incomplete)?;
        check_report(&report.mix)?;
        let mut mix_pending = self.spec.mixdown;
        for file in &mut report.files {
            if let Some(id) = file.track_id {
                file.name = wanted
                    .remove(&id)
                    .ok_or_else(|| incomplete("duplicate or unexpected stem"))?;
            } else if mix_pending {
                mix_pending = false;
            } else {
                return Err(incomplete("duplicate or unexpected mixdown"));
            }
        }
        if !wanted.is_empty() || mix_pending {
            return Err(incomplete("missing stem or mixdown"));
        }
        let out = temp.path().join("finished");
        fs::create_dir(&out).map_err(incomplete)?;
        let data = self.finish(&report, &out, stems).map_err(incomplete)?;
        let source = if stems {
            sync_directory(&out).map_err(incomplete)?;
            out
        } else {
            out.join(self.dest.file_name().context("missing output name")?)
        };
        Ok(Staged {
            _temp: temp,
            inputs,
            source,
            dest: self.dest,
            data,
        })
    }

    // The engine detects byte-identical names. Ask the actual staging volume
    // about case, Unicode normalization and short aliases before the engine
    // opens any intermediate WAV for writing. Only the private project copy
    // acquires suffixes. Reports and metadata retain the original track names.
    fn reserve_stems(
        &self,
        project: &mut Project,
        wanted: &BTreeMap<TrackId, String>,
    ) -> Result<()> {
        let folder = &self.spec.folder;
        fs::create_dir(folder)?;
        let base = sanitize_file_name(&self.spec.name);
        if self.spec.mixdown {
            File::create_new(folder.join(format!("{base}.wav")))?;
        }
        for track in &mut project.tracks {
            if !wanted.contains_key(&track.id) {
                continue;
            }
            let stem = sanitize_file_name(&track.name);
            for n in 2.. {
                let path = folder.join(format!("{base} - {}.wav", sanitize_file_name(&track.name)));
                match File::create_new(&path) {
                    Ok(_) => break,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        track.name = format!("{stem} ({n})");
                    }
                    Err(e) => {
                        return Err(e).with_context(|| format!("reserving '{}'", path.display()));
                    }
                }
            }
        }
        Ok(())
    }

    fn finish(&self, report: &engine::ExportReport, out: &Path, stems: bool) -> Result<Value> {
        let hz = self.spec.sample_rate.unwrap_or(self.render_rate);
        let ext = engine::format_extension(&self.encoding.format);
        let render_frames = (report.mix.duration_seconds * self.render_rate as f64).round() as u64;
        let max_tail = if self.spec.tail {
            (engine::MAX_TAIL_SECONDS as f64 * self.render_rate as f64).ceil() as u64
        } else {
            0
        };
        ensure!(
            (self.range_frames..=self.range_frames + max_tail).contains(&render_frames),
            "render length does not match the requested range"
        );
        let frames = (render_frames * u64::from(hz)).div_ceil(self.render_rate.into());
        ensure!(frames > 0, "empty render");
        let mut notes = Vec::new();
        let mut files = Vec::new();
        let mut total_bytes = 0;
        let mut shared_gain = 0.0;
        let mut mix_stats = None;
        if let Some(mix) = report.files.iter().find(|f| f.track_id.is_none()) {
            let (gain, note) = engine::normalize_gain(self.normalize, &mix.stats);
            notes.extend(note);
            shared_gain = gain;
        }
        for file in &report.files {
            let stem = file.track_id.is_some();
            if !stem && !self.include_mix {
                continue;
            }
            let individual = stem && self.spec.normalize_stems_individually;
            let gain = if individual {
                let (gain, note) = engine::normalize_gain(self.normalize, &file.stats);
                notes.extend(note.map(|s| format!("{}: {s}", file.name)));
                gain
            } else {
                shared_gain
            };
            let name = if stems {
                PathBuf::from(file.path.file_name().context("missing stem name")?)
                    .with_extension(ext)
            } else {
                PathBuf::from(self.dest.file_name().context("missing output name")?)
            };
            let staged = out.join(&name);
            let path = if stems {
                self.dest.join(&name)
            } else {
                self.dest.clone()
            };
            let stats = self
                .encode(file, &staged, gain, hz, frames)
                .with_context(|| format!("encoding '{}'", path.display()))?;
            if !stem {
                // A stochastic device or final sample-rate conversion can
                // change peaks after a previously safe analysis of the mix.
                ensure!(
                    self.allow_overs || (stats.clipped_samples == 0 && stats.true_peak_db <= 0.0),
                    "master rejected ({:.3} dBTP, {} full-scale samples). Reduce level, use --normalize loudness --true-peak-db -1, or keep a 32-bit float WAV with --allow-overs",
                    stats.true_peak_db,
                    stats.clipped_samples
                );
                mix_stats = Some(stats);
            }
            if stats.true_peak_db > 0.0 || stats.clipped_samples > 0 {
                notes.push(format!(
                    "{}: {:.2} dBTP, reduce level before playback",
                    file.name, stats.true_peak_db
                ));
            }
            if file.stats.peak_db <= engine::FLOOR_DB {
                notes.push(format!("{}: silent before dither", file.name));
            }
            if (!stem || individual)
                && let Normalize::Loudness { true_peak_db, .. } = self.normalize
            {
                ensure!(
                    stats.true_peak_db <= true_peak_db + 0.01,
                    "{} exceeds the requested true-peak ceiling after encoding",
                    path.display()
                );
            }
            let bytes = fs::metadata(&staged)?.len();
            total_bytes += bytes;
            files.push(json!({
                "path":path, "name":file.name, "track_id":file.track_id, "bytes":bytes,
                "sample_rate":hz, "frames":frames, "duration_seconds":frames as f64 / hz as f64,
                "gain_db":gain, "peak_db":stats.peak_db, "true_peak_db":stats.true_peak_db,
                "rms_db":stats.rms_db, "lufs_integrated":stats.lufs_integrated,
                "clipped_samples":stats.clipped_samples,
            }));
        }
        let mut text = format!(
            "{} files={} {hz}Hz {}bit {ext}",
            self.dest.display(),
            files.len(),
            self.bits
        );
        if let Some(s) = mix_stats {
            text.push_str(&format!(
                " {:.2}LUFS {:.2}dBTP",
                s.lufs_integrated, s.true_peak_db
            ));
        }
        for note in &notes {
            text.push_str(&format!("\n{note}"));
        }
        let mut data = json!({
            "text":text, "path":self.dest, "strict":true, "format":ext, "allow_overs":self.allow_overs,
            "render_sample_rate":self.render_rate, "sample_rate":hz,
            "bit_depth":self.bits, "dither":self.encoding.dither, "normalize":self.normalize,
            "start_beat":self.spec.start.beats(), "end_beat":self.spec.end.map(|t| t.beats()),
            "tail":self.spec.tail, "frames":frames, "duration_seconds":frames as f64 / hz as f64,
            "latency_samples":report.mix.latency_samples, "master":report.mix.master,
            "files":files, "total_bytes":total_bytes, "notes":notes, "warnings":[],
        });
        if let Some(stats) = mix_stats {
            data["file"] = json!(stats);
            data["gain_db"] = json!(shared_gain);
        }
        Ok(data)
    }

    fn encode(
        &self,
        file: &engine::ExportedFile,
        path: &Path,
        gain: f32,
        hz: u32,
        frames: u64,
    ) -> Result<LevelStats> {
        ensure!(
            file.sample_rate == hz && (file.duration_seconds * hz as f64).round() as u64 == frames,
            "incomplete float render"
        );
        ensure!(!path.try_exists()?, "duplicate output name");
        if self.bits == 32 && gain == 0.0 && self.tags.is_empty() {
            fs::rename(&file.path, path)?;
        } else {
            let mut buffer = audio::decode_file(&file.path)?;
            ensure!(
                buffer.frames() as u64 == frames
                    && buffer.num_channels() == 2
                    && buffer.sample_rate() == hz,
                "incorrect float render length or format"
            );
            if gain != 0.0 {
                buffer.apply_gain(cadenza_core::db_to_gain(gain));
            }
            ensure!(
                buffer.channels().iter().flatten().all(|x| x.is_finite()),
                "non-finite sample"
            );
            ensure!(
                self.bits == 32 || buffer.peak() <= 1.0,
                "integer output would clip, reduce gain, normalize, or keep a 32-bit float WAV (use --allow-overs for a hot master)"
            );
            let mut tags = self.tags.clone();
            if file.track_id.is_some() && !tags.title.is_empty() {
                tags.title.push_str(&format!(" - {}", file.name));
            }
            if matches!(self.encoding.format, audio::ExportFormat::Flac { .. }) && self.bits == 24 {
                write_flac24(path, &buffer, self.encoding.dither, &tags)?;
            } else {
                audio::export_with_metadata(&buffer, path, &self.encoding, &tags)?;
            }
            fs::remove_file(&file.path)?;
        }
        sync_output(path)?;
        verify_audio(path, Some((hz, self.bits, frames)))?
            .1
            .context("no output measurement")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn publish_new(source: &Path, dest: &Path) -> io::Result<()> {
    // rustix maps NOREPLACE to renameatx_np(RENAME_EXCL) on macOS and
    // renameat2(RENAME_NOREPLACE) on Linux. Unsupported volumes must fail closed.
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, dest, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(windows)]
fn publish_new(source: &Path, dest: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
        // Get a fully qualified extended-length path. Never resolve a symlink
        // that appeared at the destination itself after the preflight.
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let full = output_parent(path).canonicalize()?.join(name);
        let mut wide: Vec<u16> = full.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        wide.push(0);
        Ok(wide)
    }

    let from = wide_path(source)?;
    let to = wide_path(dest)?;
    // SAFETY: both UTF-16 buffers are NUL-terminated and live through the call.
    // Neither REPLACE_EXISTING nor COPY_ALLOWED is set. Files and directories
    // move in one same-volume rename or stay in staging for cleanup.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn publish_new(source: &Path, dest: &Path) -> io::Result<()> {
    if source.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "atomic directory publication is unavailable on this platform",
        ));
    }
    fs::hard_link(source, dest)
}

// Keep publication out of spawn_blocking. If the calling task is cancelled,
// dropping the worker result only removes its private directory.
pub(crate) struct Staged {
    pub(crate) _temp: tempfile::TempDir,
    pub(crate) inputs: Inputs,
    pub(crate) source: PathBuf,
    pub(crate) dest: PathBuf,
    pub(crate) data: Value,
}

impl Staged {
    pub(crate) fn publish(self) -> Result<Value> {
        self.inputs.check()?;
        publish_new(&self.source, &self.dest)
            .with_context(|| {
                format!(
                    "cannot publish '{}' without overwriting",
                    self.dest.display()
                )
            })
            .map_err(incomplete)?;
        // The rename is the commit point. Failure to sync a directory after that
        // must never falsely report that no files were published.
        let _ = sync_directory(output_parent(&self.dest));
        Ok(self.data)
    }
}

pub async fn run(ctx: &mut crate::Context, args: &[String]) -> Result<Value> {
    let (stems, rest) = match args {
        [cmd, sub, rest @ ..] if cmd == "project" && sub == "validate" => {
            let a = Args::parse(rest, &["--strict"])?;
            a.check(0, &["--strict", "--sample-rate"])?;
            let hz = rate(&a, "--sample-rate", 48_000)?;
            let opts = options(ctx, hz);
            let project = ctx.project().clone();
            return tokio::task::spawn_blocking(move || {
                let inputs = inspect_inputs(&project, &opts)?;
                let report = engine::analyze_mix(&project, &opts).map_err(incomplete)?;
                check_report(&report)?;
                inputs.check()?;
                let tracks = project.tracks.len();
                Ok(json!({
                    "valid":true,"strict":true,"tracks":tracks,"audio_files":inputs.audio.len(),
                    "plugin_files":inputs.plugins.len(),"sample_rate":hz,"warnings":[],
                    "duration_seconds":report.duration_seconds,"master":report.master,
                    "text":format!("valid strict tracks={tracks} audio={} plugins={} {hz}Hz", inputs.audio.len(), inputs.plugins.len()),
                }))
            }).await.map_err(incomplete)?;
        }
        [cmd, rest @ ..] if cmd == "render" => (false, rest),
        [cmd, sub, rest @ ..] if cmd == "export" && sub == "stems" => (true, rest),
        _ => bail!("expected project validate, render PATH or export stems DIR"),
    };
    let job = Job::parse(ctx.project(), rest, stems, |id| ctx.refs.track(id))?;
    let opts = options(ctx, job.render_rate);
    let project = ctx.project().clone();
    let mut staged = tokio::task::spawn_blocking(move || job.stage(project, &opts))
        .await
        .map_err(incomplete)??;
    if let Some(files) = staged.data["files"].as_array_mut() {
        for file in files {
            if let Some(id) = file["track_id"].as_str() {
                file["track"] = json!(ctx.refs.id(id));
            }
        }
    }
    staged.publish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadenza_model::{Clip, Device, Track};

    fn fixture(dir: &Path) -> Project {
        let input = dir.join("source.wav");
        let tone = (0..24_000)
            .map(|i| (std::f32::consts::TAU * i as f32 / 48.0).sin() * 0.5)
            .collect::<Vec<_>>();
        let buffer = audio::AudioBuffer::from_planar(48_000, vec![tone.clone(), tone]).unwrap();
        audio::export(
            &buffer,
            &input,
            &ExportOptions::wav(WavSampleFormat::Float32),
        )
        .unwrap();
        let mut p = Project::new("Mix");
        let mut t = Track::new("Audio", TrackKind::Audio);
        t.clips
            .push(Clip::audio("source", Tick::ZERO, Tick(960), input));
        p.tracks.push(t);
        p
    }

    fn stage(p: &Project, dest: &Path, stems: bool, flags: &str) -> Result<Staged> {
        let args = std::iter::once(dest.to_str().unwrap())
            .chain(flags.split_whitespace())
            .map(String::from)
            .collect::<Vec<_>>();
        let job = Job::parse(p, &args, stems, |_| Ok(p.tracks[0].id))?;
        let opts = RenderOptions {
            sample_rate: job.render_rate,
            ..Default::default()
        };
        job.stage(p.clone(), &opts)
    }

    #[test]
    fn formats_round_trip_with_dither_gain_tags_and_range() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        for (ext, bits) in [
            ("wav", 32),
            ("wav", 16),
            ("wav", 24),
            ("flac", 16),
            ("flac", 24),
        ] {
            let dest = tmp.path().join(format!("Final {bits}.{ext}"));
            let flags = format!(
                "--strict --start 0.25 --end 0.75 --bit-depth {bits} --output-sample-rate 44100 --normalize peak --peak-db -2 --artist Name"
            );
            let result = stage(&p, &dest, false, &flags)?.publish()?;
            assert_eq!(result["frames"], 11025);
            assert_eq!(result["bit_depth"], bits);
            assert_eq!(result["dither"], if bits == 32 { "none" } else { "tpdf" });
            assert!((result["file"]["peak_db"].as_f64().unwrap() + 2.0).abs() < 0.01);
            assert_eq!(audio::decode_file(&dest)?.frames(), 11025);
            if ext == "wav" {
                assert!(
                    audio::tags::read_wav_info(&dest)?.contains(&("IART".into(), "Name".into()))
                );
            }
        }
        Ok(())
    }

    #[test]
    fn encoded_master_rejects_clipping_and_intersample_overs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut p = fixture(tmp.path());
        p.tracks[0].channel.volume_db = 12.0;
        let dest = tmp.path().join("mix.wav");
        let err = stage(&p, &dest, false, "").err().unwrap();
        assert!(err.to_string().contains("master rejected"), "{err:#}");
        assert!(stage(&p, &dest, false, "--allow-overs --bit-depth 24").is_err());
        assert!(!dest.exists());
        let hot = stage(&p, &dest, false, "--allow-overs")?.publish()?;
        assert!(hot["file"]["clipped_samples"].as_u64().unwrap() > 0);
        assert!(audio::decode_file(&dest)?.peak() > 1.0);
        let stems = tmp.path().join("stems");
        assert!(stage(&p, &stems, true, "--include-mixdown").is_err());
        assert!(!stems.exists());
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            let raw = stage(&p, &stems, true, "")?.publish()?;
            assert!(raw["files"][0]["peak_db"].as_f64().unwrap() > 0.0);
        }

        // Samples at +/-0.85, but the reconstructed 12 kHz tone exceeds 0 dBTP.
        p.tracks[0].channel.volume_db = 0.0;
        let tone = [0.85, 0.85, -0.85, -0.85].repeat(6_000);
        let buffer = audio::AudioBuffer::from_planar(48_000, vec![tone.clone(), tone])?;
        audio::export(
            &buffer,
            tmp.path().join("source.wav"),
            &ExportOptions::wav(WavSampleFormat::Float32),
        )?;
        let dest = tmp.path().join("mix.flac");
        let err = stage(&p, &dest, false, "--bit-depth 16").err().unwrap();
        assert!(err.to_string().contains("0 full-scale samples"), "{err:#}");
        assert!(!dest.exists());
        let safe = stage(
            &p,
            &dest,
            false,
            "--normalize loudness --target-lufs -1 --true-peak-db -1",
        )?
        .publish()?;
        assert!(safe["file"]["true_peak_db"].as_f64().unwrap() <= -0.99);
        assert_eq!(safe["file"]["clipped_samples"], 0);
        Ok(())
    }

    #[test]
    fn no_bypass_or_silent_fallback_for_invalid_inputs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        let dest = tmp.path().join("mix.wav");
        let mut bad = p.clone();
        let mut plugin = Device::builtin("gain", "Unavailable");
        plugin.kind = DeviceKind::Clap {
            plugin_id: "unknown".into(),
            path: tmp.path().join("missing.clap"),
        };
        bad.master.inserts.push(plugin);
        let err = stage(&bad, &dest, false, "").err().unwrap();
        assert!(err.to_string().contains("missing or unscanned plugin"));
        let mut warning = p.clone();
        let mut device = Device::builtin("gain", "Bad parameter");
        device.params.insert("unknown".into(), 1.0);
        warning.master.inserts.push(device);
        let err = stage(&warning, &dest, false, "").err().unwrap();
        assert!(err.to_string().contains("has no parameter"));
        let mut offset = p.clone();
        if let ClipContent::Audio { offset_seconds, .. } = &mut offset.tracks[0].clips[0].content {
            *offset_seconds = 0.6;
        }
        let err = stage(&offset, &dest, false, "").err().unwrap();
        assert!(err.to_string().contains("source offset"));
        let mut missing_zone = p.clone();
        let zone = cadenza_model::SampleZone::full_keyboard(tmp.path().join("missing.wav"), 60);
        let sampler = Device::builtin("sampler", "Sampler").with_zones(vec![zone]);
        missing_zone
            .tracks
            .push(Track::new("Keys", TrackKind::Instrument).with_instrument(sampler));
        let err = stage(&missing_zone, &dest, false, "").err().unwrap();
        assert!(err.to_string().contains("missing.wav"));
        let source = tmp.path().join("source.wav");
        File::options().write(true).open(&source)?.set_len(10_000)?;
        assert!(stage(&p, &dest, false, "").is_err());
        fs::remove_file(source)?;
        assert!(stage(&p, &dest, false, "").is_err());
        assert_eq!(tmp.path().read_dir()?.count(), 0);
        Ok(())
    }

    #[test]
    fn flac24_bounds_rice_expansion_and_preserves_pcm_and_compression() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        // A 256-sample noise burst followed by silence makes flacenc 0.5.1
        // select a Rice-coded frame of over 300 MB. Never serialize it.
        let mut samples = vec![0.0; 2 * 4096];
        let mut seed = 0x789000_u32;
        for sample in &mut samples[..2 * 256] {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *sample = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
        }
        // Include ordinary compressible blocks and a short final block.
        for i in 0..12_000 {
            let tone = (std::f32::consts::TAU * i as f32 / 48.0).sin() * 0.5;
            samples.extend([tone, -tone]);
        }
        let buffer = audio::AudioBuffer::from_interleaved(48_000, 2, &samples)?;
        let path = tmp.path().join("master.flac");
        let tags = Metadata {
            title: "Test mix".into(),
            ..Default::default()
        };
        write_flac24(&path, &buffer, Dither::Tpdf, &tags)?;
        let mut bytes = fs::read(&path)?;
        let max_frame = u32::from_be_bytes([0, bytes[15], bytes[16], bytes[17]]);
        assert!(max_frame <= 4096 * 6 + 16);
        if usize::BITS >= 64 {
            assert!(bytes.len() < samples.len() * 3);
        }
        assert_eq!(audio::tags::read_flac_comments(&bytes), ["TITLE=Test mix"]);
        verify_audio(&path, Some((48_000, 24, buffer.frames() as u64)))?;
        let decoded = audio::decode_file(&path)?;
        assert_eq!(
            audio::export::quantize(&decoded, 24, Dither::None),
            audio::export::quantize(&buffer, 24, Dither::Tpdf)
        );
        // A bad STREAMINFO checksum must still fail strict verification.
        assert_ne!(&bytes[26..42], &[0; 16]);
        bytes[26] ^= 1;
        fs::write(&path, &bytes)?;
        assert!(
            verify_audio(&path, None)
                .unwrap_err()
                .to_string()
                .contains("checksum")
        );
        bytes[26..42].fill(0);
        fs::write(&path, bytes)?;
        assert!(verify_audio(&path, Some((48_000, 24, buffer.frames() as u64))).is_err());
        Ok(())
    }

    #[test]
    fn flac24_round_trips_short_and_exact_blocks_without_dither() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        for frames in [1, 25, 4095, 4096, 4097, 8192] {
            let path = tmp.path().join(format!("{frames}.flac"));
            let mut pcm = vec![0.0; frames * 2];
            pcm[0] = -0.5;
            pcm[frames * 2 - 1] = 0.125;
            let buffer = audio::AudioBuffer::from_interleaved(48_000, 2, &pcm)?;
            write_flac24(&path, &buffer, Dither::None, &Metadata::default())?;
            verify_audio(&path, Some((48_000, 24, frames as u64)))?;
            let decoded = audio::decode_file(&path)?;
            assert_eq!(decoded.channels(), buffer.channels());
        }
        Ok(())
    }

    #[test]
    fn rejects_mid_stream_corruption_and_nonfinite_samples() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fixture(tmp.path());
        let source = tmp.path().join("source.wav");
        let mut buffer = audio::decode_file(&source)?;
        let path = tmp.path().join("source.flac");
        audio::export(
            &buffer,
            &path,
            &ExportOptions::flac(audio::FlacBitDepth::Bits24),
        )?;
        verify_audio(&path, None)?;
        let mut bytes = fs::read(&path)?;
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0x80;
        fs::write(&path, bytes)?;
        assert!(verify_audio(&path, None).is_err());
        buffer.channel_mut(0)[200] = f32::NAN;
        audio::export(
            &buffer,
            &source,
            &ExportOptions::wav(WavSampleFormat::Float32),
        )?;
        assert!(verify_audio(&source, None).is_err());
        Ok(())
    }

    #[test]
    fn sandbox_warning_rejects_an_otherwise_complete_report() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        let mut report = engine::analyze_mix(&p, &RenderOptions::default())?;
        check_report(&report)?;
        for reason in [
            "crashed (SIGSEGV)",
            "exited unexpectedly (code 7)",
            "hung (no audio within 100 ms)",
            "stopped working (lost)",
        ] {
            let warning =
                format!("master: CLAP plugin 'test' {reason}; it was bypassed from then on");
            report.warnings = vec![warning.clone()];
            assert_eq!(warning_code(&warning), CRASH);
            assert!(check_report(&report).is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_options() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        let dest = tmp.path().join("test.flac");
        for flags in [
            "--bit-depth 32",
            "--sample-rate 1",
            "--start NaN",
            "--start 2 --end 1",
            "--start 2 --end-bar 3",
            "--normalize peak --target-lufs -14",
            "--target-lufs NaN",
            "--format wav",
            "--no-tail --tail",
            "--track @t1",
        ] {
            assert!(stage(&p, &dest, false, flags).is_err(), "{flags}");
        }
        for path in ["test.wav/", "test.wav/."] {
            assert!(stage(&p, &tmp.path().join(path), false, "").is_err());
        }
        assert!(!dest.exists());
        Ok(())
    }

    #[test]
    fn windows_device_names_are_reserved_even_with_extensions() {
        for name in [
            "con",
            "Nul.wav",
            "AUX .foo.wav",
            "pRn",
            "CONOUT$",
            "conin$.wav",
            "COM1",
            "lpt9",
            "com¹.track",
            "lpt².wav",
            "com³",
        ] {
            assert!(windows_device_name(name), "{name}");
        }
        for name in ["Console", "_nul", "LPT", "COM10", "piano.aux", "Mix - CON"] {
            assert!(!windows_device_name(name), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_rejects_aliases_and_keeps_staged_files_permanent() -> Result<()> {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TEMPORARY;

        for path in [
            "Nul.wav",
            "AUX.dir/out",
            "notes:mix.wav",
            "takes.",
            "takes ",
            r"\\.\pipe\out.wav",
            "bad\0name.wav",
        ] {
            assert!(validate_destination(Path::new(path)).is_err(), "{path:?}");
        }
        for path in [
            r"C:\Mix 1\out.wav",
            r"\\server\share\mix",
            r"\\?\C:\Music\mix",
        ] {
            validate_destination(Path::new(path))?;
        }
        let tmp = tempfile::tempdir()?;
        let mut p = fixture(tmp.path());
        p.name = " .NUL.take. ".into();
        let dest = tmp.path().join("Ścieżki");
        stage(&p, &dest, true, "--include-mixdown")?.publish()?;
        for name in ["_NUL.take.wav", "_NUL.take - Audio.wav"] {
            let path = dest.join(name);
            assert_eq!(
                path.metadata()?.file_attributes() & FILE_ATTRIBUTE_TEMPORARY,
                0
            );
            assert!(audio::decode_file(&path)?.peak() > 0.0);
        }
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn filesystem_aliases_never_mix_up_stem_audio_or_labels() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut p = fixture(tmp.path());
        let names = ["Café", "CAfÉ", "Cafe\u{301}", "Café", "Café (2)"];
        p.tracks[0].name = names[0].into();
        for name in &names[1..] {
            p.tracks.push(Track::new(*name, TrackKind::Audio));
        }
        let dest = tmp.path().join("Ścieżki i grupy");
        let data = stage(&p, &dest, true, "--no-tail")?.publish()?;
        assert_eq!(dest.read_dir()?.count(), names.len());
        for (i, name) in names.iter().enumerate() {
            let file = &data["files"][i];
            assert_eq!(file["name"], *name);
            assert_eq!(file["track_id"], json!(p.tracks[i].id));
            let path = file["path"].as_str().unwrap();
            assert_eq!(audio::decode_file(path)?.peak() > 0.0, i == 0);
        }
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn atomic_stems_and_shared_gain_even_for_duplicate_names() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut p = fixture(tmp.path());
        p.tracks.push(Track::new("Audio", TrackKind::Audio));
        let dest = tmp.path().join("stems");
        let staged = stage(
            &p,
            &dest,
            true,
            "--include-mixdown --normalize loudness --target-lufs -1 --true-peak-db -2 --format wav",
        )?;
        assert!(!dest.exists());
        let data = staged.publish()?;
        let files = data["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(dest.read_dir()?.count(), 3);
        assert!(data["file"]["true_peak_db"].as_f64().unwrap() <= -1.99);
        for f in files {
            assert_eq!(f["gain_db"], data["gain_db"]);
            assert!(Path::new(f["path"].as_str().unwrap()).is_file());
        }
        Ok(())
    }

    #[test]
    fn late_stem_error_leaves_no_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut p = fixture(tmp.path());
        p.tracks[0].channel.volume_db = 12.0;
        p.tracks.insert(0, Track::new("First", TrackKind::Audio));
        let dest = tmp.path().join("stems");
        let err = stage(&p, &dest, true, "--bit-depth 16").err().unwrap();
        assert!(err.to_string().contains("would clip"), "{err:#}");
        assert_eq!(tmp.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn destination_races_and_changed_inputs_never_publish() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        let mix = tmp.path().join("Master.WAV");
        let staged = stage(&p, &mix, false, "")?;
        fs::write(&mix, b"old")?;
        assert!(staged.publish().is_err());
        assert!(stage(&p, &mix, false, "").is_err());
        assert_eq!(fs::read(&mix)?, b"old");
        let stems = tmp.path().join("stems");
        let staged = stage(&p, &stems, true, "")?;
        fs::create_dir(&stems)?;
        assert!(staged.publish().is_err());
        assert_eq!(stems.read_dir()?.count(), 0);
        let second = tmp.path().join("master2.wav");
        let staged = stage(&p, &second, false, "")?;
        fs::remove_file(tmp.path().join("source.wav"))?;
        assert!(staged.publish().is_err());
        assert!(!second.exists());
        assert_eq!(tmp.path().read_dir()?.count(), 2);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_created_after_staging_wins() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = fixture(tmp.path());
        let dest = tmp.path().join("mix.wav");
        let missing = tmp.path().join("not-created.wav");
        let staged = stage(&p, &dest, false, "")?;
        std::os::unix::fs::symlink(&missing, &dest)?;
        assert!(staged.publish().is_err());
        assert_eq!(fs::read_link(dest)?, missing);
        assert!(!missing.exists());
        assert_eq!(tmp.path().read_dir()?.count(), 2);
        Ok(())
    }

    // See docs/export.md for the pinned upstream sandbox fixture. Use a
    // separate CLI process so the child sees the production sandbox entrypoint.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires agent-daw and Cadenza's clap_crash example"]
    fn real_clap_crash_mid_render() -> Result<()> {
        use std::process::Command;
        let bin = fs::canonicalize(std::env::var("AGENT_DAW_BIN")?)?;
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        fixture(dir);
        fs::copy(
            std::env::var("AGENT_DAW_CRASH_CLAP")?,
            dir.join("Crash.clap"),
        )?;
        let cli = |args: &[&str], code| -> Result<()> {
            let result = Command::new(&bin)
                .current_dir(dir)
                .args(["--home", "session", "--json"])
                .args(args)
                .output()?;
            let json: Value = serde_json::from_slice(&result.stdout)
                .with_context(|| String::from_utf8_lossy(&result.stderr).into_owned())?;
            assert_eq!(result.status.code(), Some(code), "{args:?}: {json}");
            if code == 22 {
                assert_eq!(json["code"], 22);
                assert!(
                    json["error"].as_str().unwrap().contains("SIGABRT"),
                    "{json}"
                );
            }
            Ok(())
        };
        cli(&["project", "new", "Crash"], 0)?;
        cli(&["plugin", "scan", "--path", "Crash.clap"], 0)?;
        cli(&["audio", "import", "source.wav", "--at", "0"], 0)?;
        cli(&["fx", "add", "@t1", "clap:dev.cadenza.test.crash"], 0)?;
        cli(&["render", "previous.wav"], 0)?;
        let original = fs::read(dir.join("previous.wav"))?;
        cli(
            &[
                "automation",
                "set",
                "@f1",
                "crash_now",
                "--point",
                "0,0",
                "--point",
                "0.49,0",
                "--point",
                "0.5,1",
            ],
            0,
        )?;
        cli(&["project", "validate", "--strict"], 22)?;
        cli(&["render", "bad.wav", "--strict"], 22)?;
        cli(&["export", "stems", "stems", "--format", "flac"], 22)?;
        assert_eq!(fs::read(dir.join("previous.wav"))?, original);
        assert!(!dir.join("bad.wav").exists() && !dir.join("stems").exists());
        assert!(dir.read_dir()?.all(|f| {
            !f.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".agent-daw-export-")
        }));
        Ok(())
    }
}
