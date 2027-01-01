//! Offline checks on already-rendered masters. No session or transport state is accessed.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cadenza_analysis::{
	FLOOR_DB, amplitude_db,
	levels::{Levels, TruePeak},
	loudness::LoudnessMeter,
};
use cadenza_audio_io::{
	self as audio, AudioBuffer, AudioFile, AudioFormat, ExportOptions, WavSampleFormat,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::McpError;

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlbumMode {
	/// Apply one gain to preserve the intended level differences.
	#[default]
	Shared,
	/// Aim for the loudness target separately on each song.
	Independent,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlbumArgs {
	/// Local lossless WAV or FLAC masters in playback order. Mono or stereo, mixed rates allowed.
	pub paths: Vec<String>,
	/// Integrated album and independent track target in LUFS, -60 to 0. Default -14.
	pub target_lufs: Option<f32>,
	/// Maximum estimated true peak for every file in dBTP, -20 to 0. Default -1.
	pub true_peak_db: Option<f32>,
	/// Optional new directory for numbered native-rate float WAV files. Omit for a report only.
	pub output_dir: Option<String>,
	/// Gain plan to write. Both plans are reported regardless of this choice. Default shared.
	#[serde(default)]
	pub output_mode: AlbumMode,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CodecArgs {
	/// Local mono or stereo lossless WAV or FLAC master.
	pub path: String,
	/// Requested bitrate in kbps for both AAC and Vorbis, 64 to 256 (up to 192 for mono). Default 128.
	pub bitrate_kbps: Option<u32>,
	/// Optional new directory for the two encoded files and their decoded float WAV previews.
	pub output_dir: Option<String>,
}

fn invalid(message: impl std::fmt::Display) -> McpError {
	McpError::Invalid(message.to_string())
}

fn io(path: &Path, e: impl std::fmt::Display) -> McpError {
	McpError::Io {
		path: path.display().to_string(),
		message: e.to_string(),
	}
}

fn local_path(name: &str) -> Result<&Path, McpError> {
	let path = Path::new(name);
	if name.trim().is_empty()
		|| name.contains("://")
		|| name.starts_with("//")
		|| name.starts_with(r"\\")
		|| path.file_name().is_none()
	{
		return Err(invalid("Expected a local filesystem path"));
	}
	Ok(path)
}

fn load(path: &Path) -> Result<AudioBuffer, McpError> {
	if !path.is_file() {
		return Err(invalid(format!(
			"Expected a regular audio file at {}",
			path.display()
		)));
	}
	let file = AudioFile::open(path).map_err(|e| io(path, e))?;
	let info = file.info();
	let pcm = info.format == AudioFormat::Wav
		&& ["pcm_s", "pcm_u", "pcm_f"]
			.iter()
			.any(|prefix| info.codec.starts_with(prefix));
	if !(pcm || info.format == AudioFormat::Flac) || !(1..=2).contains(&info.channels) {
		return Err(invalid("Use a mono or stereo PCM/float WAV or FLAC master"));
	}
	let frames = info.frames;
	let rate = info.sample_rate;
	// Reject malformed lengths before the decoder reserves a channel buffer.
	if frames == 0
		|| frames > (u32::MAX as u64 - 128) / (u64::from(info.channels) * 4)
		|| !(8_000..=384_000).contains(&rate)
	{
		return Err(invalid(
			"Expected nonempty audio at 8–384 kHz that fits a 32-bit float WAV",
		));
	}
	let buffer = file.decode().map_err(|e| io(path, e))?;
	if buffer.frames() as u64 != frames
		|| buffer.sample_rate() != rate
		|| buffer.channels().iter().flatten().any(|s| !s.is_finite())
	{
		return Err(invalid(format!(
			"Incomplete or non-finite audio in {}",
			path.display()
		)));
	}
	Ok(buffer)
}

fn write_float(path: &Path, buffer: &AudioBuffer) -> Result<(), McpError> {
	audio::export(buffer, path, &ExportOptions::wav(WavSampleFormat::Float32))
		.map_err(|e| io(path, e))
}

// Stage in a private folder on the destination volume. Reserve the final directory
// exclusively only after all work succeeds. Links never replace an existing file.
struct Bundle {
	staging: tempfile::TempDir,
	destination: Option<PathBuf>,
}

impl Bundle {
	fn new(name: Option<&str>) -> Result<Self, McpError> {
		let destination = name.map(local_path).transpose()?.map(Path::to_owned);
		let mut builder = tempfile::Builder::new();
		builder.prefix(".delivery-");
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			builder.permissions(fs::Permissions::from_mode(0o700));
		}
		let staging = if let Some(dest) = &destination {
			match dest.symlink_metadata() {
				Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
				Err(e) => return Err(io(dest, e)),
				Ok(_) => return Err(invalid("output_dir already exists. Choose a new directory")),
			}
			let parent = dest
				.parent()
				.filter(|p| !p.as_os_str().is_empty())
				.unwrap_or(Path::new("."));
			builder.tempdir_in(parent).map_err(|e| io(parent, e))?
		} else {
			builder.tempdir().map_err(invalid)?
		};
		Ok(Self {
			staging,
			destination,
		})
	}

	fn publish(&self, names: &[String]) -> Result<Vec<PathBuf>, McpError> {
		let Some(dest) = &self.destination else {
			return Ok(vec![]);
		};
		fs::create_dir(dest).map_err(|e| io(dest, e))?;
		let mut published = Vec::new();
		for name in names {
			let path = dest.join(name);
			if let Err(e) = fs::hard_link(self.staging.path().join(name), &path) {
				for file in published {
					let _ = fs::remove_file(file);
				}
				let _ = fs::remove_dir(dest);
				return Err(io(&path, e));
			}
			published.push(path);
		}
		Ok(published)
	}
}

#[derive(Debug, Clone, Copy, Serialize)]
struct Measurement {
	sample_rate: u32,
	channels: usize,
	frames: usize,
	lufs_integrated: f32,
	true_peak_db: f32,
	peak_db: f32,
	clipped_samples: u64,
}

// A mono file contributes one channel of energy and one channel of clip counts.
fn blocks(buffer: &AudioBuffer, mut push: impl FnMut(&[f32], &[f32])) {
	let zero = [0.0; 4096];
	for (i, left) in buffer.channel(0).chunks(4096).enumerate() {
		let start = 4096 * i;
		let right = if buffer.num_channels() == 2 {
			&buffer.channel(1)[start..start + left.len()]
		} else {
			&zero[..left.len()]
		};
		push(left, right)
	}
}

fn measure(buffer: &AudioBuffer) -> Result<Measurement, McpError> {
	let mut loudness = LoudnessMeter::new(buffer.sample_rate());
	let mut levels = Levels::default();
	let mut peak = TruePeak::new();
	blocks(buffer, |l, r| {
		levels.push(l, r);
		loudness.push(l, r);
		peak.push(l, r);
	});
	// Drain the interpolator without extending the loudness or sample-count windows.
	peak.push(&[0.0; 16], &[0.0; 16]);
	let true_peak_db = amplitude_db(peak.peak().max(levels.peak) as f64);
	let lufs_integrated = loudness.integrated();
	if !true_peak_db.is_finite() || !lufs_integrated.is_finite() {
		return Err(invalid("Audio exceeds the meter range"));
	}
	Ok(Measurement {
		sample_rate: buffer.sample_rate(),
		channels: buffer.num_channels(),
		frames: buffer.frames(),
		lufs_integrated,
		true_peak_db,
		peak_db: amplitude_db(levels.peak as f64),
		clipped_samples: levels.clipped,
	})
}

#[derive(Clone, Copy, Serialize)]
struct GainPlan {
	gain_db: f32,
	peak_limited: bool,
	below_gate: bool,
}

fn plan(lufs: f32, peak: f32, target: f32, ceiling: f32) -> GainPlan {
	// Don't turn the finite silence sentinel into a very large gain.
	let below_gate = lufs <= FLOOR_DB;
	let requested = if below_gate { 0.0 } else { target - lufs };
	// Leave room for float rounding when applying the gain and remeasuring.
	let limit = ceiling - peak - 0.0001;
	GainPlan {
		gain_db: requested.min(limit),
		peak_limited: requested > limit,
		below_gate,
	}
}

fn prediction(source: Measurement, plan: GainPlan) -> Value {
	json!({
		"gain_db": plan.gain_db, "peak_limited": plan.peak_limited,
		"estimated_lufs": (source.lufs_integrated > FLOOR_DB).then_some(source.lufs_integrated + plan.gain_db),
		"estimated_true_peak_db": (source.true_peak_db > FLOOR_DB).then_some(source.true_peak_db + plan.gain_db),
	})
}

/// Measure the concatenated program through a single gated meter. The common
/// meter rate never changes the native-rate track peaks or the delivery files.
fn album(args: AlbumArgs) -> Result<Value, McpError> {
	let target = args.target_lufs.unwrap_or(-14.0);
	let ceiling = args.true_peak_db.unwrap_or(-1.0);
	if args.paths.is_empty()
		|| !(-60.0..=0.0).contains(&target)
		|| !(-20.0..=0.0).contains(&ceiling)
	{
		return Err(invalid(
			"Provide at least one path, target_lufs from -60 to 0 and true_peak_db from -20 to 0",
		));
	}
	let bundle = args
		.output_dir
		.as_deref()
		.map(|name| Bundle::new(Some(name)))
		.transpose()?;
	let mut meter = LoudnessMeter::new(48_000);
	let mut songs = Vec::new();
	let mut peak = FLOOR_DB;
	for (index, path) in args.paths.iter().enumerate() {
		let buffer = load(local_path(path)?)?;
		let stats = measure(&buffer)?;
		peak = peak.max(stats.true_peak_db);
		songs.push(stats);
		if let Some(bundle) = &bundle {
			// Snapshot samples for the second pass. Don't reopen a mutable source or
			// keep the entire album in RAM while determining the shared gain.
			write_float(
				&bundle.staging.path().join(format!("source-{index}.wav")),
				&buffer,
			)?;
		}
		let converted = if buffer.sample_rate() == 48_000 {
			buffer
		} else {
			audio::resample(&buffer, 48_000).map_err(invalid)?
		};
		blocks(&converted, |l, r| meter.push(l, r));
	}

	let album_lufs = meter.integrated();
	let shared = plan(album_lufs, peak, target, ceiling);
	let mut tracks = Vec::new();
	let mut names = Vec::new();
	for (i, &stats) in songs.iter().enumerate() {
		let independent = plan(stats.lufs_integrated, stats.true_peak_db, target, ceiling);
		let mut track = json!({
			"number": i + 1, "path": args.paths[i], "source": stats,
			"below_gate": independent.below_gate,
			"shared": prediction(stats, shared),
			"independent": prediction(stats, independent)
		});
		if let Some(bundle) = &bundle {
			let name = format!("{:03}.wav", i + 1);
			let path = bundle.staging.path().join(&name);
			let source = bundle.staging.path().join(format!("source-{i}.wav"));
			let mut buffer = load(&source)?;
			fs::remove_file(&source).map_err(|e| io(&source, e))?;
			let gain = match args.output_mode {
				AlbumMode::Shared => shared,
				AlbumMode::Independent => independent,
			};
			buffer.apply_gain(10.0_f32.powf(gain.gain_db / 20.0));
			write_float(&path, &buffer)?;
			drop(buffer);
			let actual = measure(&load(&path)?)?;
			if actual.true_peak_db > ceiling
				|| actual.frames != stats.frames
				|| actual.sample_rate != stats.sample_rate
				|| actual.channels != stats.channels
			{
				return Err(invalid(format!(
					"Track {} failed leveled output verification",
					i + 1
				)));
			}
			track["output"] = json!({"file": name, "gain_db": gain.gain_db, "measured": actual});
			names.push(name);
		}
		tracks.push(track);
	}
	let outputs = match bundle {
		Some(b) => b.publish(&names)?,
		None => vec![],
	};
	Ok(json!({
		"target_lufs": target, "true_peak_db": ceiling,
		"album_lufs": album_lufs, "meter_sample_rate": 48000, "max_track_true_peak_db": peak,
		"shared": shared, "tracks": tracks, "output_mode": args.output_mode, "outputs": outputs,
		"measurement": "Gapless program order for album loudness. Native rates for track meters and files. Estimates assume unchanged loudness gating. A below-gate reading uses -144 LUFS."
	}))
}

pub async fn analyze_album(args: AlbumArgs) -> Result<Value, McpError> {
	tokio::task::spawn_blocking(move || album(args))
		.await
		.map_err(invalid)?
}

// Don't search PATH or let tool arguments, input filenames, playlists or metadata
// control the executable, demuxer, protocols or output names.
fn ffmpeg() -> Result<&'static Path, McpError> {
	#[cfg(windows)]
	let locations = [r"C:\Program Files\ffmpeg\bin\ffmpeg.exe"];
	#[cfg(not(windows))]
	let locations = [
		"/usr/bin/ffmpeg",
		"/usr/local/bin/ffmpeg",
		"/opt/homebrew/bin/ffmpeg",
	];
	locations
		.into_iter()
		.map(Path::new)
		.find(|p| p.is_file())
		.ok_or_else(|| {
			invalid(
				"No local ffmpeg in a trusted location. Install a system build with AAC and libvorbis support.",
			)
		})
}

fn run_codec(
	work: &Path,
	description: &str,
	arguments: &[&str],
	timeout: Duration,
) -> Result<(), McpError> {
	let program = ffmpeg()?;
	let mut child = Command::new(program)
		.env_clear()
		.current_dir(work)
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.args([
			"-nostdin",
			"-n",
			"-v",
			"error",
			"-xerror",
			"-protocol_whitelist",
			"file",
		])
		.args(arguments)
		.spawn()
		.map_err(|e| io(program, e))?;
	let started = Instant::now();
	while started.elapsed() < timeout {
		match child.try_wait() {
			Ok(Some(status)) if status.success() => return Ok(()),
			Ok(Some(status)) => {
				return Err(invalid(format!(
					"{description} failed ({status}). Check local AAC and libvorbis support and available disk space"
				)));
			}
			Ok(None) => std::thread::sleep(Duration::from_millis(20)),
			Err(e) => {
				let _ = child.kill();
				let _ = child.wait();
				return Err(io(program, e));
			}
		}
	}
	let _ = child.kill();
	let _ = child.wait();
	Err(invalid(format!(
		"{description} timed out after {} seconds",
		timeout.as_secs()
	)))
}

fn codecs(args: CodecArgs, timeout: Duration) -> Result<Value, McpError> {
	let bitrate = args.bitrate_kbps.unwrap_or(128);
	if !(64..=256).contains(&bitrate) {
		return Err(invalid("bitrate_kbps must be 64 to 256"));
	}
	let source = load(local_path(&args.path)?)?;
	if source.num_channels() == 1 && bitrate > 192 {
		return Err(invalid("For mono masters use a bitrate of 64 to 192 kbps"));
	}
	let native = measure(&source)?;
	// Give both encoders identical lossless PCM at a supported delivery rate.
	let input = match source.sample_rate() {
		44_100 | 48_000 => source,
		_ => audio::resample(&source, 48_000).map_err(invalid)?,
	};
	let reference = if native.sample_rate == input.sample_rate() {
		native
	} else {
		measure(&input)?
	};
	let bundle = Bundle::new(args.output_dir.as_deref())?;
	let work = bundle.staging.path();
	write_float(&work.join("reference.wav"), &input)?;
	drop(input);
	let kbps = format!("{bitrate}k");
	// The float WAV writer labels one channel as front-left. AAC expects
	// front-center for mono. Relabel the one stream without remixing or
	// attenuating it, keeping both encoders on the same reference samples.
	let channel_filter = if reference.channels == 1 {
		"channelmap=map=0:channel_layout=mono"
	} else {
		"anull"
	};
	let mut previews = Vec::new();
	let mut names = Vec::new();
	for (codec, encoder, encoded, demuxer, decoded) in [
		("aac", "aac", "preview.m4a", "mov", "aac.wav"),
		("vorbis", "libvorbis", "preview.ogg", "ogg", "vorbis.wav"),
	] {
		run_codec(
			work,
			&format!("{codec} encode"),
			&[
				"-f",
				"wav",
				"-i",
				"reference.wav",
				"-map",
				"0:a:0",
				"-map_metadata",
				"-1",
				"-af",
				channel_filter,
				"-c:a",
				encoder,
				"-b:a",
				&kbps,
				encoded,
			],
			timeout,
		)?;
		// Decode to float so that samples above full scale remain measurable.
		run_codec(
			work,
			&format!("{codec} decode"),
			&[
				"-f",
				demuxer,
				"-i",
				encoded,
				"-map",
				"0:a:0",
				"-map_metadata",
				"-1",
				"-c:a",
				"pcm_f32le",
				decoded,
			],
			timeout,
		)?;
		let result = measure(&load(&work.join(decoded))?)?;
		if result.sample_rate != reference.sample_rate || result.channels != reference.channels {
			return Err(invalid(format!(
				"{codec} changed the sample rate or channel count"
			)));
		}
		let comparable = reference.lufs_integrated > FLOOR_DB && result.lufs_integrated > FLOOR_DB;
		let mut row = json!({
			"codec": codec, "decoded": result,
			"delta": {
				"lufs_integrated": comparable.then_some(result.lufs_integrated - reference.lufs_integrated),
				"true_peak_db": result.true_peak_db - reference.true_peak_db,
				"peak_db": result.peak_db - reference.peak_db,
				"clipped_samples": result.clipped_samples as i64 - reference.clipped_samples as i64,
				"frames": result.frames as i64 - reference.frames as i64,
			},
			"overshoot_db": result.true_peak_db.max(0.0),
		});
		if bundle.destination.is_some() {
			row["encoded_file"] = json!(encoded);
			row["decoded_file"] = json!(decoded);
			names.extend([encoded.to_owned(), decoded.to_owned()]);
		}
		previews.push(row);
	}
	let outputs = bundle.publish(&names)?;
	Ok(json!({
		"path": args.path, "bitrate_kbps": bitrate, "source": native, "reference": reference,
		"previews": previews, "outputs": outputs,
		"measurement": "Decoded minus lossless reference, including any codec padding. Sources outside 44.1 or 48 kHz are converted once to 48 kHz for both previews. Samples at or above full scale count as clipped."
	}))
}

pub async fn preview_codec(args: CodecArgs) -> Result<Value, McpError> {
	tokio::task::spawn_blocking(move || codecs(args, Duration::from_secs(300)))
		.await
		.map_err(invalid)?
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f32::consts::TAU;

	// A held tone and a brief higher pickup. Different rates, gains and track
	// lengths exercise gating and prevent confusing track count with duration.
	fn master(path: &Path, rate: u32, amp: f32, beats: usize) -> String {
		let frames = beats * rate as usize / 2;
		let left: Vec<_> = (0..frames)
			.map(|i| {
				let t = i as f32 / rate as f32;
				amp * ((TAU * 330.0 * t).sin()
					+ if t < 0.08 {
						0.25 * (TAU * 990.0 * t).sin()
					} else {
						0.0
					})
			})
			.collect();
		let buffer = AudioBuffer::from_planar(rate, vec![left.clone(), left]).unwrap();
		let format = if path.extension().unwrap() == "flac" {
			ExportOptions::flac(audio::FlacBitDepth::Bits24)
		} else {
			ExportOptions::wav(WavSampleFormat::Float32)
		};
		audio::export(&buffer, path, &format).unwrap();
		path.display().to_string()
	}

	fn db(v: &Value) -> f64 {
		v.as_f64().unwrap()
	}

	#[tokio::test]
	async fn mixed_rate_album_preserves_order_contrast_and_peak_limit() {
		let root = tempfile::tempdir().unwrap();
		let paths = vec![
			master(&root.path().join("quiet.flac"), 44_100, 0.12, 3),
			master(&root.path().join("full.wav"), 48_000, 0.78, 1),
		];
		let dest = root.path().join("leveled");
		let args = AlbumArgs {
			paths: paths.clone(),
			target_lufs: Some(-2.0),
			true_peak_db: Some(-3.0),
			output_dir: Some(dest.display().to_string()),
			..Default::default()
		};
		let result = analyze_album(args.clone()).await.unwrap();
		assert_eq!(result["shared"]["peak_limited"], true);
		let rows = result["tracks"].as_array().unwrap();
		assert_eq!(rows.len(), 2);
		let gain = db(&result["shared"]["gain_db"]);
		for (i, t) in rows.iter().enumerate() {
			assert_eq!(t["path"], paths[i]);
			assert_eq!(db(&t["output"]["gain_db"]), gain);
			let audio = load(Path::new(result["outputs"][i].as_str().unwrap())).unwrap();
			assert_eq!(audio.sample_rate(), [44_100, 48_000][i]);
			assert_eq!(audio.frames(), [66_150, 24_000][i]);
			let stats = measure(&audio).unwrap();
			assert!(stats.true_peak_db <= -3.0);
			assert!(
				(stats.lufs_integrated as f64 - db(&t["source"]["lufs_integrated"]) - gain).abs()
					< 0.003
			);
			assert!(db(&t["independent"]["estimated_true_peak_db"]) <= -3.0);
		}
		assert!((db(&rows[1]["output"]["measured"]["true_peak_db"]) + 3.0).abs() < 0.002);
		assert!(db(&rows[0]["independent"]["gain_db"]) > gain + 10.0);
		assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
		let before = fs::read(dest.join("001.wav")).unwrap();
		assert!(analyze_album(args).await.is_err());
		assert_eq!(fs::read(dest.join("001.wav")).unwrap(), before);
	}

	#[tokio::test]
	async fn integrated_program_and_independent_outputs_use_different_gains() {
		let root = tempfile::tempdir().unwrap();
		let paths = vec![
			master(&root.path().join("long.wav"), 48_000, 0.10, 5),
			master(&root.path().join("short.wav"), 48_000, 0.20, 1),
		];
		let mut meter = LoudnessMeter::new(48_000);
		for path in &paths {
			let buf = load(Path::new(path)).unwrap();
			meter.push(buf.channel(0), buf.channel(1));
		}
		let mut args = AlbumArgs {
			paths,
			target_lufs: Some(-24.0),
			..Default::default()
		};
		let report = analyze_album(args.clone()).await.unwrap();
		assert_eq!(report["outputs"], json!([]));
		assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
		assert!((db(&report["album_lufs"]) - meter.integrated() as f64).abs() < 0.0001);
		assert!(
			(db(&report["shared"]["gain_db"]) + db(&report["album_lufs"]) + 24.0).abs() < 0.0001
		);
		args.output_mode = AlbumMode::Independent;
		args.output_dir = Some(root.path().join("individual").display().to_string());
		let report = analyze_album(args).await.unwrap();
		for row in report["tracks"].as_array().unwrap() {
			assert_eq!(row["output"]["gain_db"], row["independent"]["gain_db"]);
			assert!((db(&row["output"]["measured"]["lufs_integrated"]) + 24.0).abs() < 0.003);
		}
	}

	#[tokio::test]
	async fn intersample_peak_controls_gain_even_when_samples_fit() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("high.wav");
		// At one quarter of the sample rate the peaks fall between samples.
		let data = [0.8, 0.8, -0.8, -0.8].repeat(6_000);
		let buffer = AudioBuffer::from_planar(48_000, vec![data]).unwrap();
		write_float(&path, &buffer).unwrap();
		let report = analyze_album(AlbumArgs {
			paths: vec![path.display().to_string()],
			target_lufs: Some(0.0),
			true_peak_db: Some(-1.0),
			..Default::default()
		})
		.await
		.unwrap();
		let track = &report["tracks"][0];
		assert!(db(&track["source"]["peak_db"]) < -1.0);
		assert!(db(&track["source"]["true_peak_db"]) > 0.0);
		assert!(db(&track["shared"]["gain_db"]) < -1.0);
		assert!(db(&track["shared"]["estimated_true_peak_db"]) <= -1.0);
	}

	#[tokio::test]
	async fn album_handles_silence_rejects_bad_inputs_and_cleans_up() {
		assert!(analyze_album(AlbumArgs::default()).await.is_err());
		let dir = tempfile::tempdir().unwrap();
		let quiet = master(&dir.path().join("rest.wav"), 48_000, 0.0, 1);
		let mut args = AlbumArgs {
			paths: vec![quiet],
			..Default::default()
		};
		let report = analyze_album(args.clone()).await.unwrap();
		assert_eq!(report["shared"]["gain_db"], 0.0);
		assert_eq!(report["tracks"][0]["independent"]["gain_db"], 0.0);
		args.true_peak_db = Some(f32::NAN);
		assert!(analyze_album(args.clone()).await.is_err());
		args.true_peak_db = None;
		args.paths
			.push(dir.path().join("missing.wav").display().to_string());
		args.output_dir = Some(dir.path().join("unfinished").display().to_string());
		assert!(analyze_album(args).await.is_err());
		assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
	}

	#[test]
	fn bundle_refuses_directory_races_and_rolls_back_partial_publication() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("delivery");
		let bundle = Bundle::new(path.to_str()).unwrap();
		fs::write(bundle.staging.path().join("first.wav"), b"first").unwrap();
		assert!(
			bundle
				.publish(&["first.wav".into(), "missing.wav".into()])
				.is_err()
		);
		assert!(!path.exists());
		fs::create_dir(&path).unwrap();
		fs::write(path.join("first.wav"), b"existing").unwrap();
		assert!(bundle.publish(&["first.wav".into()]).is_err());
		assert_eq!(fs::read(path.join("first.wav")).unwrap(), b"existing");
	}

	#[tokio::test]
	async fn preview_timeout_cleans_up_and_report_only_downsamples_once() {
		if ffmpeg().is_err() {
			eprintln!("No trusted local ffmpeg, skipping external codec check");
			return;
		}
		let root = tempfile::tempdir().unwrap();
		let mut args = CodecArgs {
			path: master(&root.path().join("copy.flac"), 96_000, 0.25, 1),
			output_dir: Some(root.path().join("timeout").display().to_string()),
			..Default::default()
		};
		let error = codecs(args.clone(), Duration::ZERO).unwrap_err();
		assert!(error.to_string().contains("timed out"));
		assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
		args.output_dir = None;
		let result = preview_codec(args).await.unwrap();
		assert_eq!(result["outputs"], json!([]));
		assert_eq!(result["source"]["sample_rate"], 96_000);
		assert_eq!(result["reference"]["sample_rate"], 48_000);
		assert_eq!(result["reference"]["frames"], 24_000);
		for row in result["previews"].as_array().unwrap() {
			assert_eq!(row["decoded"]["sample_rate"], 48_000);
			assert!(row.get("encoded_file").is_none());
		}
	}

	#[tokio::test]
	async fn mono_preview_keeps_one_channel_and_the_reference_level() {
		if ffmpeg().is_err() {
			eprintln!("No trusted local ffmpeg, skipping external codec check");
			return;
		}
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("voice.wav");
		let samples = (0..16_000)
			.map(|i| 0.25 * (TAU * 300.0 * i as f32 / 16_000.0).sin())
			.collect();
		write_float(
			&path,
			&AudioBuffer::from_planar(16_000, vec![samples]).unwrap(),
		)
		.unwrap();
		let report = preview_codec(CodecArgs {
			path: path.display().to_string(),
			..Default::default()
		})
		.await
		.unwrap();
		assert_eq!(report["reference"]["sample_rate"], 48_000);
		assert_eq!(report["reference"]["channels"], 1);
		let rows = report["previews"].as_array().unwrap();
		assert_eq!(rows.len(), 2);
		for row in rows {
			assert_eq!(row["decoded"]["channels"], 1);
			assert!(db(&row["delta"]["lufs_integrated"]).abs() < 1.0, "{row}");
		}
	}

	#[tokio::test]
	async fn codec_previews_measure_real_decodes_and_keep_the_original() {
		if ffmpeg().is_err() {
			eprintln!("No trusted local ffmpeg, skipping external codec check");
			return;
		}
		let dir = tempfile::tempdir().unwrap();
		let input = dir.path().join("-pick up & mix.wav");
		let path = master(&input, 44_100, 1.05, 2);
		let source = fs::read(&input).unwrap();
		let dest = dir.path().join("listening");
		let args = CodecArgs {
			path,
			bitrate_kbps: Some(128),
			output_dir: Some(dest.display().to_string()),
		};
		let result = preview_codec(args.clone()).await.unwrap();
		assert_eq!(result["outputs"].as_array().unwrap().len(), 4);
		assert_eq!(result["source"], result["reference"]);
		assert!(result["source"]["clipped_samples"].as_u64().unwrap() > 0);
		let codec_rows = result["previews"].as_array().unwrap();
		assert_eq!(codec_rows.len(), 2);
		for (i, row) in codec_rows.iter().enumerate() {
			let codec = ["aac", "vorbis"][i];
			assert_eq!(row["codec"], codec);
			let encoded = dest.join(row["encoded_file"].as_str().unwrap());
			assert_eq!(audio::probe(&encoded).unwrap().codec, codec);
			assert!(load(&encoded).is_err());
			let decoded = load(&dest.join(row["decoded_file"].as_str().unwrap())).unwrap();
			let measured = measure(&decoded).unwrap();
			assert_eq!(json!(measured), row["decoded"]);
			assert!(measured.frames.abs_diff(44_100) < 2048);
			assert_eq!(measured.sample_rate, 44_100);
			assert!(db(&row["delta"]["lufs_integrated"]).abs() < 2.0);
			assert!(measured.true_peak_db > 0.0 && measured.clipped_samples > 0);
			for field in ["lufs_integrated", "true_peak_db", "clipped_samples"] {
				let diff = db(&row["decoded"][field]) - db(&result["reference"][field]);
				assert!((diff - db(&row["delta"][field])).abs() < 0.0001);
			}
		}
		assert_eq!(fs::read(&input).unwrap(), source);
		assert!(preview_codec(args).await.is_err());
		assert_eq!(fs::read_dir(&dest).unwrap().count(), 4);
	}

	#[tokio::test]
	async fn codec_rejects_remote_inputs_bad_options_and_nonfinite_samples() {
		for path in [
			"https://example.invalid/a.wav",
			"//share/data.wav",
			"pipe:0",
			"",
		] {
			let error = preview_codec(CodecArgs {
				path: path.to_string(),
				..Default::default()
			})
			.await;
			assert!(error.is_err());
		}
		assert!(
			serde_json::from_value::<CodecArgs>(json!({"path":"track.wav","executable":"other"}))
				.is_err()
		);
		let dir = tempfile::tempdir().unwrap();
		let path = master(&dir.path().join("nan.wav"), 48_000, f32::NAN, 1);
		let mut args = CodecArgs {
			path,
			bitrate_kbps: Some(999),
			..Default::default()
		};
		assert!(
			preview_codec(args.clone())
				.await
				.unwrap_err()
				.to_string()
				.contains("bitrate")
		);
		args.bitrate_kbps = None;
		assert!(preview_codec(args).await.is_err());
	}
}
