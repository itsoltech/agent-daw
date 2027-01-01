//! The sample-based built-ins in the graph: factory content, sample loading at compile
//! time, missing files, aux outputs routed to buses and persistence.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use cadenza_dsp::{FactoryPreset, FactoryZone, factory_presets};
use cadenza_engine::{analyze_mix, factory, render_offline};
use cadenza_model::{Device, LoopMode, OutputRoute, Project, SampleZone};
use common::*;

fn factory_dir() -> &'static Path {
	static DIR: OnceLock<PathBuf> = OnceLock::new();
	DIR.get_or_init(|| {
		let dir = tmp_path("bundled-sampler-library");
		// SAFETY: set once, before any thread of this binary reads it (OnceLock).
		unsafe { std::env::set_var(factory::FACTORY_SAMPLES_ENV, &dir) };
		factory::ensure_factory_samples().unwrap()
	})
}

fn recorded_presets() -> impl Iterator<Item = &'static FactoryPreset> {
	factory_presets("sampler")
		.iter()
		.filter(|p| matches!(p.category, "Acoustic" | "Guitar"))
}

fn kit() -> Device {
	factory_dir();
	let content = factory::default_content("drum_sampler").unwrap().unwrap();
	let mut d = Device::builtin("drum_sampler", "Drums").with_zones(content.zones);
	d.params = content.params;
	d
}

fn beat_project(device: Device) -> Project {
	let notes: Vec<(u8, f64, f64)> = (0..8)
		.flat_map(|i| {
			let b = i as f64 * 0.5;
			[
				(if i % 4 == 2 { 38 } else { 36 }, b, 0.25),
				(42, b + 0.25, 0.25),
			]
		})
		.collect();
	project(vec![instrument_track("Drums", device, &notes, 4.0)])
}

#[test]
fn drum_sampler_plays_the_factory_kit() {
	let p = beat_project(kit());
	let out = render_offline(&p, &opts(4.0)).unwrap();
	assert_finite(&out);
	assert!(peak(&out.left) > 0.2, "kit is audible: {}", peak(&out.left));
	let report = analyze_mix(&p, &opts(4.0)).unwrap();
	assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn sampler_plays_the_factory_multisample() {
	factory_dir();
	let content = factory::default_content("sampler").unwrap().unwrap();
	assert_eq!(content.zones.len(), 4);
	let mut d = Device::builtin("sampler", "Pad").with_zones(content.zones);
	d.params = content.params;
	let p = project(vec![instrument_track(
		"Pad",
		d,
		&[(48, 0.0, 4.0), (55, 0.0, 4.0), (64, 0.0, 4.0)],
		4.0,
	)]);
	let out = render_offline(&p, &opts(4.0)).unwrap();
	// Sustains through the loop (the samples are 3 s, the chord 2 s at 120 bpm + release).
	let late = &out.left[(1.8 * 48_000.0) as usize..(2.0 * 48_000.0) as usize];
	assert!(rms(late) > 0.05, "{}", rms(late));
}

#[test]
fn every_bundled_flac_is_listed_once() {
	factory_dir();
	let bundled = factory::bundled_sample_dir().unwrap();
	let mut on_disk: Vec<_> = std::fs::read_dir(bundled)
		.unwrap()
		.map(Result::unwrap)
		.map(|e| e.file_name().into_string().unwrap())
		.filter(|n| n.ends_with(".flac"))
		.collect();
	let mut listed: Vec<_> = factory::list_factory_samples()
		.unwrap()
		.into_iter()
		.map(|s| s.name)
		.filter(|n| n.ends_with(".flac"))
		.collect();
	on_disk.sort_unstable();
	listed.sort_unstable();
	assert_eq!(listed, on_disk);
}

#[test]
fn bundled_recordings_are_credited_mapped_installed_and_playable() {
	let dir = factory_dir();
	let bundled = factory::bundled_sample_dir().unwrap();
	let credits = std::fs::read_to_string(bundled.join("CREDITS.md")).unwrap();
	assert_eq!(recorded_presets().count(), 22);
	let mut roots = BTreeMap::new();
	for z in recorded_presets().flat_map(|p| p.zones) {
		if let Some(previous) = roots.insert(z.sample, z.root_key) {
			assert_eq!(
				previous, z.root_key,
				"{} has conflicting mappings",
				z.sample
			);
		}
	}
	assert_eq!(roots.len(), 289);
	// Revisit delivery before growing the recorded instrument library beyond 30 MB.
	let bytes: u64 = roots
		.keys()
		.map(|name| bundled.join(name).metadata().unwrap().len())
		.sum();
	assert!(
		bytes < 30_000_000,
		"bundled instruments total {bytes} bytes"
	);
	for sample in factory::list_factory_samples()
		.unwrap()
		.into_iter()
		.filter(|s| s.kind == "tonal" && s.name.ends_with(".flac"))
	{
		let name = sample.name.as_str();
		assert_eq!(roots.remove(name), Some(sample.note), "{name}");
		assert_eq!(sample.path, dir.join(name));
		assert!(bundled.join(name).is_file(), "{name} is not bundled");
		assert!(
			credits.contains(&format!("`{name}`")),
			"{name} is not in CREDITS.md"
		);
		let buf = cadenza_audio_io::decode_file(&sample.path).unwrap();
		assert_eq!(buf.sample_rate(), 32_000, "{name}");
		assert_eq!(buf.num_channels(), 1, "{name}");
		assert!(buf.peak() > 0.0, "{name} is silent");
	}
	assert!(roots.is_empty(), "unlisted recordings: {roots:?}");
}

#[test]
fn recorded_keymaps_cover_every_note_once_and_keep_their_recorded_pitch() {
	for preset in recorded_presets() {
		for z in preset.zones {
			assert!((z.key_low..=z.key_high).contains(&z.root_key));
			assert_eq!(
				cadenza_engine::detect_root(Path::new(z.sample), None),
				z.root_key
			);
			if let Some((start, end, crossfade)) = z.forward_loop {
				assert!(crossfade > 0.0 && crossfade <= start);
				assert!(start + crossfade < end);
			}
		}
		for note in 0..=127 {
			let split = 80.0_f32 / 127.0;
			for velocity in [0.0, 0.5, split.next_down(), split, 1.0] {
				let mut matching = preset.zones.iter().filter(|z| {
					(z.key_low..=z.key_high).contains(&note)
						&& (z.vel_low..=z.vel_high).contains(&velocity)
				});
				let zone = matching.next().unwrap_or_else(|| {
					panic!("{} silent at {note} velocity {velocity}", preset.name)
				});
				assert!(
					matching.next().is_none(),
					"{} overlaps at {note}",
					preset.name
				);
				if preset.name == "Upright Piano" {
					let layer = if velocity < split {
						"Soft.flac"
					} else {
						"Forte.flac"
					};
					assert!(zone.sample.ends_with(layer));
				}
			}
		}
	}
}

#[test]
fn recorded_presets_resolve_every_zone_with_its_tuning_dynamics_and_loop() {
	let dir = factory_dir();
	let mut device = Device::builtin("sampler", "Sampler");
	for preset in recorded_presets() {
		factory::apply_preset(&mut device, preset).unwrap();
		assert_eq!(device.zones.len(), preset.zones.len());
		for (zone, src) in device.zones.iter().zip(preset.zones) {
			assert_eq!(zone.sample.path, dir.join(src.sample));
			assert_eq!(zone.root_key, src.root_key);
			assert_eq!(zone.tune, src.tune);
			assert_eq!(zone.gain_db, src.gain_db);
			assert_eq!((zone.key_low, zone.key_high), (src.key_low, src.key_high));
			assert_eq!((zone.vel_low, zone.vel_high), (src.vel_low, src.vel_high));
			if let Some((start, end, crossfade)) = src.forward_loop {
				assert_eq!(zone.loop_mode, LoopMode::Forward);
				assert_eq!(zone.loop_end, Some(end));
				assert_eq!(zone.loop_start, start);
				assert_eq!(zone.loop_crossfade, crossfade);
				let info = cadenza_audio_io::probe(&zone.sample.path).unwrap();
				assert!(end <= info.duration_seconds, "{:?}", zone.sample.path);
			} else {
				assert_eq!(zone.loop_mode, LoopMode::Off);
			}
		}
	}
}

#[test]
fn sustained_recordings_loop_past_the_file_and_release_after_note_off() {
	factory_dir();
	for name in [
		"Chamber Violins",
		"Chamber Cellos",
		"Concert Flute",
		"Oboe",
		"Clarinet",
		"French Horn",
		"Solo Trumpet",
		"Alto Sax",
		"Tenor Sax",
	] {
		let preset = recorded_presets().find(|p| p.name == name).unwrap();
		assert!(
			preset.zones.iter().all(|z| z.forward_loop.is_some()),
			"{name}"
		);
		let mut device = Device::builtin("sampler", "Sampler");
		factory::apply_preset(&mut device, preset).unwrap();
		let root = device.zones[device.zones.len() / 2].root_key;
		let p = project(vec![instrument_track(
			name,
			device,
			&[(root, 0.0, 12.0)],
			16.0,
		)]);
		let out = render_offline(&p, &opts(16.0)).unwrap();
		assert_finite(&out);
		assert!(
			rms(&out.left[5 * 48_000..6 * 48_000]) > 0.001,
			"{name} stopped"
		);
		assert!(peak(&out.left[7 * 48_000..]) < 0.0001, "{name} stuck");
	}
}

#[test]
fn incomplete_factory_preset_preserves_the_previous_instrument() {
	factory_dir();
	let mut device = Device::builtin("sampler", "Sampler");
	factory::apply_preset(&mut device, &factory_presets("sampler")[0]).unwrap();
	let before = device.clone();
	let mut preset = *recorded_presets()
		.find(|p| p.name == "Electric Guitar")
		.unwrap();
	preset.zones = &const {
		[
			FactoryZone::pad("Electric Guitar 64.flac", 64),
			FactoryZone::pad("Absent recording.flac", 67),
		]
	};
	let error = factory::apply_preset(&mut device, &preset)
		.unwrap_err()
		.to_string();
	assert!(
		error.contains(preset.name) && error.contains("Absent recording.flac"),
		"{error}"
	);
	assert!(error.contains("bundled samples"), "{error}");
	assert_eq!(device, before);
}

#[test]
fn missing_samples_warn_and_stay_silent() {
	let mut device = kit();
	device.zones = vec![
		SampleZone::pad("/definitely/missing/kick.wav", 36),
		SampleZone::pad(factory_dir().join("Closed Hat.wav"), 42),
	];
	let p = beat_project(device);
	let report = analyze_mix(&p, &opts(4.0)).unwrap();
	assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
	let w = &report.warnings[0];
	assert!(
		w.contains("kick.wav") && w.contains("zone is silent") && w.contains("Drums"),
		"{w}"
	);
	// The hat still plays.
	assert!(report.master.peak_db > -40.0);
}

#[test]
fn pads_on_extra_outputs_reach_their_bus() {
	let mut device = kit();
	for z in device.zones.iter_mut().filter(|z| z.key_low == 38) {
		z.output = 2;
	}
	let mut p = beat_project(device);
	let snare_bus = bus("Snare Bus");
	let bus_id = snare_bus.id;
	p.tracks.push(snare_bus);
	let level = |p: &Project, id| {
		analyze_mix(p, &opts(4.0))
			.unwrap()
			.tracks
			.into_iter()
			.find(|t| t.track_id == id)
			.unwrap()
			.stats
			.peak_db
	};
	// Unrouted, output 2 is silent; routed, the snare lands on the bus.
	assert!(level(&p, bus_id) < -100.0);
	p.tracks[0].instrument.as_mut().unwrap().aux_outputs = vec![OutputRoute {
		port: 2,
		bus: Some(bus_id),
	}];
	assert!(level(&p, bus_id) > -30.0);
}

#[test]
fn projects_with_samples_round_trip() {
	let p = beat_project(kit());
	let path = tmp_path("samplers-roundtrip.cdz");
	p.save_json(&path).unwrap();
	let loaded = Project::load_json(&path).unwrap();
	assert_eq!(loaded, p);
	let a = render_offline(&p, &opts(2.0)).unwrap();
	let b = render_offline(&loaded, &opts(2.0)).unwrap();
	assert_eq!(max_diff(&a, &b), 0.0);
}
