//! Plan from the original, sorted clip. Keep the performance independent of selection
//! order, earlier draws and which controls are enabled. All grid positions are in the
//! song's meter. Milliseconds refer to the chosen instance of a linked pattern.

use std::collections::BTreeSet;

use cadenza_core::{BarInfo, ClipId, Meter, NoteId, PPQ, TempoMap, Tick};

use super::{Plan, Profile, Settings, Stats};
use crate::{Clip, Note, Project};

#[path = "electronic.rs"]
mod electronic;
#[path = "pocket.rs"]
mod pocket;
#[path = "refine.rs"]
mod refine;

pub(super) fn plan(
	project: &Project,
	clip: ClipId,
	ids: &BTreeSet<NoteId>,
	settings: &Settings,
) -> Result<Plan, String> {
	let (_, clip) = project
		.find_clip(clip)
		.ok_or_else(|| format!("Clip {clip} not found"))?;
	if !clip.is_midi() {
		return Err("Humanization requires a MIDI clip".into());
	}
	if clip.start.0.checked_add(clip.length.0).is_none() {
		return Err("Clip exceeds the supported timeline".into());
	}
	let notes = clip.notes();
	let notes = &notes[..notes.partition_point(|n| n.start < clip.length)];
	let selected = |n: &Note| ids.is_empty() || ids.contains(&n.id);
	let mut edits = Vec::with_capacity(notes.len());
	let mut stats = Stats::default();
	for note in notes {
		let edit = Edit::new(note, selected(note));
		stats.selected += usize::from(edit.selected);
		edits.push(edit);
	}
	if !ids.is_empty() && stats.selected != ids.len() {
		return Err("Some selected notes are missing or outside this clip".into());
	}
	if stats.selected == 0 || settings.amount == 0.0 {
		return Ok(Plan {
			patches: Vec::new(),
			stats,
		});
	}

	let clock = Clock::new(&project.tempo);
	guard_notes(clip.notes(), &mut edits, clip.length.0);
	if settings.profile.is_pocket() {
		pocket::position(project, clip, notes, &mut edits, settings, &clock);
	} else {
		position(project, clip, notes, &mut edits, settings, &clock);
	}
	Ok(refine::finish(
		project, clip, notes, edits, settings, stats, &clock,
	))
}

// Prefix times for the step tempo map. Binary searches avoid rescanning the entire
// song for every attack and handle a nudge crossing any number of tempo changes.
struct Segment {
	tick: i64,
	ms: f64,
	ms_per_tick: f64,
}

struct Clock(Vec<Segment>);

impl Clock {
	fn new(map: &TempoMap) -> Self {
		let mut segments: Vec<Segment> = Vec::with_capacity(map.points().len());
		for p in map.points() {
			let ms = segments
				.last()
				.map_or(0.0, |s| s.ms + (p.tick.0 - s.tick) as f64 * s.ms_per_tick);
			segments.push(Segment {
				tick: p.tick.0,
				ms,
				ms_per_tick: 60_000.0 / (p.bpm * PPQ as f64),
			});
		}
		Self(segments)
	}

	fn ms(&self, tick: Tick) -> f64 {
		self.shifted_ms(tick, 0.0)
	}

	// Keep fractional swing until the final rounding after millisecond offsets.
	fn shifted_ms(&self, tick: Tick, offset: f64) -> f64 {
		let tick = Tick(tick.0.saturating_add(offset as i64));
		let i = self.0.partition_point(|s| s.tick <= tick.0);
		let s = &self.0[i.saturating_sub(1)];
		s.ms + ((tick.0 - s.tick) as f64 + offset.fract()) * s.ms_per_tick
	}

	fn tick(&self, ms: f64) -> i64 {
		let i = self.0.partition_point(|s| s.ms <= ms);
		let s = &self.0[i.saturating_sub(1)];
		s.tick
			.saturating_add(((ms - s.ms) / s.ms_per_tick).round() as i64)
	}
}

// SplitMix64 finalizer. Each draw uses its own key. Subtracting two uniform halves
// gives a bounded triangular distribution with small deviations more common.
fn mix(mut x: u64) -> u64 {
	x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
	x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	x ^ (x >> 31)
}

fn draw(key: u64, stream: u64) -> f64 {
	let bits = mix(key ^ stream);
	(f64::from(bits as u32) - f64::from((bits >> 32) as u32)) / f64::from(u32::MAX)
}

struct Edit {
	selected: bool,
	start: i64,
	length: i64,
	velocity: f32,
	max_start: i64,
	fixed_length: bool,
	overlap: bool,
	constrained: bool,
}

impl Edit {
	fn new(note: &Note, selected: bool) -> Self {
		Self {
			selected,
			start: note.start.0,
			length: note.length.0,
			velocity: note.velocity,
			max_start: i64::MAX,
			fixed_length: !selected
				|| !note.bend.is_empty()
				|| !note.pressure.is_empty()
				|| !note.timbre.is_empty(),
			overlap: false,
			constrained: false,
		}
	}

	fn min_length(&self) -> i64 {
		if self.fixed_length { self.length } else { 1 }
	}
}

// Equal-pitch overlaps can be intentional (legato, doubles). Leave the timing of
// both sides alone. The furthest release catches even nested and chained overlaps.
fn guard_notes(notes: &[Note], edits: &mut [Edit], end: i64) {
	let mut furthest: [Option<(i64, usize)>; 128] = [None; 128];
	for (i, n) in notes[..edits.len()].iter().enumerate() {
		let last = &mut furthest[n.pitch as usize];
		if let Some((release, j)) = *last
			&& release > n.start.0
		{
			edits[j].overlap = true;
			edits[i].overlap = true;
		}
		let release = n.start.0.saturating_add(n.length.0);
		if last.is_none_or(|(t, _)| release > t) {
			*last = Some((release, i));
		}
	}
	// A tail that extends into a longer linked instance may be part of a
	// deliberate overlap with a hidden note. Treat it as fixed in both views.
	for n in &notes[edits.len()..] {
		if let Some((release, j)) = furthest[n.pitch as usize]
			&& release > n.start.0
		{
			edits[j].overlap = true;
		}
	}

	// Reserve the full gate for expression so moving an attack never cuts off a
	// bend, slide or pressure curve. Never force existing overhangs inside a clip.
	let mut next = [end; 128];
	for (n, e) in notes.iter().zip(edits).rev() {
		let attack = &mut next[n.pitch as usize];
		e.fixed_length |= e.overlap;
		e.max_start = if e.overlap {
			e.start
		} else {
			(*attack - e.min_length()).max(e.start)
		};
		*attack = e.start;
	}
}

// An attack may move only within the set of linked copies in which it was audible.
fn visibility_boundaries(project: &Project, clip: &Clip) -> Vec<i64> {
	let mut ends = vec![0, clip.length.0];
	if let Some(link) = clip.link {
		ends.extend(
			project
				.linked_clips(link)
				.filter(|c| c.length < clip.length)
				.map(|c| c.length.0),
		);
		ends.sort_unstable();
		ends.dedup();
	}
	ends
}

// Each distinct attack is one stroke. Ringing strings can carry across a
// bar line. A full beat of silence resets the picking or bowing hand.
#[derive(Default)]
struct Strokes {
	alternate: bool,
	release: i64,
	slurs: u128,
	slur_ends: u128,
	arrivals: u128,
}

impl Strokes {
	fn advance(&mut self, chord: &[Note], beat: i64) {
		let start = chord[0].start.0;
		self.alternate = !self.alternate && self.release > 0 && start - self.release < beat;
		for n in chord {
			self.release = self.release.max(start.saturating_add(n.length.0));
		}
	}

	// A repeated pitch needs a fresh bow even when the gates touch. Use pitch
	// sets so a held/slurred voice in a double stop can behave independently.
	fn bow(&mut self, chord: &[Note], following: &[Note], clock: &Clock, clip_start: Tick) {
		let next = following
			.chunk_by(|a, b| a.start == b.start)
			.next()
			.unwrap_or_default();
		let pitches = |notes: &[Note]| notes.iter().fold(0, |mask, n| mask | (1u128 << n.pitch));
		let next_pitches = pitches(next);
		let new_pitches = next_pitches & !pitches(chord);
		let mut outgoing = 0;
		if let Some(n) = next.first()
			&& new_pitches != 0
		{
			// Allow small performance gaps (at most 25 ms or 1/8 of the
			// interval). Never turn a fast staccato run into a slur.
			let interval = (n.start - chord[0].start).0;
			let at = clip_start + n.start;
			let tolerance = (at.0 - clock.tick(clock.ms(at) - 25.0)).min(interval / 8);
			for voice in chord {
				if voice.length.0 >= interval - tolerance {
					outgoing |= 1u128 << voice.pitch;
				}
			}
			outgoing &= !next_pitches;
		}
		// Carry the softer attack to the last note of a slur without
		// extending that note into a written rest.
		self.slur_ends = self.arrivals & !next_pitches & !outgoing;
		self.slurs = outgoing | self.slur_ends;
		self.arrivals = if outgoing == 0 { 0 } else { new_pitches };
	}
}

#[derive(Default)]
struct WindPhrase {
	first: i64,
	last: i64,
}

impl WindPhrase {
	// Look ahead only when starting a new phrase. Each note is visited once
	// plus one boundary check per phrase. Leave room to play across a bar line.
	fn scan(notes: &[Note], bar: BarInfo, phase: i64, meter_change: i64) -> Self {
		let first = notes[0].start.0;
		let boundary = (first - phase)
			.saturating_add(2 * bar.length.0)
			.min(meter_change);
		let mut last = first;
		let mut release = first;
		for n in notes {
			if n.start.0 >= boundary || n.start.0 - release >= bar.beat_length().0 / 2 {
				break;
			}
			last = n.start.0;
			release = release.max(last.saturating_add(n.length.0));
		}
		Self { first, last }
	}

	fn swell(&self, start: i64) -> f64 {
		let position = (start - self.first) as f64 / (self.last - self.first).max(1) as f64;
		4.0 * position * (1.0 - position)
	}
}

fn position(
	project: &Project,
	clip: &Clip,
	notes: &[Note],
	edits: &mut [Edit],
	s: &Settings,
	clock: &Clock,
) {
	let edges = visibility_boundaries(project, clip);
	let mut earliest = [0; 128];
	let mut floor = 0;
	// Advance the meter once per change, even on a very long song.
	let meter = project.meter();
	let mut changes = meter.change_ticks().peekable();
	let mut section = Tick::ZERO;
	let mut signature = meter.first();
	let mut strokes = Strokes::default();
	let mut wind = WindPhrase::default();
	let mut previous = &notes[..0];
	let mut i = 0;
	let mut chords = notes.chunk_by(|a, b| a.start == b.start).peekable();
	while let Some(chord) = chords.next() {
		let next = chords.peek().copied().unwrap_or_default();
		let start = chord[0].start.0;
		let j = i + chord.len();
		let group = &mut edits[i..j];
		let b = edges.partition_point(|&edge| edge <= start);
		let mut lo = floor.max(edges[b - 1]);
		let mut hi = next.first().map_or(edges[b], |n| edges[b].min(n.start.0)) - 1;

		// Intersect the feasible windows of grouped voices before applying a
		// common displacement. They stay together even against a fixed neighbour.
		for (n, e) in chord.iter().zip(group.iter()) {
			if s.group_chords && e.selected {
				lo = lo.max(if e.overlap {
					start
				} else {
					earliest[n.pitch as usize]
				});
				hi = hi.min(e.max_start);
			}
		}

		let at = clip.start + Tick(start);
		while let Some((_, tick, ts)) = changes.next_if(|(_, tick, _)| *tick <= at) {
			section = tick;
			signature = ts;
		}
		let bar = Meter::new(signature, &[]).bar_at(at - section);
		let phase = (at - section - bar.start).0;
		// The entire original clip supplies context even for a one-note edit.
		match s.profile {
			Profile::Strumming => strokes.advance(chord, bar.beat_length().0),
			Profile::Bowing => {
				strokes.advance(chord, bar.beat_length().0);
				strokes.bow(chord, &notes[j..], clock, clip.start);
			}
			Profile::Winds if i == 0 || start > wind.last => {
				let change = changes
					.peek()
					.map_or(i64::MAX, |(_, tick, _)| (*tick - clip.start).0);
				wind = WindPhrase::scan(&notes[i..], bar, phase, change);
			}
			Profile::Pulse | Profile::Percussion => strokes.advance(chord, electronic::beat(bar)),
			Profile::ClubDrums => strokes.hats(chord, electronic::beat(bar)),
			_ => {}
		}
		// Delay only straight odd sixteenths. Already swung patterns, tuplets
		// and manual offsets keep their placement.
		let swing = if phase % (PPQ / 2) == PPQ / 4 {
			s.swing * s.amount * (PPQ / 8) as f64
		} else {
			0.0
		};
		let onset = Onset {
			s,
			clock,
			clip_start: clip.start,
			phase,
			bar,
			base_ms: clock.shifted_ms(at, swing),
			shared: draw(mix(s.seed ^ mix(start as u64)), 0x4348_4f52_4400),
			voices: chord.chunk_by(|a, b| a.pitch == b.pitch).count(),
			previous,
			next,
			strokes: &strokes,
			wind: &wind,
		};

		let mut rank = 0;
		for (k, (n, e)) in chord.iter().zip(group).enumerate() {
			if k > 0 && n.pitch != chord[k - 1].pitch {
				rank += 1;
			}
			let pitch = n.pitch as usize;
			if e.selected {
				let min = if e.overlap {
					start
				} else {
					lo.max(earliest[pitch])
				};
				onset.play(n, rank, e, min, hi.min(e.max_start));
			}
			earliest[pitch] = earliest[pitch].max(e.start.saturating_add(e.min_length()));
			floor = floor.max(e.start + 1);
		}
		previous = chord;
		i = j;
	}
}

// Rank uses all distinct original pitches, so selecting only the top voice
// gives the same strum delay and voicing accent as selecting the whole chord.
struct Onset<'a> {
	s: &'a Settings,
	clock: &'a Clock,
	clip_start: Tick,
	phase: i64,
	bar: BarInfo,
	base_ms: f64,
	shared: f64,
	voices: usize,
	previous: &'a [Note],
	next: &'a [Note],
	strokes: &'a Strokes,
	wind: &'a WindPhrase,
}

impl Onset<'_> {
	fn reverse(&self) -> bool {
		(self.s.strum_ms < 0.0) ^ (self.s.profile == Profile::Strumming && self.strokes.alternate)
	}

	fn play(&self, n: &Note, rank: usize, e: &mut Edit, min: i64, max: i64) {
		let s = self.s;
		let (a, b) = n.id.0.as_u64_pair();
		let key = mix(mix(s.seed ^ a) ^ b);
		let feel = self.feel(n, rank);
		let protect = s.protect_downbeat
			&& match s.profile {
				Profile::BoomBap => matches!(n.pitch, 35 | 36) && self.phase == 0,
				Profile::ClubDrums => matches!(n.pitch, 35 | 36),
				Profile::SubBass => self.phase % electronic::beat(self.bar) == 0,
				_ => false,
			};
		if !protect {
			let timing = if s.group_chords {
				self.shared
			} else {
				draw(key, 1)
			};
			let timing = self.groove(n, timing);
			let snare = if matches!(s.profile, Profile::BoomBap | Profile::ClubDrums)
				&& matches!(n.pitch, 38 | 40)
			{
				s.snare_ms
			} else {
				0.0
			};
			let mut ms =
				self.base_ms + s.amount * (s.bias_ms + snare + timing * s.timing_ms * feel.jitter);
			if self.voices > 1 && s.strum_ms != 0.0 {
				// Clamp the anchor before spreading voices, so an early first
				// chord still gets a full upstroke or downstroke.
				let earliest = self.clock.ms(self.clip_start + Tick(min));
				e.constrained |= ms < earliest;
				let voice = if self.reverse() {
					self.voices - 1 - rank
				} else {
					rank
				};
				let spread = s.amount * s.strum_ms.abs();
				ms = ms.max(earliest)
					+ if s.profile == Profile::Pads {
						// Leave room for the bass to speak, then close up the upper voices.
						let x = voice as f64 / (self.voices - 1) as f64;
						spread * (x + 0.4 * x * (1.0 - x))
					} else {
						spread * voice as f64 / (self.voices - 1) as f64
					};
			}
			let wanted = self.clock.tick(ms).saturating_sub(self.clip_start.0);
			let wanted = refine::protected_start(s, self.bar, self.phase, n.start.0, wanted);
			e.start = wanted.clamp(min, max);
			e.constrained |= e.start != wanted;
		}

		// MIDI zero means note-off. Never wake a silent note or silence an attack.
		if n.velocity > 0.0 && (s.accents > 0.0 || s.velocity > 0) {
			let velocity = f64::from(n.velocity)
				+ s.amount * (s.accents * feel.accent + f64::from(s.velocity) * draw(key, 2))
					/ 127.0;
			e.velocity = velocity.clamp(1.0 / 127.0, 1.0) as f32;
			e.constrained |= !(1.0 / 127.0..=1.0).contains(&velocity);
		}

		let variation = feel.gate + draw(key, 3) * (1.0 - feel.gate.abs());
		let delta = self.gate_delta(n, variation);
		if e.fixed_length {
			e.constrained |= delta != 0;
		} else {
			e.length = n.length.0.saturating_add(delta).max(1);
		}
	}

	fn gate_delta(&self, n: &Note, variation: f64) -> i64 {
		let s = self.s;
		if !matches!(
			s.profile,
			Profile::Winds | Profile::Bowing | Profile::SubBass | Profile::Pads | Profile::Lead
		) {
			return (n.length.0 as f64 * variation * s.amount * s.length_pct / 100.0).round()
				as i64;
		}

		// Cap the percentage envelope in real time. A whole note shouldn't
		// lose half a second to a breath. Use the tempo at the release, even
		// when it differs from the attack, and count any existing rest.
		let release = Tick((self.clip_start + n.start).0.saturating_add(n.length.0));
		let ms = self.clock.ms(release);
		let gap = self
			.next
			.first()
			.map_or(0.0, |t| self.clock.ms(self.clip_start + t.start) - ms);
		let cap_ms = match s.profile {
			Profile::Winds if n.start.0 == self.wind.last => -(85.0 - gap).clamp(20.0, 100.0),
			Profile::Winds => gap.clamp(0.0, 12.0),
			Profile::Bowing if self.strokes.slur_ends & (1u128 << n.pitch) != 0 => 0.0,
			Profile::Bowing if variation > 0.0 => (gap + 15.0).clamp(0.0, 40.0),
			Profile::Bowing => -70.0,
			Profile::SubBass => -32.0,
			Profile::Pads => 45.0,
			Profile::Lead if variation > 0.0 => (gap + 6.0).clamp(0.0, 24.0),
			Profile::Lead => -35.0,
			_ => unreachable!(),
		};
		let cap = self.clock.tick(ms + cap_ms).abs_diff(release.0) as f64;
		let range = (n.length.0 as f64 * s.length_pct / 100.0).min(cap);
		(range * variation * s.amount).round() as i64
	}
}

// After attacks settle, trim only editable tails, including full-step drum hits
// delayed by swing. Collision safety takes precedence over requested gate variation.
fn finish_gates(notes: &[Note], edits: &mut [Edit], end: i64) {
	let mut next = [end; 128];
	for (n, e) in notes.iter().zip(edits).rev() {
		let attack = &mut next[n.pitch as usize];
		if !e.fixed_length {
			let limit = if *attack == end {
				end.max(n.start.0.saturating_add(n.length.0))
			} else {
				*attack
			};
			let max_length = limit - e.start;
			e.constrained |= e.length > max_length;
			e.length = e.length.min(max_length);
		}
		*attack = e.start;
	}
}

// Jitter scales the timing envelope, accent is in MIDI velocity units, and gate
// biases the length draw toward detached (-) or sustained (+) articulation.
struct Feel {
	jitter: f64,
	accent: f64,
	gate: f64,
}

impl Onset<'_> {
	fn feel(&self, n: &Note, rank: usize) -> Feel {
		let phase = self.phase;
		let bar = self.bar.length.0;
		let beat = match self.s.profile {
			Profile::ClubDrums
			| Profile::SubBass
			| Profile::Pulse
			| Profile::Pads
			| Profile::Lead
			| Profile::Percussion => electronic::beat(self.bar),
			_ => self.bar.beat_length().0,
		};
		let voices = self.voices;
		// Classify already played/swing-shifted attacks by their nearest sixteenth.
		// Only the classification tolerates offsets. Swing itself requires exact hits.
		let step = (phase + PPQ / 8) / (PPQ / 4);
		let on_beat = step * (PPQ / 4) % beat == 0;
		let down = step == 0;
		let weight = if down {
			6.0
		} else if on_beat {
			3.0
		} else if step % 2 == 0 {
			-2.0
		} else {
			-5.0
		};
		let arc = 1.0 - (phase as f64 * 2.0 / bar as f64 - 1.0).abs();
		let (jitter, accent, gate) = match self.s.profile {
			Profile::Natural => (1.0, weight, 0.0),
			Profile::ClubDrums
			| Profile::SubBass
			| Profile::Pulse
			| Profile::Pads
			| Profile::Lead
			| Profile::Percussion => self.electronic(n, rank, weight),
			Profile::BoomBap => match n.pitch {
				35 | 36 => (0.45, weight * 1.5, 0.0),
				38 | 40 if n.velocity < 0.5 => (0.8, -4.0, -0.5),
				38 | 40 => (0.8, if on_beat { 7.0 } else { -3.0 }, 0.0),
				42 | 44 | 46 => (1.0, weight * 2.5, if n.pitch == 46 { 0.2 } else { -0.45 }),
				_ => (1.0, weight, 0.0),
			},
			Profile::Tight => (0.65, 0.6 * weight, -0.2),
			Profile::Bass => (
				if on_beat { 0.35 } else { 0.9 },
				weight * 1.5,
				if on_beat { 0.2 } else { -0.4 },
			),
			Profile::Keys => {
				let top = voices > 1 && rank == voices - 1;
				(1.0, weight + if top { 5.0 } else { 0.0 }, 0.1)
			}
			Profile::Guitar => (
				1.0,
				weight + if voices > 1 && rank == 0 { 4.0 } else { 0.0 },
				-0.25,
			),
			Profile::Strings => (0.8, 14.0 * arc - 6.0, 0.55),
			Profile::Melody => (
				1.0,
				0.5 * weight + 10.0 * arc - 4.0,
				if phase + beat >= bar { -0.45 } else { 0.15 },
			),
			Profile::PocketDrums
			| Profile::PocketKeys
			| Profile::PocketBass
			| Profile::PocketMelody => unreachable!("Pocket profiles use the shared phrase"),
			Profile::Strumming => {
				// The pick hits the leading string hardest. Downstrokes carry
				// more weight and ring longer than the lighter return strokes.
				let up = self.reverse();
				let leading = if up { rank + 1 == voices } else { rank == 0 };
				let accent = 0.3 * weight + if up { -6.0 } else { 6.0 };
				(
					1.0,
					accent + if leading { 2.0 } else { 0.0 },
					if up { -0.85 } else { 0.6 },
				)
			}
			Profile::Winds => {
				let swell = self.wind.swell(n.start.0);
				if n.start.0 == self.wind.last {
					(0.8, 0.2 * weight - 7.0, -0.95)
				} else {
					(0.65, 0.2 * weight + 11.0 * swell - 3.0, 0.8)
				}
			}
			Profile::Bowing if self.strokes.slurs & (1u128 << n.pitch) != 0 => {
				(0.45, 0.2 * weight + 6.0 * arc - 3.0, 0.9)
			}
			Profile::Bowing if self.strokes.alternate => (0.85, 0.3 * weight - 5.0, -0.9),
			Profile::Bowing => (0.7, 0.3 * weight + 6.0, -0.6),
		};
		Feel {
			jitter,
			accent,
			gate,
		}
	}
}

#[cfg(test)]
#[path = "electronic_tests.rs"]
mod electronic_tests;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

impl Edit {
	fn velocity_delta(&mut self, n: &Note, s: &Settings, delta: f64) {
		// MIDI zero means note-off. Never wake a silent note or silence an attack.
		if n.velocity > 0.0 && (s.accents > 0.0 || s.velocity > 0) {
			let velocity = f64::from(n.velocity) + s.amount * delta / 127.0;
			self.velocity = velocity.clamp(1.0 / 127.0, 1.0) as f32;
			self.constrained |= !(1.0 / 127.0..=1.0).contains(&velocity);
		}
	}

	fn vary_length(&mut self, n: &Note, s: &Settings, variation: f64) {
		let delta =
			(n.length.0 as f64 * variation * s.amount * s.length_pct / 100.0).round() as i64;
		if self.fixed_length {
			self.constrained |= delta != 0;
		} else {
			self.length = n.length.0.saturating_add(delta).max(1);
		}
	}
}
