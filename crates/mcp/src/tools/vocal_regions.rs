//! Clip-scoped word locations and undoable breath reduction. All times entering
//! the detectors are relative to the trimmed source region. Intersections and
//! edits use song time, including tempo changes between the two boundaries.

use std::{path::PathBuf, process::Stdio, time::Duration};

use cadenza_audio_io::{self as audio, AudioBuffer, ExportOptions, WavSampleFormat};
use cadenza_core::ClipId;
use cadenza_model::{ClipContent, ClipGainRegion, Command, Project};
use cadenza_notes::{breaths, resynth};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
	McpError,
	session::{ChangeKey, SharedSession},
	tools::tuning::VocalClip,
};

type Result<T> = std::result::Result<T, McpError>;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimedWord {
	/// One spoken word, optionally with surrounding punctuation.
	pub word: String,
	/// Start in seconds from the beginning of this trimmed clip.
	pub start_seconds: f64,
	/// End in clip-relative seconds, strictly after the start.
	pub end_seconds: f64,
	/// Recognition confidence from 0 to 1. Omitted values remain uncertain.
	#[serde(default)]
	pub confidence: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Transcript {
	/// The project audio clip described by these words.
	pub clip_id: ClipId,
	/// Timed words in chronological order, including earlier occurrences.
	pub words: Vec<TimedWord>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocateWordsArgs {
	/// Audio clip IDs, one per take. Each clip is searched independently.
	pub clip_ids: Vec<ClipId>,
	/// One complete word. Matching ignores case and surrounding punctuation.
	pub word: String,
	/// Which occurrence to locate, counted from 1. Defaults to the first.
	#[serde(default)]
	pub occurrence: Option<usize>,
	/// Flag confidence below this threshold as uncertain. Default 0.65.
	#[serde(default)]
	pub min_confidence: Option<f64>,
	/// Optional per-clip transcripts in clip seconds. Clips without one use
	/// the local speech engine configured by the operator.
	#[serde(default)]
	pub transcripts: Vec<Transcript>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditBreathsArgs {
	/// Project audio clip IDs for isolated vocal takes.
	pub clip_ids: Vec<ClipId>,
	/// Reduce only the common part of inhalations on at least two takes.
	/// Defaults to true for multiple clips and false for one clip.
	#[serde(default)]
	pub overlap_only: Option<bool>,
	/// Positive reduction in dB, greater than 0 and at most 36. Default 9.
	#[serde(default)]
	pub reduction_db: Option<f32>,
	/// Optional subset of the one-based region numbers returned by preview.
	/// Defaults to all eligible regions. Preview again after changing this list,
	/// then supply the same selection on apply. Weak candidates are never edited.
	#[serde(default)]
	pub regions: Option<Vec<usize>>,
	/// Default false. Set true to apply the selected preview as one undo step.
	#[serde(default)]
	pub apply: bool,
	/// For apply, copy the preview_id returned for these clips and settings.
	#[serde(default)]
	pub preview_id: Option<String>,
}

fn invalid(message: impl Into<String>) -> McpError {
	McpError::Invalid(message.into())
}

fn snapshot(session: &SharedSession, ids: &[ClipId]) -> Result<(ChangeKey, Project)> {
	if ids.is_empty()
		|| ids.len() > 32
		|| ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
	{
		return Err(invalid("provide 1 to 32 distinct audio clip IDs"));
	}
	let guard = session.lock().map_err(|_| invalid("session unavailable"))?;
	let p = guard.document().project();
	for &id in ids {
		let c = VocalClip::find(p, id)?;
		if c.notes
			.is_some_and(|edits| edits.notes.iter().any(|n| n.time.is_some()))
		{
			return Err(invalid(
				"render the vocal timing edits first so the source matches the timeline",
			));
		}
	}
	Ok((guard.change_key(), p.clone()))
}

fn check_key(expected: ChangeKey, actual: ChangeKey) -> Result<()> {
	if expected != actual {
		return Err(invalid(
			"project changed during analysis, run a new preview",
		));
	}
	Ok(())
}

fn source(c: &VocalClip<'_>) -> Result<AudioBuffer> {
	let input = audio::decode_file(c.file)
		.map_err(|e| invalid(format!("cannot decode clip {}: {e}", c.clip.id)))?;
	let sr = f64::from(input.sample_rate());
	let first = (sr * c.region.0).round() as usize;
	let end = ((sr * c.region.1).round() as usize).min(input.frames());
	if first >= end {
		return Err(invalid("the clip has no playable source audio"));
	}
	let channels: Vec<_> = input.channels().iter().map(|x| &x[first..end]).collect();
	let mono = resynth::mono(&channels);
	if mono.iter().any(|x| !x.is_finite()) {
		return Err(invalid("the vocal contains non-finite samples"));
	}
	let buffer = AudioBuffer::from_planar(input.sample_rate(), vec![mono])
		.map_err(|e| invalid(e.to_string()))?;
	if buffer.sample_rate() == breaths::RATE {
		Ok(buffer)
	} else {
		audio::resample(&buffer, breaths::RATE).map_err(|e| invalid(e.to_string()))
	}
}

fn configured_path(name: &str) -> Result<PathBuf> {
	std::env::var_os(name)
		.map(PathBuf::from)
		.filter(|p| p.is_absolute() && p.is_file())
		.ok_or_else(|| {
			invalid(format!(
				"supply timestamped transcripts or configure {name} with an absolute local file path"
			))
		})
}

fn normalize(word: &str) -> String {
	word.trim_matches(|c: char| !c.is_alphanumeric())
		.to_lowercase()
}

#[derive(Deserialize)]
struct SpeechOutput {
	transcription: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
	offsets: Offsets,
	text: String,
	#[serde(default)]
	tokens: Vec<Token>,
}

#[derive(Deserialize)]
struct Offsets {
	from: u64,
	to: u64,
}

#[derive(Deserialize)]
struct Token {
	text: String,
	p: f64,
}

// Full JSON with split-on-word yields one segment per word. Punctuation
// and decoder control tokens have their own probabilities. They do not
// measure how confident the engine was in the spoken word.
fn parse_speech(bytes: &[u8], duration: f64) -> Result<Vec<TimedWord>> {
	let output: SpeechOutput = serde_json::from_slice(bytes)
		.map_err(|_| invalid("local speech engine returned invalid word timestamps"))?;
	let mut words = Vec::new();
	for s in output.transcription {
		let text = s.text.trim();
		let start = s.offsets.from as f64 / 1000.0;
		let end = s.offsets.to as f64 / 1000.0;
		if normalize(text).is_empty() || start >= duration {
			continue;
		}
		let confidence = s
			.tokens
			.iter()
			.filter(|t| {
				!t.text.trim_start().starts_with('[') && t.text.chars().any(char::is_alphanumeric)
			})
			.map(|t| t.p)
			.reduce(f64::min);
		let precise = text.split_whitespace().count() == 1 && end <= duration && end > start;
		// Never invent a finer boundary when an engine returns several
		// words in a segment. Preserve the ordinal and flag it for review.
		for part in text.split_whitespace() {
			if !normalize(part).is_empty() {
				words.push(TimedWord {
					word: part.to_owned(),
					start_seconds: start,
					end_seconds: end.min(duration).max(start),
					confidence: if precise { confidence } else { None },
				});
			}
		}
	}
	// A repeated interval may represent duplicated recognition of a single
	// utterance. Keep the ordinal, but withhold confidence on both sides.
	// Two passes also cover nested spans and backwards timestamp jumps.
	let mut last_end = 0.0_f64;
	for word in &mut words {
		if word.start_seconds < last_end {
			word.confidence = None;
		}
		last_end = last_end.max(word.end_seconds);
	}
	let mut next_start = duration;
	for word in words.iter_mut().rev() {
		if word.end_seconds > next_start {
			word.confidence = None;
		}
		next_start = next_start.min(word.start_seconds);
	}
	Ok(words)
}

async fn transcribe(buffer: AudioBuffer) -> Result<Vec<TimedWord>> {
	let program = configured_path("CADENZA_WHISPER_CLI")?;
	let model = configured_path("CADENZA_WHISPER_MODEL")?;
	let duration = buffer.duration_seconds();
	let work = tokio::task::spawn_blocking(move || {
		let mut builder = tempfile::Builder::new();
		builder.prefix("speech-");
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			builder.permissions(std::fs::Permissions::from_mode(0o700));
		}
		let work = builder
			.tempdir()
			.map_err(|e| invalid(format!("cannot create speech workspace: {e}")))?;
		let mut options = ExportOptions::wav(WavSampleFormat::Int16);
		options.dither = audio::Dither::None;
		audio::export(&buffer, work.path().join("clip.wav"), &options)
			.map_err(|e| invalid(format!("cannot prepare clip for local recognition: {e}")))?;
		Ok::<_, McpError>(work)
	})
	.await
	.map_err(|_| invalid("speech input preparation failed"))??;
	// No command, model, arguments, or paths originate in the tool request.
	// The operator supplies a trusted offline executable. The private
	// workspace is dropped on every return, including errors and cancellation.
	let mut child = tokio::process::Command::new(program)
		.current_dir(work.path())
		.arg("-m")
		.arg(model)
		.args([
			"-f", "clip.wav", "-ojf", "-of", "words", "-ml", "1", "-sow", "-l", "auto", "-np",
		])
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.kill_on_drop(true)
		.spawn()
		.map_err(|e| invalid(format!("cannot start local speech engine: {e}")))?;
	let status = match tokio::time::timeout(Duration::from_secs(120), child.wait()).await {
		Ok(result) => result.map_err(|e| invalid(format!("local speech engine failed: {e}")))?,
		Err(_) => {
			let _ = child.kill().await;
			return Err(invalid(
				"local speech engine timed out after 120 seconds, use a shorter clip",
			));
		}
	};
	if !status.success() {
		return Err(invalid(format!("local speech engine exited with {status}")));
	}
	let path = work.path().join("words.json");
	let info = tokio::fs::symlink_metadata(&path)
		.await
		.map_err(|_| invalid("no full JSON from local speech engine"))?;
	if !info.is_file() || info.len() > 32 * 1024 * 1024 {
		return Err(invalid(
			"unexpected local speech output, use a shorter clip",
		));
	}
	let bytes = tokio::fs::read(path)
		.await
		.map_err(|_| invalid("cannot read speech output"))?;
	parse_speech(&bytes, duration)
}

fn check_words(words: &[TimedWord], duration: f64, supplied: bool) -> Result<()> {
	let mut last = 0.0;
	for w in words {
		if normalize(&w.word).is_empty()
			|| w.word.split_whitespace().count() != 1
			|| !w.start_seconds.is_finite()
			|| !w.end_seconds.is_finite()
			|| w.start_seconds < last
			|| w.end_seconds < w.start_seconds
			|| (supplied && w.start_seconds == w.end_seconds)
			|| w.end_seconds > duration + 1e-6
			|| w.confidence.is_some_and(|p| !(0.0..=1.0).contains(&p))
		{
			return Err(invalid(
				"provide ordered individual words with valid clip-relative boundaries and confidence between 0 and 1",
			));
		}
		if supplied {
			last = w.end_seconds;
		}
	}
	Ok(())
}

/// Read-only. Occurrences are counted before confidence filtering so a weak
/// match cannot silently shift the requested ordinal to the following word.
pub async fn locate_words(session: SharedSession, args: LocateWordsArgs) -> Result<Value> {
	let occurrence = args.occurrence.unwrap_or(1);
	let minimum = args.min_confidence.unwrap_or(0.65);
	let term = normalize(&args.word);
	if occurrence == 0
		|| !(0.0..=1.0).contains(&minimum)
		|| term.is_empty()
		|| args.word.split_whitespace().count() != 1
	{
		return Err(invalid(
			"provide one word, a positive occurrence and min_confidence between 0 and 1",
		));
	}
	for (i, t) in args.transcripts.iter().enumerate() {
		if !args.clip_ids.contains(&t.clip_id)
			|| args.transcripts[..i].iter().any(|s| s.clip_id == t.clip_id)
		{
			return Err(invalid("use at most one transcript per requested clip"));
		}
	}
	let (key, project) = snapshot(&session, &args.clip_ids)?;
	let project = std::sync::Arc::new(project);
	let mut matches = Vec::new();
	for id in args.clip_ids {
		let clip = VocalClip::find(&project, id)?;
		let owned;
		let transcript = args.transcripts.iter().find(|t| t.clip_id == id);
		let (words, duration) = if let Some(t) = transcript {
			(&t.words, clip.region.1 - clip.region.0)
		} else {
			let p = project.clone();
			let input = tokio::task::spawn_blocking(move || source(&VocalClip::find(&p, id)?))
				.await
				.map_err(|_| invalid("cannot prepare the vocal clip"))??;
			let duration = input.duration_seconds();
			owned = transcribe(input).await?;
			(&owned, duration)
		};
		check_words(words, duration, transcript.is_some())?;
		let hits: Vec<_> = words
			.iter()
			.filter(|w| normalize(&w.word) == term)
			.collect();
		let mut found = json!({"clip_id":id, "occurrences":hits.len(),
            "source": if transcript.is_some() {"transcript"} else {"local_asr"},
            "status":"missing", "uncertain":true});
		if let Some(w) = hits.get(occurrence - 1) {
			let weak = |x: &&TimedWord| x.confidence.is_none_or(|p| p < minimum);
			let earlier_uncertain = hits[..occurrence - 1].iter().any(weak);
			let uncertain = weak(w) || earlier_uncertain;
			let start = project.tempo.tick_to_seconds(clip.clip.start);
			let a = start + w.start_seconds;
			let b = start + w.end_seconds;
			found["status"] = json!(if uncertain { "uncertain" } else { "located" });
			found["uncertain"] = json!(uncertain);
			found["earlier_uncertain"] = json!(earlier_uncertain);
			found["confidence"] = json!(w.confidence);
			found["start_seconds"] = json!(w.start_seconds);
			found["end_seconds"] = json!(w.end_seconds);
			found["song_start_seconds"] = json!(a);
			found["song_end_seconds"] = json!(b);
			found["start_beat"] = json!(project.tempo.seconds_to_tick(a).beats());
			found["end_beat"] = json!(project.tempo.seconds_to_tick(b).beats());
		}
		matches.push(found);
	}
	check_key(
		key,
		session
			.lock()
			.map_err(|_| invalid("session unavailable"))?
			.change_key(),
	)?;
	Ok(
		json!({"word":args.word,"occurrence":occurrence,"matches":matches,"changed":false,
       "timing":"Clip-relative seconds and song positions. Speech recognition estimates boundaries. Check uncertain occurrences by ear."}),
	)
}

const MIN_SCORE: f64 = 0.75;
const MIN_OVERLAP: f64 = 0.05;
const RAMP: f64 = 0.008;

#[derive(Clone, Copy, Serialize)]
struct Candidate {
	clip_id: ClipId,
	song_start_seconds: f64,
	song_end_seconds: f64,
	score: f64,
}

#[derive(Clone, Copy, Serialize)]
struct Region {
	number: usize,
	clip_id: ClipId,
	song_start_seconds: f64,
	song_end_seconds: f64,
	start_beat: f64,
	end_beat: f64,
	score: f64,
}

// Intersections are measured in timeline seconds, never file-relative
// seconds. Merge intersecting pairs before changing any gains so three
// coincident breaths never result in two reductions on the same take.
fn regions(project: &Project, candidates: &[Candidate], overlap: bool) -> Vec<Region> {
	let mut result = Vec::new();
	for a in candidates.iter().filter(|a| a.score >= MIN_SCORE) {
		let start = a.song_start_seconds;
		let end = a.song_end_seconds;
		let mut spans: Vec<(f64, f64)> = Vec::new();
		if overlap {
			// Detection windows are bounded in length. This limits the
			// search on long multi-take sessions.
			let k = candidates.partition_point(|b| b.song_start_seconds < start - 1.5);
			for b in &candidates[k..] {
				if b.song_start_seconds >= end {
					break;
				}
				if a.clip_id == b.clip_id || b.score < MIN_SCORE {
					continue;
				}
				let left = start.max(b.song_start_seconds);
				let right = end.min(b.song_end_seconds);
				if right <= left {
					continue;
				}
				if let Some(last) = spans.last_mut()
					&& left <= last.1
				{
					last.1 = last.1.max(right);
				} else {
					spans.push((left, right));
				}
			}
		} else {
			spans.push((start, end));
		}
		for (left, right) in spans {
			if right - left < MIN_OVERLAP {
				continue;
			}
			// Keep source timing independent of grid resolution. Beats
			// are for locating the edit in the arrangement only.
			let tempo = &project.tempo;
			result.push(Region {
				number: result.len() + 1,
				clip_id: a.clip_id,
				song_start_seconds: left,
				song_end_seconds: right,
				start_beat: tempo.seconds_to_tick(left).beats(),
				end_beat: tempo.seconds_to_tick(right).beats(),
				score: a.score,
			});
		}
	}
	result
}

// The original clip remains intact. No additional boundary rounding,
// edge fades or crossfades are introduced outside the selected sound.
fn gain_edit(
	project: &Project,
	id: ClipId,
	selected: &[Region],
	reduction: f32,
) -> Result<Command> {
	let (track, c) = project
		.find_clip(id)
		.ok_or_else(|| invalid("missing vocal clip"))?;
	if track.freeze.is_some() {
		return Err(invalid(format!(
			"unfreeze the track containing {id} before editing its breaths"
		)));
	}
	let ClipContent::Audio {
		offset_seconds,
		gain_regions,
		..
	} = &c.content
	else {
		return Err(invalid("expected audio"));
	};
	let origin = project.tempo.tick_to_seconds(c.start) - offset_seconds;
	let mut regions = gain_regions.clone();
	regions.extend(selected.iter().map(|r| ClipGainRegion {
		start_seconds: r.song_start_seconds - origin,
		end_seconds: r.song_end_seconds - origin,
		gain_db: -reduction,
		ramp_seconds: RAMP,
	}));
	regions.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
	if regions
		.windows(2)
		.any(|p| p[0].end_seconds > p[1].start_seconds)
	{
		return Err(invalid(format!(
			"a selected breath on {id} overlaps an existing gain region, exclude it and preview again"
		)));
	}
	Ok(Command::SetClipGainRegions { clip: id, regions })
}

fn plan(project: &Project, args: &EditBreathsArgs) -> Result<(Value, Vec<Command>)> {
	let overlap = args.overlap_only.unwrap_or(args.clip_ids.len() > 1);
	let reduction = args.reduction_db.unwrap_or(9.0);
	if !(reduction > 0.0 && reduction <= 36.0) {
		return Err(invalid("reduction_db must be positive and at most 36 dB"));
	}
	if overlap && args.clip_ids.len() < 2 {
		return Err(invalid("overlap_only requires at least two takes"));
	}
	// A session revision can restart between CLI invocations. Bind the
	// preview to the actual project, settings and input samples as well.
	let mut digest = Sha256::new();
	digest.update(b"vocal-breaths-v1");
	digest.update(
		serde_json::to_vec(&(project, &args.clip_ids, overlap, reduction, &args.regions))
			.map_err(|e| invalid(format!("cannot identify project: {e}")))?,
	);
	let mut candidates = Vec::new();
	for &id in &args.clip_ids {
		let c = VocalClip::find(project, id)?;
		let input = source(&c)?;
		let samples = input.channel(0);
		digest.update((samples.len() as u64).to_le_bytes());
		for s in samples {
			digest.update(s.to_le_bytes());
		}
		let origin = project.tempo.tick_to_seconds(c.clip.start);
		candidates.extend(breaths::detect(samples).into_iter().map(|b| Candidate {
			clip_id: id,
			song_start_seconds: origin + b.start,
			song_end_seconds: origin + b.end,
			score: b.score,
		}));
	}
	candidates.sort_by(|a, b| a.song_start_seconds.total_cmp(&b.song_start_seconds));
	let regions = regions(project, &candidates, overlap);
	digest.update(serde_json::to_vec(&regions).map_err(|e| invalid(e.to_string()))?);
	let preview_id: String = digest
		.finalize()
		.iter()
		.map(|b| format!("{b:02x}"))
		.collect();
	if args.apply && args.preview_id.as_deref() != Some(&preview_id) {
		return Err(invalid(
			"stale or missing preview_id, preview these clips and settings again",
		));
	}
	if let Some(nums) = &args.regions
		&& (nums.is_empty() || nums.iter().any(|n| *n == 0 || *n > regions.len()))
	{
		return Err(invalid(
			"select one or more valid region numbers from this preview",
		));
	}
	let mut commands = Vec::new();
	let mut selected = Vec::new();
	for &id in &args.clip_ids {
		let chosen: Vec<_> = regions
			.iter()
			.filter(|r| {
				r.clip_id == id
					&& args
						.regions
						.as_ref()
						.is_none_or(|nums| nums.contains(&r.number))
			})
			.copied()
			.collect();
		if !chosen.is_empty() {
			selected.extend(chosen.iter().map(|r| r.number));
			if args.apply {
				commands.push(gain_edit(project, id, &chosen, reduction)?);
			}
		}
	}
	let response = json!({
		"preview_id":preview_id, "overlap_only":overlap, "reduction_db":reduction, "ramp_seconds":RAMP,
		"candidates":candidates, "minimum_score":MIN_SCORE, "regions":regions, "selected":selected,
		"applied":!commands.is_empty(), "applied_count": if commands.is_empty(){0}else{selected.len()},
		"method":"Isolated vocal heuristic. Review candidates by ear. Selected gain regions have short ramps inside their boundaries and leave source files untouched."
	});
	Ok((response, commands))
}

pub async fn edit_breaths(session: SharedSession, args: EditBreathsArgs) -> Result<Value> {
	let (key, project) = snapshot(&session, &args.clip_ids)?;
	let (response, commands) = tokio::task::spawn_blocking(move || plan(&project, &args))
		.await
		.map_err(|_| invalid("breath analysis failed"))??;
	let mut guard = session.lock().map_err(|_| invalid("session unavailable"))?;
	check_key(key, guard.change_key())?;
	if !commands.is_empty() {
		guard.document_mut().execute(Command::Batch {
			label: "Reduce vocal breaths".into(),
			commands,
		})?;
	}
	Ok(response)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::session::Session;
	use cadenza_core::Tick;
	use cadenza_engine::{RenderOptions, render_offline};
	use cadenza_model::{Clip, Document, Track, TrackKind};
	use std::path::Path;

	fn session(project: Project) -> SharedSession {
		let mut s = Session::new();
		s.reset(Document::new(project), None);
		s.into_shared()
	}

	fn takes(files: &[PathBuf], duration: f64, offset: f64) -> (Project, Vec<ClipId>) {
		let mut p = Project::new("Vocals");
		let mut ids = Vec::new();
		for (i, file) in files.iter().enumerate() {
			let mut t = Track::new(format!("Take {i}"), TrackKind::Audio);
			let mut c = Clip::audio(
				"Vocal",
				Tick::from_beats(i as f64 * 0.25),
				Tick::from_beats(duration * 2.0),
				file,
			);
			if let ClipContent::Audio { offset_seconds, .. } = &mut c.content {
				*offset_seconds = offset;
			}
			ids.push(c.id);
			t.clips.push(c);
			p.tracks.push(t);
		}
		(p, ids)
	}

	#[tokio::test]
	async fn repeated_words_are_counted_per_take_without_editing() {
		let (p, ids) = takes(&["a.wav".into(), "b.wav".into()], 2.0, 1.0);
		let s = session(p.clone());
		let words = |i: usize, prob: f64| {
			json!({"clip_id":ids[i],"words":[
				{"word":"Air,","start_seconds":0.1,"end_seconds":0.3,"confidence":0.8},
				{"word":"fair","start_seconds":0.4,"end_seconds":0.6,"confidence":0.98},
				{"word":"AIR","start_seconds":0.8,"end_seconds":1.1,"confidence":prob},
				{"word":"air","start_seconds":1.4,"end_seconds":1.6,"confidence":0.99}
			]})
		};
		let mut request = json!({"clip_ids":ids,"word":"air","occurrence":2,"transcripts":[words(0,0.93),words(1,0.12)]});
		let result = locate_words(s.clone(), serde_json::from_value(request.clone()).unwrap())
			.await
			.unwrap();
		let hits = &result["matches"];
		assert_eq!(hits[0]["status"], "located");
		assert_eq!(hits[1]["status"], "uncertain");
		assert_eq!(hits[0]["occurrences"], 3);
		assert_eq!(hits[1]["start_seconds"], 0.8);
		assert_eq!(hits[1]["start_beat"], 1.85);
		assert_eq!(hits[1]["confidence"], 0.12);
		request["occurrence"] = json!(4);
		let missing = locate_words(s.clone(), serde_json::from_value(request.clone()).unwrap())
			.await
			.unwrap();
		assert_eq!(missing["matches"][0]["status"], "missing");
		request["transcripts"][0]["words"][1]["start_seconds"] = json!(0.11);
		assert!(
			locate_words(s.clone(), serde_json::from_value(request.clone()).unwrap())
				.await
				.is_err()
		);
		request["executable"] = json!("/untrusted");
		assert!(serde_json::from_value::<LocateWordsArgs>(request).is_err());
		let guard = s.lock().unwrap();
		assert_eq!(guard.document().project(), &p);
		assert!(!guard.document().can_undo());
	}

	#[test]
	fn duplicate_and_partially_overlapping_speech_timestamps_keep_ordinals_but_abstain() {
		for (start, end) in [(100, 450), (325, 720), (180, 290)] {
			let item = |from: u64, to: u64| {
				json!({
					"text":"air",
					"offsets":{"from":from,"to":to},
					"tokens":[{"text":"air","p":0.97}]
				})
			};
			let output = json!({"transcription":[item(100,450),item(start,end),item(720,960)]});
			let words = parse_speech(&serde_json::to_vec(&output).unwrap(), 1.0).unwrap();
			check_words(&words, 1.0, false).unwrap();
			assert_eq!(words.len(), 3);
			assert_eq!(words[1].start_seconds, start as f64 / 1000.0);
			assert!(words[0].confidence.is_none());
			assert!(words[1].confidence.is_none());
			assert_eq!(words[2].confidence, Some(0.97));
		}
	}

	#[test]
	fn speech_output_preserves_uncertainty_without_extending_audio() {
		let out = json!({"transcription":[
			{"text":"","offsets":{"from":0,"to":120}},
			{"text":" low,","offsets":{"from":120,"to":480},"tokens":[{"text":" low","p":0.87},{"text":",","p":0.1}]},
			{"text":" low","offsets":{"from":540,"to":1100},"tokens":[{"text":" low","p":0.95}]},
			{"text":" surplus","offsets":{"from":1100,"to":1490}}
		]});
		let words = parse_speech(&serde_json::to_vec(&out).unwrap(), 1.0).unwrap();
		assert_eq!(words.len(), 2);
		assert_eq!(words[0].start_seconds, 0.12);
		assert_eq!(words[0].confidence, Some(0.87));
		assert_eq!(words[1].end_seconds, 1.0);
		assert_eq!(words[1].confidence, None);
	}

	fn vocal(file: &Path, mut seed: u32) {
		let mut noise = || {
			seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
			(seed as f32 / u32::MAX as f32 - 0.5) * 0.18
		};
		// A 100 ms file lead-in followed by a quiet pause, an inhale
		// and a bright fricative. The clip omits the lead-in.
		let mut samples = vec![0.1; 1600];
		samples.extend(vec![0.0; 3200]);
		let mut last = noise();
		for i in 0..8000 {
			let n = noise();
			let envelope = (std::f32::consts::PI * i as f32 / 8000.0).sin();
			samples.push(envelope * (n + last) * 0.4);
			last = n;
		}
		for _ in 0..3200 {
			let n = noise();
			samples.push(n - last);
			last = n;
		}
		samples.extend(vec![0.0; 1600]);
		let buffer = AudioBuffer::from_planar(16000, vec![samples]).unwrap();
		audio::export(&buffer, file, &ExportOptions::wav(WavSampleFormat::Float32)).unwrap();
	}

	fn backing_pair(dir: &Path) -> (Project, Vec<ClipId>) {
		let files = [dir.join("a.wav"), dir.join("b.wav")];
		vocal(&files[0], 13);
		vocal(&files[1], 93);
		takes(&files, 1.0, 0.1)
	}

	async fn breaths_request(s: &SharedSession, args: Value) -> Result<Value> {
		edit_breaths(s.clone(), serde_json::from_value(args).unwrap()).await
	}

	#[tokio::test]
	async fn disjoint_breaths_leave_history_empty_until_individual_edits_are_requested() {
		let dir = tempfile::tempdir().unwrap();
		let (mut p, ids) = backing_pair(dir.path());
		p.tracks[1].clips[0].start = Tick::from_beats(2.0);
		let s = session(p);
		let preview = breaths_request(&s, json!({"clip_ids":ids})).await.unwrap();
		assert_eq!(preview["candidates"].as_array().unwrap().len(), 2);
		assert_eq!(preview["regions"], json!([]));
		let result = breaths_request(
			&s,
			json!({
				"clip_ids":ids, "apply":true, "preview_id":preview["preview_id"]
			}),
		)
		.await
		.unwrap();
		assert_eq!(result["applied"], false);
		assert_eq!(result["applied_count"], 0);
		assert!(!s.lock().unwrap().document().can_undo());
		let individual = breaths_request(&s, json!({"clip_ids":ids,"overlap_only":false}))
			.await
			.unwrap();
		assert_eq!(individual["regions"].as_array().unwrap().len(), 2);
	}

	#[test]
	fn coincident_takes_are_reduced_once_and_weak_candidates_do_not_trigger_edits() {
		let p = Project::new("Three takes");
		let mut candidates = [0.9, 0.87, 0.93, 0.6].map(|score| Candidate {
			clip_id: ClipId::new(),
			song_start_seconds: 0.1,
			song_end_seconds: 0.5,
			score,
		});
		assert_eq!(regions(&p, &candidates, true).len(), 3);
		candidates[1].score = 0.1;
		candidates[2].score = 0.1;
		assert!(regions(&p, &candidates, true).is_empty());
	}

	#[tokio::test]
	async fn overlapping_inhales_render_quieter_but_consonants_are_unchanged() {
		let dir = tempfile::tempdir().unwrap();
		let (p, ids) = backing_pair(dir.path());
		let s = session(p.clone());
		let original = std::fs::read(dir.path().join("a.wav")).unwrap();
		let preview = breaths_request(&s, json!({"clip_ids":ids})).await.unwrap();
		assert_eq!(preview["applied"], false);
		assert_eq!(preview["applied_count"], 0);
		assert_eq!(preview["regions"].as_array().unwrap().len(), 2, "{preview}");
		let a = &preview["regions"][0];
		let b = &preview["regions"][1];
		assert_eq!(a["start_beat"], b["start_beat"]);
		assert_eq!(a["end_beat"], b["end_beat"]);
		assert!(a["song_start_seconds"].as_f64().unwrap() > 0.325);
		assert!(b["song_end_seconds"].as_f64().unwrap() < 0.7);
		assert!(!s.lock().unwrap().document().can_undo());
		let args = json!({"clip_ids":ids,"apply":true,"preview_id":preview["preview_id"]});
		let applied = breaths_request(&s, args.clone()).await.unwrap();
		assert_eq!(applied["applied"], true);
		assert_eq!(applied["applied_count"], 2);
		let changed = s.lock().unwrap().document().project().clone();
		assert_eq!(changed.tracks[0].clips.len(), 1);
		let dry = render_offline(&p, &RenderOptions::default()).unwrap().left;
		let wet = render_offline(&changed, &RenderOptions::default())
			.unwrap()
			.left;
		let expected = cadenza_core::db_to_gain(-9.0);
		let mut peak = 0.0_f32;
		for i in 0..dry.len() {
			let time = i as f64 / 48000.0;
			if (0.45..0.55).contains(&time) {
				peak = peak.max(dry[i].abs());
				assert!((wet[i] - dry[i] * expected).abs() < 1e-6);
			}
			if !(0.325..0.7).contains(&time) {
				assert_eq!(wet[i], dry[i], "unexpected edit at {time}");
			}
		}
		assert!(peak > 0.01);
		assert_eq!(std::fs::read(dir.path().join("a.wav")).unwrap(), original);
		assert!(breaths_request(&s, args).await.is_err());
		let mut guard = s.lock().unwrap();
		guard.document_mut().undo().unwrap();
		assert_eq!(guard.document().project(), &p);
		assert!(!guard.document().can_undo());
		guard.document_mut().redo().unwrap();
		assert_eq!(guard.document().project(), &changed);
	}

	#[tokio::test]
	async fn source_gain_preserves_every_outside_sample_at_fractional_boundaries() {
		let dir = tempfile::tempdir().unwrap();
		let (mut original, ids) = backing_pair(dir.path());
		original.tempo.set_point(Tick::ZERO, 118.0);
		original.tempo.set_point(Tick(1561), 113.0);
		for (i, t) in original.tracks.iter_mut().enumerate() {
			t.clips[0].start = Tick(960 + i as i64 * 133);
			let ClipContent::Audio { offset_seconds, .. } = &mut t.clips[0].content else {
				unreachable!()
			};
			*offset_seconds = 0.091367;
		}
		let s = session(original.clone());
		let preview = breaths_request(&s, json!({"clip_ids":ids})).await.unwrap();
		let applied = breaths_request(
			&s,
			json!({
				"clip_ids":ids,"apply":true,"preview_id":preview["preview_id"]
			}),
		)
		.await
		.unwrap();
		assert_eq!(applied["applied_count"], 2, "{preview}");
		let edited = s.lock().unwrap().document().project().clone();
		for sample_rate in [44100, 48000] {
			let opts = RenderOptions {
				sample_rate,
				..Default::default()
			};
			let sr = f64::from(sample_rate);
			for bpm in [118.0, 103.0] {
				for (i, &id) in ids.iter().enumerate() {
					let mut dry = original.clone();
					let mut wet = edited.clone();
					for p in [&mut dry, &mut wet] {
						p.tempo.set_point(Tick::ZERO, bpm);
						p.tracks.remove(1 - i);
					}
					let clip = &wet.tracks[0].clips[0];
					assert_eq!(clip.id, id);
					let ClipContent::Audio {
						offset_seconds,
						gain_regions,
						..
					} = &clip.content
					else {
						unreachable!()
					};
					assert_eq!(gain_regions.len(), 1);
					let gain = gain_regions[0];
					let origin = original.tempo.tick_to_seconds(clip.start) - offset_seconds;
					let region = &preview["regions"][i];
					assert_eq!(region["clip_id"], json!(id));
					let requested_start = region["song_start_seconds"].as_f64().unwrap();
					let requested_end = region["song_end_seconds"].as_f64().unwrap();
					assert!((gain.start_seconds + origin - requested_start).abs() < 1e-10);
					assert!((gain.end_seconds + origin - requested_end).abs() < 1e-10);
					let start = wet.tempo.tick_to_sample(clip.start, sr) as f64;
					let offset = (offset_seconds * sr).round();
					let before = render_offline(&dry, &opts).unwrap().left;
					let after = render_offline(&wet, &opts).unwrap().left;
					assert_eq!(before.len(), after.len());
					let mut changed = 0;
					for (j, (old, new)) in before.iter().zip(&after).enumerate() {
						let file_time = (j as f64 - start + offset) / sr;
						if !(gain.start_seconds..gain.end_seconds).contains(&file_time) {
							assert_eq!(
								old, new,
								"unexpected edit at frame {j} at {sample_rate} Hz, {bpm} BPM"
							);
						} else if old != new {
							changed += 1;
						}
					}
					assert!(changed > 1000);
				}
			}
		}
	}

	#[tokio::test]
	async fn source_gains_survive_and_overlaps_fail_before_any_take_changes() {
		let dir = tempfile::tempdir().unwrap();
		let (mut original, ids) = backing_pair(dir.path());
		let existing = ClipGainRegion {
			start_seconds: 0.85,
			end_seconds: 0.95,
			gain_db: -2.0,
			ramp_seconds: 0.01,
		};
		let ClipContent::Audio { gain_regions, .. } = &mut original.tracks[0].clips[0].content
		else {
			unreachable!()
		};
		gain_regions.push(existing);
		let s = session(original.clone());
		let preview = breaths_request(&s, json!({"clip_ids":ids, "regions":[1]}))
			.await
			.unwrap();
		breaths_request(
			&s,
			json!({
				"clip_ids":ids, "regions":[1], "apply":true, "preview_id":preview["preview_id"]
			}),
		)
		.await
		.unwrap();
		let edited = s.lock().unwrap().document().project().clone();
		let ClipContent::Audio { gain_regions, .. } = &edited.tracks[0].clips[0].content else {
			unreachable!()
		};
		assert_eq!(gain_regions.len(), 2);
		assert_eq!(gain_regions[1], existing);
		assert!(gain_regions[0].end_seconds < existing.start_seconds);
		// Reverse the order so the candidate on the untouched take is
		// planned before the conflict on the previously edited take.
		let reversed = [ids[1], ids[0]];
		let preview = breaths_request(&s, json!({"clip_ids":reversed}))
			.await
			.unwrap();
		let result = breaths_request(
			&s,
			json!({
				"clip_ids":reversed, "apply":true, "preview_id":preview["preview_id"]
			}),
		)
		.await;
		assert!(
			result
				.unwrap_err()
				.to_string()
				.contains("overlaps an existing gain")
		);
		let mut guard = s.lock().unwrap();
		assert_eq!(guard.document().project(), &edited);
		guard.document_mut().undo().unwrap();
		assert_eq!(guard.document().project(), &original);
	}

	#[tokio::test]
	async fn selective_commit_binds_settings_and_audio_across_fresh_sessions() {
		let dir = tempfile::tempdir().unwrap();
		let (p, ids) = backing_pair(dir.path());
		let preview = breaths_request(&session(p.clone()), json!({"clip_ids":ids, "regions":[1]}))
			.await
			.unwrap();
		let request =
			json!({"clip_ids":ids,"preview_id":preview["preview_id"],"apply":true,"regions":[1]});
		let mut shifted = p.clone();
		shifted.tracks[0].clips[0].start = Tick::from_beats(1.0);
		assert!(
			breaths_request(&session(shifted), request.clone())
				.await
				.is_err()
		);
		let s = session(p.clone());
		let mut expanded = request.clone();
		expanded.as_object_mut().unwrap().remove("regions");
		assert!(breaths_request(&s, expanded).await.is_err());
		let mut swapped = request.clone();
		swapped["regions"] = json!([2]);
		assert!(breaths_request(&s, swapped).await.is_err());
		assert!(!s.lock().unwrap().document().can_undo());
		let mut bad = request.clone();
		bad["reduction_db"] = json!(12);
		assert!(breaths_request(&s, bad).await.is_err());
		let out = breaths_request(&s, request.clone()).await.unwrap();
		assert_eq!(out["applied_count"], 1);
		assert_eq!(
			s.lock().unwrap().document().project().tracks[1],
			p.tracks[1]
		);
		vocal(&dir.path().join("b.wav"), 52);
		assert!(breaths_request(&session(p), request).await.is_err());
		assert!(check_key((1, 2), (1, 3)).is_err());
		assert!(check_key((1, 2), (2, 2)).is_err());
	}

	/// Optional live smoke test with two authorized recordings of the same
	/// repeated word. The caller provides a platform path list of test takes.
	#[tokio::test]
	#[ignore = "requires configured offline speech engine, CADENZA_TEST_ASR_TAKES and CADENZA_TEST_ASR_WORD"]
	async fn local_recognizer_on_two_takes() {
		let paths = std::env::var_os("CADENZA_TEST_ASR_TAKES").unwrap();
		let files: Vec<_> = std::env::split_paths(&paths).collect();
		assert_eq!(files.len(), 2);
		let (p, ids) = takes(&files, 30.0, 0.0);
		let s = session(p);
		let out = locate_words(
			s.clone(),
			serde_json::from_value(json!({
				"clip_ids":ids, "word":std::env::var("CADENZA_TEST_ASR_WORD").unwrap(),"occurrence":2
			}))
			.unwrap(),
		)
		.await
		.unwrap();
		for hit in out["matches"].as_array().unwrap() {
			assert_ne!(hit["status"], "missing", "{out}");
			assert!(hit["start_seconds"].as_f64().unwrap() > 0.0);
			assert!(hit["end_seconds"].as_f64().unwrap() > hit["start_seconds"].as_f64().unwrap());
		}
		assert!(!s.lock().unwrap().document().can_undo());
	}
}
