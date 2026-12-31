//! Strict, level-matched auditions of the same region of the full mix.
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result, ensure};
use cadenza_analysis::LevelStats;
use cadenza_core::{ClipId, Tick, db_to_gain};
use cadenza_engine::{RenderOptions, render_to_wav};
use cadenza_model::{Command, Document, Project, humanize::Plan};
use cadenza_plugin_host::PluginCatalog;
use serde_json::{Value, json};

use crate::{
    Context, error,
    export::{Staged, check_report, incomplete, inspect_inputs, verify_audio},
};

const RATE: u32 = 48_000;
const TARGET_LUFS: f32 = -14.0;
const CEILING_DBTP: f32 = -1.0;
const PEAK_MARGIN_DB: f32 = 0.01;

pub(super) async fn render(
    ctx: &Context,
    clip: ClipId,
    a: &Plan,
    b: &Plan,
    out: &Path,
    start: Option<f64>,
    end: Option<f64>,
) -> Result<Value> {
    let project = ctx.project();
    let (_, source) = project.find_clip(clip).context("unknown MIDI clip")?;
    for beat in [start, end].into_iter().flatten() {
        ensure!(
            beat.is_finite() && beat >= 0.0,
            "expected a finite non-negative absolute beat"
        );
    }
    let start = start.map(Tick::from_beats).unwrap_or(source.start);
    let end = match end {
        Some(beat) => Tick::from_beats(beat),
        None => Tick(
            source
                .start
                .0
                .checked_add(source.length.0)
                .context("clip end overflow")?,
        ),
    };
    ensure!(end > start, "end must be after start");
    ensure!(out.file_name().is_some(), "specify a new output directory");

    // Keep the session (including its lazy plugin catalog) untouched. The project
    // already contains the resolved media paths used by normal offline exports.
    let catalog = cadenza_mcp::session::uses_plugins(project)
        .then(|| ctx.session.plugin_cache_path().to_owned());
    let hosting = ctx.session.plugin_hosting().clone();
    let project = project.clone();
    let commands = [a.command(clip), b.command(clip)];
    let dest = out.to_owned();
    let staged = tokio::task::spawn_blocking(move || {
        let opts = RenderOptions {
            sample_rate: RATE,
            start,
            end: Some(end),
            plugins: catalog.map(|path| Arc::new(PluginCatalog::load_or_default(path))),
            hosting,
            ..Default::default()
        };
        stage(&project, &opts, commands, dest)
    })
    .await
    .map_err(incomplete)??;
    // A cancelled caller must never publish a detached worker's files.
    staged.publish()
}

fn stage(
    project: &Project,
    opts: &RenderOptions,
    [a, b]: [Option<Command>; 2],
    dest: PathBuf,
) -> Result<Staged> {
    let end = opts.end.context("missing comparison end")?;
    let first = project.tempo.tick_to_sample(opts.start, RATE.into());
    let last = project.tempo.tick_to_sample(end, RATE.into());
    ensure!(
        last > first && last < i64::MAX as u64 / 2,
        "invalid render range"
    );
    let frames = last - first;
    ensure!(
        frames <= u64::from(u32::MAX - 128) / 8,
        "render exceeds the 4 GiB WAV limit, choose a shorter range"
    );
    match fs::symlink_metadata(&dest) {
        Ok(_) => {
            return Err(incomplete(format!(
                "destination '{}' exists, choose a new directory",
                dest.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(incomplete(e)),
    }
    // The only edits are note patches. Media and plugin inputs are shared by all
    // three passes, and Staged checks their stamps again just before publication.
    let inputs = inspect_inputs(project, opts)?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(incomplete)?;
    let temp = tempfile::Builder::new()
        .prefix(".agent-daw-compare-")
        .tempdir_in(parent)
        .map_err(incomplete)?;
    let source = temp.path().join("finished");
    fs::create_dir(&source).map_err(incomplete)?;

    let mut takes = Vec::new();
    let mut target = TARGET_LUFS;
    for (name, command) in [("original", None), ("a", a), ("b", b)] {
        let mut doc;
        let mix = if let Some(command) = command {
            doc = Document::new(project.clone());
            doc.execute(command)?;
            doc.project()
        } else {
            project
        };
        let raw = temp.path().join(format!("{name}.wav"));
        let report = render_to_wav(mix, opts, &raw).map_err(incomplete)?;
        check_report(&report)?;
        // Measure the actual take, including inter-sample peaks at the cut.
        // A second pass through a stochastic instrument could sound different.
        let stats = measure(&raw, frames).map_err(incomplete)?;
        ensure!(
            stats.lufs_integrated > -70.0,
            error(
                20,
                format!("{name} mix is silent or below the integrated loudness gate in this range")
            )
        );
        // Lower the shared target to accommodate the most transient take. Keep
        // a small rounding margin, without compressing or limiting any variant.
        target =
            target.min(stats.lufs_integrated + CEILING_DBTP - PEAK_MARGIN_DB - stats.true_peak_db);
        takes.push((name, raw, stats));
    }
    ensure!(
        target > -70.0,
        error(
            20,
            "cannot match the mixes above the loudness gate with safe true peaks"
        )
    );

    let mut files = Vec::new();
    for (name, raw, input) in takes {
        let file = format!("{name}.wav");
        let output = source.join(&file);
        let (gain, stats) = match_loudness(&raw, &output, frames, input, target)
            .with_context(|| format!("matching {name}"))
            .map_err(incomplete)?;
        fs::remove_file(raw).map_err(incomplete)?;
        files.push(json!({
            "variant":name, "path":dest.join(file), "gain_db":gain,
            "input_lufs_integrated":input.lufs_integrated, "input_true_peak_db":input.true_peak_db,
            "lufs_integrated":stats.lufs_integrated, "peak_db":stats.peak_db,
            "true_peak_db":stats.true_peak_db, "clipped_samples":stats.clipped_samples,
        }));
    }
    File::open(&source)
        .and_then(|dir| dir.sync_all())
        .map_err(incomplete)?;
    let data = json!({
        "path":dest, "sample_rate":RATE, "channels":2, "bit_depth":32, "frames":frames,
        "duration_seconds":frames as f64 / RATE as f64,
        "start_beat":opts.start.beats(), "end_beat":end.beats(), "tail":false,
        "target_lufs":target, "true_peak_ceiling_db":CEILING_DBTP, "files":files,
    });
    Ok(Staged {
        _temp: temp,
        inputs,
        source,
        dest,
        data,
    })
}

fn measure(path: &Path, frames: u64) -> Result<LevelStats> {
    let stats = verify_audio(path, Some((RATE, 32, frames)))?
        .1
        .context("missing measurement")?;
    ensure!(
        stats.true_peak_db.is_finite() && stats.lufs_integrated.is_finite(),
        "non-finite levels"
    );
    Ok(stats)
}

fn match_loudness(
    raw: &Path,
    output: &Path,
    frames: u64,
    input: LevelStats,
    target: f32,
) -> Result<(f32, LevelStats)> {
    let mut gain = target - input.lufs_integrated;
    // Stream from the raw WAV instead of buffering the three mixes in memory.
    // The absolute LUFS gate can change which blocks count after gain.
    for _ in 0..3 {
        let factor = db_to_gain(gain);
        let mut reader = hound::WavReader::open(raw)?;
        let mut writer = hound::WavWriter::create(output, reader.spec())?;
        for sample in reader.samples::<f32>() {
            writer.write_sample(sample? * factor)?;
        }
        writer.finalize()?;
        let stats = measure(output, frames)?;
        ensure!(
            stats.true_peak_db <= CEILING_DBTP && stats.clipped_samples == 0,
            "true-peak ceiling exceeded"
        );
        let difference = target - stats.lufs_integrated;
        if difference.abs() <= 0.05 {
            File::open(output)?.sync_all()?;
            return Ok((gain, stats));
        }
        gain = (gain + difference).min(CEILING_DBTP - PEAK_MARGIN_DB - input.true_peak_db);
    }
    Err(anyhow::anyhow!(
        "could not match loudness within the true-peak ceiling"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadenza_model::{
        Clip, Device, DeviceKind, Note, Track, TrackKind,
        humanize::{Settings, plan},
    };

    fn song() -> Project {
        let mut project = Project::new("performance");
        project.tempo.set_point(Tick(2880), 60.0);
        let mut track = Track::new("keys", TrackKind::Instrument)
            .with_instrument(Device::builtin("poly_synth", "Synth"));
        track.clips.push(
            Clip::midi("part", Tick(1920), Tick(1920)).with_notes([Note::new(
                60,
                Tick(240),
                Tick(480),
                0.8,
            )]),
        );
        project.tracks.push(track);
        project
    }

    fn fixture(home: &Path, project: Project) -> (Context, ClipId, Plan, Plan) {
        let clip = project.tracks[0].clips[0].id;
        let delayed = |bias_ms| {
            plan(
                &project,
                clip,
                &Default::default(),
                &Settings {
                    bias_ms,
                    timing_ms: 0.0,
                    ..Settings::default()
                },
            )
            .unwrap()
        };
        let a = delayed(20.0);
        let b = delayed(55.0);
        let mut session = cadenza_mcp::Session::with_plugin_cache(home.join("plugins.json"));
        session.reset(Document::new(project), None);
        (
            Context {
                session,
                refs: Default::default(),
                home: home.into(),
                epoch: 1,
                rev: 2,
            },
            clip,
            a,
            b,
        )
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn matched_full_mix_keeps_transients_tempo_and_source_document() -> Result<()> {
        use cadenza_audio_io::{AudioBuffer, ExportOptions, WavSampleFormat, export};

        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("auditions");
        let file = tmp.path().join("backing.wav");
        let mut song = song();
        song.tracks[0].channel.volume_db = -12.0;
        // Put a hot transient on another track after the engine's de-click fade.
        let mut backing = vec![0.0; 24_000];
        backing[1024..1120].copy_from_slice(&[0.85, 0.85, -0.85, -0.85].repeat(24));
        export(
            &AudioBuffer::from_planar(RATE, vec![backing.clone(), backing])?,
            &file,
            &ExportOptions::wav(WavSampleFormat::Float32),
        )?;
        let mut track = Track::new("backing", TrackKind::Audio);
        track
            .clips
            .push(Clip::audio("hit", Tick(1920), Tick(960), &file));
        song.tracks.push(track);
        let (ctx, clip, a, b) = fixture(tmp.path(), song);
        let before = ctx.session.document().clone();
        let data = render(&ctx, clip, &a, &b, &dest, None, None).await?;
        assert_eq!(ctx.session.document(), &before);
        assert_eq!(data["start_beat"], 2.0);
        assert_eq!(data["end_beat"], 4.0);
        assert_eq!(data["frames"], 72_000);
        let target = data["target_lufs"].as_f64().unwrap();
        assert!(target < TARGET_LUFS as f64);
        assert_eq!(dest.read_dir()?.count(), 3);
        let mut highest_peak = f32::NEG_INFINITY;
        for (i, (name, onset)) in [("original", 6000), ("a", 6960), ("b", 8650)]
            .into_iter()
            .enumerate()
        {
            let result = &data["files"][i];
            let path = dest.join(format!("{name}.wav"));
            assert_eq!(result["path"], json!(path));
            let stats = measure(&path, 72_000)?;
            assert!((f64::from(stats.lufs_integrated) - target).abs() <= 0.05);
            highest_peak = highest_peak.max(stats.true_peak_db);
            assert_eq!(stats.clipped_samples, 0);
            assert_eq!(result["lufs_integrated"], json!(stats.lufs_integrated));
            let buffer = cadenza_audio_io::decode_file(&path)?;
            let left = buffer.channel(0);
            let gain = db_to_gain(result["gain_db"].as_f64().unwrap() as f32);
            assert!((left[1024] / gain - 0.85).abs() < 1e-5);
            let first_note = left
                .iter()
                .enumerate()
                .skip(2000)
                .find(|(_, x)| x.abs() > 1e-6)
                .unwrap()
                .0;
            assert!(
                first_note.abs_diff(onset) < 30,
                "{name} starts at {first_note}"
            );
        }
        assert!((-1.02..=CEILING_DBTP).contains(&highest_peak));
        let err = render(&ctx, clip, &a, &b, &dest, None, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("exists"));
        assert_eq!(dest.read_dir()?.count(), 3);
        Ok(())
    }

    #[tokio::test]
    async fn invalid_ranges_and_silent_takes_leave_no_outputs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("compare");
        let (ctx, clip, a, b) = fixture(tmp.path(), song());
        for (start, end) in [
            (-1., 3.),
            (2., f64::NAN),
            (1., f64::MAX),
            (2., 2.),
            (3., 2.),
        ] {
            assert!(
                render(&ctx, clip, &a, &b, &dest, Some(start), Some(end))
                    .await
                    .is_err()
            );
        }
        for (end, name) in [(2.1, "original"), (2.32, "b")] {
            let err = render(&ctx, clip, &a, &b, &dest, None, Some(end))
                .await
                .unwrap_err();
            assert!(
                err.to_string().contains(&format!("{name} mix is silent")),
                "{err:#}"
            );
        }
        assert_eq!(tmp.path().read_dir()?.count(), 0);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn destination_created_during_comparison_wins_even_if_empty() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("takes");
        let opts = RenderOptions {
            start: Tick::from_beats(2.2),
            end: Some(Tick::from_beats(2.5)),
            ..Default::default()
        };
        let staged = stage(&song(), &opts, [None, None], dest.clone())?;
        assert_eq!(staged.data["frames"], 7200);
        assert!(!dest.exists());
        fs::create_dir(&dest)?;
        assert!(staged.publish().is_err());
        assert_eq!(dest.read_dir()?.count(), 0);
        assert_eq!(tmp.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn missing_plugins_and_engine_warnings_block_comparison() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("compare");
        let mut plugin = Device::builtin("unused", "Missing");
        plugin.kind = DeviceKind::Clap {
            plugin_id: "missing".into(),
            path: tmp.path().join("missing.clap"),
        };
        let invalid = Device::builtin("gain", "Trim").with_param("unknown", 1.0);
        for (device, reason) in [
            (plugin, "missing or unscanned plugin"),
            (invalid, "has no parameter"),
        ] {
            let mut project = song();
            project.master.inserts.push(device);
            let (ctx, clip, a, b) = fixture(tmp.path(), project);
            let err = render(&ctx, clip, &a, &b, &dest, None, None)
                .await
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err:#}");
        }
        assert_eq!(tmp.path().read_dir()?.count(), 0);
        Ok(())
    }
}
