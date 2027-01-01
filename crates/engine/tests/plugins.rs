//! Third-party CLAP plugins inside the engine: parameters, latency compensation, plugin
//! instruments, state restore and graceful bypass of missing plugins. Plugins run
//! sandboxed (the engine default); `sandbox.rs` covers parity with in-process hosting.

mod common;
mod plugin_support;

use cadenza_core::{ModulatorId, ParamAddress};
use cadenza_engine::{RenderOptions, analyze_mix, compile_hosted, render_offline};
use cadenza_model::{
	AutomationLane, AutomationPoint, Clip, Device, DeviceKind, LfoShape, ModTarget, Modulator,
	ModulatorKind, PointShape, Track, TrackKind,
};
use common::*;
use plugin_support::{GAIN_ID, SINE_ID, catalog, plugin_path, sandboxed};

const NOTES: &[(u8, f64, f64)] = &[
	(60, 0.0, 1.0),
	(64, 1.25, 0.5),
	(67, 2.0, 1.5),
	(72, 3.1, 0.6),
];

fn plugin_device(id: &str, name: &str) -> Device {
	let mut d = Device::builtin("unused", name);
	d.kind = DeviceKind::Clap {
		plugin_id: id.into(),
		path: plugin_path(id),
	};
	d
}

fn plugin_gain(db: Option<f32>) -> Device {
	let d = plugin_device(GAIN_ID, "Test Gain");
	match db {
		Some(db) => d.with_param("0", db),
		None => d,
	}
}

fn with_plugins(end_beats: f64) -> RenderOptions {
	RenderOptions {
		plugins: Some(catalog()),
		hosting: sandboxed(),
		..opts(end_beats)
	}
}

fn inverter() -> Device {
	Device::builtin("gain", "Invert")
		.with_param("invert_left", 1.0)
		.with_param("invert_right", 1.0)
}

fn gain_modulation(mut source: Modulator, depth: f32) -> Modulator {
	source.targets.push(ModTarget {
		param: "0".into(),
		depth,
	});
	source
}

fn test_tone(name: &str, amplitude: f64) -> Track {
	let wav = write_sine_wav(
		name,
		48_000,
		2,
		(hound::SampleFormat::Float, 32),
		750.,
		amplitude,
		2.,
	);
	let mut track = Track::new("Tone", TrackKind::Audio);
	track
		.clips
		.push(Clip::audio("Tone", beats(0.), beats(4.), wav));
	track
}

#[test]
fn plugin_modulation_follows_changed_audio_in_the_live_graph_without_an_automation_lane() {
	use cadenza_engine::{Player, PluginHosting};
	use cadenza_model::{MonitorMode, TrackInput};

	let mut gain = plugin_gain(Some(0.0));
	gain.modulators.push(gain_modulation(
		Modulator::envelope(ModulatorId::new()),
		-0.25,
	));
	let mut track = Track::new("Live input", TrackKind::Audio);
	track.input = Some(TrackInput {
		monitor: MonitorMode::On,
		..TrackInput::mono(0)
	});
	track.channel.inserts.push(gain);
	// No clips or automation. Feed the input at two levels on a single player.
	let p = project(vec![track]);
	for hosting in [PluginHosting::in_process(), sandboxed()] {
		let (mut player, mut dev) = Player::virtual_device(48_000, 1);
		player.set_plugins(Some(catalog()));
		player.set_hosting(hosting);
		let warnings = player.load(&p).unwrap();
		assert!(warnings.is_empty(), "{warnings:?}");
		player.play().unwrap();
		let [quiet, loud] = [0.005, 0.5].map(|level| {
			let input: [f32; 256] =
				std::array::from_fn(|i| level * (std::f32::consts::TAU * i as f32 / 64.).sin());
			let mut output = [0.; 512];
			for _ in 0..180 {
				dev.process(&mut output, &input);
			}
			rms(&output)
		});
		// 40/60 of the detector range times 1/4 of the 72 dB parameter span.
		let change = 20. * (loud / quiet).log10();
		assert!((change - 28.).abs() < 0.25, "output change {change} dB");
	}
}

#[test]
fn plugin_modulation_uses_the_timeline_as_its_base_after_reload() {
	let mut track = test_tone("modulation-base.wav", 0.25);
	let dry = render_offline(&project(vec![track.clone()]), &opts(4.)).unwrap();
	let mut gain = plugin_gain(Some(-30.));
	let mut lfo = Modulator::lfo(ModulatorId::new());
	if let ModulatorKind::Lfo { shape, .. } = &mut lfo.kind {
		*shape = LfoShape::Square;
	}
	gain.modulators.push(gain_modulation(lfo, 0.1));
	let address = ParamAddress::device(Some(track.id), gain.id, "0");
	track.channel.inserts.push(gain);
	let mut p = project(vec![track]);
	p.automation.push(AutomationLane::new(
		address,
		vec![
			AutomationPoint::new(beats(0.), -12.).with_shape(PointShape::Hold),
			AutomationPoint::new(beats(2.), -6.),
		],
	));
	let reloaded = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
	let wet = render_offline(&reloaded, &with_plugins(4.)).unwrap();
	for (i, expected) in [-4.8, -19.2, 1.2, -13.2].into_iter().enumerate() {
		let range = i * 24_000 + 4_800..i * 24_000 + 19_200;
		let db = 20. * (rms(&wet.left[range.clone()]) / rms(&dry.left[range])).log10();
		assert!((db - expected).abs() < 0.05, "window {i} got {db} dB");
	}
}

#[test]
fn plugin_modulation_skips_stale_targets_and_never_guesses_an_opaque_base() {
	let mut gain = plugin_gain(None);
	let mut data = b"CDZ1".to_vec();
	data.extend_from_slice(&(-20.0f32).to_le_bytes());
	gain.state = Some(cadenza_plugin_host::encode_state(&data));
	let mut env = gain_modulation(Modulator::envelope(ModulatorId::new()), 0.2);
	env.targets.push(ModTarget {
		param: "99".into(),
		depth: 0.25,
	});
	gain.modulators.push(env);
	let mut track = test_tone("modulation-stale.wav", 0.5);
	let dry = render_offline(&project(vec![track.clone()]), &opts(4.)).unwrap();
	track.channel.inserts.push(gain);
	let p = project(vec![track]);
	let options = with_plugins(4.);
	let result = analyze_mix(&p, &options).unwrap();
	assert!(
		result
			.warnings
			.iter()
			.any(|w| w.contains("explicit parameter")),
		"{:?}",
		result.warnings
	);
	assert!(
		result.warnings.iter().any(|w| w.contains("99")),
		"{:?}",
		result.warnings
	);
	let wet = render_offline(&p, &options).unwrap();
	assert!((rms(&wet.left) / rms(&dry.left) - 0.1).abs() < 0.001);
}

#[test]
fn plugin_gain_changes_track_level() {
	let dry = render_offline(&project(vec![synth_track("s", NOTES, 4.0)]), &opts(4.0)).unwrap();
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(plugin_gain(Some(-12.0)));
	let p = project(vec![t]);
	let wet = render_offline(&p, &with_plugins(4.0)).unwrap();
	assert_finite(&wet);
	let ratio = rms(&wet.left) / rms(&dry.left);
	let expected = 10f64.powf(-12.0 / 20.0);
	assert!(
		(ratio - expected).abs() < 0.01,
		"ratio {ratio}, expected {expected}"
	);
	let report = analyze_mix(&p, &with_plugins(4.0)).unwrap();
	assert!(report.warnings.is_empty(), "{:?}", report.warnings);
	assert_eq!(report.latency_samples, 64);
}

#[test]
fn plugin_latency_is_compensated() {
	let mut wet = synth_track("wet", NOTES, 4.0);
	wet.channel.inserts.push(plugin_gain(Some(0.0)));
	let mut dry = synth_track("dry", NOTES, 4.0);
	dry.channel.inserts.push(inverter());
	let p = project(vec![wet.clone(), dry]);
	let graph = compile_hosted(&p, 48_000, 512, Some(&catalog()), &sandboxed()).unwrap();
	// Realtime graphs batch 4 quanta per sandbox round trip (3 quanta of latency).
	let batching = if cadenza_plugin_host::SANDBOX_SUPPORTED {
		96
	} else {
		0
	};
	assert_eq!(graph.latency_samples(), 64 + batching);
	assert!(graph.warnings().is_empty(), "{:?}", graph.warnings());

	let wet_alone = render_offline(&project(vec![wet]), &with_plugins(4.0)).unwrap();
	assert!(peak(&wet_alone.left) > 0.05);
	let sum = render_offline(&p, &with_plugins(4.0)).unwrap();
	let residual = peak(&sum.left).max(peak(&sum.right));
	assert!(residual < 1e-5, "residual {residual}");

	// The render is timeline-aligned: identical to the plugin-free render.
	let reference =
		render_offline(&project(vec![synth_track("s", NOTES, 4.0)]), &opts(4.0)).unwrap();
	assert!(max_diff(&reference, &wet_alone) < 1e-6);
}

#[test]
fn plugin_render_is_block_size_independent() {
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(plugin_gain(Some(-3.0)));
	let p = project(vec![t]);
	let a = render_offline(
		&p,
		&RenderOptions {
			block_size: 64,
			..with_plugins(4.0)
		},
	)
	.unwrap();
	let b = render_offline(
		&p,
		&RenderOptions {
			block_size: 1000,
			..with_plugins(4.0)
		},
	)
	.unwrap();
	assert_eq!(max_diff(&a, &b), 0.0);
}

#[test]
fn plugin_instrument_plays_notes() {
	let t = instrument_track(
		"sine",
		plugin_device(SINE_ID, "Test Sine"),
		&[(69, 0.0, 1.0)],
		2.0,
	);
	let p = project(vec![t]);
	let out = render_offline(&p, &with_plugins(2.0)).unwrap();
	assert_finite(&out);
	let beat = 24_000; // 120 bpm at 48 kHz
	let note = rms(&out.left[1_000..beat - 1_000]);
	let after = rms(&out.left[beat + 4_800..]);
	assert!(note > 0.05, "note rms {note}");
	assert!(after < 1e-4, "after release rms {after}");
	let report = analyze_mix(&p, &with_plugins(2.0)).unwrap();
	assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn plugin_state_is_restored() {
	let mut state = b"CDZ1".to_vec();
	state.extend_from_slice(&(-20.0f32).to_le_bytes());
	let mut gain = plugin_gain(None);
	gain.state = Some(cadenza_plugin_host::encode_state(&state));
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(gain.clone());
	let restored = render_offline(&project(vec![t]), &with_plugins(4.0)).unwrap();
	let dry = render_offline(&project(vec![synth_track("s", NOTES, 4.0)]), &opts(4.0)).unwrap();
	let ratio = rms(&restored.left) / rms(&dry.left);
	assert!((ratio - 0.1).abs() < 0.005, "ratio {ratio}");

	// Explicit params win over the stored state.
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(gain.with_param("0", 0.0));
	let overridden = render_offline(&project(vec![t]), &with_plugins(4.0)).unwrap();
	assert!(max_diff(&overridden, &dry) < 1e-6);
}

#[test]
fn missing_plugins_are_bypassed_with_warnings() {
	let dry = render_offline(&project(vec![synth_track("s", NOTES, 4.0)]), &opts(4.0)).unwrap();

	let mut missing_fx = plugin_gain(Some(-12.0));
	missing_fx.kind = DeviceKind::Clap {
		plugin_id: "com.example.not-installed".into(),
		path: "/nowhere/missing.clap".into(),
	};
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(missing_fx);
	let mut synth = Track::new("ghost", TrackKind::Instrument);
	synth.instrument = Some(Device {
		kind: DeviceKind::Vst3 {
			class_id: "0123456789ABCDEF0123456789ABCDEF".into(),
			path: "/nowhere/missing.vst3".into(),
		},
		..Device::builtin("unused", "Ghost Synth")
	});
	let p = project(vec![t, synth]);

	// Effects pass audio through; a missing instrument is silent; nothing fails.
	let out = render_offline(&p, &with_plugins(4.0)).unwrap();
	assert!(max_diff(&out, &dry) < 1e-6);
	let report = analyze_mix(&p, &with_plugins(4.0)).unwrap();
	assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
	assert!(report.warnings.iter().all(|w| w.contains("bypassed")));
	assert!(
		report.warnings[0].contains("scan_plugins"),
		"{:?}",
		report.warnings
	);

	// Without a catalog plugin devices are bypassed too, with a clear reason.
	let mut t = synth_track("s", NOTES, 4.0);
	t.channel.inserts.push(plugin_gain(Some(-12.0)));
	let report = analyze_mix(&project(vec![t]), &opts(4.0)).unwrap();
	assert!(
		report
			.warnings
			.iter()
			.any(|w| w.contains("no plugin catalog")),
		"{:?}",
		report.warnings
	);
}

#[test]
fn seeking_silences_plugin_instrument_voices() {
	let t = instrument_track(
		"sine",
		plugin_device(SINE_ID, "Test Sine"),
		&[(69, 0.0, 4.0)],
		8.0,
	);
	let p = project(vec![t]);
	let mut graph = compile_hosted(&p, 48_000, 512, Some(&catalog()), &sandboxed()).unwrap();
	let mut l = vec![0.0f32; 4_800];
	let mut r = vec![0.0f32; 4_800];
	graph.play();
	graph.process(&mut l, &mut r);
	assert!(rms(&l[2_400..]) > 0.05, "note sounds before the seek");
	// Past the note: the plugin is reset (no wildcard note-off is sent) and stays silent.
	graph.seek(beats(6.0));
	graph.process(&mut l, &mut r);
	assert!(
		peak(&l[960..]) < 1e-4,
		"voice killed by reset, peak {}",
		peak(&l[960..])
	);
	// Seeking back into the note chases it in again.
	graph.seek(beats(1.0));
	graph.process(&mut l, &mut r);
	assert!(
		rms(&l[2_400..]) > 0.05,
		"chased note sounds after seeking back"
	);
}
