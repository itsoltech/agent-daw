//! A non-destructive MIDI pattern on an instrument track, before its instrument.
//! Timing is in quarter notes. The step index follows the song, including rests.

use crate::{ModelError, Track, TrackKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_STEPS: usize = 16;
pub const RATES: [(u8, &str); 6] = [
	(1, "1/4"),
	(2, "1/8"),
	(3, "1/8T"),
	(4, "1/16"),
	(6, "1/16T"),
	(8, "1/32"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArpMode {
	#[default]
	Up,
	Down,
	UpDown,
	AsPlayed,
	Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ArpStep {
	/// Percentage of the input velocity. Zero makes a rest.
	pub velocity: u8,
	/// Length in percent of this step, after swing.
	pub gate: u8,
	/// Semitones from the selected pitch.
	pub transpose: i8,
}

impl Default for ArpStep {
	fn default() -> Self {
		Self {
			velocity: 100,
			gate: 70,
			transpose: 0,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Arpeggiator {
	pub enabled: bool,
	pub mode: ArpMode,
	/// Steps per quarter note (1, 2, 3, 4, 6, 8).
	pub rate: u8,
	/// Number of octaves including the played one (1–4).
	pub octaves: u8,
	/// Delay of the second step of each pair, in percent of a straight step (0–75).
	pub swing: u8,
	/// 1–16 steps. The rhythm repeats independently from the pitch cycle.
	pub steps: Vec<ArpStep>,
}

impl Default for Arpeggiator {
	fn default() -> Self {
		Self {
			enabled: true,
			mode: ArpMode::Up,
			rate: 4,
			octaves: 1,
			swing: 0,
			steps: vec![ArpStep::default(); 8],
		}
	}
}

impl Arpeggiator {
	/// Absolute grid step and progress in that step, shared by playback and editor.
	pub fn position(&self, beat: f64) -> (u64, f64) {
		let grid = beat.max(0.0) * f64::from(self.rate);
		let pair = (grid * 0.5).floor() * 2.0;
		let split = 1.0 + f64::from(self.swing) * 0.01;
		let pos = grid - pair;
		let (step, fraction) = if pos < split {
			(pair as u64, pos / split)
		} else {
			(pair as u64 + 1, (pos - split) / (2.0 - split))
		};
		(step, fraction)
	}

	pub(crate) fn validate(&self, track: &Track) -> Result<(), ModelError> {
		if track.kind != TrackKind::Instrument {
			return Err(ModelError::InstrumentNotAllowed {
				track: track.id,
				kind: track.kind,
			});
		}
		if !RATES.iter().any(|(r, _)| *r == self.rate) {
			return Err(ModelError::invalid(
				"arpeggiator rate",
				self.rate,
				"use 1, 2, 3, 4, 6 or 8 steps per beat",
			));
		}
		if !(1..=4).contains(&self.octaves) {
			return Err(ModelError::invalid(
				"arpeggiator octaves",
				self.octaves,
				"expected 1–4",
			));
		}
		if self.swing > 75 {
			return Err(ModelError::invalid(
				"arpeggiator swing",
				self.swing,
				"expected 0–75%",
			));
		}
		if !(1..=MAX_STEPS).contains(&self.steps.len()) {
			return Err(ModelError::invalid(
				"arpeggiator steps",
				self.steps.len(),
				"expected 1–16 steps",
			));
		}
		for (i, s) in self.steps.iter().enumerate() {
			if s.velocity > 150
				|| !(1..=100).contains(&s.gate)
				|| !(-24..=24).contains(&s.transpose)
			{
				return Err(ModelError::invalid(
					"arpeggiator step",
					i + 1,
					"use velocity 0–150%, gate 1–100%, transpose −24 to 24 semitones",
				));
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Command, Document, Project};

	#[test]
	fn reversible_and_backward_compatible() {
		let t = Track::new("Pulse", TrackKind::Instrument);
		let id = t.id;
		let mut p = Project::new("Arp");
		p.tracks.push(t);
		let before = serde_json::to_string(&p).unwrap();
		assert!(!before.contains("arpeggiator"));
		let mut doc = Document::new(p);
		let old = doc.project().freeze_source(id);
		let edit = |settings| Command::SetArpeggiator {
			track: id,
			settings: Some(settings),
		};
		doc.execute(edit(Arpeggiator::default())).unwrap();
		assert_ne!(old, doc.project().freeze_source(id));
		let copy: Project =
			serde_json::from_str(&serde_json::to_string(doc.project()).unwrap()).unwrap();
		assert_eq!(
			copy.tracks[0].arpeggiator.as_deref(),
			Some(&Arpeggiator::default())
		);
		doc.undo().unwrap();
		assert_eq!(doc.project().freeze_source(id), old);
		assert!(doc.project().tracks[0].arpeggiator.is_none());
		doc.redo().unwrap();
		assert!(doc.project().tracks[0].arpeggiator.is_some());
	}

	#[test]
	fn rejects_invalid_patterns_and_noninstrument_tracks() {
		let t = Track::new("Synth", TrackKind::Instrument);
		for bad in [
			r#"{"rate":0}"#,
			r#"{"steps":[]}"#,
			r#"{"octaves":0}"#,
			r#"{"swing":76}"#,
			r#"{"steps":[{"gate":0}]}"#,
			r#"{"steps":[{"velocity":151}]}"#,
			r#"{"steps":[{"transpose":25}]}"#,
		] {
			let config: Arpeggiator = serde_json::from_str(bad).unwrap();
			assert!(config.validate(&t).is_err());
		}
		let arp = Arpeggiator::default();
		assert!(arp.validate(&Track::new("Bus", TrackKind::Bus)).is_err());
		assert!(
			Arpeggiator {
				steps: vec![ArpStep::default(); MAX_STEPS + 1],
				..arp
			}
			.validate(&t)
			.is_err()
		);
	}
}
