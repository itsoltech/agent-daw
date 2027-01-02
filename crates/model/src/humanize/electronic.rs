//! Articulation for sequenced parts. Read the original neighbouring attacks,
//! including unselected voices. The common planner applies all time bounds.

use super::{BarInfo, Note, Onset, Profile, Strokes, Tick};

/// Group compound meters by dotted beats, matching the anchor control.
pub(super) fn beat(bar: BarInfo) -> i64 {
	let ts = bar.signature;
	let compound = ts.denominator >= 8 && ts.numerator >= 6 && ts.numerator.is_multiple_of(3);
	bar.beat_length().0 * if compound { 3 } else { 1 }
}

impl Strokes {
	// A kick or snare between two hats doesn't change the sticking.
	pub(super) fn hats(&mut self, chord: &[Note], beat: i64) {
		if let Some(hat) = chord.iter().find(|n| matches!(n.pitch, 42 | 44 | 46)) {
			self.advance(std::slice::from_ref(hat), beat);
		}
	}
}

impl Onset<'_> {
	// Spend part of the timing allowance on a recurring gesture. The rest
	// stays seeded per note (or per chord). Zero Timing disables both.
	pub(super) fn groove(&self, n: &Note, noise: f64) -> f64 {
		let stroke = |strong, light| {
			if self.strokes.alternate {
				light
			} else {
				strong
			}
		};
		let lean: f64 = match self.s.profile {
			Profile::ClubDrums if self.s.group_chords && self.voices > 1 => 0.0,
			Profile::ClubDrums if matches!(n.pitch, 42 | 44 | 46) => stroke(-0.15, 0.35),
			Profile::SubBass => {
				let beat = beat(self.bar);
				// Sit behind the beat on the "and", push the pickup into the next hit.
				let phase = self.phase % beat;
				if phase >= beat * 3 / 4 {
					-0.35
				} else if phase >= beat / 4 {
					0.4
				} else {
					0.0
				}
			}
			Profile::Pulse => stroke(-0.12, 0.28),
			Profile::Percussion => stroke(-0.23, 0.38),
			_ => return noise,
		};
		lean + (1.0 - lean.abs()) * noise
	}

	// Jitter multiplier, velocity accent (MIDI units), gate bias (-1 to 1).
	pub(super) fn electronic(&self, n: &Note, rank: usize, weight: f64) -> (f64, f64, f64) {
		let light = self.strokes.alternate;
		let strong = weight > 0.0;
		match self.s.profile {
			Profile::ClubDrums => self.club(n, weight),
			Profile::SubBass => {
				// Leave space for a new low-frequency attack even on pitch changes.
				let short = self
					.next
					.first()
					.is_some_and(|m| (m.start - n.start).0 <= beat(self.bar) / 2);
				let gate = if short {
					-0.9
				} else if strong {
					-0.58
				} else {
					-0.78
				};
				(if strong { 0.25 } else { 1.0 }, 1.15 * weight, gate)
			}
			Profile::Pulse => {
				// Lift the finger earlier on repeated plucks. The accent cycle
				// follows the played notes, including triplets and syncopations.
				let close = |a: &Note, b: &Note| {
					b.start.0 - a.start.0.saturating_add(a.length.0) < beat(self.bar)
				};
				let repeat = self
					.previous
					.binary_search_by_key(&n.pitch, |m| m.pitch)
					.is_ok_and(|i| close(&self.previous[i], n));
				let reattack = self
					.next
					.binary_search_by_key(&n.pitch, |m| m.pitch)
					.is_ok_and(|i| close(n, &self.next[i]));
				let hand = if light { -3.0 } else { 3.0 };
				let accent = weight + hand - if repeat { 3.0 } else { 0.0 };
				let gate = if repeat || reattack {
					-0.9
				} else if light {
					-0.68
				} else {
					-0.22
				};
				(if strong { 0.5 } else { 0.9 }, accent, gate)
			}
			Profile::Pads => {
				// Keep the outside lines audible without stacking every chord
				// tone at the same dynamic. Inner voices linger more quietly.
				let (voice, gate) = if self.voices == 1 {
					(0.0, 0.65)
				} else if rank == 0 {
					(3.0, 0.54)
				} else if rank + 1 == self.voices {
					(6.0, 0.68)
				} else {
					(-7.0, 0.85)
				};
				(0.55, voice + 0.3 * weight, gate)
			}
			Profile::Lead => self.lead(n, weight),
			Profile::Percussion => {
				// Pitched mallets, independent of GM note numbers. The rebound
				// is lighter and shorter, even at a constant subdivision.
				if light {
					(1.0, 0.45 * weight - 6.5, -0.85)
				} else {
					(0.8, 0.45 * weight + 5.5, 0.6)
				}
			}
			_ => unreachable!("only electronic profiles use these gestures"),
		}
	}

	fn club(&self, n: &Note, weight: f64) -> (f64, f64, f64) {
		let beat = beat(self.bar);
		let remaining = self.bar.length.0 - self.phase;
		let fill = 1.0 - (remaining as f64 / beat as f64).min(1.0);
		let (jitter, accent, gate) = match n.pitch {
			35 | 36 => (0.18, 0.7 * weight, -0.25),
			38 | 40 if n.velocity < 0.45 => (0.6, -6.0, -0.8),
			38..=40 if weight > 0.0 => (0.24, 6.0, -0.15),
			38..=40 => (0.6, -4.0 + 13.0 * fill, -0.65),
			42 | 44 | 46 => {
				let open = n.pitch == 46;
				let hand = if self.strokes.alternate { -8.0 } else { 5.0 };
				let accent = if n.velocity < 0.25 {
					-4.0
				} else {
					hand + 0.65 * weight + if open { 7.0 } else { 0.0 }
				};
				(1.0, accent, if open { 0.55 } else { -0.75 })
			}
			41 | 43 | 45 | 47 | 48 | 50 => (0.75, -3.0 + 16.0 * fill, -0.35),
			_ => (0.85, weight, -0.3),
		};
		let grouped = self.s.group_chords && self.voices > 1;
		(if grouped { 0.5 } else { jitter }, accent, gate)
	}

	fn lead(&self, n: &Note, weight: f64) -> (f64, f64, f64) {
		let rest = beat(self.bar) / 2;
		let pause = |a: &Note, b: &Note| b.start.0 - a.start.0.saturating_add(a.length.0) >= rest;
		let previous = self.previous.last();
		let next = self.next.first();
		let opening = previous.is_none_or(|p| pause(p, n));
		let closing = next.is_none_or(|m| pause(n, m));
		let accent = if opening {
			6.0
		} else if closing {
			-7.0
		} else if previous.is_some_and(|p| p.pitch < n.pitch)
			&& next.is_some_and(|m| m.pitch < n.pitch)
		{
			7.0
		} else if previous.is_some_and(|p| p.pitch == n.pitch) {
			-4.0
		} else {
			-1.5
		};
		// Join only close intervals with at most a small existing gap.
		// Repeated notes need a fresh attack. A written pause must still breathe.
		let join = self.voices == 1
			&& self.next.len() == 1
			&& next.is_some_and(|m| {
				let span = (m.start - n.start).0;
				let release = Tick((self.clip_start + n.start).0.saturating_add(n.length.0));
				(1..=7).contains(&m.pitch.abs_diff(n.pitch))
					&& n.length.0 >= span - span / 8
					&& self.clock.ms(self.clip_start + m.start) - self.clock.ms(release) <= 18.0
			});
		let gate = if join {
			0.96
		} else if closing {
			-0.85
		} else {
			-0.65
		};
		(
			if opening { 0.5 } else { 0.8 },
			accent + 0.35 * weight,
			gate,
		)
	}
}
