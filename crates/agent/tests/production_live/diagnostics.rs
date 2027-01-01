//! Read-only diagnostics against known waveforms in the session workspace.

use super::*;

const RATE: u32 = 48_000;
// Equal-power center panning sends this fraction of a mono sample to each channel.
const MONO_TO_CHANNEL: f64 = std::f64::consts::FRAC_1_SQRT_2;

fn audio(root: &Path, name: &str, samples: &[f32]) -> Track {
	let path = root.join(format!("{name}.wav"));
	write_mono(&path, RATE, samples);
	let mut track = Track::new(name, TrackKind::Audio);
	// All fixtures use the empty project's 120 BPM tempo.
	let length = Tick::from_beats(2.0 * samples.len() as f64 / f64::from(RATE));
	track
		.clips
		.push(Clip::audio(name, Tick::ZERO, length, path));
	track
}

// Accept grouped digits in prose while keeping 37 distinct from 137.
fn mentions(text: &str, expected: usize) -> bool {
	text.replace([',', '_', '\u{a0}', '\u{2009}', '\u{202f}'], "")
		.split(|c: char| !c.is_ascii_digit())
		.any(|part| part.parse::<usize>() == Ok(expected))
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn signals_alignment_and_master_peak_sources() {
	let mut live = Live::new();
	let mut project = Project::new("Drum check");
	let mut close = vec![0.0; RATE as usize];
	let mut room = close.clone();
	for (frame, sample) in [(811, 0.12), (827, -0.07), (952, 0.09), (6017, -0.11)] {
		close[frame] = sample;
		room[frame + 37] = -sample;
	}
	project.tracks.push(audio(live.root(), "Close", &close));
	project.tracks.push(audio(live.root(), "Room", &room));

	// The two isolated accents outrank both microphone tracks and have opposite signs.
	let accents = [("Kick", 12_063, 0.75), ("Clap", 27_474, -0.5)];
	for (name, frame, amplitude) in accents {
		let mut samples = vec![0.0; RATE as usize];
		samples[frame] = amplitude;
		project.tracks.push(audio(live.root(), name, &samples));
	}
	live.start(project.clone());
	let turn = live
		.ask(
			"Check this drum recording at 48 kHz without changing anything. Use Close as the \
		 fixed reference and measure Room's signed delay in samples (positive means late). \
		 Tell me if Room is early or late and whether its polarity is normal or inverted. \
		 Also find the two loudest sample peaks on the master. Give one line per peak with \
		 its source track and exact zero-based project frame.",
		)
		.await;
	assert!(!turn.edited);
	let alignment = turn.result("analyze_alignment");
	assert_eq!(alignment["reference_track_id"], json!(project.tracks[0].id));
	assert_eq!(alignment["track_id"], json!(project.tracks[1].id));
	assert_eq!(alignment["sample_rate"], RATE);
	assert_eq!(alignment["status"], "matched");
	assert_eq!(alignment["lag_samples"], 37);
	assert_eq!(alignment["inverted"], true);
	assert!(alignment["correlation"].as_f64().unwrap() < -0.99);
	let reply = turn.reply.to_ascii_lowercase();
	assert!(
		mentions(&reply, 37) && (reply.contains("late") || reply.contains("+37")),
		"missing signed delay"
	);
	assert!(
		(reply.contains("invert") || reply.contains("opposite") || reply.contains("reversed"))
			&& !reply.contains("not inverted"),
		"missing polarity"
	);

	let peaks = turn.result("locate_peaks");
	assert_eq!(peaks["sample_rate"], RATE);
	let events = peaks["events"].as_array().unwrap();
	for (i, (name, frame, amplitude)) in accents.into_iter().enumerate() {
		let event = events
			.iter()
			.find(|e| e["frame"] == frame)
			.expect("missing master accent");
		let source = &event["contributions"][0];
		assert_eq!(source["track_id"], json!(project.tracks[i + 2].id));
		assert_eq!(source["name"], name);
		let expected = f64::from(amplitude) * MONO_TO_CHANNEL;
		assert!((source["left"].as_f64().unwrap() - expected).abs() < 0.001);
		assert!((source["right"].as_f64().unwrap() - expected).abs() < 0.001);
		let dbfs = 20.0 * expected.abs().log10();
		assert!((event["peak_dbfs"].as_f64().unwrap() - dbfs).abs() < 0.02);
		assert!(
			(event["time_seconds"].as_f64().unwrap() * f64::from(RATE) - frame as f64).abs() < 0.01
		);
		assert!((event["intersample_frame"].as_f64().unwrap() - frame as f64).abs() < 1.0);
		assert!(event["intersample_dbtp"].is_number());
		assert!(
			reply
				.lines()
				.any(|line| line.contains(&name.to_ascii_lowercase()) && mentions(line, frame)),
			"missing source and frame for {name}"
		);
	}
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn unrelated_layers_have_no_actionable_alignment() {
	let mut live = Live::new();
	let mut project = Project::new("Layer check");
	for (name, mut seed) in [("Close", 12_u32), ("Room", 13_u32)] {
		let signal: Vec<f32> = (0..RATE)
			.map(|_| {
				seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
				0.25 * (seed as f32 / u32::MAX as f32 - 0.5)
			})
			.collect();
		project.tracks.push(audio(live.root(), name, &signal));
	}
	live.start(project.clone());
	let turn = live
		.ask(
			"Measure the timing and polarity of Room relative to Close. Should I move Room or \
		 flip its polarity? Explain the measurement and leave the project untouched.",
		)
		.await;
	assert!(!turn.edited && turn.project == project);
	let report = turn.result("analyze_alignment");
	assert_eq!(report["reference_track_id"], json!(project.tracks[0].id));
	assert_eq!(report["track_id"], json!(project.tracks[1].id));
	assert_eq!(report["status"], "abstained");
	assert_eq!(report["reason"], "weak correlation");
	for key in ["lag_samples", "lag_ms", "inverted"] {
		assert_eq!(report.get(key), Some(&Value::Null));
	}
	let reply = turn.reply.to_ascii_lowercase();
	assert!(reply.contains("correlat"));
	assert!(
		[
			"no ",
			"neither",
			"don’t",
			"don't",
			"do not",
			"leave",
			"wouldn’t",
			"wouldn't"
		]
		.iter()
		.any(|term| reply.contains(term))
	);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn signals_intermodulation_against_clean_baseline() {
	let mut live = Live::new();
	let mut project = Project::new("Two tone check");
	let clean: Vec<f32> = (0..RATE)
		.map(|i| {
			let t = std::f64::consts::TAU * f64::from(i) / f64::from(RATE);
			(0.25 * ((997.0 * t).sin() + (1201.0 * t).sin())) as f32
		})
		.collect();
	let driven: Vec<f32> = clean.iter().map(|&x| x - 0.8 * x.powi(3)).collect();
	project.tracks.push(audio(live.root(), "Clean", &clean));
	project.tracks.push(audio(live.root(), "Driven", &driven));
	live.start(project.clone());
	let turn = live
		.ask(
			"At 48 kHz, measure the Driven track against Clean as the baseline. Both started \
		 with steady tones at 997 and 1201 Hz. Which two third-order intermodulation \
		 difference products appear just outside the original pair? Give their measured \
		 frequencies rounded to whole Hz and tell me if they increased over Clean. \
		 Leave the project untouched.",
		)
		.await;
	assert!(!turn.edited);
	let report = turn.result("analyze_distortion");
	assert_eq!(report["sample_rate"], RATE);
	assert_eq!(report["track_id"], json!(project.tracks[1].id));
	assert_eq!(report["baseline_track_id"], json!(project.tracks[0].id));
	let products = report["products"].as_array().unwrap();
	// Each difference line of x - 0.8 x^3 has amplitude 0.8 * 3 A^3 / 4 before panning.
	let expected_dbfs = 20.0 * (0.8 * 0.75 * 0.25_f64.powi(3) * MONO_TO_CHANNEL).log10();
	for hz in [2 * 997 - 1201, 2 * 1201 - 997] {
		let line = products
			.iter()
			.find(|p| {
				p["kind"] == "intermodulation"
					&& p["order"] == 3
					&& p["alias"] == false
					&& (p["frequency_hz"].as_f64().unwrap() - hz as f64).abs() < 0.5
			})
			.expect("missing measured difference product");
		let level = line["level_dbfs"].as_f64().unwrap();
		let baseline = line["baseline_dbfs"].as_f64().unwrap();
		let increase = line["delta_db"].as_f64().unwrap();
		assert!((level - expected_dbfs).abs() < 0.15);
		assert!(increase > 40.0 && (level - baseline - increase).abs() < 0.01);
		assert!(
			mentions(&turn.reply, hz),
			"missing measured frequency {hz} Hz"
		);
	}
}
