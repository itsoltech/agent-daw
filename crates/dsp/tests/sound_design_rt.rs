//! RT contract and repeatable render checks for the sound design devices.
//! Run the separate cost report on an idle machine with
//! `cargo test --locked --release -p cadenza-dsp --test sound_design_rt -- --ignored --nocapture`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::Instant;

use cadenza_dsp::instruments::instrument_rack::macro_targets;
use cadenza_dsp::instruments::voice_readings::decode_voices;
use cadenza_dsp::{
	DeviceRole, FactoryZone, LoopMode, MidiEvent, NoteExpressionKind, Processor, SampleBuffer,
	Transport, Zone, cc, create, device_info, factory_presets, readings, uses_samples,
};

const RATE: usize = 48_000;

#[derive(Default, Debug, Clone, Copy, PartialEq)]
struct Heap {
	allocs: usize,
	reallocs: usize,
	frees: usize,
	bytes: i64,
}

// Each test runs its own simulated callback. Do not mix in other test threads.
thread_local! {
	static TRACK: Cell<Option<Heap>> = const { Cell::new(None) };
}

fn record(update: impl FnOnce(&mut Heap)) {
	let _ = TRACK.try_with(|cell| {
		if let Some(mut heap) = cell.get() {
			update(&mut heap);
			cell.set(Some(heap));
		}
	});
}

struct Counter;

#[global_allocator]
static ALLOC: Counter = Counter;

fn allocated(ptr: *mut u8, layout: Layout) -> *mut u8 {
	record(|h| {
		h.allocs = h.allocs.saturating_add(1);
		if !ptr.is_null() {
			h.bytes = h.bytes.saturating_add(layout.size() as i64);
		}
	});
	ptr
}

// SAFETY: forward the original layout, pointer and size to System unchanged.
// The counter never allocates, unwinds, or reads the allocation itself.
unsafe impl GlobalAlloc for Counter {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		allocated(unsafe { System.alloc(layout) }, layout)
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		allocated(unsafe { System.alloc_zeroed(layout) }, layout)
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
		let new = unsafe { System.realloc(ptr, layout, size) };
		record(|h| {
			h.reallocs = h.reallocs.saturating_add(1);
			if !new.is_null() {
				h.bytes = h.bytes.saturating_add(size as i64 - layout.size() as i64);
			}
		});
		new
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		record(|h| {
			h.frees = h.frees.saturating_add(1);
			h.bytes = h.bytes.saturating_sub(layout.size() as i64);
		});
		unsafe { System.dealloc(ptr, layout) }
	}
}

fn measured<T>(run: impl FnOnce() -> T) -> (T, Heap) {
	assert!(TRACK.replace(Some(Heap::default())).is_none());
	let result = run();
	(result, TRACK.take().unwrap())
}

#[test]
fn counts_zeroed_allocations_growth_and_frees_separately() {
	let (mut bytes, first) = measured(|| black_box(vec![0u8; 64]));
	let (_, growth) = measured(|| bytes.reserve_exact(64));
	let (_, last) = measured(|| drop(black_box(bytes)));
	assert_eq!((first.allocs, first.bytes), (1, 64));
	assert_eq!((growth.reallocs, growth.bytes), (1, 64));
	assert_eq!((last.frees, last.bytes), (1, -128));
}

fn rt<T>(id: &str, run: impl FnOnce() -> T) -> T {
	let (result, heap) = measured(run);
	assert_eq!(
		heap,
		Heap::default(),
		"{id} touched the heap in the callback"
	);
	result
}

fn set(p: &mut dyn Processor, values: &[(&str, f32)]) {
	for &(name, value) in values {
		let index = p
			.info()
			.param_index(name)
			.unwrap_or_else(|| panic!("{}.{name}", p.info().id));
		p.set_param(index, value);
	}
}

// Synthetic PCM keeps this test independent of the host and its sample cache.
fn zones() -> Vec<Zone> {
	let channel = |step: f32| (0..4096).map(|i| (i as f32 * step).sin() * 0.3).collect();
	let mono = SampleBuffer::mono(44_100.0, channel(0.031)).shared();
	let stereo = SampleBuffer::new(32_000.0, vec![channel(0.043), channel(0.053)]).shared();
	let mut soft = Zone::new(mono, 0, 127, 57);
	soft.vel_high = 0.7;
	soft.loop_mode = LoopMode::Forward;
	soft.loop_start = 0.015;
	soft.loop_end = Some(0.065);
	soft.loop_crossfade = 0.01;
	let mut loud = Zone::new(stereo, 0, 127, 48);
	loud.vel_low = 0.71;
	loud.loop_mode = LoopMode::PingPong;
	loud.round_robin = 1;
	let mut reverse = loud.clone();
	reverse.reverse = true;
	reverse.choke = 1;
	vec![soft, loud, reverse, Zone::default()]
}

// Keep the factory mapping, replacing host files with shared synthetic PCM.
// Use a short hit for one-shots so a hi-hat does not ring for three seconds.
fn factory_map(zones: &[FactoryZone]) -> Vec<Zone> {
	if zones.is_empty() {
		return Vec::new();
	}
	let pcm: Vec<f32> = (0..3 * RATE)
		.map(|i| 0.3 * (i as f32 * 0.03).sin())
		.collect();
	let hit = SampleBuffer::mono(RATE as f32, pcm[..RATE / 4].to_vec()).shared();
	let sustained = SampleBuffer::mono(RATE as f32, pcm).shared();
	zones
		.iter()
		.map(|z| {
			let sample = if z.forward_loop.is_some() {
				&sustained
			} else {
				&hit
			};
			let mut zone = Zone {
				vel_low: z.vel_low,
				vel_high: z.vel_high,
				gain_db: z.gain_db,
				pan: z.pan,
				round_robin: z.round_robin,
				tune: z.tune,
				choke: z.choke,
				attack_ms: z.attack_ms,
				decay_ms: z.decay_ms,
				reverse: z.reverse,
				..Zone::new(sample.clone(), z.key_low, z.key_high, z.root_key)
			};
			if let Some((start, end, fade)) = z.forward_loop {
				zone.loop_mode = LoopMode::Forward;
				zone.loop_start = start;
				zone.loop_end = Some(end);
				zone.loop_crossfade = fade;
			}
			zone
		})
		.collect()
}

fn on(pitch: u8, velocity: f32) -> MidiEvent {
	MidiEvent::NoteOn {
		offset: 0,
		pitch,
		velocity,
	}
}

fn pedal(value: f32) -> MidiEvent {
	MidiEvent::ControlChange {
		offset: 0,
		controller: cc::SUSTAIN,
		value,
	}
}

fn peak(left: &[f32], right: &[f32]) -> f32 {
	left.iter().chain(right).fold(0.0_f32, |level, x| {
		assert!(x.is_finite(), "non-finite sample {x}");
		level.max(x.abs())
	})
}

fn stress(id: &str) {
	let mut p = create(id).unwrap();
	assert_eq!(p.info().id, id);
	let effect = p.info().role == DeviceRole::Effect;
	let mut swarm: Vec<_> = (0..=127).map(|note| on(note, 1.0)).collect();
	swarm.push(pedal(1.0));
	swarm.extend((0..=127).map(|pitch| MidiEvent::NoteOff { pitch, offset: 3 }));
	let playing = [
		on(36, 1.0),
		on(46, 0.9),
		on(60, 0.65),
		MidiEvent::NoteBend {
			pitch: 60,
			offset: 1,
			semitones: 48.0,
		},
		MidiEvent::NoteExpression {
			pitch: 60,
			offset: 2,
			kind: NoteExpressionKind::Timbre,
			value: 1.0,
		},
		MidiEvent::PitchBend {
			offset: 3,
			value: -1.0,
		},
		MidiEvent::ChannelPressure {
			offset: 4,
			value: 1.0,
		},
		on(42, 0.75).with_offset(5),
		on(38, 0.35).with_offset(6),
	];
	let stop = [pedal(0.0), MidiEvent::AllNotesOff { offset: 7 }];
	let events: [&[MidiEvent]; 4] = [&swarm, &playing, &playing, &stop];

	// Re-prepare the same instance, including both ends of the engine's rate range.
	for (rate, max) in [
		(48_000, 1),
		(8_000, 128),
		(44_100, 333),
		(48_000, 2048),
		(96_000, 1024),
		(192_000, 512),
		(384_000, 256),
	] {
		p.prepare(rate as f32, max);
		if uses_samples(id) {
			assert!(p.set_zones(zones()));
		}
		let mut left = vec![0.0; max];
		let mut right = vec![0.0; max];
		let latency = p.latency();
		for i in 0..32 {
			let n = [max, 7, 64, 1, 127, 31, 256][i % 7].min(max);
			// A NaN sentinel also catches instruments that only write part of a block.
			left.fill(if effect { 0.9 } else { f32::NAN });
			right.fill(if effect { -0.5 } else { f32::NAN });
			let mut meters = [0.0; readings::MAX];
			rt(id, || {
				if i != 0 {
					for (j, param) in p.info().params.iter().enumerate() {
						let value = match i % 8 {
							1 => param.max,
							2 => param.min,
							3 => f32::INFINITY,
							4 => f32::NEG_INFINITY,
							5 | 6 if (i + j) % 2 == 0 => param.max,
							5 | 6 => param.min,
							7 if id == "vintage" && param.id == "mode" => 1.0,
							_ => param.default,
						};
						p.set_param(j, value);
						p.set_param(j, f32::NAN);
					}
					p.set_param(usize::MAX, 1.0);
				}
				p.process(
					&mut left[..n],
					&mut right[..n],
					events[i % 4],
					&Transport::default(),
				);
				let count = p.readings(&mut meters);
				assert!(meters[..count].iter().all(|x| x.is_finite()));
				assert_eq!(p.latency(), latency);
				assert!(p.tail_seconds().is_finite() && p.tail_seconds() >= 0.0);
				if i % 8 == 6 {
					p.reset();
					p.idle();
				}
			});
			let level = peak(&left[..n], &right[..n]);
			assert!(
				level <= 1.0,
				"{id} {rate} Hz, step {i}, {n} frames, peak {level}"
			);
		}
	}
}

type Stereo = [Vec<f32>; 2];
type Block = (Transport, Vec<MidiEvent>);

fn input(id: &str, frames: usize) -> Stereo {
	let mut audio = [vec![0.0; frames], vec![0.0; frames]];
	if device_info(id).unwrap().role == DeviceRole::Effect {
		for (channel, hz) in audio.iter_mut().zip([220.0, 330.0]) {
			for (i, sample) in channel.iter_mut().enumerate() {
				let t = i as f32 * std::f32::consts::TAU / RATE as f32;
				*sample = 0.35 * (hz * t).sin() + 0.1 * (4_030.0 * t).sin();
			}
		}
	}
	audio
}

// Schedule the same absolute sample offsets for each partition of the stereo buffers.
fn schedule(id: &str, part: &str, frames: usize, block: usize) -> Vec<Block> {
	let beat = RATE / 2;
	let mut blocks: Vec<Block> = (0..frames)
		.step_by(block)
		.map(|pos| {
			let bar = pos / (4 * beat);
			let transport = Transport {
				playing: true,
				beat_position: pos as f64 / beat as f64,
				bar_start: (bar * 4) as f64,
				bar_number: bar as i32,
				..Transport::default()
			};
			(transport, Vec::new())
		})
		.collect();
	let mut send = |i: usize, e: MidiEvent| {
		blocks[i / block].1.push(e.with_offset((i % block) as u32));
	};
	for start in (0..frames).step_by(beat) {
		match (id, part) {
			("vintage" | "studio_room", _) => {}
			("drum_designer", _) | ("instrument_rack", "Organic Drums" | "Attack and Body") => {
				send(start, on(36, 0.95));
				send(start, on(42, 0.8));
				send(start + 6_007, on(38, 0.3));
				if matches!(part, "Live Pocket" | "Organic Drums") {
					// Quiet grace stroke 22 ms before the accent.
					send(start + 10_944, on(38, 0.19));
				}
				send(start + 12_000, on(38, 0.9));
				send(start + 12_000, on(46, 0.7));
				send(start + 18_001, on(42, 0.6));
			}
			// A plucked low note, a short overlap for the slide, then a rest.
			("hybrid_synth", "Finger Bass") => {
				let pitch = [36, 34, 31, 33][(start / beat) % 4];
				send(start, on(pitch, 0.85));
				send(start + 12_109, on(pitch + 5, 0.55));
				send(start + 13_400, MidiEvent::NoteOff { pitch, offset: 0 });
				send(
					start + 19_997,
					MidiEvent::NoteOff {
						pitch: pitch + 5,
						offset: 0,
					},
				);
			}
			_ => {
				let keys = [36, 55, 60, 64];
				for (i, &pitch) in keys.iter().enumerate() {
					send(start + i * 19, on(pitch, 0.6 + i as f32 * 0.08));
				}
				let half_pedal = matches!(part, "Felt Upright" | "Room Keys");
				if half_pedal {
					send(start + 5_161, pedal(0.39));
				}
				send(start + 10_000, pedal(1.0));
				for pitch in keys {
					send(start + 15_007, MidiEvent::NoteOff { pitch, offset: 0 });
				}
				if half_pedal {
					send(start + 16_501, pedal(0.65));
					send(start + 18_010, pedal(0.47));
				}
				send(start + 19_997, pedal(0.0));
			}
		}
	}
	blocks
}

fn render(p: &mut dyn Processor, [left, right]: &mut Stereo, blocks: &[Block], block: usize) {
	for ((l, r), (transport, events)) in left
		.chunks_mut(block)
		.zip(right.chunks_mut(block))
		.zip(blocks)
	{
		p.process(l, r, events, transport);
	}
}

fn prepare(id: &str, params: &[(&str, f32)], map: &[Zone], block: usize) -> Box<dyn Processor> {
	let mut p = create(id).unwrap();
	set(&mut *p, params);
	p.prepare(RATE as f32, block);
	if uses_samples(id) {
		assert!(p.set_zones(map.to_vec()));
	}
	p
}

// Exercise the DSP part of every patch. Modulators are evaluated by the engine.
fn presets(id: &str) {
	let patches = factory_presets(id);
	assert!(!patches.is_empty(), "{id} has no factory presets");
	let frames = RATE / 2;
	let source = input(id, frames);
	for patch in patches {
		let regular = schedule(id, patch.name, frames, 512);
		let odd = schedule(id, patch.name, frames, 73);
		let mut p = prepare(id, patch.params, &factory_map(patch.zones), 512);
		let mut reference = source.clone();
		rt(id, || render(&mut *p, &mut reference, &regular, 512));
		let level = peak(&reference[0], &reference[1]);
		assert!(
			(1e-5..=1.0).contains(&level),
			"{id} {} peak {level}",
			patch.name
		);
		for (n, blocks, tolerance) in [(512, &regular, 0.0), (73, &odd, 1e-4)] {
			let mut replay = source.clone();
			rt(id, || {
				p.reset();
				render(&mut *p, &mut replay, blocks, n);
			});
			for (i, (a, b)) in reference
				.iter()
				.flatten()
				.zip(replay.iter().flatten())
				.enumerate()
			{
				assert!(
					(a - b).abs() <= tolerance,
					"{id} {} block {n}, sample {i}: {a} vs {b}",
					patch.name
				);
			}
		}
	}
}

#[test]
fn drum_designer_rt() {
	stress("drum_designer");
	presets("drum_designer");
}

#[test]
fn hybrid_synth_rt() {
	stress("hybrid_synth");
	presets("hybrid_synth");
}

#[test]
fn instrument_rack_rt() {
	stress("instrument_rack");
	presets("instrument_rack");
}

// Recorded at 251e760, before the performance controls. Compare float bits
// only on the Linux x86_64 target used for the other DSP fingerprints.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn legacy_rack_sound_with_default_performance_controls() {
	let mut p = prepare(
		"instrument_rack",
		&[
			("drum_mute", 0.0),
			("drum_variation", 61.0),
			("synth_string", 44.0),
			("synth_resonator", 27.0),
			("synth_hammer", 39.0),
		],
		&[],
		128,
	);
	let mut audio = input("instrument_rack", RATE);
	// Continue the ringing kit underneath the keys without resetting the rack.
	for (part, expected) in [
		("drum_designer", 0x5a23_304d_8938_3a56),
		("hybrid_synth", 0x894b_dde8_808c_f89b),
	] {
		render(&mut *p, &mut audio, &schedule(part, "", RATE, 128), 128);
		let hash = audio.iter().flatten().fold(0xcbf29ce484222325_u64, |h, x| {
			(h ^ u64::from(x.to_bits())).wrapping_mul(0x100000001b3)
		});
		assert_eq!(hash, expected, "legacy rack {part}");
	}
}

#[test]
fn vintage_rt() {
	stress("vintage");
	presets("vintage");
}

#[test]
fn studio_room_rt() {
	stress("studio_room");
	presets("studio_room");
}

// Compare the same live automation with legal targets and with values the
// processor must clamp or ignore. Keep other controls musical so the new
// sources stay audible throughout the test, including while notes release.
fn modulation(id: &str, part: &str, params: &[(&str, f32)], controls: &[&str]) {
	// Match the engine's modulation quantum.
	const QUANTUM: usize = 32;
	let mut p = prepare(id, params, &[], QUANTUM);
	let info = p.info();
	let indices: Vec<_> = controls
		.iter()
		.map(|name| {
			info.param_index(name)
				.unwrap_or_else(|| panic!("missing {id}.{name}"))
		})
		.collect();
	let blocks = schedule(id, part, RATE, QUANTUM);
	let mut take = |moving: bool, invalid: bool| {
		let mut audio = input(id, RATE);
		let [left, right] = &mut audio;
		rt(id, || {
			for &i in &indices {
				p.set_param(i, info.params[i].default);
			}
			p.reset();
			for (step, ((l, r), (transport, events))) in left
				.chunks_mut(QUANTUM)
				.zip(right.chunks_mut(QUANTUM))
				.zip(&blocks)
				.enumerate()
			{
				if moving {
					for (j, &i) in indices.iter().enumerate() {
						let spec = info.params[i];
						let value = match (step / 32 + j) % 4 {
							0 if invalid => f32::NEG_INFINITY,
							0 => spec.min,
							1 if invalid => f32::INFINITY,
							1 => spec.max,
							_ => spec.min + (spec.max - spec.min) * ((step + j) % 17) as f32 / 17.0,
						};
						p.set_param(i, value);
						if invalid {
							p.set_param(i, f32::NAN);
						}
					}
				}
				p.process(l, r, events, transport);
			}
		});
		assert!(
			peak(left, right) <= 1.0,
			"{id} overloaded during modulation"
		);
		audio
	};
	let steady = take(false, false);
	let active = take(true, false);
	let replay = take(true, true);
	assert!(
		steady
			.iter()
			.flatten()
			.zip(active.iter().flatten())
			.any(|(a, b)| (a - b).abs() > 1e-4),
		"{id} {part} modulation had no effect"
	);
	for (i, (a, b)) in active
		.iter()
		.flatten()
		.zip(replay.iter().flatten())
		.enumerate()
	{
		assert_eq!(
			a, b,
			"{id} {part} changed on reset or invalid input at sample {i}"
		);
	}
}

fn appended_controls(id: &str, last: &str, prefix: &str, names: &[&str]) {
	let info = device_info(id).unwrap();
	let first = info.param_index(last).unwrap() + 1;
	for (j, &name) in names.iter().enumerate() {
		assert_eq!(info.param_index(name), Some(first + j), "{id}.{name}");
		let param = info.params[first + j];
		assert_eq!((param.min, param.default, param.max), (0.0, 0.0, 100.0));
		let rack_id = format!("{prefix}_{name}");
		assert!(
			macro_targets().any(|(_, p)| p.id == rack_id),
			"missing {rack_id}"
		);
	}
}

#[test]
fn drum_designer_live_modulation() {
	let drums = ["hands", "position", "rebound"];
	appended_controls("drum_designer", "gain", "drum", &drums);
	modulation("drum_designer", "Live Pocket", &[], &drums);
}

#[test]
fn hybrid_synth_live_modulation() {
	let keys = [
		"sympathy",
		"action",
		"key_off",
		"pluck",
		"palm_mute",
		"slide",
	];
	appended_controls("hybrid_synth", "glide", "synth", &keys);
	modulation(
		"hybrid_synth",
		"Felt Upright",
		&[("string", 44.0), ("resonator", 27.0)],
		&keys,
	);
	modulation(
		"hybrid_synth",
		"Finger Bass",
		&[("string", 65.0), ("mono", 1.0), ("glide", 40.0)],
		&keys,
	);
}

#[test]
fn instrument_rack_live_modulation() {
	let target = |id| macro_targets().find(|(_, p)| p.id == id).unwrap().0 as f32;
	modulation(
		"instrument_rack",
		"Organic Drums",
		&[
			("drum_mute", 0.0),
			("synth_string", 44.0),
			("macro1_target", target("drum_position")),
			("macro1_max", 100.0),
			("macro1_target2", target("synth_pluck")),
			("macro1_max2", 100.0),
			("macro2_target", target("drum_rebound")),
			("macro2_max", 100.0),
			("macro2_target2", target("synth_action")),
			("macro2_max2", 100.0),
		],
		&["macro1", "macro2"],
	);
}

#[test]
fn organic_drums_plays_exactly_one_sample_layer_at_each_velocity_boundary() {
	let id = "instrument_rack";
	let patch = factory_presets(id)
		.iter()
		.find(|p| p.name == "Organic Drums")
		.unwrap();
	let zones = factory_map(patch.zones);
	let mut p = prepare(id, patch.params, &zones, 64);
	for pitch in [36, 38, 42] {
		let mut layers = zones
			.iter()
			.enumerate()
			.filter(|(_, z)| z.root_key == pitch)
			.collect::<Vec<_>>();
		layers.sort_by(|(_, a), (_, b)| a.vel_low.total_cmp(&b.vel_low));
		assert_eq!(layers.len(), 3, "missing velocity layer on {pitch}");
		let mut low = 0.0;
		for (index, zone) in layers {
			// Inclusive zone boundaries must also work between MIDI's 7-bit steps.
			assert_eq!(zone.vel_low, low, "velocity gap or overlap on {pitch}");
			for velocity in [zone.vel_low.max(1.0 / 127.0), zone.vel_high] {
				let mut meters = [0.0; readings::MAX];
				let n = rt(id, || {
					p.reset();
					p.process(
						&mut [0.0; 64],
						&mut [0.0; 64],
						&[on(pitch, velocity)],
						&Transport::default(),
					);
					p.readings(&mut meters)
				});
				let mut voices = decode_voices(&meters[..n]);
				assert_eq!(
					voices.next().and_then(|v| v.zone),
					Some(index),
					"key {pitch} at {velocity}"
				);
				assert!(
					voices.next().is_none(),
					"stacked samples on {pitch} at {velocity}"
				);
			}
			low = zone.vel_high.next_up();
		}
		assert_eq!(low, 1.0_f32.next_up(), "missing top velocity on {pitch}");
	}
}

#[test]
fn studio_room_live_changes_and_wet_return() {
	let id = "studio_room";
	modulation(
		id,
		"",
		&[],
		&[
			"size", "distance", "decay", "damping", "early", "low_cut", "width", "mix",
		],
	);
	let mut p = prepare(id, &[("mix", 0.0)], &[], 128);
	// A constant input makes any sudden step in the mix control measurable.
	let mut dry = [vec![0.25; RATE / 2], vec![-0.25; RATE / 2]];
	let mut transition = dry.clone();
	let mut wet = [vec![0.0; RATE / 2], vec![0.0; RATE / 2]];
	let mut silence = wet.clone();
	let blocks = schedule(id, "", RATE / 2, 128);
	wet[0][0] = 0.5;
	rt(id, || {
		render(&mut *p, &mut dry, &blocks, 128);
		set(&mut *p, &[("mix", 100.0)]);
		render(&mut *p, &mut transition, &blocks, 128);
		p.reset();
		render(&mut *p, &mut wet, &blocks, 128);
		p.reset();
		render(&mut *p, &mut silence, &blocks, 128);
	});
	for ((before, after), dc) in dry.iter().zip(&transition).zip([0.25, -0.25]) {
		assert!(
			before.iter().all(|&x| x == dc),
			"zero mix changed the dry input"
		);
		let mut last = dc;
		for &sample in after {
			assert!((sample - last).abs() < 0.025, "mix jump {last} to {sample}");
			last = sample;
		}
		assert!((last - dc).abs() > 0.1, "mix change had no effect");
	}
	assert_eq!([wet[0][0], wet[1][0]], [0.0; 2], "dry signal in wet return");
	assert!(peak(&wet[0][1..], &wet[1][1..]) > 1e-5, "no room response");
	assert_eq!(
		peak(&silence[0], &silence[1]),
		0.0,
		"room leaked after reset"
	);
}

// Measure only the last block, 250 ms after the event. A 30 ms release
// and the short unlooped test samples have ended by then.
fn late_peak(p: &mut dyn Processor, changes: &[(&str, f32)], events: &[MidiEvent]) -> f32 {
	rt(p.info().id, || {
		set(p, changes);
		let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
		for i in 0..48 {
			let ev = if i == 0 { events } else { &[] };
			p.process(&mut l, &mut r, ev, &Transport::default());
		}
		peak(&l, &r)
	})
}

const KEY_UP: MidiEvent = MidiEvent::NoteOff {
	offset: 13,
	pitch: 60,
};
const SOLO_SAMPLE: [(&str, f32); 2] = [("sample_solo", 1.0), ("sample_amp_release", 30.0)];

#[test]
fn hybrid_synth_disabling_piano_under_half_pedal_releases_the_key() {
	let mut p = prepare(
		"hybrid_synth",
		&[("action", 100.0), ("release", 20.0)],
		&[],
		256,
	);
	assert!(late_peak(&mut *p, &[], &[pedal(0.39), on(60, 0.9)]) > 1e-4);
	// This depth allows partial damping but is below the binary sustain threshold.
	late_peak(&mut *p, &[("action", 0.0)], &[KEY_UP]);
	let level = late_peak(&mut *p, &[], &[]);
	assert!(
		level < 1e-5,
		"held after leaving half-pedal mode, peak {level}"
	);
}

#[test]
fn hybrid_synth_raising_key_off_does_not_replay_an_old_release() {
	let id = "hybrid_synth";
	let mut p = prepare(id, &[("key_off", 100.0), ("release", 20.0)], &[], 256);
	late_peak(&mut *p, &[], &[on(60, 0.9)]);
	assert!(late_peak(&mut *p, &[("key_off", 0.0)], &[KEY_UP]) < 1e-5);
	let [mut l, mut r] = [[0.0; 256]; 2];
	rt(id, || {
		set(&mut *p, &[("key_off", 100.0)]);
		p.process(&mut l, &mut r, &[], &Transport::default());
	});
	let level = peak(&l, &r);
	assert!(level < 1e-5, "old key-off noise returned, peak {level}");
}

#[test]
fn pedal_holds_then_releases_synth_and_looped_rack_sample() {
	for (id, params) in [
		("hybrid_synth", [("sustain", 100.0), ("release", 30.0)]),
		("instrument_rack", SOLO_SAMPLE),
	] {
		let mut p = prepare(id, &params, &zones(), 256);
		let mut play = |events: &[MidiEvent]| late_peak(&mut *p, &[], events);
		assert!(play(&[on(60, 0.6)]) > 1e-4, "{id} silent");
		assert!(play(&[KEY_UP]) < 1e-5, "{id} hanging note without pedal");
		play(&[pedal(1.0), on(60, 0.6)]);
		assert!(play(&[KEY_UP]) > 1e-4, "{id} released before pedal up");
		assert!(
			play(&[pedal(0.0)]) < 1e-5,
			"{id} hanging note after pedal up"
		);
	}
}

#[test]
fn instrument_rack_routes_releases_across_macro_edits_and_replaces_active_zones() {
	let id = "instrument_rack";
	let mut p = prepare(id, &SOLO_SAMPLE, &zones(), 256);
	let mut play =
		|params: &[(&str, f32)], events: &[MidiEvent]| late_peak(&mut *p, params, events);
	// A gate belongs to the original key, even if a layer changes its
	// split and transposition while the physical key is still down.
	assert!(play(&[], &[on(60, 0.6)]) > 1e-4);
	let target = |id| macro_targets().find(|(_, p)| p.id == id).unwrap().0 as f32;
	play(
		&[
			("macro1_target", target("sample_shift")),
			("macro1_max", -25.0),
			("macro1_target2", target("sample_key_low")),
			("macro1_max2", 60.0),
			("macro1", 100.0),
			("sample_mute", 1.0),
		],
		&[KEY_UP],
	);
	assert!(
		play(&[("sample_mute", 0.0)], &[]) < 1e-5,
		"unmuting revived a released sample"
	);
	assert!(play(&[], &[on(60, 0.6)]) < 1e-5, "macro split ignored");
	// The loud layer alternates ping-pong and a short reverse hit.
	assert!(play(&[("macro1", 0.0)], &[on(60, 0.9)]) > 1e-4);
	assert!(play(&[], &[on(60, 0.9)]) < 1e-5);
	assert!(play(&[], &[on(60, 0.9)]) > 1e-4);
	assert!(p.set_zones(vec![Zone::default()]));
	let [mut l, mut r] = [[0.0; 256]; 2];
	rt(id, || {
		p.process(&mut l, &mut r, &[on(60, 0.9)], &Transport::default())
	});
	assert_eq!(peak(&l, &r), 0.0, "stale sample after map replacement");
}

// Linux schedstat's first field is the calling thread's scheduled runtime in ns.
// The clock is optional. Only read it outside the render loop.
fn thread_ns() -> Option<u64> {
	if !cfg!(target_os = "linux") {
		return None;
	}
	std::fs::read_to_string("/proc/thread-self/schedstat")
		.ok()?
		.split_whitespace()
		.next()?
		.parse()
		.ok()
}

fn spread(data: &mut [f64]) -> String {
	data.sort_unstable_by(f64::total_cmp);
	let Some(&median) = data.get(data.len() / 2) else {
		return "unavailable".into();
	};
	format!("{median:.2} [{:.2}, {:.2}]", data[0], data[data.len() - 1])
}

fn cost(id: &str, part: &str, params: &[(&str, f32)], map: &[Zone]) {
	const BLOCK: usize = 128;
	const FRAMES: usize = 8 * RATE;
	const RUNS: usize = 7;
	let source = input(id, FRAMES);
	let blocks = schedule(id, part, FRAMES, BLOCK);
	let mut audio = source.clone();
	let make = || prepare(id, params, map, BLOCK);
	// Pay for caches once. Fixture PCM is shared, but the measured device
	// owns its zone map, voice storage and any internal scratch buffers.
	let mut warm = make();
	rt(id, || render(&mut *warm, &mut audio, &blocks, BLOCK));
	drop(warm);
	let (mut p, init) = measured(make);
	let mut wall = [0.0; RUNS];
	let mut cpu = Vec::with_capacity(RUNS);
	let budget = 100.0 * RATE as f64 / FRAMES as f64;
	for elapsed in &mut wall {
		audio.clone_from(&source);
		p.reset();
		let before = thread_ns();
		let start = Instant::now();
		render(&mut *p, &mut audio, &blocks, BLOCK);
		black_box(&audio);
		*elapsed = start.elapsed().as_secs_f64() * budget;
		if let (Some(a), Some(b)) = (before, thread_ns())
			&& b > a
		{
			cpu.push((b - a) as f64 * 1e-9 * budget);
		}
	}
	let (_, end) = measured(|| drop(p));
	assert_eq!(
		init.bytes + end.bytes,
		0,
		"{id} heap balance changed during rendering"
	);
	let level = peak(&audio[0], &audio[1]);
	assert!(level > 1e-5, "{id} {part} is silent");
	println!(
		"{id:16} {part:15} {:>9} B   {:>21}   {:>21}   {level:.3}",
		init.bytes,
		spread(&mut cpu),
		spread(&mut wall)
	);
}

#[test]
#[ignore = "machine-dependent release measurement"]
fn sound_cost() {
	println!(
		"48 kHz stereo, 128 frames, 7 runs of 8 s. Percent of audio duration, median [min, max]."
	);
	println!(
		"Heap is net requested storage after prepare and zone setup. Shared synthetic PCM is excluded."
	);
	println!(
		"Device           Part            Heap bytes    CPU (callback thread)      Wall (render loop)   Peak"
	);
	cost("drum_designer", "6 hits/beat", &[], &[]);
	cost("hybrid_synth", "4 keys", &[], &[]);
	cost(
		"hybrid_synth",
		"4 keys + models",
		&[
			("string", 30.0),
			("resonator", 25.0),
			("fm_level", 35.0),
			("additive", 25.0),
		],
		&[],
	);
	cost(
		"instrument_rack",
		"4 keys x4",
		&[("drum_mute", 0.0)],
		&zones(),
	);
	for (id, name) in [
		("instrument_rack", "Warm Keys"),
		("instrument_rack", "Organic Drums"),
		("instrument_rack", "Room Keys"),
		("hybrid_synth", "Finger Bass"),
		("studio_room", "Intimate Studio"),
	] {
		let patch = factory_presets(id)
			.iter()
			.find(|p| p.name == name)
			.unwrap_or_else(|| panic!("missing {id} preset {name}"));
		cost(id, name, patch.params, &factory_map(patch.zones));
		if id == "studio_room" {
			let mut wet = patch.params.to_vec();
			wet.push(("mix", 100.0));
			cost(id, "100% return", &wet, &[]);
		}
	}
	for (mode, name) in ["tape", "vinyl", "sampler"].iter().enumerate() {
		cost("vintage", name, &[("mode", mode as f32)], &[]);
	}
}
