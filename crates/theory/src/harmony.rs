//! Chord readings from simultaneous notes. Given a key, prefer complete
//! voicings, use the bass to break ties and keep competing interpretations.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use cadenza_core::{PPQ, Tick};
use serde::Serialize;

use crate::{Chord, PitchClass, Scale, ScaleKind};

#[derive(Debug, Clone, Copy)]
pub struct TimedPitch {
	pub start: Tick,
	pub end: Tick,
	pub pitch: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reading {
	pub chord: String,
	pub roman: String,
	pub function: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Segment {
	pub start_beat: f64,
	pub end_beat: f64,
	pub bass: String,
	pub pitch_classes: Vec<String>,
	#[serde(flatten)]
	pub reading: Option<Reading>,
	pub alternatives: Vec<Reading>,
	pub evidence: &'static str,
	pub ambiguous: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub resolves_to: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub resolution_of: Option<String>,
}

struct Shape {
	suffix: &'static str,
	intervals: u16,
}

// Use the chord parser's spellings and interval definitions as the sole
// vocabulary. A template is a 12-bit pitch-class mask relative to its root.
static SHAPES: LazyLock<Vec<Shape>> = LazyLock::new(|| {
	[
		"", "m", "dim", "aug", "7", "maj7", "m7", "m7b5", "dim7", "6", "m6", "sus2", "sus4",
		"7sus4", "add9", "9", "maj9", "m9", "mmaj7",
	]
	.into_iter()
	.map(|suffix| {
		let chord = Chord::parse(&format!("C{suffix}")).expect("known chord quality");
		Shape {
			suffix,
			intervals: chord
				.pitch_classes()
				.iter()
				.fold(0, |mask, pc| mask | 1 << pc.0),
		}
	})
	.collect()
});

#[derive(Clone, Copy)]
struct Candidate {
	root: u8,
	suffix: &'static str,
	missing: u32,
	extra: u32,
	in_key: bool,
	in_parallel: bool,
}

impl Candidate {
	fn degree(self, key: Scale) -> String {
		let mut degree = key.degree_of(self.root);
		let mut accidental = "";
		if degree.is_none() {
			if key.kind == ScaleKind::NaturalMinor && self.in_parallel {
				degree = key.degree_of(self.root + 11);
				accidental = "#";
			} else {
				degree = key.degree_of(self.root + 1);
				accidental = "b";
			}
		}
		let numeral = ["I", "II", "III", "IV", "V", "VI", "VII"];
		let mut name = degree
			.and_then(|n| numeral.get(n as usize - 1))
			.copied()
			.unwrap_or("?")
			.to_owned();
		if self.suffix.starts_with("dim")
			|| self.suffix.starts_with('m') && !self.suffix.starts_with("maj")
		{
			name.make_ascii_lowercase();
		}
		format!("{accidental}{name}")
	}

	fn reading(self, key: Scale) -> Reading {
		let suffix = match self.suffix {
			"m" => "",
			"m7" => "7",
			"m9" => "9",
			"m6" => "6",
			"mmaj7" => "maj7",
			other => other,
		};
		let function = match key.degree_of(self.root) {
			Some(5) if matches!(self.suffix, "" | "7" | "9") => "dominant",
			_ if !self.in_key && self.in_parallel => "borrowed",
			_ if !self.in_key => "chromatic",
			Some(1) => "tonic",
			Some(2 | 4) => "predominant",
			Some(5 | 7) => "dominant",
			Some(3 | 6) => "tonic_substitute",
			_ => "uncertain",
		};
		let degree = self.degree(key);
		let root = if degree.starts_with('b') {
			PitchClass(self.root).flat_name()
		} else {
			name(self.root, key)
		};
		Reading {
			chord: format!("{root}{}", self.suffix),
			roman: format!("{degree}{suffix}"),
			function,
		}
	}
}

fn name(pc: u8, key: Scale) -> &'static str {
	let flat = matches!(key.root.0, 1 | 3 | 5 | 8 | 10)
		|| (key.kind.intervals()[2] == 3 && matches!(key.root.0, 0 | 2 | 7));
	PitchClass(pc).name(flat)
}

fn scale_mask(scale: Scale) -> u16 {
	(0..12u8)
		.filter(|pc| scale.contains(*pc))
		.fold(0u16, |m, pc| m | 1 << pc)
}

fn candidates(mask: u16, bass: u8, scale: u16, parallel: u16) -> Vec<Candidate> {
	let mut found = Vec::new();
	if mask.count_ones() < 2 {
		return found;
	}
	for root in 0..12u8 {
		if mask & (1 << root) == 0 {
			continue;
		}
		for shape in SHAPES.iter() {
			let chord = ((shape.intervals << root) | (shape.intervals >> (12 - root))) & 0xfff;
			let extra = (mask & !chord).count_ones();
			let missing = (chord & !mask).count_ones();
			if extra + missing <= 1 {
				found.push(Candidate {
					root,
					suffix: shape.suffix,
					missing,
					extra,
					in_key: chord & !scale == 0,
					in_parallel: chord & !parallel == 0,
				});
			}
		}
	}
	found.sort_by_key(|c| (c.extra + c.missing, c.root != bass, !c.in_key));
	found
}

struct Span {
	start: Tick,
	end: Tick,
	mask: u16,
	bass: u8,
}

fn spans(notes: &[TimedPitch]) -> Vec<Span> {
	let mut events = Vec::with_capacity(notes.len() * 2);
	for n in notes.iter().filter(|n| n.end > n.start) {
		events.push((n.start, n.pitch, true));
		events.push((n.end, n.pitch, false));
	}
	events.sort_unstable();
	let mut playing = BTreeMap::<u8, usize>::new();
	let mut result: Vec<Span> = Vec::new();
	let mut previous = Tick::ZERO;
	for (at, pitch, on) in events {
		if previous < at
			&& let Some((&low, _)) = playing.first_key_value()
		{
			let mask = playing
				.keys()
				.fold(0u16, |mask, pitch| mask | 1 << (pitch % 12));
			let bass = low % 12;
			if let Some(last) = result.last_mut()
				&& last.end == previous
				&& last.mask == mask
				&& last.bass == bass
			{
				last.end = at;
			} else {
				result.push(Span {
					start: previous,
					end: at,
					mask,
					bass,
				});
			}
		}
		if on {
			*playing.entry(pitch).or_default() += 1;
		} else if let Some(count) = playing.get_mut(&pitch) {
			*count -= 1;
			if *count == 0 {
				playing.remove(&pitch);
			}
		}
		previous = at;
	}
	result
}

/// Analyze held pitch classes in a major or natural minor key. Allow a short
/// articulation gap of up to a sixteenth note before a resolution. A single
/// pitch or an unsupported cluster has no chord label.
pub fn analyze(notes: &[TimedPitch], key: Scale) -> Vec<Segment> {
	let scale = scale_mask(key);
	let parallel = scale_mask(Scale::new(
		key.root,
		if key.kind == ScaleKind::Major {
			ScaleKind::NaturalMinor
		} else {
			ScaleKind::Major
		},
	));
	let mut result: Vec<Segment> = Vec::new();
	let mut previous: Option<(Candidate, Tick)> = None;
	for span in spans(notes) {
		let possibilities = candidates(span.mask, span.bass, scale, parallel);
		let best = possibilities.first().copied();
		let alternatives: Vec<_> = possibilities
			.iter()
			.skip(1)
			.take_while(|c| best.is_some_and(|b| b.extra + b.missing == c.extra + c.missing))
			.take(4)
			.map(|c| c.reading(key))
			.collect();
		let exact = best.is_some_and(|b| b.extra + b.missing == 0);
		let reading = best.map(|b| b.reading(key));
		let flats = reading.as_ref().is_some_and(|r| {
			r.roman.starts_with('b') || (r.function == "borrowed" && key.kind == ScaleKind::Major)
		});
		let spell = |pc| {
			if flats {
				PitchClass(pc).flat_name()
			} else {
				name(pc, key)
			}
		};
		let mut segment = Segment {
			start_beat: span.start.beats(),
			end_beat: span.end.beats(),
			bass: spell(span.bass).into(),
			pitch_classes: (0..12u8)
				.filter(|p| span.mask & (1 << p) != 0)
				.map(|pc| spell(pc).to_owned())
				.collect(),
			reading,
			ambiguous: !exact || !alternatives.is_empty(),
			alternatives,
			evidence: match best {
				None => "insufficient",
				Some(_) if exact => "complete",
				Some(c) if c.extra > 0 => "extra_tone",
				Some(_) => "missing_tone",
			},
			resolves_to: None,
			resolution_of: None,
		};
		// A major triad in the key can move up a fourth without tonicizing
		// its destination. Require chromatic evidence for an applied dominant.
		if let (Some((dominant, end)), Some(target), Some(prior)) =
			(previous, best, result.last_mut())
			&& (span.start - end).0 <= PPQ / 4
			&& exact && matches!(target.suffix, "" | "m" | "m7" | "maj7" | "7")
			&& key.contains(target.root)
			&& let Some(reading) = prior.reading.as_mut()
		{
			let degree = target.degree(key);
			let fifth = (dominant.root + 5) % 12 == target.root;
			let substitute =
				(dominant.root + 11) % 12 == target.root && matches!(dominant.suffix, "7" | "9");
			if substitute || (fifth && target.root != key.root.0 && !dominant.in_key) {
				prior.alternatives.insert(0, reading.clone());
				let prefix = if substitute { "subV" } else { "V" };
				reading.roman = format!("{prefix}{}", dominant.suffix);
				if target.root != key.root.0 {
					reading.roman.push('/');
					reading.roman.push_str(&degree);
				}
				reading.function = if substitute {
					"tritone_substitution"
				} else {
					"applied_dominant"
				};
			}
			if substitute || (fifth && matches!(reading.function, "dominant" | "applied_dominant"))
			{
				prior.resolves_to = Some(degree);
				segment.resolution_of = Some(reading.roman.clone());
			}
		}
		previous = best
			.filter(|c| exact && matches!(c.suffix, "" | "7" | "9"))
			.map(|c| (c, span.end));
		result.push(segment);
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;

	fn progression(events: &[(i64, &[u8])]) -> Vec<Segment> {
		let notes: Vec<_> = events
			.iter()
			.flat_map(|&(beat, pitches)| {
				pitches.iter().map(move |&pitch| TimedPitch {
					start: Tick::from_beats(beat as f64),
					end: Tick::from_beats(beat as f64 + 1.0),
					pitch,
				})
			})
			.collect();
		analyze(&notes, Scale::parse("C major").unwrap())
	}

	#[test]
	fn secondary_dominant_in_inversion_resolves_to_vi() {
		let s = progression(&[(0, &[56, 59, 62, 64]), (1, &[57, 60, 64])]);
		let d = s[0].reading.as_ref().unwrap();
		assert_eq!(s[0].bass, "G#");
		assert_eq!(d.chord, "E7");
		assert_eq!(d.roman, "V7/vi");
		assert_eq!(d.function, "applied_dominant");
		assert_eq!(s[0].resolves_to.as_deref(), Some("vi"));
		assert_eq!(s[1].resolution_of.as_deref(), Some("V7/vi"));
		assert_eq!(s[1].reading.as_ref().unwrap().chord, "Am");
		assert_eq!(s[1].start_beat, 1.0);
	}

	#[test]
	fn avoid_tonicizing_every_fourth_or_resolving_across_silence() {
		let s = progression(&[
			(0, &[60, 64, 67]),
			(1, &[53, 57, 60]),
			(2, &[52, 56, 59, 62]),
			(4, &[57, 60, 64]),
			(5, &[55, 59, 62, 65]),
			(6, &[60, 64, 67]),
		]);
		assert_eq!(s[0].reading.as_ref().unwrap().function, "tonic");
		assert_eq!(s[2].resolves_to, None);
		assert_eq!(s[3].resolution_of, None);
		assert_eq!(s[4].reading.as_ref().unwrap().roman, "V7");
		assert_eq!(s[5].resolution_of.as_deref(), Some("V7"));
	}

	#[test]
	fn ambiguous_qualities_and_incomplete_chords_keep_alternatives() {
		let s = progression(&[(0, &[60, 64, 67, 69]), (1, &[60, 67]), (2, &[60])]);
		assert_eq!(s[0].reading.as_ref().unwrap().chord, "C6");
		assert!(s[0].alternatives.iter().any(|r| r.chord == "Am7"));
		assert_eq!(s[1].evidence, "missing_tone");
		assert!(s[1].alternatives.iter().any(|r| r.chord == "Cm"));
		assert!(s[2].reading.is_none());
		assert!(s.iter().all(|s| s.ambiguous));
	}

	#[test]
	fn recognizes_modal_borrowing_and_a_substitute_with_its_destination() {
		let s = progression(&[
			(0, &[53, 56, 60]),
			(1, &[56, 60, 63]),
			(2, &[49, 53, 56, 59]),
			(3, &[48, 52, 55]),
		]);
		let labels = s
			.iter()
			.map(|s| s.reading.as_ref().unwrap())
			.collect::<Vec<_>>();
		assert_eq!(labels[0].roman, "iv");
		assert_eq!(labels[0].function, "borrowed");
		assert_eq!(labels[1].chord, "Ab");
		assert_eq!(s[1].bass, "Ab");
		assert_eq!(labels[1].roman, "bVI");
		assert_eq!(labels[2].chord, "Db7");
		assert_eq!(labels[2].function, "tritone_substitution");
		assert_eq!(s[3].resolution_of.as_deref(), Some("subV7"));
	}
}
