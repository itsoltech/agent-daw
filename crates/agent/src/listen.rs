//! Consent for bounded offline excerpts in an isolated Codex turn.
//! The observer sees the request and metadata, never the WAV payload.
mod render;
mod request;

use std::sync::{Arc, Mutex};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use cadenza_mcp::{ChangeKey, SharedSession};
use cadenza_model::Project;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::{AppContext, CancelToken, tools::PathPolicy};

pub const NAME: &str = "listen_to_mix";
pub const TRACK: &str = "listen_to_track";
pub const CLIP: &str = "listen_to_clip";
pub const BUS: &str = "listen_to_bus";
pub const SELECTION: &str = "listen_to_selection";
pub const REFERENCE: &str = "listen_to_reference";
pub const COMPARE: &str = "compare_audio";

const TOOLS: [(&str, &str); 7] = [
	(NAME, "Listen to the current master mix."),
	(
		TRACK,
		"Listen to one audio or instrument track post-fader, before sends, output buses and master effects. Use its track_id from get_project.",
	),
	(
		CLIP,
		"Listen only to one clip through its track's processing. Use clip_id from get_project and a range inside the clip in song beats.",
	),
	(
		BUS,
		"Listen to a bus post-fader, including its routed inputs and sends into it. Pass the bus track's ID as bus_id.",
	),
	(
		SELECTION,
		"Listen to the clips selected when the request started, or the master in the active loop if no clips are selected. Omit both beats for the full selection or give both to narrow it.",
	),
	(
		REFERENCE,
		"Listen to a reference file from the project folder (path), or omit path for the user's chosen reference. Count beats from file start at the project tempo.",
	),
	(
		COMPARE,
		"After edits, compare the master before this request (A) and now (B) at matched loudness. Both excerpts require consent. Audio arrives in A, B order.",
	),
];

pub fn is_listen(name: &str) -> bool {
	TOOLS.iter().any(|&(tool, _)| tool == name)
}

pub(crate) fn definitions() -> impl Iterator<Item = Value> {
	TOOLS.into_iter().map(|(name, purpose)| {
		let mut properties = json!({
			"start_beat":{"type":"number","minimum":0},
			"end_beat":{"type":"number","exclusiveMinimum":0}
		});
		let mut required = vec!["start_beat", "end_beat"];
		match name {
			SELECTION => required.clear(),
			REFERENCE => properties["path"] = json!({"type":"string","minLength":1}),
			TRACK | CLIP | BUS => {
				let id = match name {
					TRACK => "track_id",
					CLIP => "clip_id",
					_ => "bus_id",
				};
				properties[id] = json!({"type":"string","format":"uuid"});
				required.push(id);
			}
			_ => {}
		}
		json!({
			"type":"function", "name":name, "deferLoading":false,
			"description":format!("{purpose} Use zero-based project beats, end exclusive, up to 15 seconds. Requires audio input and permission. Never retry a denial."),
			"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
		})
	})
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioPermission {
	#[default]
	Ask,
	AllowAll,
	Block,
}

#[derive(Clone, Debug)]
pub struct AudioRequest {
	pub id: u64,
	pub project: String,
	pub source: String,
	pub model: String,
	pub provider: String,
	pub start_beat: f64,
	pub end_beat: f64,
	pub seconds: f64,
}

#[derive(Default)]
struct State {
	mode: AudioPermission,
	version: u64,
	next: u64,
	pending: Option<(AudioRequest, oneshot::Sender<bool>)>,
}

/// One gate shared by the editor and its single AI worker. Each approval is
/// consumed by exactly one call, even if a stale dialog is clicked later.
#[derive(Clone, Default)]
pub struct AudioAccess(Arc<Mutex<State>>);

impl AudioAccess {
	fn state(&self) -> std::sync::MutexGuard<'_, State> {
		self.0.lock().unwrap_or_else(|e| e.into_inner())
	}

	pub fn set_mode(&self, mode: AudioPermission) {
		let mut state = self.state();
		if state.mode != mode {
			state.mode = mode;
			state.version += 1;
			state.pending = None;
		}
	}

	pub fn pending(&self) -> Option<AudioRequest> {
		self.state().pending.as_ref().map(|(r, _)| r.clone())
	}

	pub fn answer(&self, id: u64, allow: bool) -> bool {
		let mut state = self.state();
		state
			.pending
			.take_if(|(request, _)| request.id == id)
			.is_some_and(|(_, reply)| reply.send(allow).is_ok())
	}

	/// Approve the displayed call and remember the choice for future calls.
	pub fn allow_all(&self, id: u64) -> bool {
		let mut state = self.state();
		if state
			.pending
			.take_if(|(request, _)| request.id == id)
			.is_some_and(|(_, reply)| reply.send(true).is_ok())
		{
			state.mode = AudioPermission::AllowAll;
			true
		} else {
			false
		}
	}

	async fn authorize(
		&self,
		mut request: AudioRequest,
		cancel: &CancelToken,
	) -> Result<u64, String> {
		let (version, id, rx) = {
			let mut state = self.state();
			match state.mode {
				AudioPermission::Block => return Err("Audio sharing is blocked.".into()),
				AudioPermission::AllowAll => return Ok(state.version),
				AudioPermission::Ask => {}
			}
			let (tx, rx) = oneshot::channel();
			state.next += 1;
			request.id = state.next;
			state.pending = Some((request, tx));
			(state.version, state.next, rx)
		};
		let allowed = tokio::select! {
			biased;
			_ = cancel.cancelled() => false,
			reply = rx => matches!(reply, Ok(true)),
		};
		let mut state = self.state();
		state.pending.take_if(|(r, _)| r.id == id);
		if allowed && state.version == version {
			Ok(version)
		} else {
			Err(
				"Audio was not shared. Respect this decision and continue without listening."
					.into(),
			)
		}
	}
}

const CHANGED: &str = "The request, project or permission changed. Audio not sent.";
const UNAVAILABLE: &str = "Project is unavailable.";

/// Exactly one editing turn. Never carry the before snapshot, selection or
/// reference policy over to the next user request, even on a reused thread.
pub(crate) struct Turn<'a> {
	session: SharedSession,
	access: &'a AudioAccess,
	context: &'a AppContext,
	policy: &'a PathPolicy,
	initial: ChangeKey,
	before: Arc<Project>,
}

pub(crate) struct Excerpt {
	pub urls: Vec<String>,
	pub metadata: Value,
	version: u64,
	revision: ChangeKey,
}

impl<'a> Turn<'a> {
	pub fn new(
		session: SharedSession,
		access: &'a AudioAccess,
		context: &'a AppContext,
		policy: &'a PathPolicy,
	) -> Result<Self, String> {
		let (initial, before) = {
			let state = session.lock().map_err(|_| UNAVAILABLE)?;
			(
				state.change_key(),
				Arc::new(state.document().project().clone()),
			)
		};
		Ok(Self {
			session,
			access,
			context,
			policy,
			initial,
			before,
		})
	}

	fn current(&self, version: u64, revision: ChangeKey, cancel: &CancelToken) -> bool {
		let unchanged = self
			.session
			.lock()
			.is_ok_and(|s| s.change_key() == revision);
		unchanged && self.access.state().version == version && !cancel.is_cancelled()
	}

	pub fn valid(&self, excerpt: &Excerpt, cancel: &CancelToken) -> bool {
		self.current(excerpt.version, excerpt.revision, cancel)
	}

	pub async fn excerpt(
		&self,
		name: &str,
		args: &Value,
		model: &str,
		provider: &str,
		cancel: &CancelToken,
	) -> Result<Excerpt, String> {
		if cancel.is_cancelled() {
			return Err(CHANGED.into());
		}
		if self.access.state().mode == AudioPermission::Block {
			return Err("Audio sharing is blocked.".into());
		}
		let (revision, project) = {
			let state = self.session.lock().map_err(|_| UNAVAILABLE)?;
			let revision = state.change_key();
			if revision.0 != self.initial.0 {
				return Err(CHANGED.into());
			}
			let snapshot = if revision == self.initial {
				if name == COMPARE {
					return Err("There are no edits to compare in this request.".into());
				}
				self.before.clone()
			} else {
				Arc::new(state.document().project().clone())
			};
			(revision, snapshot)
		};
		let mut request = request::Request::new(
			name,
			args,
			&project,
			&self.before,
			self.context,
			self.policy,
		)?;
		let prompt = |source: &str, seconds| AudioRequest {
			id: 0,
			project: project.name.clone(),
			source: source.to_owned(),
			start_beat: request.start.beats(),
			end_beat: request.end.beats(),
			seconds,
			model: model.into(),
			provider: provider.into(),
		};
		// In Ask mode each half of a comparison consumes its own grant.
		// A denial, cancellation or stale revision discards the entire pair.
		let version = self.access.state().version;
		if !self.current(version, revision, cancel) {
			return Err(CHANGED.into());
		}
		if let request::Source::Comparison { before_seconds } = request.source {
			self.access
				.authorize(prompt("A · Before", before_seconds), cancel)
				.await?;
			if !self.current(version, revision, cancel) {
				return Err(CHANGED.into());
			}
		}
		self.access
			.authorize(prompt(&request.label, request.seconds), cancel)
			.await?;
		if !self.current(version, revision, cancel) {
			return Err(CHANGED.into());
		}
		request.metadata["model"] = json!(model);
		let before = self.before.clone();
		let stop = cancel.clone();
		let task = tokio::task::spawn_blocking(move || {
			let urls = request.render(project, &before, &stop)?;
			Ok(Excerpt {
				urls,
				metadata: request.metadata,
				version,
				revision,
			})
		});
		tokio::select! {
			biased;
			_ = cancel.cancelled() => Err(CHANGED.into()),
			result = task => result.map_err(|_| "Audio rendering failed.")?,
		}
	}
}

impl request::Request {
	fn render(
		&mut self,
		mut project: Arc<Project>,
		before: &Project,
		cancel: &CancelToken,
	) -> Result<Vec<String>, String> {
		use request::Source;
		let (start, end) = (self.start, self.end);
		let audio = match &self.source {
			Source::Master => render::audio(&project, start, end, None)?,
			Source::Channels { tracks, clips } => {
				if !clips.is_empty() {
					for track in &mut Arc::make_mut(&mut project).tracks {
						if tracks.contains(&track.id) {
							// A freeze is the entire track and might include unapproved clips.
							track.freeze = None;
							track.clips.retain(|c| clips.contains(&c.id));
						}
					}
				}
				render::audio(&project, start, end, Some(tracks))?
			}
			Source::Reference(reference) => {
				reference.check()?;
				let frames = render::samples(&project, start, end)?;
				let audio =
					cadenza_engine::render_file_range(&reference.path, render::SAMPLE_RATE, frames)
						.map_err(
							|_| "Could not decode that range. Choose a range within the audio file.",
						)?;
				reference.check()?;
				audio
			}
			Source::Comparison { before_seconds } => {
				let mut a = render::audio(before, start, end, None)?;
				if cancel.is_cancelled() {
					return Err(CHANGED.into());
				}
				let mut b = render::audio(&project, start, end, None)?;
				let (method, [ga, gb]) = render::match_loudness(&mut a, &mut b)?;
				self.metadata["loudness_match"] = json!(method);
				self.metadata["a"] =
					json!({"label":"A · Before","seconds":before_seconds,"gain_db":ga});
				self.metadata["b"] =
					json!({"label":self.label,"seconds":self.seconds,"gain_db":gb});
				return Ok(vec![url(a)?, url(b)?]);
			}
		};
		Ok(vec![url(audio)?])
	}
}

fn url(audio: cadenza_engine::StereoBuffer) -> Result<String, String> {
	let wav = render::encode(&audio.left, &audio.right)?;
	if wav.len() > 3_000_000 {
		return Err("Audio excerpt exceeds the size limit.".to_owned());
	}
	let mut url = String::from("data:audio/wav;base64,");
	STANDARD.encode_string(wav, &mut url);
	Ok(url)
}

#[cfg(test)]
mod tests;
