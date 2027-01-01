//! Musical interpretation of existing parts. No source audio is read here.

use std::collections::HashSet;

use cadenza_core::{ClipId, NoteId, Tick};
use cadenza_model::{ClipContent, Command, ModelError, NotePatch, Project};
use cadenza_theory::{
	Scale, ScaleKind,
	harmony::{self, TimedPitch},
	stress::{self, Language},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{McpError, Session};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StressOverride {
	/// Word number from the preview, starting at 1.
	pub word: usize,
	/// Primary syllable in this word, starting at 1. Use 0 for an unstressed word.
	pub stress: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapStressArgs {
	/// MIDI clip containing the vocal melody or a guide part.
	pub clip_id: ClipId,
	/// Pronunciation rules for English (en) or Polish (pl).
	pub language: Language,
	/// One phrase. Use spaces between words and optional hyphens between syllables.
	pub text: String,
	/// Correct stress using word numbers from the preview. Preview again after corrections.
	#[serde(default)]
	pub overrides: Vec<StressOverride>,
	/// Optional word number (1-based) carrying the main phrase emphasis.
	/// Its stressed syllable receives a stronger velocity accent.
	#[serde(default)]
	pub focus_word: Option<usize>,
	/// Optional note IDs, one per syllable, in onset order. Skip extra notes of a melisma.
	/// Omit for all sounding notes of the clip.
	#[serde(default)]
	pub note_ids: Option<Vec<NoteId>>,
	/// Velocity contrast from 0 to 1. Defaults to 0.12. Pitch, timing and expression stay intact.
	#[serde(default)]
	pub strength: Option<f32>,
	/// Defaults to false for preview. Only set true after approval of these exact changes.
	#[serde(default)]
	pub apply: bool,
	/// For apply, repeat the preview inputs and supply the returned preview_id.
	#[serde(default)]
	pub preview_id: Option<String>,
}

fn meter_accent(project: &Project, onset: Tick) -> &'static str {
	let bar = project.meter().bar_at(onset);
	let offset = (onset - bar.start).0;
	let beat = bar.beat_length().0;
	if offset == 0 {
		"downbeat"
	} else if offset % beat != 0 {
		"offbeat"
	} else if bar.signature.numerator >= 6
		&& bar.signature.numerator.is_multiple_of(3)
		&& offset % (3 * beat) != 0
	{
		"subdivision"
	} else {
		"beat"
	}
}

/// Review primary lexical accents against note onsets and propose a velocity-only edit.
pub fn map_stress(session: &mut Session, args: MapStressArgs) -> Result<Value, McpError> {
	let strength = args.strength.unwrap_or(0.12);
	if !(0.0..=1.0).contains(&strength) {
		return Err(McpError::Invalid("strength must be between 0 and 1".into()));
	}
	if args.text.len() > 8192 || args.text.chars().any(char::is_numeric) {
		return Err(McpError::Invalid(
			"Use a short phrase of at most 8192 bytes and spell out numbers".into(),
		));
	}
	let mut words = stress::scan(args.language, &args.text);
	let count: usize = words.iter().map(|w| w.syllables.len()).sum();
	if !(1..=256).contains(&count) {
		return Err(McpError::Invalid(
			"Provide a phrase of 1 to 256 syllables".into(),
		));
	}
	let mut overridden = HashSet::new();
	for change in &args.overrides {
		let number = change.word;
		let Some(word) = number.checked_sub(1).and_then(|i| words.get_mut(i)) else {
			return Err(McpError::Invalid(format!(
				"Word {number} is outside 1..={}",
				words.len()
			)));
		};
		if !overridden.insert(number) || change.stress > word.syllables.len() {
			return Err(McpError::Invalid(format!(
				"Give word {number} one stress value in 0..={}",
				word.syllables.len()
			)));
		}
		word.stress = change.stress;
		word.source = "override";
		word.review = false;
	}
	if let Some(focus) = args.focus_word
		&& focus
			.checked_sub(1)
			.and_then(|i| words.get(i))
			.is_none_or(|w| w.stress == 0)
	{
		return Err(McpError::Invalid(
			"Choose a focus_word from the preview with a stressed syllable or supply a stress override".into(),
		));
	}
	let project = session.document().project();
	let (track, clip) = project
		.find_clip(args.clip_id)
		.ok_or(ModelError::ClipNotFound(args.clip_id))?;
	if !clip.is_midi() {
		return Err(McpError::Invalid(
			"Select a MIDI clip for stress mapping".into(),
		));
	}
	if track.freeze.is_some() {
		return Err(McpError::Invalid(
			"Unfreeze the track before mapping stress".into(),
		));
	}
	let selected = args
		.note_ids
		.as_ref()
		.map(|ids| ids.iter().copied().collect::<HashSet<_>>());
	let notes: Vec<_> = clip
		.notes()
		.iter()
		.filter(|n| n.start < clip.length && n.velocity > 0.0)
		.filter(|n| selected.as_ref().is_none_or(|ids| ids.contains(&n.id)))
		.collect();
	if let Some(ids) = &args.note_ids
		&& (ids.is_empty() || !ids.iter().copied().eq(notes.iter().map(|n| n.id)))
	{
		return Err(McpError::Invalid(
			"Select distinct audible note IDs from this clip in onset order".into(),
		));
	}
	let mut warnings = Vec::<String>::new();
	let simultaneous = notes.windows(2).any(|n| n[0].start == n[1].start);
	let aligned = !simultaneous && notes.len() == count;
	if simultaneous {
		warnings.push("Choose a single melody note at each onset with note_ids.".into());
	}
	if notes.len() != count {
		warnings.push(format!(
			"{count} syllables for {} notes. Correct the hyphens or select one note per syllable with note_ids.",
			notes.len()
		));
	}
	if words.iter().any(|w| w.review) {
		warnings.push(
			"Check estimated stresses and syllable breaks against the intended pronunciation."
				.into(),
		);
	}
	let linked: Vec<_> = clip
		.link
		.into_iter()
		.flat_map(|id| project.linked_clips(id))
		.filter(|c| c.id != clip.id)
		.map(|c| c.id)
		.collect();
	if !linked.is_empty() {
		warnings.push(
			"Applying will also edit the listed linked clips. Unlink first to edit only this part."
				.into(),
		);
	}
	let mut syllables = Vec::with_capacity(count);
	let mut patches = Vec::new();
	for (w, word) in words.iter().enumerate() {
		for (s, text) in word.syllables.iter().enumerate() {
			let stressed = word.stress == s + 1;
			let focus = stressed && args.focus_word == Some(w + 1);
			let mut row = json!({
				"word": w + 1, "syllable": s + 1, "text": text, "stressed": stressed,
				"source": word.source, "review": word.review, "focus": focus
			});
			if aligned {
				let note = notes[syllables.len()];
				let onset = clip.start + note.start;
				let v = note.velocity;
				let next = if stressed {
					let accent = if focus {
						(strength * 1.5).min(1.0)
					} else {
						strength
					};
					v + accent * (1.0 - v)
				} else {
					v * (1.0 - strength * 0.5)
				};
				row["note_id"] = json!(note.id);
				row["pitch"] = json!(note.pitch);
				row["beat"] = json!(onset.beats());
				row["duration_beats"] = json!(note.length.min(clip.length - note.start).beats());
				row["metrical_accent"] = json!(meter_accent(project, onset));
				row["velocity_before"] = json!(v);
				row["velocity_after"] = json!(next);
				if next != v {
					patches.push(NotePatch {
						id: note.id,
						velocity: Some(next),
						pitch: None,
						start: None,
						length: None,
						bend: None,
						pressure: None,
						timbre: None,
					});
				}
			}
			syllables.push(row);
		}
	}
	// A CLI process may reload the same project with a different revision.
	// Bind approval to the actual notes, boundaries, linked copies and proposal.
	let preview_id = if aligned {
		let data = serde_json::to_vec(&(
			"stress-v1",
			clip,
			track.id,
			&linked,
			args.language,
			&args.text,
			&args.overrides,
			strength,
			&syllables,
		))
		.map_err(|e| McpError::Invalid(e.to_string()))?;
		Some(
			Sha256::digest(data)
				.iter()
				.map(|b| format!("{b:02x}"))
				.collect::<String>(),
		)
	} else {
		None
	};
	let note_count = notes.len();
	let changed = patches.len();
	if args.apply {
		if preview_id.is_none() || args.preview_id != preview_id {
			return Err(McpError::Invalid(
				"Missing, mismatched or stale preview_id. Preview the current mapping and obtain approval before applying.".into(),
			));
		}
		if changed > 0 {
			session.document_mut().execute(Command::Batch {
				label: "Map syllable stress".into(),
				commands: vec![Command::UpdateNotes {
					clip: args.clip_id,
					notes: patches,
				}],
			})?;
		}
	}
	Ok(json!({
		"applied": args.apply && changed > 0, "clip_id": args.clip_id, "language": args.language,
		"syllables": syllables, "note_count": note_count, "syllable_count": count,
		"linked_clip_ids": linked, "warnings": warnings, "proposed_changes": changed,
		"changed": if args.apply { changed } else { 0 },
		"preview_id": if args.apply { None } else { preview_id }
	}))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HarmonyArgs {
	/// Analyze a MIDI clip or an audio clip with previously detected notes.
	#[serde(default)]
	pub clip_id: Option<ClipId>,
	/// Instead of clip_id, combine these clips in song time, for example several pitched voices.
	#[serde(default)]
	pub clip_ids: Vec<ClipId>,
	/// Major or minor key, for example C major or F# minor. Omit or use auto for a duration-weighted estimate.
	#[serde(default)]
	pub key: Option<String>,
	/// Inclusive song position in quarter notes. Defaults to the earliest clip start.
	#[serde(default)]
	pub start_beat: Option<f64>,
	/// Exclusive song position in quarter notes. Defaults to the latest clip end.
	#[serde(default)]
	pub end_beat: Option<f64>,
	/// For arpeggios, group tones in fixed windows of this many quarter notes from start_beat.
	/// Omit to use actual overlapping note spans. Adjacent identical sonorities merge.
	#[serde(default)]
	pub window_beats: Option<f64>,
}

fn beat(value: f64) -> Result<Tick, McpError> {
	let t = Tick::from_beats(value);
	if !value.is_finite() || value < 0.0 || t.0 == i64::MAX {
		return Err(McpError::Invalid(
			"Use finite, nonnegative beat positions in the project range".into(),
		));
	}
	Ok(t)
}

/// Read clip pitches in project time. Only stored note edits are inspected,
/// so invoking this tool cannot trigger transcription or modify the project.
pub fn analyze_harmony(session: &Session, args: HarmonyArgs) -> Result<Value, McpError> {
	let project = session.document().project();
	let ids = match (args.clip_id, args.clip_ids.is_empty()) {
		(Some(clip), true) => vec![clip],
		(None, false) => args.clip_ids,
		_ => {
			return Err(McpError::Invalid(
				"Supply clip_id or a nonempty clip_ids list".into(),
			));
		}
	};
	if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
		return Err(McpError::Invalid("Each clip may appear only once".into()));
	}
	let clips = ids
		.iter()
		.map(|&id| {
			let (_, clip) = project.find_clip(id).ok_or(ModelError::ClipNotFound(id))?;
			if !clip.sounds() {
				return Err(McpError::Invalid(format!(
					"Clip {id} is muted or an inactive take"
				)));
			}
			Ok(clip)
		})
		.collect::<Result<Vec<_>, McpError>>()?;
	let start = args
		.start_beat
		.map(beat)
		.transpose()?
		.unwrap_or_else(|| clips.iter().map(|c| c.start).min().unwrap());
	let end = args
		.end_beat
		.map(beat)
		.transpose()?
		.unwrap_or_else(|| clips.iter().map(|c| c.end()).max().unwrap());
	let window = args.window_beats.map(beat).transpose()?;
	if start >= end || window == Some(Tick::ZERO) {
		return Err(McpError::Invalid(
			"Select a positive beat range and a window of at least one tick".into(),
		));
	}
	let mut notes = Vec::new();
	let mut weights = [0.0; 12];
	let mut transcribed = 0;
	let mut bends = false;
	for clip in clips {
		let mut push = |onset: Tick, offset: Tick, pitch: u8| {
			let a = onset.max(clip.start).max(start);
			let b = offset.min(clip.end()).min(end);
			if b <= a {
				return false;
			}
			weights[usize::from(pitch % 12)] += (b - a).beats();
			let (a, b) = if let Some(width) = window {
				let left = Tick(a.0 - (a - start).0 % width.0);
				let right = Tick(b.0.saturating_add((width.0 - (b - start).0 % width.0) % width.0));
				(left, right.min(end))
			} else {
				(a, b)
			};
			notes.push(TimedPitch {
				start: a,
				end: b,
				pitch,
			});
			true
		};
		match &clip.content {
			ClipContent::Midi { notes, .. } => {
				for n in notes
					.iter()
					.filter(|n| n.start < clip.length && n.velocity > 0.0)
				{
					let at = clip.start + n.start;
					if push(at, Tick(at.0.saturating_add(n.length.0)), n.pitch) {
						bends |= !n.bend.is_empty();
					}
				}
			}
			ClipContent::Audio {
				notes,
				offset_seconds,
				..
			} => {
				let edits = notes.as_ref().ok_or_else(|| {
					McpError::Invalid(format!(
						"Run detect_audio_notes on clip {} before analyzing harmony",
						clip.id
					))
				})?;
				let tempo = &project.tempo;
				let origin = tempo.tick_to_seconds(clip.start) - offset_seconds;
				for n in &edits.notes {
					let (a, b) = n.output_span();
					let pitch = n.result_pitch().round().clamp(0.0, 127.0) as u8;
					if push(
						tempo.seconds_to_tick((origin + a).max(0.0)),
						tempo.seconds_to_tick((origin + b).max(0.0)),
						pitch,
					) {
						transcribed += 1;
					}
				}
			}
		}
	}
	if notes.is_empty() {
		return Err(McpError::Invalid(
			"No pitched notes overlap the selected range".into(),
		));
	}
	let mut warnings = Vec::<String>::new();
	let supplied = args
		.key
		.as_deref()
		.map(str::trim)
		.filter(|k| !k.eq_ignore_ascii_case("auto"));
	let key = if let Some(key) = supplied {
		let scale = Scale::parse(key)?;
		if !matches!(scale.kind, ScaleKind::Major | ScaleKind::NaturalMinor) {
			return Err(McpError::Invalid(
				"Use a major or natural minor key for chord functions".into(),
			));
		}
		scale
	} else {
		warnings.push(
			"Estimated key. Check the tonic and supply a key for short or modulating passages."
				.into(),
		);
		Scale::infer(&weights)
			.ok_or_else(|| McpError::Invalid("Specify a major or minor key".into()))?
	};
	if transcribed > 0 {
		warnings.push(
			"Transcribed notes use edited centers rounded to semitones and edited note times."
				.into(),
		);
	}
	if bends {
		warnings.push("MIDI analysis uses written pitches and ignores bend curves.".into());
	}
	let segments = harmony::analyze(&notes, key);
	if segments.iter().any(|s| s.ambiguous) {
		warnings
			.push("Check ambiguous spans against the bass and the surrounding progression.".into());
	}
	Ok(json!({
		"key": super::notes::scale_name(&key), "key_source": if supplied.is_some() { "given" } else { "inferred" },
		"start_beat": start.beats(), "end_beat": end.beats(), "window_beats": window.map(Tick::beats),
		"clip_ids": ids, "note_count": notes.len(), "transcribed_notes": transcribed,
		"segments": segments, "warnings": warnings
	}))
}
