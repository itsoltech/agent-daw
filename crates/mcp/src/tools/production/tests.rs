use std::{f64::consts::TAU, sync::Arc};

use cadenza_engine::{PluginHosting, RenderOptions, analyze_mix};
use cadenza_library::Library;
use cadenza_model::{Clip, Device, Marker, Track, TrackKind};

use super::*;

const RATE: u32 = 16_000;

fn stereo_track(
	dir: &tempfile::TempDir,
	project: &mut Project,
	end_beat: f64,
	signal: impl Fn(usize) -> [f32; 2],
) {
	let path = dir.path().join("stereo.wav");
	let mut wav = hound::WavWriter::create(
		&path,
		hound::WavSpec {
			channels: 2,
			sample_rate: RATE,
			bits_per_sample: 32,
			sample_format: hound::SampleFormat::Float,
		},
	)
	.unwrap();
	let end = Tick::from_beats(end_beat);
	for i in 0..project.tempo.tick_to_sample(end, f64::from(RATE)) as usize {
		for x in signal(i) {
			wav.write_sample(x).unwrap();
		}
	}
	wav.finalize().unwrap();
	let mut track = Track::new("Stereo", TrackKind::Audio);
	track.clips.push(Clip::audio("Mix", Tick::ZERO, end, path));
	project.tracks.push(track);
}

async fn report(project: Project, args: ReviewArgs) -> Value {
	let input = AnalysisInput {
		project,
		library: Arc::new(Library::core()),
		plugins: None,
		hosting: PluginHosting::in_process(),
	};
	let result = review_production(
		input,
		ReviewArgs {
			sample_rate: Some(RATE),
			..args
		},
	)
	.await
	.unwrap();
	assert_eq!(result["warnings"], json!([]));
	assert_eq!(result["sample_rate"], RATE);
	result
}

fn check<'a>(result: &'a Value, kind: &str) -> &'a Value {
	result["checks"]
		.as_array()
		.unwrap()
		.iter()
		.find(|c| c["kind"] == kind)
		.unwrap_or_else(|| panic!("missing {kind} in {result}"))
}

#[tokio::test]
async fn a_good_average_can_hide_one_section_with_cancelled_bass() {
	let dir = tempfile::tempdir().unwrap();
	let mut p = Project::new("Break");
	p.tempo.set_point(Tick::from_beats(1.5), 96.0);
	p.markers.push(Marker::new(Tick::from_beats(1.5), "Break"));
	p.markers.push(Marker::new(Tick::from_beats(2.5), "Return"));
	// Seek past the count-in. One beat takes 8000 frames before the tempo
	// change and 10000 after it. Neither cut falls on a 512-frame boundary.
	stereo_track(&dir, &mut p, 3.5, |i| {
		let t = TAU * i as f64 / f64::from(RATE);
		let x = 0.2 * ((80.0 * t).cos() + (800.0 * t).cos()) as f32;
		match i {
			0..4_000 => [1.25; 2],
			4_000..12_000 => [x; 2],
			12_000..22_000 => [0.4 * x, -0.2 * x],
			_ => [0.4 * x; 2],
		}
	});
	let result = report(
		p,
		ReviewArgs {
			start_beat: Some(0.5),
			..Default::default()
		},
	)
	.await;
	assert_eq!(result["frames"], 28_000);
	assert_eq!(result["master"]["clipped_samples"], 0);
	for key in ["broadband_mono_loss_db", "bass_mono_loss_db"] {
		assert!(
			result["translation"][key].as_f64().unwrap() < 0.5,
			"{result}"
		);
	}
	let sections = result["sections"].as_array().unwrap();
	assert_eq!(sections.len(), 3);
	for (i, section) in sections.iter().enumerate() {
		assert_eq!(section["start_beat"], i as f64 + 0.5);
		assert_eq!(section["end_beat"], i as f64 + 1.5);
		// In the break, the two channels carry 10% of the original power.
		// Folding them to mono retains 1%, another 10 dB down.
		let loss = if i == 1 { 10.0 } else { 0.0 };
		assert_eq!(section["mono_loss_db"], loss, "{section}");
		assert_eq!(section["bass_mono_loss_db"], loss, "{section}");
	}
	let delta = sections[1]["delta_lu"].as_f64().unwrap();
	assert!((delta + 10.0).abs() < 0.1, "{result}");
	assert!((sections[2]["delta_lu"].as_f64().unwrap() - 2.04).abs() < 0.1);
	for (kind, expected) in [
		("mono_loss_db", 10.0),
		("bass_mono_loss_db", 10.0),
		("section_delta_lu", delta),
	] {
		let cue = check(&result, kind);
		assert_eq!(cue["start_beat"], 1.5);
		assert_eq!(cue["end_beat"], 2.5);
		assert_eq!(cue["value"], expected);
	}
	// Most of this phone loss already occurs in mono.
	assert!(sections[1]["phone_loss_db"].as_f64().unwrap() > 9.0);
	assert!(
		result["checks"]
			.as_array()
			.unwrap()
			.iter()
			.all(|c| c["kind"] != "phone_loss_db")
	);
}

#[tokio::test]
async fn master_delay_crosses_cuts_and_its_final_echo_only_affects_the_whole_mix() {
	let dir = tempfile::tempdir().unwrap();
	let mut p = Project::new("Echo");
	p.markers.push(Marker::new(Tick::from_beats(1.0), "Bass"));
	p.markers.push(Marker::new(Tick::from_beats(2.0), "Wide"));
	// Every burst ends at a cut. A fully wet 250 ms delay puts it entirely
	// in the following section, with the loudest burst in the tail.
	stereo_track(&dir, &mut p, 3.0, |i| {
		let t = TAU * i as f64 / f64::from(RATE);
		let high = (800.0 * t).sin() as f32;
		match i {
			4_000..8_000 => [0.2 * (80.0 * t).sin() as f32; 2],
			12_000..16_000 => [0.2 * high, -0.2 * high],
			20_000..24_000 => [0.6 * high; 2],
			_ => [0.0; 2],
		}
	});
	p.master.inserts.push(
		Device::builtin("delay", "Echo")
			.with_param("sync", 0.0)
			.with_param("time", 250.0)
			.with_param("feedback", 0.0)
			.with_param("mix", 100.0),
	);
	let reference = analyze_mix(
		&p,
		&RenderOptions {
			sample_rate: RATE,
			hosting: PluginHosting::in_process(),
			..Default::default()
		},
	)
	.unwrap()
	.master;
	let result = report(p.clone(), ReviewArgs::default()).await;
	assert_eq!(result["frames"], 28_000);
	assert_eq!(result["tail_frames"], 4_000);
	for (key, measured) in [
		("lufs_integrated", reference.lufs_integrated),
		("rms_db", reference.rms_db),
		("true_peak_db", reference.true_peak_db),
		("crest_factor_db", reference.crest_factor_db),
	] {
		let actual = result["master"][key].as_f64().unwrap();
		// Reports expose two decimal places.
		assert!(
			(actual - f64::from(measured)).abs() < 0.0051,
			"{key}: {result}"
		);
	}
	let body = report(
		p,
		ReviewArgs {
			tail: Some(false),
			..Default::default()
		},
	)
	.await;
	assert_eq!(body["frames"], 24_000);
	assert_eq!(body["tail_frames"], 0);
	assert_eq!(body["sections"], result["sections"]);
	assert!(body["master"]["true_peak_db"].as_f64().unwrap() < -13.0);
	assert!(reference.true_peak_db > -5.0);
	assert_eq!(body["translation"]["broadband_mono_loss_db"], 3.01);
	assert!(
		result["translation"]["broadband_mono_loss_db"]
			.as_f64()
			.unwrap() < 0.5
	);

	let sections = result["sections"].as_array().unwrap();
	assert_eq!(sections.len(), 3);
	assert!(sections[0]["lufs"].is_null());
	assert!(sections[1]["lufs"].is_number());
	assert!(sections[1]["delta_lu"].is_null());
	assert_eq!(sections[1]["mono_loss_db"], 0.0);
	assert_eq!(sections[2]["mono_loss_db"], 144.0);
	assert!(sections[2]["bass_mono_loss_db"].is_null());
	// Complete cancellation in the third section must not mask a separate
	// small-speaker problem in the second, where mono alone loses nothing.
	let phone = check(&result, "phone_loss_db");
	assert_eq!(phone["start_beat"], 1.0);
	assert_eq!(phone["end_beat"], 2.0);
	assert_eq!(phone["value"], sections[1]["phone_loss_db"]);
	assert!(phone["value"].as_f64().unwrap() > 18.0);
	assert_eq!(check(&result, "mono_loss_db")["start_beat"], 2.0);
}

#[tokio::test]
async fn a_muted_track_yields_no_mix_advice_or_spurious_zero_measurements() {
	let dir = tempfile::tempdir().unwrap();
	let mut p = Project::new("Muted");
	stereo_track(&dir, &mut p, 2.0, |_| [0.5, -0.5]);
	p.tracks[0].channel.mute = true;
	p.markers.push(Marker::new(Tick::from_beats(1.0), "Pause"));
	let result = report(p, ReviewArgs::default()).await;
	assert_eq!(result["checks"], json!([]));
	for key in [
		"lufs_integrated",
		"rms_db",
		"true_peak_db",
		"crest_factor_db",
	] {
		assert_eq!(result["master"].get(key), Some(&Value::Null), "{key}");
	}
	assert!(
		result["translation"]
			.as_object()
			.unwrap()
			.values()
			.all(Value::is_null)
	);
	let sections = result["sections"].as_array().unwrap();
	assert_eq!(sections.len(), 2);
	for section in sections {
		for key in [
			"lufs",
			"delta_lu",
			"mono_loss_db",
			"bass_rms_db",
			"bass_mono_loss_db",
			"phone_loss_db",
		] {
			assert_eq!(section.get(key), Some(&Value::Null), "{key}");
		}
	}
}

#[tokio::test]
async fn entry_contrast_measures_one_second_on_each_side_even_when_section_means_match() {
	let dir = tempfile::tempdir().unwrap();
	let mut p = Project::new("Lift");
	p.markers.push(Marker::new(Tick::from_beats(4.0), "Drop"));
	p.markers.push(Marker::new(Tick::from_beats(8.0), "Short"));
	stereo_track(&dir, &mut p, 9.0, |i| {
		let level = if (i / RATE as usize).is_multiple_of(2) {
			0.4
		} else {
			0.1
		};
		[(level * (440.0 * TAU * i as f64 / f64::from(RATE)).sin()) as f32; 2]
	});
	let result = report(p, ReviewArgs::default()).await;
	let s = &result["sections"];
	assert!(s[0]["entry_delta_lu"].is_null());
	assert!(s[1]["delta_lu"].as_f64().unwrap().abs() < 0.1);
	assert!(
		(s[1]["entry_delta_lu"].as_f64().unwrap() - 12.04).abs() < 0.1,
		"{s}"
	);
	assert!(s[2]["entry_delta_lu"].is_null());
	assert!(s[0].get("exit_lufs").is_none());
}

#[test]
fn grid_tracks_meter_changes_and_falls_back_when_cues_are_dense() {
	use cadenza_core::{MeterChange, TimeSignature};
	let mut p = Project::new("Bridge");
	p.time_signature_changes.push(MeterChange::new(
		1,
		TimeSignature {
			numerator: 3,
			denominator: 4,
		},
	));
	let (source, ranges) =
		spans(&p, Tick::from_beats(2.0), Tick::from_beats(9.0), Some(1)).unwrap();
	assert_eq!(source, "bars");
	assert_eq!(
		ranges.iter().map(|s| s.start.beats()).collect::<Vec<_>>(),
		[2.0, 4.0, 7.0]
	);
	assert_eq!(ranges[2].end.beats(), 9.0);
	for i in 1..=16 {
		p.markers.push(Marker::new(Tick(i), "cue"));
	}
	let end = Tick::from_beats(1000.0);
	let (source, ranges) = spans(&p, Tick::ZERO, end, None).unwrap();
	assert_eq!(source, "bars");
	assert!(ranges.len() <= MAX_SECTIONS);
	assert_eq!(ranges.last().unwrap().end, end);
}
