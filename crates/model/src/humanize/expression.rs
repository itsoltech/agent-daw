//! A single gentle swell for a sustained voice. Every curve starts and ends
//! at rest because the instruments keep the last values through the release.
use cadenza_core::Tick;

use super::{Profile, Settings};
use crate::{Note, NoteBendPoint, NotePatch, NoteValuePoint};

const STEP_MS: f64 = 24.0;
const MAX_STEPS: u32 = 32;

// Keep ensemble voices closer to pitch. Leave fixed-pitch, plucked,
// bass and rhythmic parts to the timing and velocity controls.
fn profile_depth(profile: Profile) -> f64 {
	match profile {
		Profile::Winds | Profile::Bowing | Profile::Lead => 1.0,
		Profile::Melody | Profile::PocketMelody => 0.8,
		Profile::Strings | Profile::Pads | Profile::Natural => 0.5,
		_ => 0.0,
	}
}

pub(super) fn supports(profile: Profile) -> bool {
	profile_depth(profile) > 0.0
}

// Shift the peak without moving either endpoint. Squaring the arch softens
// the first and last steps where the note meets the unmodified performance.
fn swell(t: f64, skew: f64) -> f64 {
	let x = t + skew * t * (1.0 - t);
	let arch = 4.0 * x * (1.0 - x);
	arch * arch
}

/// `gate` and `duration_ms` describe the audible part after timing and gate edits.
pub(super) fn inflect(
	note: &Note,
	gate: Tick,
	duration_ms: f64,
	settings: &Settings,
	seed: u64,
	patch: &mut NotePatch,
) -> bool {
	let strength = settings.expression * settings.amount * profile_depth(settings.profile);
	if !(strength > 0.0 && strength <= 1.0)
		|| !duration_ms.is_finite()
		|| duration_ms < 300.0
		|| note.velocity <= 0.0
		|| patch.velocity.is_some_and(|v| v <= 0.0)
		|| !note.bend.is_empty()
		|| !note.pressure.is_empty()
		|| !note.timbre.is_empty()
		|| patch.bend.is_some()
		|| patch.pressure.is_some()
		|| patch.timbre.is_some()
	{
		return false;
	}

	// The engine holds each point until the next. Bound both the step size
	// on shorter notes and the number of events on a multi-bar sustain.
	let steps = ((duration_ms / STEP_MS).ceil() as u32).clamp(16, MAX_STEPS);
	let gate = gate.min(patch.length.unwrap_or(note.length));
	if gate.0 <= i64::from(steps) {
		return false;
	}
	let unit = |shift: u32| f64::from((seed >> shift) as u16) / f64::from(u16::MAX);
	let sustain = (duration_ms / (STEP_MS * f64::from(MAX_STEPS))).min(1.0);
	let gain = strength * sustain * (0.65 + 0.35 * unit(0));
	let skew = 0.5 * (unit(16) - 0.5);
	let direction = if seed >> 63 == 0 { 1.0 } else { -1.0 };
	let pitch = direction * (0.015 + 0.015 * unit(32));

	let mut bend = Vec::with_capacity(steps as usize + 1);
	let mut pressure = Vec::with_capacity(steps as usize + 1);
	let mut timbre = Vec::with_capacity(steps as usize + 1);
	for i in 0..=steps {
		// Note-relative ticks strictly inside the gate, even for long linked clips.
		let tick = Tick((i128::from(gate.0 - 1) * i128::from(i) / i128::from(steps)) as i64);
		let t = f64::from(i) / f64::from(steps);
		// Brightness leads pressure slightly and the pitch follows. Built-in
		// filters add 24 * pressure + 48 * (timbre - 0.5) semitones, so even
		// at full depth the combined lift stays below 1.3 semitones.
		timbre.push(NoteValuePoint {
			tick,
			value: (0.5 + 0.010 * gain * swell(t, skew + 0.15)) as f32,
		});
		pressure.push(NoteValuePoint {
			tick,
			value: (0.032 * gain * swell(t, skew)) as f32,
		});
		bend.push(NoteBendPoint {
			tick,
			semitones: (pitch * gain * swell(t, skew - 0.15)) as f32,
		});
	}
	patch.bend = Some(bend);
	patch.pressure = Some(pressure);
	patch.timbre = Some(timbre);
	true
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::PPQ;

	fn patch(note: &Note) -> NotePatch {
		NotePatch {
			id: note.id,
			pitch: None,
			start: Some(Tick(24)),
			length: None,
			velocity: Some(0.7),
			bend: None,
			pressure: None,
			timbre: None,
		}
	}

	fn enabled(profile: Profile) -> Settings {
		Settings {
			expression: 1.0,
			..Settings::preset(profile)
		}
	}

	#[test]
	fn presets_and_rhythmic_parts_keep_the_original_performance() {
		let note = Note::new(60, Tick::ZERO, Tick(PPQ), 0.6);
		let mut p = patch(&note);
		for profile in Profile::ALL {
			let s = Settings::preset(profile);
			assert!(!inflect(&note, note.length, 500.0, &s, 7, &mut p));
			let s = enabled(profile);
			assert_eq!(
				inflect(&note, note.length, 500.0, &s, 7, &mut patch(&note)),
				supports(profile),
				"{profile:?}"
			);
		}
		for profile in [
			Profile::BoomBap,
			Profile::PocketDrums,
			Profile::ClubDrums,
			Profile::SubBass,
			Profile::Pulse,
			Profile::Percussion,
			Profile::Keys,
			Profile::Strumming,
		] {
			assert!(!supports(profile));
		}
		let mut s = enabled(Profile::Lead);
		for (gate, ms) in [(0, 500.0), (12, 500.0), (PPQ, 299.0), (PPQ, f64::NAN)] {
			assert!(!inflect(&note, Tick(gate), ms, &s, 7, &mut p));
		}
		s.amount = 0.0;
		assert!(!inflect(&note, note.length, 500.0, &s, 7, &mut p));
		assert_eq!(p, patch(&note));
	}

	#[test]
	fn even_one_written_curve_protects_the_entire_note() {
		let s = enabled(Profile::Winds);
		let mut note = Note::new(60, Tick::ZERO, Tick(PPQ), 0.6);
		let skip = |note: &Note, mut p: NotePatch| {
			let original = p.clone();
			assert!(!inflect(note, note.length, 500.0, &s, 7, &mut p));
			assert_eq!(p, original);
		};
		let point = NoteValuePoint {
			tick: Tick(12),
			value: 0.8,
		};
		skip(
			&note,
			NotePatch {
				pressure: Some(vec![point]),
				..patch(&note)
			},
		);
		note.pressure.push(point);
		skip(&note, patch(&note));
		note.pressure.clear();
		note.timbre.push(point);
		skip(&note, patch(&note));
		note.timbre.clear();
		note.bend.push(NoteBendPoint {
			tick: Tick(12),
			semitones: 0.1,
		});
		skip(&note, patch(&note));
		note.bend.clear();
		note.velocity = 0.0;
		skip(&note, patch(&note));
	}

	#[test]
	fn held_steps_are_subtle_and_return_to_rest_inside_the_final_gate() {
		let note = Note::new(60, Tick::ZERO, Tick(PPQ), 0.6);
		let s = enabled(Profile::Bowing);
		for (gate, ms) in [
			(96, 300.0),
			(PPQ, 500.0),
			(4 * PPQ, 2_000.0),
			(i64::MAX, 1e16),
		] {
			for seed in [0, u64::MAX, 0x0000_ffff_0000_ffff] {
				let mut p = patch(&note);
				p.length = Some(Tick(gate.max(PPQ)));
				assert!(inflect(&note, Tick(gate), ms, &s, seed, &mut p));
				let b = p.bend.unwrap();
				let pressure = p.pressure.unwrap();
				let timbre = p.timbre.unwrap();
				assert_eq!(b.len(), pressure.len());
				assert_eq!(b.len(), timbre.len());
				assert!(b.len() <= 33);
				assert_eq!(b[0].tick, Tick::ZERO);
				assert_eq!(b.last().unwrap().tick, Tick(gate - 1));
				assert!(b.windows(2).all(|w| w[0].tick < w[1].tick));
				let mut last = (0.0, 0.0);
				for (i, bend) in b.iter().enumerate() {
					assert_eq!(bend.tick, pressure[i].tick);
					assert_eq!(bend.tick, timbre[i].tick);
					let cutoff = 24.0 * pressure[i].value + 48.0 * (timbre[i].value - 0.5);
					assert!((0.0..1.3).contains(&cutoff));
					assert!(bend.semitones.abs() <= 0.03);
					assert!((bend.semitones - last.0).abs() < 0.004);
					assert!((cutoff - last.1).abs() < 0.16);
					if i == 0 || i + 1 == b.len() {
						assert_eq!(
							(bend.semitones, pressure[i].value, timbre[i].value),
							(0.0, 0.0, 0.5)
						);
					}
					last = (bend.semitones, cutoff);
				}
			}
		}
	}

	#[test]
	fn repeatable_curves_scale_around_their_resting_values() {
		let note = Note::new(72, Tick(42), Tick(2 * PPQ), 0.8);
		let take = |seed, expression, amount| {
			let s = Settings {
				expression,
				amount,
				..Settings::preset(Profile::Pads)
			};
			let mut p = patch(&note);
			assert!(inflect(&note, note.length, 1000.0, &s, seed, &mut p));
			p
		};
		let full = take(7, 1.0, 1.0);
		assert_eq!(full, take(7, 1.0, 1.0));
		assert_ne!(full, take(u64::MAX, 1.0, 1.0));
		let soft = take(7, 0.5, 0.5);
		let middle = |p: &NotePatch| {
			let i = p.bend.as_ref().unwrap().len() / 2;
			[
				p.bend.as_ref().unwrap()[i].semitones,
				p.pressure.as_ref().unwrap()[i].value,
				p.timbre.as_ref().unwrap()[i].value - 0.5,
			]
		};
		for (a, b) in middle(&full).into_iter().zip(middle(&soft)) {
			assert!(a > 0.0 && (b - a * 0.25).abs() < f32::EPSILON);
		}
	}
}
