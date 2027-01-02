//! Merge chased, live and scheduled notes before arpeggiating them. Output is bounded
//! by one pass-through per input plus at most one release, three expression events
//! and one attack per sample. No sorting, allocating or locking on the audio thread.
use crate::{QUANTUM, graph::TempoSegment};
use cadenza_core::PPQ;
use cadenza_dsp::{MidiEvent, NoteExpressionKind, cc};
use cadenza_model::{ArpMode, Arpeggiator};

fn buffer(input: usize) -> Vec<MidiEvent> {
	Vec::with_capacity(input + QUANTUM * 5 + 2)
}

#[derive(Default, Clone, Copy)]
struct Key {
	held: u32,
	velocity: f32,
	bend: Option<f32>,
	pressure: Option<f32>,
	timbre: Option<f32>,
}

pub(crate) struct Player {
	pub variation: crate::velocity::Variation,
	settings: Arpeggiator,
	keys: [Key; 128],
	/// Insertion order matters in As Played mode.
	pitches: Vec<u8>,
	/// Source and sounding pitch (after octave cycling and transposition).
	sounding: Option<(u8, u8)>,
	step: Option<Step>,
	live_sample: i64,
	output: Vec<MidiEvent>,
}

#[derive(Clone, Copy)]
pub(crate) struct Clock<'a> {
	pub tempo: &'a [TempoSegment],
	pub sample_rate: f64,
	pub start: i64,
	pub wrap: Option<(usize, i64)>,
	pub preview: bool,
	pub bpm: f64,
}

/// Rounded sample positions for the current swung step, including its gate.
struct Step {
	start: i64,
	gate_end: i64,
	end: i64,
}

impl Clock<'_> {
	fn beat_at(&self, sample: i64) -> f64 {
		if self.preview {
			return sample as f64 * self.bpm / (60.0 * self.sample_rate);
		}
		let i = self
			.tempo
			.partition_point(|s| s.start_sample <= sample as f64);
		let seg = self.tempo[i.saturating_sub(1)];
		seg.start_beat + (sample as f64 - seg.start_sample) * seg.bpm / (60.0 * self.sample_rate)
	}

	/// Swing and gates can land on fractional ticks in separate tempo segments.
	fn sample_at(&self, tick: f64) -> i64 {
		if self.preview {
			(tick / PPQ as f64 * 60.0 / self.bpm * self.sample_rate).round() as i64
		} else {
			crate::graph::sample_at_tick(self.tempo, tick, self.sample_rate)
		}
	}
}

impl Player {
	pub fn new(settings: &Arpeggiator, capacity: usize) -> Self {
		Self {
			settings: settings.clone(),
			variation: Default::default(),
			keys: [Key::default(); 128],
			pitches: Vec::with_capacity(128),
			sounding: None,
			step: None,
			live_sample: 0,
			output: buffer(capacity),
		}
	}

	pub fn reset(&mut self) {
		self.keys.fill(Key::default());
		self.pitches.clear();
		self.sounding = None;
		self.step = None;
		self.live_sample = 0;
	}

	fn release(&mut self, offset: u32) {
		if let Some((_, pitch)) = self.sounding.take() {
			self.output.push(MidiEvent::NoteOff { offset, pitch });
		}
	}

	fn event(&mut self, event: MidiEvent) {
		let offset = event.offset();
		match event {
			MidiEvent::NoteOn {
				pitch, velocity, ..
			} if pitch < 128 && velocity > 0.0 => {
				let key = &mut self.keys[pitch as usize];
				if key.held == 0 {
					if self.settings.mode == ArpMode::AsPlayed {
						self.pitches.push(pitch);
					} else {
						let at = self.pitches.partition_point(|p| *p < pitch);
						self.pitches.insert(at, pitch);
					}
				}
				key.held = key.held.saturating_add(1);
				key.velocity = velocity;
			}
			MidiEvent::NoteOff { pitch, .. } | MidiEvent::NoteOn { pitch, .. } if pitch < 128 => {
				let key = &mut self.keys[pitch as usize];
				key.held = key.held.saturating_sub(1);
				if key.held == 0 {
					*key = Key::default();
					self.pitches.retain(|p| *p != pitch);
					if self.sounding.is_some_and(|(source, _)| source == pitch) {
						self.release(offset);
					}
					if self.pitches.is_empty() {
						self.step = None;
						self.live_sample = 0;
					}
				}
			}
			MidiEvent::AllNotesOff { .. }
			| MidiEvent::ControlChange {
				controller: cc::ALL_NOTES_OFF | cc::ALL_SOUND_OFF,
				..
			} => {
				self.release(offset);
				self.reset();
				self.output.push(event);
			}
			MidiEvent::NoteBend {
				pitch, semitones, ..
			} if pitch < 128 => {
				self.keys[pitch as usize].bend = Some(semitones);
				if let Some((source, out)) = self.sounding
					&& source == pitch
				{
					self.output.push(MidiEvent::NoteBend {
						offset,
						pitch: out,
						semitones,
					});
				}
			}
			MidiEvent::NoteExpression {
				pitch, kind, value, ..
			} if pitch < 128 => {
				let key = &mut self.keys[pitch as usize];
				match kind {
					NoteExpressionKind::Pressure => key.pressure = Some(value),
					NoteExpressionKind::Timbre => key.timbre = Some(value),
				}
				if let Some((source, out)) = self.sounding
					&& source == pitch
				{
					self.output.push(MidiEvent::NoteExpression {
						offset,
						pitch: out,
						kind,
						value,
					});
				}
			}
			_ => self.output.push(event),
		}
	}

	fn trigger(&mut self, offset: u32, step: u64, velocity: u8, transpose: i8) {
		let count = self.pitches.len() as u64;
		let size = count * u64::from(self.settings.octaves.clamp(1, 4));
		let index = match self.settings.mode {
			ArpMode::Up | ArpMode::AsPlayed => step % size,
			ArpMode::Down => size - 1 - step % size,
			ArpMode::UpDown => {
				let top = size - 1;
				let i = step % (top * 2).max(1);
				top - top.abs_diff(i)
			}
			ArpMode::Random => {
				// Stateless integer hash: identical after a seek or loop restart.
				let mut x = step.wrapping_add(0x9e3779b97f4a7c15);
				x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
				x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
				(x ^ (x >> 31)) % size
			}
		};
		let source = self.pitches[(index % count) as usize];
		let key = self.keys[source as usize];
		let mut pitch = i16::from(source) + 12 * (index / count) as i16 + i16::from(transpose);
		// Keep the intended pitch class when the octave stack reaches a MIDI edge.
		while pitch > 127 {
			pitch -= 12;
		}
		while pitch < 0 {
			pitch += 12;
		}
		let pitch = pitch as u8;
		if let Some(semitones) = key.bend {
			self.output.push(MidiEvent::NoteBend {
				offset,
				pitch,
				semitones,
			});
		}
		for (kind, value) in [
			(NoteExpressionKind::Pressure, key.pressure),
			(NoteExpressionKind::Timbre, key.timbre),
		] {
			if let Some(value) = value {
				self.output.push(MidiEvent::NoteExpression {
					offset,
					pitch,
					kind,
					value,
				});
			}
		}
		self.output.push(MidiEvent::NoteOn {
			offset,
			pitch,
			velocity: self.variation.play(
				step,
				pitch,
				(key.velocity * (f32::from(velocity) / 100.0)).min(1.0),
			),
		});
		self.sounding = Some((source, pitch));
	}

	fn tick(&mut self, offset: u32, sample: i64, clock: &Clock<'_>) {
		if self.pitches.is_empty() || self.settings.steps.is_empty() {
			return;
		}
		if let Some(step) = &self.step
			&& (step.start..step.end).contains(&sample)
		{
			if sample >= step.gate_end {
				self.release(offset);
			}
			return;
		}

		// Estimate from the integer sample, then check the next edge in the
		// forward direction. A boundary at n + 0.5 still belongs to sample n + 1.
		let a = &self.settings;
		let (mut index, _) = a.position(clock.beat_at(sample));
		let ticks = PPQ as f64 / f64::from(a.rate);
		let edge = |i: u64| {
			let swing = if i % 2 == 1 { f64::from(a.swing) } else { 0.0 };
			(i as f64 * 100.0 + swing) * ticks / 100.0
		};
		let mut end = clock.sample_at(edge(index + 1));
		if sample >= end {
			index += 1;
			end = clock.sample_at(edge(index + 1));
		}
		let s = a.steps[(index % a.steps.len() as u64) as usize];
		let start = edge(index);
		let gate_end = if s.gate == 100 {
			end
		} else {
			clock.sample_at(start + (edge(index + 1) - start) * f64::from(s.gate) / 100.0)
		};
		self.step = Some(Step {
			start: clock.sample_at(start),
			gate_end,
			end,
		});
		self.release(offset);
		if s.velocity > 0 && sample < gate_end {
			self.trigger(offset, index, s.velocity, s.transpose);
		}
	}

	pub fn process(&mut self, input: &[MidiEvent], clock: Clock<'_>, stop: bool) -> &[MidiEvent] {
		self.output.clear();
		if stop {
			self.release(0);
			self.reset();
		}
		let mut input = input.iter().copied().peekable();
		let mut sample = clock.start;
		for i in 0..QUANTUM {
			if let Some((at, to)) = clock.wrap
				&& i == at
			{
				self.release(i as u32);
				self.step = None;
				sample = to;
			}
			while let Some(event) = input.next_if(|e| e.offset() <= i as u32) {
				self.event(event);
			}
			if self.pitches.is_empty() && input.peek().is_none() {
				break;
			}
			if clock.preview {
				if !self.pitches.is_empty() {
					self.tick(i as u32, self.live_sample, &clock);
					self.live_sample += 1;
				}
			} else {
				self.tick(i as u32, sample.max(0), &clock);
			}
			sample += 1;
		}
		&self.output
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{graph::tempo_segments, schedule::MidiSchedule};
	use cadenza_core::{TempoMap, Tick};
	use cadenza_dsp::MidiEvent::*;
	use cadenza_model::{ArpStep, Clip, Note};

	// Eight samples per straight sixteenth. Each block spans one quarter note.
	fn clock() -> Clock<'static> {
		Clock {
			tempo: &[TempoSegment {
				start_sample: 0.,
				start_seconds: 0.,
				start_beat: 0.,
				bpm: 120.,
			}],
			sample_rate: 64.,
			start: 0,
			wrap: None,
			preview: false,
			bpm: 120.,
		}
	}

	fn on(offset: u32, pitch: u8) -> MidiEvent {
		NoteOn {
			offset,
			pitch,
			velocity: 0.8,
		}
	}

	fn attacks(events: &[MidiEvent]) -> Vec<(u32, u8)> {
		events
			.iter()
			.filter_map(|e| match *e {
				NoteOn { offset, pitch, .. } => Some((offset, pitch)),
				_ => None,
			})
			.collect()
	}

	// C stays held while E changes to F on the second sixteenth. Feed the
	// same sample offsets as live MIDI when testing the stopped preview clock.
	fn chord_change(a: &Arpeggiator, tempo: &TempoMap, preview: bool) -> Vec<MidiEvent> {
		let rate = 44_100.;
		let clip = Clip::midi("chord", Tick::ZERO, Tick(960)).with_notes([
			Note::new(60, Tick::ZERO, Tick(960), 0.8),
			Note::new(64, Tick::ZERO, Tick(240), 0.8),
			Note::new(65, Tick(240), Tick(720), 0.8),
		]);
		let mut schedule = MidiSchedule::from_clips(&[clip], tempo, rate);
		let segments = tempo_segments(tempo, rate);
		let mut player = Player::new(a, 16);
		let mut input = Vec::with_capacity(16);
		let mut output = Vec::new();
		for start in (0..=tempo.tick_to_sample(Tick(800), rate) as i64).step_by(QUANTUM) {
			input.clear();
			schedule.collect(start, QUANTUM, 0, &mut input);
			let block = Clock {
				start: if preview { 0 } else { start },
				tempo: &segments,
				sample_rate: rate,
				preview,
				bpm: tempo.bpm_at(Tick::ZERO),
				wrap: None,
			};
			for event in player.process(&input, block, false) {
				output.push(event.with_offset(start as u32 + event.offset()));
			}
		}
		output
	}

	#[test]
	fn half_sample_steps_use_the_new_chord_in_playback_and_preview() {
		let tempo = TempoMap::constant(120.);
		for preview in [false, true] {
			let events = chord_change(&Arpeggiator::default(), &tempo, preview);
			assert_eq!(
				attacks(&events),
				[(0, 60), (5513, 65), (11025, 60), (16538, 65)]
			);
		}
	}

	#[test]
	fn steps_follow_scheduled_samples_across_tempo_changes() {
		let mut tempo = TempoMap::constant(120.);
		tempo.set_point(Tick(240), 60.);
		tempo.set_point(Tick(600), 137.);
		let events = chord_change(&Arpeggiator::default(), &tempo, false);
		let sample = |tick| tempo.tick_to_sample(Tick(tick), 44_100.) as u32;
		assert_eq!(
			attacks(&events),
			[
				(0, 60),
				(sample(240), 65),
				(sample(480), 60),
				(sample(720), 65)
			]
		);
	}

	#[test]
	fn off_grid_tempo_anchor_preserves_half_sample_when_seeking() {
		let mut tempo = TempoMap::constant(140.);
		tempo.set_point(Tick(496), 120.);
		let rate = 44_100.;
		let segments = tempo_segments(&tempo, rate);
		// Dividing the tempo anchor in samples back to seconds would round
		// tick 1440 to 31447, one sample ahead of the scheduled attack.
		let boundary = tempo.tick_to_sample(Tick(1440), rate) as i64;
		assert_eq!(boundary, 31448);
		let block = Clock {
			start: boundary - 1,
			tempo: &segments,
			sample_rate: rate,
			..clock()
		};
		let mut player = Player::new(&Arpeggiator::default(), 2);
		let events = player.process(&[on(0, 60), on(0, 64)], block, false);
		assert_eq!(attacks(events), [(1, 60)]);
	}

	#[test]
	fn round_swung_gates_and_attacks_independently() {
		let a = Arpeggiator {
			swing: 25,
			steps: vec![ArpStep {
				gate: 80,
				..Default::default()
			}],
			..Default::default()
		};
		let events = chord_change(&a, &TempoMap::constant(120.), false);
		// Gate ends at tick 240 of a 300-tick first step, then at tick 444.
		assert_eq!(
			&events[..5],
			[
				on(0, 60),
				NoteOff {
					offset: 5513,
					pitch: 60
				},
				on(6891, 65),
				NoteOff {
					offset: 10198,
					pitch: 65
				},
				on(11025, 60)
			]
		);
	}

	#[test]
	fn swing_moves_the_pair_boundary_and_gate_follows_the_swung_length() {
		let step = ArpStep {
			gate: 50,
			..Default::default()
		};
		let a = Arpeggiator {
			swing: 50,
			steps: vec![
				step,
				ArpStep {
					transpose: 12,
					velocity: 150,
					..step
				},
				ArpStep {
					velocity: 0,
					..step
				},
				ArpStep {
					velocity: 50,
					..step
				},
			],
			..Default::default()
		};
		let mut p = Player::new(&a, 2);
		let chord = [on(0, 64), on(0, 60)];
		let expected = [
			on(0, 60),
			NoteOff {
				offset: 6,
				pitch: 60,
			},
			NoteOn {
				offset: 12,
				pitch: 76,
				velocity: 1.,
			},
			NoteOff {
				offset: 14,
				pitch: 76,
			},
			NoteOn {
				offset: 28,
				pitch: 64,
				velocity: 0.4,
			},
			NoteOff {
				offset: 30,
				pitch: 64,
			},
		];
		assert_eq!(p.process(&chord, clock(), false), expected);
		p.reset();
		assert_eq!(
			p.process(
				&chord,
				Clock {
					preview: true,
					..clock()
				},
				false
			),
			expected
		);
	}

	#[test]
	fn order_octaves_and_repeatable_random_after_chase() {
		let chord = [on(0, 64), on(0, 60), on(0, 67)];
		for (mode, expected) in [
			(ArpMode::Up, [60, 64, 67, 72]),
			(ArpMode::Down, [79, 76, 72, 67]),
			(ArpMode::AsPlayed, [64, 60, 67, 76]),
			(ArpMode::UpDown, [60, 64, 67, 64]),
		] {
			let a = Arpeggiator {
				mode,
				octaves: if mode == ArpMode::UpDown { 1 } else { 2 },
				..Default::default()
			};
			let mut p = Player::new(&a, 3);
			let e = attacks(p.process(&chord, clock(), false));
			assert_eq!(
				e,
				expected
					.into_iter()
					.enumerate()
					.map(|(i, k)| (8 * i as u32, k))
					.collect::<Vec<_>>()
			);
		}
		let mut p = Player::new(
			&Arpeggiator {
				mode: ArpMode::Random,
				..Default::default()
			},
			3,
		);
		p.process(&chord, clock(), false);
		let next = Clock {
			start: 32,
			..clock()
		};
		let run = p.process(&[], next, false).to_vec();
		p.reset();
		assert_eq!(run, p.process(&chord, next, false));
	}

	#[test]
	fn expression_tracks_the_sounding_key_and_duplicate_note_ons_release_once() {
		let a = Arpeggiator {
			steps: vec![ArpStep {
				transpose: -12,
				gate: 100,
				..Default::default()
			}],
			..Default::default()
		};
		let mut p = Player::new(&a, 8);
		let bend = |pitch| NoteBend {
			offset: 0,
			pitch,
			semitones: 2.,
		};
		let pressure = |pitch| NoteExpression {
			offset: 3,
			pitch,
			kind: NoteExpressionKind::Pressure,
			value: 0.4,
		};
		let off = |offset, pitch| NoteOff { offset, pitch };
		assert_eq!(
			p.process(
				&[
					bend(60),
					on(0, 60),
					on(1, 60),
					off(2, 60),
					pressure(60),
					off(5, 60),
					on(8, 60),
					AllNotesOff { offset: 10 }
				],
				clock(),
				false
			),
			[
				bend(48),
				on(0, 48),
				pressure(48),
				off(5, 48),
				on(8, 48),
				off(10, 48),
				AllNotesOff { offset: 10 }
			]
		);
		p.process(&[on(0, 60)], clock(), false);
		assert_eq!(p.process(&[], clock(), true), [off(0, 48)]);
		assert!(p.process(&[], clock(), false).is_empty());
	}

	#[test]
	fn tempo_and_mid_block_loop_reanchor_the_pattern() {
		let tempo = [
			clock().tempo[0],
			TempoSegment {
				start_sample: 8.,
				start_seconds: 0.125,
				start_beat: 0.25,
				bpm: 60.,
			},
		];
		let mut p = Player::new(&Arpeggiator::default(), 2);
		let cycle = Clock {
			tempo: &tempo,
			wrap: Some((19, 0)),
			..clock()
		};
		assert_eq!(
			attacks(p.process(&[on(0, 60), on(0, 64)], cycle, false)),
			[(0, 60), (8, 64), (19, 60), (27, 64)]
		);
	}
}
