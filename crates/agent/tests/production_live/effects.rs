use super::*;

// One beat at 120 BPM.
fn source(project: &mut Project, root: &Path, name: &str, sample: impl Fn(usize) -> f32) {
	let path = root.join(format!("{name}.wav"));
	let samples = (0..24_000).map(sample).collect::<Vec<_>>();
	write_mono(&path, 48_000, &samples);
	let mut track = Track::new(name, TrackKind::Audio);
	track
		.clips
		.push(Clip::audio(name, Tick::ZERO, Tick::from_beats(1.0), path));
	project.tracks.push(track);
}

fn sine(i: usize, hz: f64) -> f32 {
	(std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32
}

fn rms(samples: &[f32]) -> f32 {
	(samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
}

fn kick(i: usize) -> f32 {
	if i < 2400 {
		return 0.0;
	}
	let n = i - 2400;
	0.32 * (-(n as f32) / 9600.0).exp() * sine(n, 110.0)
}

type InsertExpectation<'a> = (&'a str, &'a [(&'a str, f32)]);

// Removing only the requested inserts must recover every clip, route and mixer setting,
// including the untouched reference track. Check the effective values even for sparse presets.
fn check_inserts(before: &Project, turn: &Turn, targets: &[InsertExpectation<'_>]) {
	assert!(turn.edited);
	let mut stripped = turn.project.clone();
	for (track, &(id, params)) in stripped.tracks.iter_mut().zip(targets) {
		assert_eq!(track.channel.inserts.len(), 1, "{}", track.name);
		let device = track.channel.inserts.pop().unwrap();
		assert_eq!(device.builtin_id(), Some(id), "{}", track.name);
		assert!(!device.bypass && device.sidechain.is_none() && device.midi_input.is_none());
		assert!(device.aux_outputs.is_empty() && device.modulators.is_empty());
		let info = cadenza_mcp::tools::devices::get_device_info(
			None,
			cadenza_mcp::tools::devices::GetDeviceInfoArgs {
				device: id.into(),
				param_query: None,
				limit: None,
				offset: None,
				include_non_automatable: true,
			},
		)
		.unwrap();
		for &(key, _) in params {
			assert!(info.params.iter().any(|p| p.id == key), "{id}.{key}");
		}
		for p in info.params {
			let default = p.default as f32;
			let expected = params
				.iter()
				.find(|(key, _)| *key == p.id)
				.map_or(default, |&(_, v)| v);
			let actual = device.params.get(&p.id).copied().unwrap_or(default);
			assert_eq!(actual, expected, "{id}.{}", p.id);
		}
	}
	assert_eq!(&stripped, before);
}

// Audition a single track on a copy. None bypasses the insert, Some(&[]) plays the agent's edit.
fn audition(project: &Project, index: usize, settings: Option<&[(&str, f32)]>) -> Vec<f32> {
	let mut solo = project.clone();
	solo.tracks = vec![project.tracks[index].clone()];
	let device = &mut solo.tracks[0].channel.inserts[0];
	if let Some(params) = settings {
		for &(key, value) in params {
			device.params.insert(key.into(), value);
		}
	} else {
		device.bypass = true;
	}
	let audio = render_left(&solo, 1.0);
	assert!(audio.iter().all(|x| x.is_finite()));
	audio
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn inserts_shape_hits_reduce_rate_and_drive_a_speaker() {
	let mut live = Live::new();
	let mut before = Project::new("Rhythm textures");
	source(&mut before, live.root(), "Drum", kick);
	source(&mut before, live.root(), "Shaker", |i| {
		0.12 * sine(i, 11_000.0)
	});
	source(&mut before, live.root(), "Guitar", |i| {
		0.2 * sine(i, 220.0) + 0.08 * sine(i, 8400.0)
	});
	source(&mut before, live.root(), "Room", |i| 0.03 * sine(i, 380.0));
	live.start(before.clone());
	let turn = live
		.ask(
			"Add one built-in insert per named track. On Drum shape transients with 0 dB attack, \
			 16 ms attack hold and -12 dB sustain. On Shaker reduce the sample rate to 8000 Hz with \
			 pre-filter off. On Guitar enable both amplifier and speaker cabinet with 18 dB drive. \
			 Leave other controls at defaults and change nothing else.",
		)
		.await;
	check_inserts(
		&before,
		&turn,
		&[
			(
				"transient_shaper",
				&[("attack", 0.0), ("hold", 16.0), ("sustain", -12.0)],
			),
			("rate_reducer", &[("rate", 8000.0), ("filter", 0.0)]),
			(
				"amp_cab",
				&[("amp_on", 1.0), ("cab_on", 1.0), ("drive", 18.0)],
			),
		],
	);
	let p = &turn.project;
	let dry = audition(p, 0, None);
	let shaped = audition(p, 0, Some(&[]));
	let delta_db = |range: std::ops::Range<usize>| {
		20.0 * (rms(&shaped[range.clone()]) / rms(&dry[range])).log10()
	};
	assert!(delta_db(2400..2880).abs() < 0.05);
	assert!((delta_db(14_400..19_200) + 12.0).abs() < 0.2);

	// At 8 kHz the 11 kHz component folds to 3 kHz and each sample lasts six frames.
	let dry = audition(p, 1, None);
	let raw = audition(p, 1, Some(&[]));
	let filtered = audition(p, 1, Some(&[("filter", 1.0)]));
	let body = 4800..19_200;
	assert_eq!(raw.len(), dry.len());
	assert!(rms(&raw[body.clone()]) > 0.8 * rms(&dry[body.clone()]));
	for (held, input) in raw[body.clone()]
		.as_chunks::<6>()
		.0
		.iter()
		.zip(dry[body.clone()].as_chunks::<6>().0)
	{
		assert!(held.iter().all(|s| (*s - input[0]).abs() < 1e-6));
	}
	assert!(rms(&filtered[body.clone()]) < 0.05 * rms(&raw[body.clone()]));

	let dry = audition(p, 2, None);
	let amp = audition(p, 2, Some(&[("cab_on", 0.0)]));
	let full = audition(p, 2, Some(&[]));
	let off = audition(p, 2, Some(&[("amp_on", 0.0), ("cab_on", 0.0)]));
	assert!(off == dry);
	// Compare at equal RMS so a simple gain change cannot satisfy either stage.
	let difference = |a: &[f32], b: &[f32]| {
		let a = &a[body.clone()];
		let b = &b[body.clone()];
		let (la, lb) = (rms(a), rms(b));
		let residual = a.iter().zip(b).map(|(x, y)| (x / la - y / lb).powi(2));
		(residual.sum::<f32>() / a.len() as f32).sqrt()
	};
	assert!(difference(&amp, &dry) > 0.1);
	assert!(difference(&full, &amp) > 0.1);
	live.check_undo(&before);
}

// Neither the technique nor the device or its settings appear in the brief.
#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn knowledge_to_audio_from_a_musical_brief() {
	let mut live = Live::new();
	let mut before = Project::new("Low end");
	source(&mut before, live.root(), "Kick", kick);
	source(&mut before, live.root(), "Bass", |i| {
		if i < 14_400 { 0.0 } else { 0.1 * sine(i, 55.0) }
	});
	live.start(before.clone());
	let turn = live
		.ask(
			"The Kick rings over the entrance of the Bass. I like its initial punch. \
		 Search the production knowledge base and read a relevant technique first. \
		 Then use one built-in insert to make the ring a little quieter while preserving \
		 that first impact. Apply the change to Kick only. Leave the clips, faders, \
		 and everything else alone.",
		)
		.await;
	let mut steps = turn.calls.iter().filter(|c| c.result.is_some());
	let mut hits = Vec::new();
	let read = steps
		.find_map(|c| {
			let data = c.result.as_ref()?;
			match c.name.as_str() {
				"knowledge_search" => {
					hits.extend(data["results"].as_array()?.iter().map(|h| &h["id"]));
					None
				}
				"knowledge_get" if data["kind"] == "technique" && hits.contains(&&data["id"]) => {
					Some(&data["id"])
				}
				_ => None,
			}
		})
		.expect("expected the agent to read a technique returned by search");
	assert!(steps.any(|c| c.name == "insert_device"));
	assert!(turn.edited);
	let mut unchanged = turn.project.clone();
	let device = unchanged.tracks[0].channel.inserts.pop().unwrap();
	assert_eq!(unchanged, before);
	let dry = audition(&turn.project, 0, None);
	let wet = audition(&turn.project, 0, Some(&[]));
	let gain =
		|span: std::ops::Range<usize>| 20.0 * (rms(&wet[span.clone()]) / rms(&dry[span])).log10();
	let attack = gain(2400..2880);
	let ring = gain(14_400..19_200);
	eprintln!(
		"{read} -> {}: attack {attack:.2} dB, ring {ring:.2} dB",
		device.builtin_id().unwrap()
	);
	assert!(attack.abs() < 0.25);
	assert!(ring < -0.5 && ring > -12.0);
	live.check_undo(&before);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn inserts_saturate_only_treble_and_tune_internal_feedback() {
	let mut live = Live::new();
	let mut before = Project::new("Harmonics");
	source(&mut before, live.root(), "Keys", |i| {
		0.22 * (sine(i, 70.0) + sine(i, 5100.0))
	});
	source(&mut before, live.root(), "Click", |i| {
		if i == 4800 { 0.4 } else { 0.0 }
	});
	source(&mut before, live.root(), "Bass", |i| 0.05 * sine(i, 90.0));
	live.start(before.clone());
	let turn = live
		.ask(
			"Add one built-in saturation insert per named track. On Keys drive only the high band \
			 by 18 dB, leaving lows and mids at 0 dB. On Click use 6 dB drive with internal feedback \
			 at 80% tuned to 400 Hz. Keep other controls at defaults and change nothing else.",
		)
		.await;
	check_inserts(
		&before,
		&turn,
		&[
			(
				"multiband_saturator",
				&[("low_drive", 0.0), ("mid_drive", 0.0), ("high_drive", 18.0)],
			),
			(
				"resonant_saturator",
				&[("drive", 6.0), ("feedback", 80.0), ("frequency", 400.0)],
			),
		],
	);
	let p = &turn.project;
	let dry = audition(p, 0, None);
	let driven = audition(p, 0, Some(&[]));
	let neutral = audition(p, 0, Some(&[("high_drive", 0.0)]));
	assert!(neutral == dry);
	// Measure complete cycles of both tones and the new third harmonic, away from fades.
	let amplitude = |signal: &[f32], hz: f64| {
		let mut a = 0.0;
		let mut b = 0.0;
		for (i, &v) in signal[4800..14_400].iter().enumerate() {
			let (s, c) = (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin_cos();
			a += f64::from(v) * s;
			b += f64::from(v) * c;
		}
		a.hypot(b) / 4800.0
	};
	assert!((amplitude(&driven, 70.0) / amplitude(&dry, 70.0) - 1.0).abs() < 0.02);
	assert!(amplitude(&driven, 15_300.0) > amplitude(&dry, 15_300.0) + 0.002);

	let dry = audition(p, 1, None);
	let ringing = audition(p, 1, Some(&[]));
	let muted_loop = audition(p, 1, Some(&[("feedback", 0.0)]));
	assert!(dry[4800].abs() > 0.1);
	assert!(ringing.iter().all(|x| x.abs() <= 1.0));
	assert!(
		dry[4801..]
			.iter()
			.chain(&muted_loop[4801..])
			.all(|x| x.abs() < 1e-6)
	);
	// A 400 Hz loop takes 120 frames at 48 kHz, with damping around the tap.
	assert!(ringing[4801..4919].iter().all(|x| x.abs() < 1e-6));
	assert!(ringing[4920].abs() > 0.05);
	assert!(ringing[5040].abs() > 0.01);
	assert!(ringing[9600..].iter().all(|x| x.abs() < 0.001));
	let octave_up = audition(p, 1, Some(&[("frequency", 800.0)]));
	assert!(octave_up[4860].abs() > 0.05);
	live.check_undo(&before);
}
