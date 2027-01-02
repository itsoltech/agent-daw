//! Shared, metered performance for the four Pocket profiles. All choices come
//! from the original song coordinates and seed, never a clip-local counter,
//! selection, note UUID or another variant's edits.

use cadenza_core::{BarInfo, Meter, PPQ, Tick};

use super::{Clock, Edit, Profile, Settings, draw, mix, refine, visibility_boundaries};
use crate::{Clip, Note, Project};

// A recurring subdivision motif, a different inflection on each of four bars,
// and a little variation on the repeat. The third bar pushes into the last
// response. Classifying the nearest subdivision never quantizes the source.
struct Pulse {
	key: u64,
	bar: usize,
	down: bool,
	beat: bool,
	offbeat: bool,
	middle: bool,
	late: bool,
	motion: f64,
	energy: f64,
}

impl Pulse {
	fn new(seed: u64, bar: BarInfo, phase: i64) -> Self {
		let ts = bar.signature;
		let unit = bar.beat_length().0;
		let compound = ts.denominator >= 8 && ts.numerator >= 6 && ts.numerator.is_multiple_of(3);
		let beat = if compound { 3 * unit } else { unit };
		let step = (PPQ / 4).min(unit);
		let slot = ((phase + step / 2) / step).min((bar.length.0 - 1) / step);
		let index = bar.index as u64;
		let part = (index % 4) as usize;
		let meter = (u64::from(ts.numerator) << 32) | u64::from(ts.denominator);
		let phrase = mix(seed ^ mix(meter) ^ mix(index / 4));
		let motif = mix(phrase ^ mix(slot as u64));
		let key = mix(motif ^ mix(index) ^ 0x726f_6c65);
		let late = slot * step * 2 >= bar.length.0;
		let breath = [0.0, 0.4, -0.44, 0.08][part];
		let answer = if late { -0.45 * breath } else { breath };
		Self {
			key,
			bar: part,
			down: slot == 0,
			beat: (slot * step) % beat == 0,
			offbeat: slot % 2 != 0,
			middle: slot * step * 2 == bar.length.0,
			late,
			motion: answer + 0.36 * draw(motif, 1) + 0.2 * draw(key, 2),
			energy: [0.12, -0.64, 0.76, -0.16][part] + 0.32 * draw(motif, 3) + 0.27 * draw(key, 4),
		}
	}

	fn weight(&self) -> f64 {
		if self.down {
			1.0
		} else if self.beat {
			0.55
		} else if self.offbeat {
			-0.85
		} else {
			-0.45
		}
	}

	// A roll already in the performance retains its finger order and spacing
	// ratios. Vary its width around the existing span instead of adding a
	// second strum. For block chords let the reply lead with the top note.
	fn spread(&self, strum: f64, rank: f64, offset: f64, span: f64) -> f64 {
		if strum == 0.0 {
			return 0.0;
		}
		let amount = strum.abs();
		if span > 0.0 {
			let shape = [-0.32, 0.36, -0.68, -0.09][self.bar] + 0.24 * draw(self.key, 6);
			let delta = (shape * amount).clamp(-0.75 * span, 0.75 * span);
			let fraction = offset / span;
			// A small negative setting should reverse continuously, not flip
			// every finger by the full width when the control crosses zero.
			let reverse = (-strum / span * 2.0).clamp(0.0, 1.0);
			return (fraction + reverse * (1.0 - 2.0 * fraction)) * (span + delta) - offset;
		}
		let reverse = (self.late && self.bar.is_multiple_of(2)) ^ (strum < 0.0);
		let finger = if reverse { 1.0 - rank } else { rank };
		let shape = finger + 0.66 * draw(self.key, 7) * finger * (1.0 - finger);
		amount * shape * (0.76 + 0.24 * draw(self.key, 8))
	}
}

// A roll must contain at least three different held pitches. Use the first
// onset as the anchor, so a sequence of small gaps never absorbs a whole run.
// Chords on one exact tick are always processed together.
fn group_end(notes: &[Note], clip: &Clip, edge: i64, roll: bool, clock: &Clock) -> usize {
	let first = notes[0].start;
	let simultaneous = notes.iter().take_while(|n| n.start == first).count();
	if !roll || simultaneous == notes.len() {
		return simultaneous;
	}
	let mut pitches = 0u128;
	let mut release = i64::MAX;
	let mut end = 0;
	let first_ms = clock.ms(clip.start + first);
	for onset in notes.chunk_by(|a, b| a.start == b.start) {
		let at = onset[0].start;
		let span = (at - first).0;
		if at.0 >= edge || span > PPQ / 12 || clock.ms(clip.start + at) - first_ms > 45.0 {
			break;
		}
		for n in onset {
			let bit = 1u128 << n.pitch;
			if pitches & bit != 0 {
				return simultaneous;
			}
			pitches |= bit;
			release = release.min(n.start.0.saturating_add(n.length.0));
		}
		if release - at.0 < span.max(PPQ / 16) {
			break;
		}
		end += onset.len();
	}
	if end >= 3 { end } else { simultaneous }
}

// Reserve a tick between successive attacks in a protected roll. Work back
// from the rightmost limit so a fixed finger or expression gate cannot be
// overtaken. Simultaneous fingers share their slot.
fn reserve_roll(edits: &mut [Edit], mut ceiling: i64) {
	for attack in edits.chunk_by_mut(|a, b| a.start == b.start).rev() {
		let mut latest = ceiling;
		for e in attack {
			e.max_start = e.max_start.min(ceiling);
			latest = latest.min(if e.selected { e.max_start } else { e.start });
		}
		ceiling = latest - 1;
	}
}

// A GM key on a bass or keyboard track is not evidence of a kick. Only use
// drum instruments and active drum layers of a Rack. Inspect the MIDI in the
// source project, never a preview or a rendered audio file.
fn kick_map(project: &Project, clip: &Clip) -> Vec<Tick> {
	let mut kicks = Vec::new();
	let from = Tick(clip.start.0.saturating_sub(PPQ));
	let to = Tick(clip.end().0.saturating_add(PPQ));
	for track in &project.tracks {
		let Some(device) = track.instrument.as_ref() else {
			continue;
		};
		if device.bypass || track.channel.mute {
			continue;
		}
		let rack = match device.builtin_id() {
			Some("drum_machine" | "drum_designer" | "drum_sampler") => false,
			Some("instrument_rack") if super::super::rack_drums_enabled(device) => true,
			_ => continue,
		};
		if track.folder.is_some()
			&& project
				.folders_of(track.id)
				.iter()
				.any(|id| project.track(*id).is_some_and(|folder| folder.channel.mute))
		{
			continue;
		}
		let param = |name: &str, default| device.params.get(name).copied().unwrap_or(default);
		let shift = param("drum_shift", 0.0).clamp(-24.0, 24.0).round() as i32;
		let keys = param("drum_key_low", 0.0).round()..=param("drum_key_high", 127.0).round();
		let velocities = param("drum_vel_low", 0.0)..=param("drum_vel_high", 1.0);
		for c in &track.clips {
			if !c.sounds()
				|| c.id == clip.id
				|| !c.is_midi()
				|| c.start > to
				|| c.start.0.saturating_add(c.length.0) <= from.0
			{
				continue;
			}
			let notes = c.notes();
			let i = notes.partition_point(|n| n.start < from - c.start);
			for n in &notes[i..] {
				if n.start >= c.length || n.start > to - c.start {
					break;
				}
				if n.velocity <= 0.0
					|| (rack
						&& (!keys.contains(&f32::from(n.pitch))
							|| !velocities.contains(&n.velocity)))
				{
					continue;
				}
				let pitch = i32::from(n.pitch) + if rack { shift } else { 0 };
				if matches!(pitch, 35 | 36) {
					kicks.push(c.start + n.start);
				}
			}
		}
	}
	kicks.sort_unstable();
	kicks.dedup();
	kicks
}

// Distances in milliseconds, even across a tempo change.
fn nearest_kick(kicks: &[Tick], clock: &Clock, at: Tick) -> Option<f64> {
	let i = kicks.partition_point(|&k| k < at);
	let ms = clock.ms(at);
	kicks[i.saturating_sub(1)..(i + 1).min(kicks.len())]
		.iter()
		.map(|&k| clock.ms(k) - ms)
		.min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

struct Gesture {
	// Signed fractions of the timing and gate controls. Accent is in MIDI units.
	timing: f64,
	accent: f64,
	gate: f64,
}

impl Pulse {
	fn drums(&self, note: &Note) -> Gesture {
		let weight = self.weight();
		let energy = self.energy;
		let response = if self.late { 1.0 } else { -1.0 };
		let (timing, accent, gate) = match note.pitch {
			35 | 36 => (0.65 * self.motion, 4.0 * weight + 5.5 * energy - 3.0, -0.15),
			38 | 40 if note.velocity < 0.5 => {
				// Soft answers are most audible in the spaces between strong bars.
				(-0.72 - 0.65 * energy, 2.0 - 8.0 * energy, -0.6)
			}
			38 | 40 => {
				// Trade emphasis between backbeats, leaning into the late
				// reply instead of driving both loud hits toward the ceiling.
				let backbeat = if self.bar.is_multiple_of(2) {
					-response
				} else {
					response
				};
				(
					0.65 * self.motion - 0.28 * backbeat,
					6.0 * backbeat + 4.0 * response + 2.5 * energy - 1.0,
					-0.1,
				)
			}
			42 | 44 | 46 => {
				let ghost = note.velocity < 0.26;
				let accent = if ghost {
					-3.0 + 5.0 * energy
				} else if note.pitch == 46 {
					14.0 - 7.0 * energy
				} else {
					// Resist adding a second full accent to an already-played hat.
					let target = if self.down || (self.beat && self.middle) {
						88.0
					} else if self.beat {
						74.0
					} else if self.offbeat {
						34.0
					} else {
						44.0
					};
					((target - f64::from(note.velocity) * 127.0) * 0.48).clamp(-19.0, 14.0)
						+ energy * 6.0 - if self.late && self.bar == 3 { 7.0 } else { 0.0 }
				};
				(
					self.motion + 0.31 * draw(self.key, 11),
					accent,
					if note.pitch == 46 { 0.36 } else { -0.52 },
				)
			}
			_ => (self.motion, 6.0 * energy + 4.0 * weight - 3.0, -0.35),
		};
		Gesture {
			timing,
			accent,
			gate,
		}
	}

	fn keys(&self, rank: f64, chord: bool) -> Gesture {
		let top = chord && rank == 1.0;
		let inner = chord && rank > 0.0 && !top;
		let voice = if top {
			13.0
		} else if inner {
			-10.0
		} else {
			-4.0
		};
		let ring = [-0.1, 0.26, -0.21, 0.45][self.bar];
		let gate = if self.late {
			-0.9 + rank * 0.7
		} else {
			ring + (rank - 0.5) * 0.59
		};
		Gesture {
			timing: self.motion
				+ if self.late {
					0.27 * draw(self.key, 12)
				} else {
					0.0
				},
			accent: voice + self.energy * 6.0 - if self.late { 3.0 } else { 0.0 },
			gate,
		}
	}

	fn bass(
		&self,
		at: Tick,
		n: &Note,
		next: Option<&Note>,
		kicks: &[Tick],
		clock: &Clock,
	) -> Gesture {
		let kick = nearest_kick(kicks, clock, at).filter(|delta| delta.abs() <= 50.0);
		// Lean towards a nearby kick without quantizing the bass onto it or
		// adding another offset to an already delayed entrance.
		let timing = if let Some(distance) = kick {
			0.53 * self.motion + (distance / 50.0).clamp(-0.55, 0.55)
		} else {
			self.motion
		};
		let pickup = next.is_some_and(|m| (m.start - n.start).0 <= PPQ / 2);
		let short = n.length.0 < PPQ / 2;
		let gate = if pickup {
			-0.8 - self.energy * 0.22
		} else if short {
			-0.42 + self.energy * 0.14
		} else if self.down {
			0.24 * self.energy
		} else {
			-0.28 + self.energy * 0.43
		};
		Gesture {
			timing,
			accent: 6.5 * self.energy
				+ if pickup {
					-7.0
				} else if self.down {
					1.0
				} else if kick.is_some() {
					2.0
				} else {
					-4.0
				},
			gate,
		}
	}

	// Give the kick nearest the original release some space, including after
	// the timing draw. Do not cut a held bass at the first kick it spans.
	// Normalize at full Length (40%) so reducing Length fades out this rule.
	fn bass_limit(
		&self,
		at: Tick,
		moved: Tick,
		length: Tick,
		kicks: &[Tick],
		clock: &Clock,
	) -> f64 {
		let end = Tick(at.0.saturating_add(length.0));
		if let Some(distance) = nearest_kick(kicks, clock, end) {
			let kick_ms = clock.ms(end) + distance;
			if distance.abs() < 90.0 && kick_ms - clock.ms(at) > 50.0 {
				let gap = 35.0 - 9.0 * self.energy;
				let target = clock.tick(kick_ms - gap);
				return ((target - moved.0) as f64 / length.0 as f64 - 1.0) / 0.4;
			}
		}
		1.0
	}

	fn melody(&self, n: &Note, previous: Option<&Note>, next: Option<&Note>) -> Gesture {
		let connected =
			|a: &Note, b: &Note| (b.start - a.start).0 <= a.length.0.saturating_add(PPQ / 2);
		let opening = previous.is_none_or(|a| !connected(a, n));
		let closing = next.is_none_or(|b| !connected(n, b));
		let peak =
			previous.is_some_and(|a| n.pitch > a.pitch) && next.is_some_and(|b| n.pitch > b.pitch);
		let (accent, gate) = if closing && !opening {
			(-15.0, 0.83)
		} else if peak {
			(10.0, -0.32)
		} else if opening {
			(5.0, -0.58)
		} else {
			(-3.0, -0.24)
		};
		Gesture {
			timing: self.motion + if closing { 0.28 } else { -0.16 },
			accent: accent + 7.0 * self.energy + self.weight() * 2.0,
			gate: gate + 0.15 * self.energy,
		}
	}
}

// Reuse the ordinary plan's safety bounds. Adjacent onsets cannot cross, except
// that the fingers of one recognized keyboard roll may exchange places.
pub(super) fn position(
	project: &Project,
	clip: &Clip,
	notes: &[Note],
	edits: &mut [Edit],
	s: &Settings,
	clock: &Clock,
) {
	let kicks = if s.profile == Profile::PocketBass {
		kick_map(project, clip)
	} else {
		Vec::new()
	};
	let edges = visibility_boundaries(project, clip);
	let mut earliest = [0; 128];
	let mut floor = 0;
	let meter = project.meter();
	let mut changes = meter.change_ticks().peekable();
	let (mut section_bar, mut section, mut signature) = (0, Tick::ZERO, meter.first());

	let mut i = 0;
	while i < notes.len() {
		let first = &notes[i];
		let at = clip.start + first.start;
		while let Some(change) = changes.next_if(|(_, tick, _)| *tick <= at) {
			(section_bar, section, signature) = change;
		}
		let mut bar = Meter::new(signature, &[]).bar_at(at - section);
		bar.index += i64::from(section_bar);
		let phase = (at - section - bar.start).0;
		let pulse = Pulse::new(s.seed, bar, phase);
		let b = edges.partition_point(|&edge| edge <= first.start.0);
		let keys = s.profile == Profile::PocketKeys;
		let bar_end = first.start.0.saturating_add(bar.length.0 - phase);
		let j = i + group_end(
			&notes[i..],
			clip,
			edges[b].min(bar_end),
			keys && s.group_chords,
			clock,
		);
		let chord = &notes[i..j];
		let next = notes.get(j);
		let previous = i.checked_sub(1).map(|p| &notes[p]);
		let start_ms = clock.ms(at);
		let span = clock.ms(clip.start + notes[j - 1].start) - start_ms;
		let pitches = chord.iter().fold(0u128, |bits, n| bits | 1u128 << n.pitch);
		let voices = pitches.count_ones();
		let mut lo = floor.max(edges[b - 1]);
		let mut hi = next.map_or(edges[b], |n| edges[b].min(n.start.0)) - 1;
		if s.group_chords && span == 0.0 {
			for (n, e) in chord.iter().zip(&edits[i..j]) {
				if e.selected {
					lo = lo.max(if e.overlap {
						n.start.0
					} else {
						earliest[n.pitch as usize]
					});
					hi = hi.min(e.max_start);
				}
			}
		}

		// A roll shares one timing gesture. Use the strongest protection
		// anywhere in it, including an unselected finger landing on a beat.
		let mut protection_phase = phase;
		let mut keep_order = false;
		if span > 0.0 && (s.anchor > 0.0 || s.preserve > 0.0) {
			let mut strongest = 0.0;
			for n in chord {
				let at = phase + (n.start - first.start).0;
				let strength = refine::protection(s, bar, at);
				if strength > strongest {
					strongest = strength;
					protection_phase = at;
				}
			}
			keep_order = strongest > 0.0 && s.strum_ms >= 0.0;
			if keep_order {
				reserve_roll(&mut edits[i..j], hi);
			}
		}

		// Leave played, rolled and swung attacks on their existing groove.
		let swing = if phase % (PPQ / 2) == PPQ / 4 && span == 0.0 {
			s.swing * s.amount * (PPQ / 8) as f64
		} else {
			0.0
		};
		let base = clock.shifted_ms(at, swing);
		let mut attack = first.start;
		for (n, e) in chord.iter().zip(&mut edits[i..j]) {
			if keep_order && n.start != attack {
				lo = lo.max(floor);
				attack = n.start;
			}
			let pitch = n.pitch as usize;
			if e.selected {
				let rank = (pitches & ((1u128 << n.pitch) - 1)).count_ones();
				let rank = f64::from(rank) / f64::from((voices - 1).max(1));
				let gesture = match s.profile {
					Profile::PocketDrums => pulse.drums(n),
					Profile::PocketKeys => pulse.keys(rank, voices > 1),
					Profile::PocketBass => pulse.bass(at, n, next, &kicks, clock),
					Profile::PocketMelody => pulse.melody(n, previous, next),
					_ => unreachable!("only Pocket profiles use this planner"),
				};
				let random = mix(pulse.key ^ mix(at.0 as u64) ^ u64::from(n.pitch));
				let kick = s.profile == Profile::PocketDrums && matches!(n.pitch, 35 | 36);
				if !(kick && s.protect_downbeat && phase == 0) {
					let min = if e.overlap {
						n.start.0
					} else {
						lo.max(earliest[pitch])
					};
					let max = hi.min(e.max_start);
					let noise = if s.group_chords { pulse.key } else { random };
					let motion = if s.group_chords && voices > 1 && !keys {
						pulse.motion
					} else {
						gesture.timing
					};
					let timing = (motion + 0.52 * draw(noise, 17)).clamp(-1.0, 1.0);
					let snare = if s.profile == Profile::PocketDrums && matches!(n.pitch, 38 | 40) {
						s.snare_ms
					} else {
						0.0
					};
					let offset = clock.ms(clip.start + n.start) - start_ms;
					let mut ms =
						base + offset + s.amount * (s.bias_ms + snare + s.timing_ms * timing);
					if voices > 1 && s.strum_ms != 0.0 {
						if span == 0.0 {
							let lower = clock.ms(clip.start + Tick(min));
							e.constrained |= ms < lower;
							ms = ms.max(lower);
						}
						ms += s.amount
							* if keys {
								pulse.spread(s.strum_ms, rank, offset, span)
							} else {
								s.strum_ms.abs() * if s.strum_ms < 0.0 { 1.0 - rank } else { rank }
							};
					}
					let wanted = clock.tick(ms).saturating_sub(clip.start.0);
					let wanted =
						refine::protected_start(s, bar, protection_phase, n.start.0, wanted);
					e.start = wanted.clamp(min, max);
					e.constrained |= e.start != wanted;
				}

				let velocity =
					s.accents * gesture.accent + f64::from(s.velocity) * draw(random, 18);
				e.velocity_delta(n, s, velocity);
				let mut gate = gesture.gate + 0.22 * draw(random, 19);
				if !kicks.is_empty() {
					gate = gate.min(pulse.bass_limit(
						at,
						clip.start + Tick(e.start),
						n.length,
						&kicks,
						clock,
					));
				}
				e.vary_length(n, s, gate.clamp(-1.0, 1.0));
			}
			earliest[pitch] = earliest[pitch].max(e.start.saturating_add(e.min_length()));
			floor = floor.max(e.start + 1);
		}
		i = j;
	}
}
