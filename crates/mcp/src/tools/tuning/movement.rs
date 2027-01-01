//! The Notes editor's pitch and time gestures, including a cut and move of
//! just part of a held note. Stage the cuts until the entire move is valid.

use cadenza_model::{NoteSpan, audio_notes};
use cadenza_notes::{clip, edit};

use super::*;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveAudioNotesArgs {
	pub clip_id: ClipId,
	/// Explicit note numbers from get_audio_notes, counting from 1. Never defaults to all.
	pub notes: Vec<usize>,
	/// Copy from get_audio_notes or the open Notes editor to reject stale numbering.
	pub notes_version: Option<String>,
	/// Absolute destination, e.g. "C4". Choose only one of pitch, semitones, steps.
	pub pitch: Option<PitchInput>,
	/// Exact relative pitch change, including fractions. Preserves any detuning.
	pub semitones: Option<f64>,
	/// Scale degrees from each current pitch snapped to key. 0 snaps in place.
	pub steps: Option<i32>,
	/// Only for steps. E.g. "A minor", "nearest" for chromatic, "auto" (default) for detected.
	pub key: Option<String>,
	/// Also move the notes in time by this many milliseconds. Negative is earlier.
	pub time_ms: Option<f64>,
	/// For one note, where to start the edit as % of its audible duration (default 0).
	pub from_pct: Option<f64>,
	/// Where to stop (default 100). Each cut must leave over 20 ms on each side.
	pub to_pct: Option<f64>,
	/// Fade pitch moves inside the edited note, 0..500 ms. Default 40 ms.
	pub blend_ms: Option<f32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MovedAudioNote {
	/// One-based number after any cuts.
	pub note: usize,
	pub previous_beat: f64,
	pub beat: f64,
	pub before: String,
	pub now: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MoveAudioNotesOutput {
	pub changed: usize,
	pub splits: usize,
	/// After the move, including any new note numbers.
	pub notes_version: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub scale: Option<String>,
	/// First 24 changed notes, in song order.
	pub changes: Vec<MovedAudioNote>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub undo_label: Option<String>,
}

impl MoveAudioNotesArgs {
	fn scale(&self, edits: &NoteEdits) -> Result<Option<Scale>, McpError> {
		let choices = [
			self.pitch.is_some(),
			self.semitones.is_some(),
			self.steps.is_some(),
		];
		let count = choices.into_iter().filter(|v| *v).count();
		if count > 1 || (count == 0 && self.time_ms.is_none()) {
			return Err(McpError::Invalid(
				"choose one of pitch, semitones, steps and/or give time_ms".into(),
			));
		}
		if self.key.is_some() && self.steps.is_none() {
			return Err(McpError::Invalid("key applies only to steps".into()));
		}
		if let Some(ms) = self.blend_ms
			&& (count == 0 || !(0.0..=audio_notes::MAX_BLEND_MS).contains(&ms))
		{
			return Err(McpError::Invalid(
				"blend_ms requires a pitch move and 0..500 ms".into(),
			));
		}
		if self.steps.is_none() {
			return Ok(None);
		}
		let chromatic = Scale::new(PitchClass(0), ScaleKind::Chromatic);
		Ok(Some(match KeyPlan::parse(self.key.as_deref())? {
			KeyPlan::Scale(scale) => scale,
			KeyPlan::Nearest => chromatic,
			KeyPlan::Detected => {
				let notes: Vec<_> = edits.notes.iter().map(TuningNote::from).collect();
				tuning::fit_scale(&notes, 1)
					.first()
					.map_or(chromatic, |fit| fit.scale)
			}
		}))
	}

	fn destination(&self, n: &AudioNote, scale: Option<&Scale>) -> Result<f64, McpError> {
		let current = n.result_pitch();
		let target = if let Some(p) = self.pitch {
			f64::from(p.0)
		} else if let (Some(steps), Some(scale)) = (self.steps, scale) {
			let key = (scale.kind != ScaleKind::Chromatic).then_some(scale);
			let base = edit::snap_target(key, current) as u8;
			let to = scale.transpose(base, steps);
			// Scale::transpose clamps at the ends of the MIDI range.
			if !scale.contains(to)
				|| steps
					.checked_neg()
					.is_none_or(|back| scale.transpose(to, back) != base)
			{
				return Err(McpError::Invalid("scale move outside MIDI range".into()));
			}
			f64::from(to)
		} else {
			current + self.semitones.unwrap_or(0.0)
		};
		if !(0.0..=127.0).contains(&target) || (target - n.center).abs() > audio_notes::MAX_SHIFT {
			return Err(McpError::Invalid(format!(
				"use MIDI 0..127 within 24 semitones of the sung {}",
				sung(n.center)
			)));
		}
		Ok(target)
	}
}

// Percentages describe the original selection, even if the second cut is
// made in a newly created note. Return the number of the isolated piece.
fn isolate(
	vocal: &VocalClip,
	edits: &mut NoteEdits,
	number: usize,
	from: f64,
	to: f64,
) -> Result<usize, McpError> {
	let n = &edits.notes[number - 1];
	let (a, b) = n.output_span();
	let (start, end) = (a.max(vocal.region.0), b.min(vocal.region.1));
	let at = |f| n.source_at(start + (end - start) * f);
	let (left, right) = (at(from), at(to));
	let (cut_left, cut_right) = (left > n.start + 1e-9, right < n.end - 1e-9);
	let analysis = analyze_file(vocal.file, &default_cache_dir())?;
	let mut current = number;
	for (cut, when, advance) in [(cut_left, left, true), (cut_right, right, false)] {
		if cut {
			let id = edits.notes[current - 1].id;
			*edits = clip::split(&analysis, edits, id, when, &mut AudioNoteId::new)
				.map_err(|e| McpError::Invalid(e.to_string()))?;
			current += usize::from(advance);
		}
	}
	Ok(current)
}

/// Perform a Notes editor move in one undo step. Validate the entire selection
/// against the same snapshot before splitting anything.
pub fn move_audio_notes(
	session: &mut Session,
	args: MoveAudioNotesArgs,
) -> Result<MoveAudioNotesOutput, McpError> {
	let project = session.document().project();
	let vocal = VocalClip::editable(project, args.clip_id)?;
	let original = vocal.edits()?;
	let version = vocal.notes_version();
	if args.notes_version.as_ref().is_some_and(|s| s != &version) {
		return Err(McpError::Invalid(
			"stale notes_version, read get_audio_notes again".into(),
		));
	}
	let mut numbers = args.notes.clone();
	numbers.sort_unstable();
	numbers.dedup();
	if numbers.is_empty() || numbers.len() != args.notes.len() {
		return Err(McpError::Invalid(
			"give one or more distinct note numbers".into(),
		));
	}
	for &number in &numbers {
		vocal.audible(original, number)?;
	}
	let scale = args.scale(original)?;
	let from = percent("from_pct", args.from_pct.unwrap_or(0.0), 0.0, 100.0)?;
	let to = percent("to_pct", args.to_pct.unwrap_or(100.0), 0.0, 100.0)?;
	let part = from > 0.0 || to < 1.0;
	if part && (numbers.len() != 1 || from >= to) {
		return Err(McpError::Invalid(
			"use from_pct < to_pct on a single note".into(),
		));
	}
	let mut edited = original.clone();
	if part {
		numbers[0] = isolate(&vocal, &mut edited, numbers[0], from, to)?;
	}

	let mut changes = Vec::new();
	let mut changed = 0;
	let dt = args.time_ms.unwrap_or(0.0) / 1000.0;
	for number in numbers {
		let n = &mut edited.notes[number - 1];
		let old = n.result_pitch();
		let target = args.destination(n, scale.as_ref())?;
		let retune = (target - old).abs() > 1e-9;
		if !retune && dt.abs() < 1e-6 {
			continue;
		}
		if retune {
			n.pitch = ((target - n.center).abs() > 1e-9).then_some(target);
			n.blend_ms = args.blend_ms.unwrap_or(40.0);
		}
		let (start, end) = n.output_span();
		if dt.abs() >= 1e-6 {
			let span = NoteSpan {
				start: start + dt,
				end: end + dt,
			};
			if span.start < vocal.region.0 || span.end > vocal.region.1 {
				return Err(McpError::Invalid(format!(
					"note {number} would move outside the clip"
				)));
			}
			let back = (span.start - n.start).abs() < 1e-6 && (span.end - n.end).abs() < 1e-6;
			n.time = (!back).then_some(span);
		}
		if changes.len() < 24 {
			changes.push(MovedAudioNote {
				note: number,
				previous_beat: vocal.beat(project, start.max(vocal.region.0)),
				beat: vocal.beat(project, n.output_span().0.max(vocal.region.0)),
				before: sung(old),
				now: sung(n.result_pitch()),
			});
		}
		changed += 1;
	}

	let label = "Move audio notes";
	let mut out = MoveAudioNotesOutput {
		changed,
		splits: 0,
		notes_version: version,
		scale: scale.as_ref().map(scale_name),
		changes,
		undo_label: (changed > 0).then(|| label.into()),
	};
	if changed > 0 {
		audio_notes::validate(&edited)?;
		edit::time_map(&clip::to_segmentation(&edited), &clip::to_edits(&edited))
			.map_err(|e| McpError::Invalid(e.to_string()))?;
		out.splits = edited.notes.len() - original.notes.len();
		out.notes_version = VocalClip {
			notes: Some(&edited),
			..vocal
		}
		.notes_version();
		session
			.document_mut()
			.execute(replace_command(args.clip_id, label, edited))?;
	}
	Ok(out)
}
