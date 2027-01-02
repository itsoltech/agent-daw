//! MIDI performance planning shared by the piano roll and the headless editor.
//! A plan is relative to one project snapshot. Audition and commit the same
//! patches; never build a second take by modifying the first take.
use std::collections::BTreeSet;

use cadenza_core::{ClipId, NoteId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Clip, Command, NotePatch, Project, Track};

mod engine;
mod expression;
#[cfg(test)]
mod expression_link_tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
	#[default]
	Natural,
	BoomBap,
	Tight,
	Bass,
	Keys,
	Guitar,
	Strings,
	Melody,
	Strumming,
	Winds,
	Bowing,
	PocketDrums,
	PocketKeys,
	PocketBass,
	PocketMelody,
	ClubDrums,
	SubBass,
	Pulse,
	Pads,
	Lead,
	Percussion,
}

impl Profile {
	pub const ALL: [Self; 21] = [
		Self::Natural,
		Self::BoomBap,
		Self::Tight,
		Self::Bass,
		Self::Keys,
		Self::Guitar,
		Self::Strings,
		Self::Melody,
		Self::Strumming,
		Self::Winds,
		Self::Bowing,
		Self::PocketDrums,
		Self::PocketKeys,
		Self::PocketBass,
		Self::PocketMelody,
		Self::ClubDrums,
		Self::SubBass,
		Self::Pulse,
		Self::Pads,
		Self::Lead,
		Self::Percussion,
	];

	/// Profiles sharing the same performance at the same song position.
	pub fn is_pocket(self) -> bool {
		matches!(
			self,
			Self::PocketDrums | Self::PocketKeys | Self::PocketBass | Self::PocketMelody
		)
	}

	/// Only drum profiles use GM note numbers and the dedicated kick/snare controls.
	pub fn is_drums(self) -> bool {
		matches!(self, Self::BoomBap | Self::PocketDrums | Self::ClubDrums)
	}

	pub fn id(self) -> &'static str {
		match self {
			Self::Natural => "natural",
			Self::BoomBap => "boom_bap",
			Self::Tight => "tight",
			Self::Bass => "bass",
			Self::Keys => "keys",
			Self::Guitar => "guitar",
			Self::Strings => "strings",
			Self::Melody => "melody",
			Self::Strumming => "strumming",
			Self::Winds => "winds",
			Self::Bowing => "bowing",
			Self::PocketDrums => "pocket_drums",
			Self::PocketKeys => "pocket_keys",
			Self::PocketBass => "pocket_bass",
			Self::PocketMelody => "pocket_melody",
			Self::ClubDrums => "club_drums",
			Self::SubBass => "sub_bass",
			Self::Pulse => "pulse",
			Self::Pads => "pads",
			Self::Lead => "lead",
			Self::Percussion => "percussion",
		}
	}
}

/// Fully resolved controls. Resolve a preset *before* applying any overrides.
/// The serialized form includes every control, so it can reproduce an audition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Settings {
	pub profile: Profile,
	pub seed: u64,
	/// Scales the complete effect, 0 (identity) to 1 (full).
	pub amount: f64,
	/// Maximum random onset displacement in milliseconds.
	pub timing_ms: f64,
	/// Maximum random velocity displacement in MIDI units.
	pub velocity: u8,
	/// Signed shift of the part in milliseconds.
	pub bias_ms: f64,
	/// Fraction of half a sixteenth, applied to straight odd sixteenths.
	pub swing: f64,
	/// Strength of the profile's accent pattern.
	pub accents: f64,
	/// Maximum length variation in percent.
	pub length_pct: f64,
	/// Total spread in milliseconds. Negative reverses the order (the first
	/// stroke of each phrase for Strumming).
	pub strum_ms: f64,
	/// Additional shift for GM snare hits in drum profiles.
	pub snare_ms: f64,
	pub protect_downbeat: bool,
	pub group_chords: bool,
	/// Reduce displacement on the metrical beat without quantizing notes.
	#[serde(default)]
	pub anchor: f64,
	/// Reduce additional displacement on notes already played off the grid.
	#[serde(default)]
	pub preserve: f64,
	/// Shape the dynamic contour between rests.
	#[serde(default)]
	pub phrase: f64,
	/// Add gentle curves to sustained notes without replacing written gestures.
	#[serde(default)]
	pub expression: f64,
}

impl Default for Settings {
	fn default() -> Self {
		Self::preset(Profile::Natural)
	}
}

impl Settings {
	/// Musical starting points, not instrument detection. A drum profile must
	/// be requested explicitly so GM drum numbers never affect pitched parts.
	pub fn preset(profile: Profile) -> Self {
		let base = Self {
			profile,
			seed: 7,
			amount: 1.0,
			timing_ms: 5.0,
			velocity: 4,
			bias_ms: 0.0,
			swing: 0.0,
			accents: 0.35,
			length_pct: 3.0,
			strum_ms: 0.0,
			snare_ms: 0.0,
			protect_downbeat: false,
			group_chords: true,
			anchor: 0.0,
			preserve: 0.0,
			phrase: 0.0,
			expression: 0.0,
		};
		match profile {
			Profile::Natural => base,
			Profile::ClubDrums => Self {
				timing_ms: 7.0,
				velocity: 7,
				length_pct: 0.0,
				accents: 0.7,
				snare_ms: 3.0,
				anchor: 0.42,
				preserve: 0.8,
				protect_downbeat: true,
				group_chords: false,
				..base
			},
			Profile::SubBass => Self {
				timing_ms: 4.0,
				velocity: 3,
				length_pct: 10.0,
				accents: 0.45,
				anchor: 0.95,
				preserve: 0.9,
				protect_downbeat: true,
				..base
			},
			Profile::Pulse => Self {
				timing_ms: 5.0,
				velocity: 6,
				length_pct: 14.0,
				accents: 0.65,
				anchor: 0.65,
				preserve: 0.75,
				phrase: 0.22,
				..base
			},
			Profile::Pads => Self {
				timing_ms: 9.0,
				velocity: 5,
				length_pct: 6.0,
				strum_ms: 15.0,
				accents: 0.6,
				anchor: 0.1,
				preserve: 0.7,
				phrase: 0.38,
				..base
			},
			Profile::Lead => Self {
				timing_ms: 8.0,
				velocity: 5,
				length_pct: 12.0,
				accents: 0.7,
				anchor: 0.24,
				preserve: 0.68,
				phrase: 0.5,
				group_chords: false,
				..base
			},
			Profile::Percussion => Self {
				timing_ms: 8.0,
				velocity: 7,
				length_pct: 8.0,
				accents: 0.7,
				anchor: 0.3,
				preserve: 0.8,
				phrase: 0.25,
				group_chords: false,
				..base
			},
			Profile::BoomBap => Self {
				timing_ms: 3.0,
				velocity: 5,
				swing: 0.22,
				accents: 0.8,
				length_pct: 0.0,
				snare_ms: 15.0,
				protect_downbeat: true,
				group_chords: false,
				..base
			},
			Profile::Tight => Self {
				timing_ms: 2.0,
				velocity: 2,
				accents: 0.15,
				length_pct: 0.0,
				..base
			},
			Profile::Bass => Self {
				timing_ms: 2.5,
				velocity: 3,
				bias_ms: 5.0,
				length_pct: 6.0,
				..base
			},
			Profile::Keys => Self {
				timing_ms: 6.0,
				velocity: 5,
				strum_ms: 8.0,
				accents: 0.5,
				..base
			},
			Profile::Guitar => Self {
				timing_ms: 4.0,
				velocity: 6,
				strum_ms: 28.0,
				accents: 0.55,
				length_pct: 7.0,
				..base
			},
			Profile::Strings => Self {
				timing_ms: 8.0,
				velocity: 3,
				strum_ms: 11.0,
				accents: 0.55,
				length_pct: 4.0,
				..base
			},
			Profile::Melody => Self {
				timing_ms: 7.0,
				velocity: 5,
				accents: 0.65,
				length_pct: 8.0,
				group_chords: false,
				..base
			},
			Profile::Strumming => Self {
				timing_ms: 4.0,
				velocity: 3,
				strum_ms: 32.0,
				accents: 0.8,
				length_pct: 12.0,
				..base
			},
			Profile::Winds => Self {
				timing_ms: 6.0,
				velocity: 3,
				accents: 0.8,
				length_pct: 18.0,
				..base
			},
			Profile::Bowing => Self {
				timing_ms: 5.0,
				velocity: 2,
				accents: 0.75,
				length_pct: 10.0,
				..base
			},
			Profile::PocketDrums => Self {
				timing_ms: 8.0,
				velocity: 8,
				accents: 0.8,
				length_pct: 0.0,
				snare_ms: 4.0,
				protect_downbeat: true,
				group_chords: false,
				..base
			},
			Profile::PocketKeys => Self {
				timing_ms: 10.0,
				velocity: 5,
				accents: 0.9,
				length_pct: 32.0,
				strum_ms: 18.0,
				..base
			},
			Profile::PocketBass => Self {
				timing_ms: 7.0,
				velocity: 4,
				accents: 0.8,
				length_pct: 40.0,
				..base
			},
			Profile::PocketMelody => Self {
				timing_ms: 10.0,
				velocity: 5,
				accents: 0.95,
				length_pct: 40.0,
				group_chords: false,
				..base
			},
		}
	}

	pub fn validate(&self) -> Result<(), String> {
		for (name, value, min, max) in [
			("amount", self.amount, 0.0, 1.0),
			("anchor", self.anchor, 0.0, 1.0),
			("preserve", self.preserve, 0.0, 1.0),
			("phrase", self.phrase, 0.0, 1.0),
			("expression", self.expression, 0.0, 1.0),
			("timing_ms", self.timing_ms, 0.0, 60.0),
			("velocity", f64::from(self.velocity), 0.0, 40.0),
			("bias_ms", self.bias_ms, -80.0, 80.0),
			("swing", self.swing, 0.0, 0.75),
			("accents", self.accents, 0.0, 1.0),
			("length_pct", self.length_pct, 0.0, 40.0),
			("strum_ms", self.strum_ms, -100.0, 100.0),
			("snare_ms", self.snare_ms, -50.0, 50.0),
		] {
			if !(min..=max).contains(&value) {
				return Err(format!("{name} must be in {min}..={max}"));
			}
		}
		Ok(())
	}
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Stats {
	pub selected: usize,
	pub changed: usize,
	pub constrained: usize,
	pub max_shift_ms: f64,
	pub rms_shift_ms: f64,
	pub rms_velocity: f64,
	pub max_velocity: f64,
	pub lengths_changed: usize,
	pub expression_changed: usize,
}

#[derive(Debug, Clone)]
pub struct Plan {
	pub patches: Vec<NotePatch>,
	pub stats: Stats,
}

impl Plan {
	pub fn command(&self, clip: ClipId) -> Option<Command> {
		(!self.patches.is_empty()).then(|| Command::UpdateNotes {
			clip,
			notes: self.patches.clone(),
		})
	}
}

fn rack_drums_enabled(d: &crate::Device) -> bool {
	let on = |key| d.params.get(key).is_some_and(|&x| x >= 0.5);
	d.params.get("drum_mute").is_some_and(|&x| x < 0.5)
		&& (on("drum_solo") || !["synth_solo", "ep_solo", "sample_solo"].into_iter().any(on))
}

/// Existing expressions and very short notes are filtered per voice in the planner.
/// A linked pattern must be safe to annotate on all its destinations.
pub fn can_add_expression(project: &Project, clip: &Clip, profile: Profile) -> bool {
	expression::supports(profile)
		&& project
			.tracks
			.iter()
			.filter(|t| {
				t.clips
					.iter()
					.any(|c| c.id == clip.id || (clip.link.is_some() && c.link == clip.link))
			})
			.all(|t| {
				!t.arpeggiator.as_ref().is_some_and(|a| a.enabled)
					&& t.instrument.as_ref().is_none_or(|d| match d.builtin_id() {
						Some("drum_machine" | "drum_designer" | "drum_sampler") => false,
						Some("instrument_rack") => !rack_drums_enabled(d),
						_ => true,
					})
			})
}

/// A frozen track plays cached audio, even when a linked MIDI copy changes.
pub fn frozen_track<'a>(project: &'a Project, clip: &Clip) -> Option<&'a Track> {
	project.tracks.iter().find(|t| {
		t.freeze.is_some()
			&& t.clips
				.iter()
				.any(|c| c.id == clip.id || (clip.link.is_some() && c.link == clip.link))
	})
}

/// Empty selection means all visible notes. Explicit filters that match
/// nothing must be handled by the caller before invoking this function.
pub fn plan(
	project: &Project,
	clip: ClipId,
	ids: &BTreeSet<NoteId>,
	settings: &Settings,
) -> Result<Plan, String> {
	settings.validate()?;
	engine::plan(project, clip, ids, settings)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn presets_round_trip_and_reject_invalid_controls() {
		for p in Profile::ALL {
			let settings = Settings::preset(p);
			settings.validate().unwrap();
			let json = serde_json::to_value(settings).unwrap();
			assert_eq!(json["profile"], p.id());
			assert_eq!(serde_json::from_value::<Settings>(json).unwrap(), settings);
		}
		for bad in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
			assert!(
				Settings {
					amount: bad,
					..Settings::default()
				}
				.validate()
				.is_err()
			);
		}
	}
}
