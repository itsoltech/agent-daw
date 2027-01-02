//! Read-only measurements of the active project's rendered signal. Track taps
//! include inserts, pan and fader and are aligned to the master in the same pass.

use cadenza_analysis::{
	alignment::AlignmentAnalyzer, amplitude_db, distortion::ToneAnalyzer, peaks::PeakLocator,
};
use cadenza_core::TrackId;
use cadenza_engine::{RenderOptions, analysis::visit_render_taps};
use cadenza_model::{Output, TrackKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{mix::AnalysisInput, render::build_options};
use crate::McpError;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlignmentArgs {
	/// Fixed reference track or bus.
	pub reference_track_id: TrackId,
	/// Related track or bus. A positive lag means this signal arrives later.
	pub track_id: TrackId,
	/// Search this far in each direction, in milliseconds (default 10, maximum 100).
	#[serde(default)]
	pub max_lag_ms: Option<f64>,
	/// First project beat in quarter notes, zero based. Defaults to 0.
	#[serde(default)]
	pub start_beat: Option<f64>,
	/// Exclusive end beat. Omit for the end of the project and its effect tail.
	#[serde(default)]
	pub end_beat: Option<f64>,
	/// Offline render sample rate in Hz. Defaults to 48000.
	#[serde(default)]
	pub sample_rate: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DistortionArgs {
	/// One or two known steady input frequencies in Hz, below Nyquist.
	pub tones_hz: Vec<f64>,
	/// Processed track or bus. Omit to inspect the master.
	#[serde(default)]
	pub track_id: Option<TrackId>,
	/// Optional clean track carrying the same tones at matching gain and timing.
	#[serde(default)]
	pub baseline_track_id: Option<TrackId>,
	/// Highest harmonic and intermodulation order to inspect, 2..10 (default 5).
	#[serde(default)]
	pub max_order: Option<usize>,
	/// Report spectral lines at or above this dBFS level, -140..24 (default -90).
	#[serde(default)]
	pub min_dbfs: Option<f32>,
	/// First project beat in quarter notes, zero based. Defaults to 0.
	#[serde(default)]
	pub start_beat: Option<f64>,
	/// Exclusive end beat. Omit for the end of the project and its effect tail.
	#[serde(default)]
	pub end_beat: Option<f64>,
	/// Offline render sample rate in Hz. Defaults to 48000.
	#[serde(default)]
	pub sample_rate: Option<u32>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeakArgs {
	/// Strongest master sample events to return, 1..64 (default 8).
	#[serde(default)]
	pub max_events: Option<usize>,
	/// Keep events at least this many milliseconds apart, 0..10000 (default 10).
	#[serde(default)]
	pub min_separation_ms: Option<f64>,
	/// Minimum master sample peak in dBFS, -144..60 (default -60).
	#[serde(default)]
	pub threshold_dbfs: Option<f64>,
	/// First project beat in quarter notes, zero based. Defaults to 0.
	#[serde(default)]
	pub start_beat: Option<f64>,
	/// Exclusive end beat. Omit for the end of the project and its effect tail.
	#[serde(default)]
	pub end_beat: Option<f64>,
	/// Offline render sample rate in Hz. Defaults to 48000.
	#[serde(default)]
	pub sample_rate: Option<u32>,
}

fn invalid(message: impl Into<String>) -> McpError {
	McpError::Invalid(message.into())
}

pub(super) fn options(
	input: &AnalysisInput,
	start: Option<f64>,
	end: Option<f64>,
	rate: Option<u32>,
) -> Result<RenderOptions, McpError> {
	let bad_time = |b: f64| !b.is_finite() || b < 0.0;
	if start.is_some_and(bad_time) || end.is_some_and(bad_time) {
		return Err(invalid("beat positions must be finite and nonnegative"));
	}
	let opts = build_options(
		start,
		end,
		rate,
		input.plugins.clone(),
		input.hosting.clone(),
	);
	if !(8000..=384000).contains(&opts.sample_rate) {
		return Err(invalid("sample_rate must be 8000..384000 Hz"));
	}
	let rate = f64::from(opts.sample_rate);
	let frame = |t| input.project.tempo.tick_to_sample(t, rate);
	let first = frame(opts.start);
	let last = frame(opts.end.unwrap_or_else(|| input.project.end_tick()));
	if last <= first || last >= i64::MAX as u64 / 2 {
		return Err(invalid(
			"choose a nonempty render interval with end_beat after start_beat",
		));
	}
	Ok(opts)
}

fn render(
	input: &AnalysisInput,
	opts: &RenderOptions,
	ids: &[TrackId],
	mut push: impl FnMut([f32; 2], &[[f32; 2]]),
) -> Result<Value, McpError> {
	for id in ids {
		if input
			.project
			.track(*id)
			.is_none_or(|t| t.kind == TrackKind::Folder)
		{
			return Err(invalid(format!(
				"select an audio channel or bus from the active project, got {id}"
			)));
		}
	}
	let start_frame = input
		.project
		.tempo
		.tick_to_sample(opts.start, f64::from(opts.sample_rate));
	let mut frames = 0_u64;
	let warnings = visit_render_taps(&input.project, opts, ids, |master, taps| {
		frames += 1;
		push(master, taps);
	})?;
	Ok(
		json!({"sample_rate":opts.sample_rate,"start_frame":start_frame,"frames":frames,"warnings":warnings}),
	)
}

pub(super) async fn blocking(
	f: impl FnOnce() -> Result<Value, McpError> + Send + 'static,
) -> Result<Value, McpError> {
	tokio::task::spawn_blocking(f)
		.await
		.map_err(|e| invalid(format!("diagnostic render failed: {e}")))?
}

pub async fn analyze_alignment(
	input: AnalysisInput,
	args: AlignmentArgs,
) -> Result<Value, McpError> {
	blocking(move || {
		if args.track_id == args.reference_track_id {
			return Err(invalid("select two different channels"));
		}
		let opts = options(&input, args.start_beat, args.end_beat, args.sample_rate)?;
		let ms = args.max_lag_ms.unwrap_or(10.0);
		let sr = f64::from(opts.sample_rate);
		let radius = (sr * ms / 1000.0).round() as usize;
		if radius == 0 || !ms.is_finite() || ms > 100.0 {
			return Err(invalid(
				"max_lag_ms must cover at least one frame and be at most 100 ms",
			));
		}
		let mut mid = AlignmentAnalyzer::new(radius);
		let mut side = AlignmentAnalyzer::new(radius);
		let ids = [args.reference_track_id, args.track_id];
		let mut out = render(&input, &opts, &ids, |_, taps| {
			let [a, b] = taps[0];
			let [x, y] = taps[1];
			mid.push(0.5 * a + 0.5 * b, 0.5 * x + 0.5 * y);
			side.push(0.5 * a - 0.5 * b, 0.5 * x - 0.5 * y);
		})?;
		let mut result = mid.finish();
		let mut basis = "mid";
		if result.silent_layer() {
			result = side.finish();
			basis = "side";
		}
		let lag_ms = result.lag_samples.map(|x| x as f64 * 1000.0 / sr);
		out["reference_track_id"] = json!(args.reference_track_id);
		out["track_id"] = json!(args.track_id);
		out["basis"] = json!(basis);
		out["lag_ms"] = json!(lag_ms);
		out["sign_convention"] =
			json!("Positive lag means the target follows the reference. No edits applied.");
		out.as_object_mut()
			.unwrap()
			.append(json!(result).as_object_mut().unwrap());
		Ok(out)
	})
	.await
}

pub async fn analyze_distortion(
	input: AnalysisInput,
	args: DistortionArgs,
) -> Result<Value, McpError> {
	blocking(move || analyze_products(input, args)).await
}

fn analyze_products(input: AnalysisInput, args: DistortionArgs) -> Result<Value, McpError> {
	let opts = options(&input, args.start_beat, args.end_beat, args.sample_rate)?;
	if args.track_id.is_some() && args.track_id == args.baseline_track_id {
		return Err(invalid("use a distinct clean baseline channel"));
	}
	let max_order = args.max_order.unwrap_or(5);
	let min_dbfs = args.min_dbfs.unwrap_or(-90.0);
	ToneAnalyzer::validate(opts.sample_rate, &args.tones_hz, max_order, min_dbfs)
		.map_err(invalid)?;
	let ids: Vec<_> = args
		.track_id
		.into_iter()
		.chain(args.baseline_track_id)
		.collect();
	let mut test = ToneAnalyzer::default();
	let mut baseline = args.baseline_track_id.map(|_| ToneAnalyzer::default());
	let mut out = render(&input, &opts, &ids, |master, taps| {
		test.push(args.track_id.map_or(master, |_| taps[0]));
		if let Some(clean) = &mut baseline {
			clean.push(taps[taps.len() - 1]);
		}
	})?;
	let result = test
		.finish(
			baseline,
			opts.sample_rate,
			&args.tones_hz,
			max_order,
			min_dbfs,
		)
		.map_err(invalid)?;
	out["track_id"] = json!(args.track_id);
	out["baseline_track_id"] = json!(args.baseline_track_id);
	out["tones_hz"] = json!(args.tones_hz);
	out["interpretation"] = json!(concat!(
		"Measured stereo spectral lines at predicted frequencies. ",
		"A matching line alone cannot establish its cause. ",
		"Compare delta_db against the clean baseline."
	));
	out.as_object_mut()
		.unwrap()
		.append(json!(result).as_object_mut().unwrap());
	Ok(out)
}

pub async fn locate_peaks(input: AnalysisInput, args: PeakArgs) -> Result<Value, McpError> {
	blocking(move || analyze_peaks(input, args)).await
}

fn analyze_peaks(input: AnalysisInput, args: PeakArgs) -> Result<Value, McpError> {
	let opts = options(&input, args.start_beat, args.end_beat, args.sample_rate)?;
	let sr = f64::from(opts.sample_rate);
	let start = input.project.tempo.tick_to_sample(opts.start, sr);
	let limit = args.max_events.unwrap_or(8);
	let separation_ms = args.min_separation_ms.unwrap_or(10.0);
	let threshold = args.threshold_dbfs.unwrap_or(-60.0);
	if !(1..=64).contains(&limit)
		|| !(0.0..=10000.0).contains(&separation_ms)
		|| !(-144.0..=60.0).contains(&threshold)
	{
		return Err(invalid(
			"use max_events 1..64, min_separation_ms 0..10000 and threshold_dbfs -144..60",
		));
	}
	let separation = (separation_ms * sr / 1000.0).ceil() as u64;
	let mut finder = PeakLocator::new(10_f64.powf(threshold / 20.0) as f32, separation, limit);
	let tracks: Vec<_> = input
		.project
		.tracks
		.iter()
		.filter(|t| t.kind != TrackKind::Folder)
		.collect();
	let ids: Vec<_> = tracks.iter().map(|t| t.id).collect();
	let mut out = render(&input, &opts, &ids, |master, taps| {
		finder.push(master, taps)
	})?;
	let report = finder.finish();
	let db = |v: f32| amplitude_db(f64::from(v));
	out["events"] = Value::Array(
		report
			.events
			.iter()
			.map(|e| {
				let frame = start + e.frame;
				let mut active: Vec<_> = tracks
					.iter()
					.zip(&e.taps)
					.filter_map(|(t, &[l, r])| {
						let v = l.abs().max(r.abs());
						(v > 0.0).then_some((v, t, l, r))
					})
					.collect();
				active.sort_by(|a, b| b.0.total_cmp(&a.0));
				let contributions: Vec<_> = active
					.iter()
					.take(8)
					.map(|&(v, t, l, r)| {
						json!({
							"track_id":t.id,"name":t.name,"bus":t.kind==TrackKind::Bus,
							"feeds_master":t.channel.output==Output::Master,
							"left":l,"right":r,"peak_dbfs":db(v)
						})
					})
					.collect();
				let [l, r] = e.master;
				json!({
					"frame":frame, "time_seconds":frame as f64/sr,
					"channel":if l.abs() == r.abs() { "both" } else if l.abs()>r.abs() { "left" } else { "right" },
					"left":l, "right":r, "peak_dbfs":db(e.amplitude()),
					"intersample_frame":e.intersample.map(|p| start as f64+p.frame),
					"intersample_dbtp":e.intersample.map(|p| db(p.amplitude)),
					"contributions":contributions, "more_contributors":active.len().saturating_sub(8)
				})
			})
			.collect(),
	);
	out["strongest_intersample"] = json!(report.strongest_intersample.map(|p| json!({
		"frame":start as f64+p.frame,"time_seconds":(start as f64+p.frame)/sr, "dbtp":db(p.amplitude)
	})));
	out["interpretation"] = json!(concat!(
		"Zero-based project frames. The eight loudest coincident channel taps are post-fader, ",
		"before downstream processing. Do not sum nested buses with their inputs. ",
		"Intersample values are separate 4x estimates."
	));
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_engine::PluginHosting;
	use cadenza_library::Library;
	use cadenza_model::{Clip, Device, Project, Track};
	use std::{f64::consts::TAU, sync::Arc};

	fn input(project: Project) -> AnalysisInput {
		AnalysisInput {
			project,
			library: Arc::new(Library::core()),
			plugins: None,
			hosting: PluginHosting::in_process(),
		}
	}

	fn layer(dir: &tempfile::TempDir, name: &str, signal: impl Fn(usize) -> f32) -> Track {
		let path = dir.path().join(format!("{name}.wav"));
		let mut writer = hound::WavWriter::create(
			&path,
			hound::WavSpec {
				channels: 2,
				sample_rate: 48000,
				bits_per_sample: 32,
				sample_format: hound::SampleFormat::Float,
			},
		)
		.unwrap();
		for n in 0..24000 {
			let x = signal(n);
			writer.write_sample(x).unwrap();
			writer.write_sample(x).unwrap();
		}
		writer.finalize().unwrap();
		let mut track = Track::new(name, TrackKind::Audio);
		track
			.clips
			.push(Clip::audio(name, Tick::ZERO, Tick::from_beats(1.0), path));
		track
	}

	#[tokio::test]
	async fn alignment_uses_post_insert_audio_and_compensates_device_latency() {
		let dir = tempfile::tempdir().unwrap();
		let mut p = Project::new("Alignment");
		let probe = |i| {
			if matches!(i, 1253 | 1291 | 8020 | 15682) {
				0.35
			} else {
				0.0
			}
		};
		let reference = layer(&dir, "Impulse", probe);
		let mut target = layer(&dir, "Offset", |i| probe(i.saturating_sub(37)));
		target.channel.inserts.push(
			Device::builtin("gain", "Invert")
				.with_param("invert_left", 1.0)
				.with_param("invert_right", 1.0),
		);
		target
			.channel
			.inserts
			.push(Device::builtin("limiter", "Guard"));
		let args = json!({"track_id":target.id,"reference_track_id":reference.id});
		p.tracks.extend([reference, target]);
		let result = analyze_alignment(input(p), serde_json::from_value(args).unwrap())
			.await
			.unwrap();
		assert_eq!(result["status"], "matched", "{result}");
		assert_eq!(result["lag_samples"], 37);
		assert_eq!(result["inverted"], true);
		assert!(result["correlation"].as_f64().unwrap() < -0.99);
	}

	#[tokio::test]
	async fn distortion_measures_rendered_products_relative_to_clean_track() {
		let dir = tempfile::tempdir().unwrap();
		let mut p = Project::new("Two tones");
		let tone = |i: usize| {
			let t = TAU * i as f64 / 48000.0;
			(0.25 * ((5003.0 * t).sin() + (11111.0 * t).sin())) as f32
		};
		let clean = layer(&dir, "Clean", tone);
		let mut test = layer(&dir, "Clipped", tone);
		test.channel.inserts.push(
			Device::builtin("saturator", "Drive")
				.with_param("mode", 2.0)
				.with_param("drive", 18.0),
		);
		let args = json!({"track_id":test.id,"baseline_track_id":clean.id,"tones_hz":[5003.0,11111.0],"max_order":3});
		p.tracks.extend([test, clean]);
		let result = analyze_distortion(input(p), serde_json::from_value(args).unwrap())
			.await
			.unwrap();
		assert_eq!(result["fundamentals"].as_array().unwrap().len(), 2);
		let products = result["products"].as_array().unwrap();
		assert!(
			products
				.iter()
				.any(|line| line["kind"] == "harmonic" && line["delta_db"].as_f64().unwrap() > 30.0),
			"{result}"
		);
		assert!(
			products.iter().any(|line| line["kind"] == "intermodulation"
				&& line["alias"] == true
				&& (line["frequency_hz"].as_f64().unwrap() - 20775.0).abs() < 0.5),
			"{result}"
		);
	}

	#[tokio::test]
	async fn peaks_find_two_tracks_in_one_bar_with_absolute_sample_times() {
		let dir = tempfile::tempdir().unwrap();
		let mut p = Project::new("Peaks");
		// Start at frame 12000. Place the first event past the seek fade but
		// immediately before a quantum boundary to exercise interpolation history.
		let a = layer(&dir, "Early", |i| if i == 12063 { 0.5 } else { 0.0 });
		let mut b = layer(&dir, "Late", |i| if i == 13474 { -0.25 } else { 0.0 });
		b.channel.inserts.push(Device::builtin("limiter", "Guard"));
		let ids = [a.id, b.id];
		p.tracks.extend([a, b]);
		p.master.inserts.push(Device::builtin("limiter", "Guard"));
		let reference = cadenza_engine::render_offline(
			&p,
			&build_options(
				Some(0.5),
				Some(1.0),
				None,
				None,
				PluginHosting::in_process(),
			),
		)
		.unwrap();
		let result = locate_peaks(
			input(p),
			PeakArgs {
				start_beat: Some(0.5),
				end_beat: Some(1.0),
				..Default::default()
			},
		)
		.await
		.unwrap();
		assert_eq!(result["frames"], 12000);
		let events = result["events"].as_array().unwrap();
		assert_eq!(events.len(), 2, "{result}");
		for (i, (frame, level)) in [(12063, -6.0206), (13474, -12.0412)]
			.into_iter()
			.enumerate()
		{
			let e = &events[i];
			assert_eq!(e["frame"], frame, "{result}");
			assert_eq!(e["left"], json!(reference.left[frame - 12000]));
			assert_eq!(e["contributions"][0]["track_id"], json!(ids[i]));
			assert!(
				(e["peak_dbfs"].as_f64().unwrap() - level).abs() < 0.01,
				"{e}"
			);
			assert!((e["time_seconds"].as_f64().unwrap() * 48000.0 - frame as f64).abs() < 1e-6);
			assert!((e["intersample_frame"].as_f64().unwrap() - frame as f64).abs() < 1.0);
			assert!(e["intersample_dbtp"].is_number());
		}
	}

	#[tokio::test]
	async fn peak_taps_preserve_signed_values_and_identify_nested_routes() {
		let dir = tempfile::tempdir().unwrap();
		let mut p = Project::new("Submix");
		let bus = Track::new("Group", TrackKind::Bus);
		let mut positive = layer(&dir, "Positive", |i| if i == 1024 { 0.5 } else { 0.0 });
		let negative = layer(&dir, "Negative", |i| if i == 1024 { -0.25 } else { 0.0 });
		positive.channel.output = Output::Bus(bus.id);
		p.tracks.extend([positive, negative, bus]);
		let result = locate_peaks(input(p), PeakArgs::default()).await.unwrap();
		let event = &result["events"][0];
		let values = event["contributions"].as_array().unwrap();
		assert_eq!(values.len(), 3);
		assert!(
			values
				.iter()
				.any(|tap| tap["bus"] == true && tap["feeds_master"] == true)
		);
		let signed: f64 = values
			.iter()
			.filter(|tap| tap["feeds_master"] == true)
			.map(|tap| tap["left"].as_f64().unwrap())
			.sum();
		assert!((signed - 0.25).abs() < 1e-6);
		assert!((event["left"].as_f64().unwrap() - signed).abs() < 1e-6);
	}

	#[tokio::test]
	async fn diagnostics_reject_unknown_channels_and_invalid_ranges() {
		let x = TrackId::new();
		let mut p = Project::new("Bounds");
		p.tracks.push(Track::new("Folder", TrackKind::Folder));
		let args = json!({"reference_track_id":x,"track_id":p.tracks[0].id,"end_beat":1});
		assert!(
			analyze_alignment(input(p.clone()), serde_json::from_value(args).unwrap())
				.await
				.is_err()
		);
		assert!(
			locate_peaks(
				input(p.clone()),
				PeakArgs {
					start_beat: Some(-0.2),
					..Default::default()
				}
			)
			.await
			.is_err()
		);
		let d = json!({"tones_hz":[24000.0],"end_beat":1});
		assert!(
			analyze_distortion(input(p), serde_json::from_value(d).unwrap())
				.await
				.is_err()
		);
		assert!(serde_json::from_value::<PeakArgs>(json!({"path":"irrelevant.wav"})).is_err());
	}
}
