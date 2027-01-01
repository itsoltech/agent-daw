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
	assert!(!roots.is_empty());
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
fn recorded_keymaps_cover_every_pitch_and_velocity_without_accidental_layers() {
	assert_eq!(
		cadenza_model::sample::MAX_ROUND_ROBIN,
		cadenza_dsp::instruments::sample_voice::MAX_ROUND_ROBIN
	);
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
			let mut zones: Vec<_> = preset
				.zones
				.iter()
				.filter(|z| (z.key_low..=z.key_high).contains(&note))
				.collect();
			zones.sort_by(|a, b| a.vel_low.total_cmp(&b.vel_low));
			let mut low = 0.0_f32;
			for layer in zones.chunk_by(|a, b| a.vel_low == b.vel_low) {
				let first = layer[0];
				assert_eq!(first.vel_low, low, "{} at {note}", preset.name);
				assert!((low..=1.0).contains(&first.vel_high));
				// Alternates must be mutually exclusive at every velocity in the layer.
				let takes = match preset.name {
					"Electric Guitar" | "Electric Bass" | "Picked Bass" => 4,
					_ if first.round_robin > 0 => 2,
					_ => 1,
				};
				assert_eq!(layer.len(), takes, "{} at {note}", preset.name);
				for other in &layer[1..] {
					assert_eq!(other.vel_high, first.vel_high);
					assert_eq!(other.root_key, first.root_key);
					assert_eq!(other.round_robin, first.round_robin);
					assert_ne!(other.sample, first.sample);
				}
				low = first.vel_high.next_up();
			}
			assert_eq!(low, 1.0_f32.next_up(), "{} at {note}", preset.name);
		}
	}
}

#[test]
fn each_recorded_dynamic_uses_the_intended_performance_at_every_root() {
	for (name, splits) in [
		(
			"Grand Piano",
			&[(0_u8, "Soft"), (55, "Medium"), (95, "Forte")][..],
		),
		("Upright Piano", &[(0, "Soft"), (80, "Forte")][..]),
		("Timpani", &[(0, "Soft"), (80, "Forte")][..]),
	] {
		let preset = recorded_presets().find(|p| p.name == name).unwrap();
		for root in preset.zones.chunk_by(|a, b| a.root_key == b.root_key) {
			let layers = root.chunk_by(|a, b| a.vel_low == b.vel_low);
			assert_eq!(layers.clone().count(), splits.len(), "{name}");
			for (layer, &(velocity, dynamic)) in layers.zip(splits) {
				assert_eq!(layer[0].vel_low, f32::from(velocity) / 127.0);
				for zone in layer {
					assert!(zone.sample.contains(dynamic), "{}", zone.sample);
				}
			}
		}
	}
}

#[test]
fn repeated_notes_cycle_real_takes_independently_per_root() {
	factory_dir();
	for name in [
		"Staccato Violins",
		"Staccato Cellos",
		"Pizzicato Bass",
		"Pizzicato Violins",
		"Pizzicato Cellos",
		"Staccato Horn",
		"Staccato Trumpet",
		"Timpani",
		"Archtop Guitar",
		"Electric Guitar",
		"Muted Guitar",
		"Electric Bass",
		"Picked Bass",
	] {
		let preset = recorded_presets().find(|p| p.name == name).unwrap();
		assert!(preset.zones.iter().all(|z| z.round_robin > 0), "{name}");
		let mut device = Device::builtin("sampler", preset.name);
		factory::apply_preset(&mut device, preset).unwrap();
		// Isolate each attack from the previous note's release (especially timpani).
		let device = device
			.with_param("amp_release", 100.0)
			.with_param("variation", 0.0)
			.with_param("vibrato", 0.0);
		let first = preset.zones[0].root_key;
		let second = preset.zones.last().unwrap().root_key;
		// Inserting another root must not skip the next take of the first pitch.
		let takes = preset
			.zones
			.iter()
			.filter(|z| z.root_key == first && z.vel_low == 0.0)
			.count();
		let mut notes = vec![(first, 0.0, 0.5), (second, 2.0, 0.5)];
		for i in 1..=takes {
			notes.push((first, 2.0 * (i + 1) as f64, 0.5));
		}
		let beats = 2.0 * notes.len() as f64;
		let p = project(vec![instrument_track(preset.name, device, &notes, beats)]);
		let out = render_offline(&p, &opts(beats)).unwrap();
		let attack = |i: usize| {
			let start = if i == 0 { 0 } else { (i + 1) * 48_000 };
			&out.left[start..start + 12_000]
		};
		for i in 0..takes {
			assert!(rms(attack(i)) > 0.001, "{name} take {i}");
			for j in 0..i {
				assert!(
					attack(j)
						.iter()
						.zip(attack(i))
						.any(|(x, y)| (x - y).abs() > 0.01),
					"{name} takes {i} and {j}"
				);
			}
		}
		let (a, again) = (attack(0), attack(takes));
		assert!(
			a.iter().zip(again).all(|(x, y)| (x - y).abs() < 1e-5),
			"{}",
			preset.name
		);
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
			assert_eq!(zone.round_robin, src.round_robin);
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
		"Pipe Organ",
		"Solo Violin",
		"Chamber Violins",
		"Chamber Violas",
		"Chamber Cellos",
		"Bowed Bass",
		"Piccolo",
		"Concert Flute",
		"Oboe",
		"Clarinet",
		"Bassoon",
		"French Horn",
		"Solo Trumpet",
		"Tenor Trombone",
		"Tuba",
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
