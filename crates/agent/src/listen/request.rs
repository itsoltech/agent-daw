//! Resolve tool arguments against a single immutable project revision. Never
//! infer IDs from selection descriptions, which can include user-supplied names.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cadenza_core::{ClipId, Tick, TrackId};
use cadenza_mcp::tools::audio::AUDIO_EXTENSIONS;
use cadenza_model::{Project, TrackKind};
use serde_json::{Value, json};

use super::{BUS, CLIP, COMPARE, NAME, REFERENCE, SELECTION, TRACK, render};
use crate::{AppContext, tools::PathPolicy};

pub(super) enum Source {
	Master,
	Channels {
		tracks: Vec<TrackId>,
		clips: HashSet<ClipId>,
	},
	Reference(Reference),
	Comparison {
		before_seconds: f64,
	},
}

pub(super) struct Request {
	pub source: Source,
	pub label: String,
	pub start: Tick,
	pub end: Tick,
	pub seconds: f64,
	pub metadata: Value,
}

fn label(kind: &str, name: &str) -> String {
	let clean: String = name
		.chars()
		.filter(|c| {
			!c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
		})
		.take(64)
		.collect();
	format!("{kind} · {clean}")
}

impl Request {
	pub fn new(
		name: &str,
		args: &Value,
		project: &Project,
		before: &Project,
		context: &AppContext,
		policy: &PathPolicy,
	) -> Result<Self, String> {
		let mut fields = args.as_object().cloned().ok_or("Expected an object.")?;
		let mut bounds = if name == SELECTION
			&& !fields.contains_key("start_beat")
			&& !fields.contains_key("end_beat")
		{
			None
		} else {
			let mut beat = |key| {
				fields
					.remove(key)
					.and_then(|v| v.as_f64())
					.ok_or("Supply both start_beat and end_beat as numbers.")
			};
			Some(render::ticks(beat("start_beat")?, beat("end_beat")?)?)
		};
		let (source, label, mut metadata) = match name {
			NAME => (Source::Master, "Master".into(), json!({"source":"master"})),
			TRACK | BUS => {
				let key = if name == TRACK { "track_id" } else { "bus_id" };
				let track = fields
					.remove(key)
					.and_then(|v| v.as_str()?.parse().ok())
					.and_then(|id| project.track(id))
					.ok_or("Unknown track or bus ID.")?;
				let kind = match (name, track.kind) {
					(TRACK, TrackKind::Instrument | TrackKind::Audio) => "Track",
					(BUS, TrackKind::Bus) => "Bus",
					_ => return Err(
						"Expected an audio or instrument track for track_id, or a bus for bus_id."
							.into(),
					),
				};
				(
					Source::Channels {
						tracks: vec![track.id],
						clips: HashSet::new(),
					},
					label(kind, &track.name),
					json!({"source":kind.to_lowercase(), (key):track.id}),
				)
			}
			CLIP => {
				let id = fields
					.remove("clip_id")
					.and_then(|v| v.as_str()?.parse().ok())
					.ok_or("Invalid clip_id.")?;
				let (track, clip) = project.find_clip(id).ok_or("Unknown clip ID.")?;
				narrow(&mut bounds, (clip.start, clip_end(clip)?))?;
				(
					Source::Channels {
						tracks: vec![track.id],
						clips: HashSet::from([id]),
					},
					label("Clip", &clip.name),
					json!({"source":"clip","clip_id":id}),
				)
			}
			SELECTION if !context.selected_clip_ids.is_empty() => {
				let clips = context
					.selected_clip_ids
					.iter()
					.copied()
					.collect::<HashSet<_>>();
				let tracks = selected_tracks(project, &clips, &mut bounds)?;
				let count = clips.len();
				(
					Source::Channels { tracks, clips },
					format!("Selection · {count}"),
					json!({"source":"selection","clip_count":count}),
				)
			}
			SELECTION => {
				if !context.selected_clips.is_empty() {
					return Err("The selected clips could not be identified.".into());
				}
				let (start, end) = context
					.loop_beats
					.ok_or("Select clips or enable a loop first.")?;
				narrow(&mut bounds, render::ticks(start, end)?)?;
				(Source::Master, "Loop".into(), json!({"source":"selection"}))
			}
			REFERENCE => {
				let path = fields.remove("path");
				let raw = match &path {
					Some(value) => value.as_str().ok_or("Invalid reference path.")?,
					None => context
						.reference_file
						.as_deref()
						.ok_or("Choose a reference or specify a project audio file.")?,
				};
				let reference = Reference::resolve(policy, raw)?;
				let label = label(
					"Reference",
					&reference
						.path
						.file_name()
						.unwrap_or_default()
						.to_string_lossy(),
				);
				(
					Source::Reference(reference),
					label,
					json!({"source":"reference"}),
				)
			}
			COMPARE => {
				let (start, end) = bounds.ok_or("Missing comparison range.")?;
				let before_seconds = render::checked_frames(before, start, end)? as f64
					/ f64::from(render::SAMPLE_RATE);
				(
					Source::Comparison { before_seconds },
					"B · After".into(),
					json!({"source":"comparison"}),
				)
			}
			_ => return Err("Unknown listening tool.".into()),
		};
		if !fields.is_empty() {
			return Err("Unexpected listening arguments. Use only the advertised fields.".into());
		}
		let (start, end) = bounds.ok_or("Missing audio range.")?;
		let frames = if matches!(source, Source::Reference(_)) {
			let samples = render::samples(project, start, end)?;
			samples.end - samples.start
		} else {
			render::checked_frames(project, start, end)? as u64
		};
		let seconds = frames as f64 / f64::from(render::SAMPLE_RATE);
		metadata["start_beat"] = json!(start.beats());
		metadata["end_beat"] = json!(end.beats());
		metadata["seconds"] = json!(seconds);
		metadata["format"] = json!("WAV");
		if !matches!(source, Source::Comparison { .. }) {
			metadata["label"] = json!(label);
		}
		Ok(Self {
			source,
			label,
			start,
			end,
			seconds,
			metadata,
		})
	}
}

fn clip_end(clip: &cadenza_model::Clip) -> Result<Tick, String> {
	clip.start
		.0
		.checked_add(clip.length.0)
		.map(Tick)
		.ok_or_else(|| "Invalid clip position.".into())
}

/// Scan once even when the editor has selected thousands of clips.
fn selected_tracks(
	project: &Project,
	clips: &HashSet<ClipId>,
	bounds: &mut Option<(Tick, Tick)>,
) -> Result<Vec<TrackId>, String> {
	let mut first = Tick(i64::MAX);
	let mut last = Tick::ZERO;
	let mut tracks = Vec::new();
	let mut found = 0;
	for track in &project.tracks {
		let mut included = false;
		for clip in track.clips.iter().filter(|clip| clips.contains(&clip.id)) {
			first = first.min(clip.start);
			last = last.max(clip_end(clip)?);
			found += 1;
			included = true;
		}
		if included {
			tracks.push(track.id);
		}
	}
	if found != clips.len() {
		return Err("A selected clip no longer exists.".into());
	}
	narrow(bounds, (first, last))?;
	Ok(tracks)
}

fn narrow(bounds: &mut Option<(Tick, Tick)>, (first, last): (Tick, Tick)) -> Result<(), String> {
	let (start, end) = *bounds.get_or_insert((first, last));
	if start < first || end > last {
		return Err("Choose a range inside the clip or selection.".into());
	}
	Ok(())
}

/// File identity mirrors the engine's decoded-audio cache. Check again after
/// approval and after rendering, including the canonical path of the file.
#[derive(PartialEq)]
pub(super) struct Reference {
	pub path: PathBuf,
	size: u64,
	modified: SystemTime,
}

impl Reference {
	fn resolve(policy: &PathPolicy, raw: &str) -> Result<Self, String> {
		const INVALID: &str = "Use an existing project audio file or the user's chosen reference.";
		let candidate = Path::new(raw.trim());
		// resolve_read also supports output paths. Require an existing directory
		// first so this read-only operation never creates subdirectories.
		if candidate.is_relative() || candidate.starts_with(policy.root()) {
			let dir = candidate.parent().and_then(Path::to_str).ok_or(INVALID)?;
			policy.resolve_dir(dir).map_err(|_| INVALID)?;
		}
		let path = policy
			.resolve_read(raw, AUDIO_EXTENSIONS)
			.map_err(|_| INVALID)?;
		if !path
			.extension()
			.and_then(|s| s.to_str())
			.is_some_and(|ext| {
				AUDIO_EXTENSIONS
					.iter()
					.any(|allowed| ext.eq_ignore_ascii_case(allowed))
			}) {
			return Err(INVALID.into());
		}
		Self::inspect(&path).ok_or_else(|| INVALID.into())
	}

	fn inspect(path: &Path) -> Option<Self> {
		if cadenza_core::paths::real_path(path).ok()? != path {
			return None;
		}
		let meta = path.metadata().ok()?;
		meta.is_file().then_some(Self {
			path: path.to_owned(),
			size: meta.len(),
			modified: meta.modified().ok()?,
		})
	}

	pub fn check(&self) -> Result<(), String> {
		if Self::inspect(&self.path).as_ref() != Some(self) {
			return Err("Reference file changed. Audio not sent.".into());
		}
		Ok(())
	}
}
