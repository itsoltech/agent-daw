//! The AI producer chat: conversation state for the chat panel and the controller that
//! drives the background worker ([`worker`]). No egui here (unit-tested).
//!
//! Editing while the AI works — the decision: the AI's edits of one request form ONE undo
//! step ("AI: <request>", a document undo group closed when the request ends), and while
//! a request runs the user's edit commands are refused (the edit panels are shown
//! read-only; undo/redo, open/new and imports wait), except values coming from plugin
//! editor windows, which are queued and applied right after. Transport stays usable. Stop
//! cancels at the next tool boundary (or aborts the model call in flight) and still
//! closes the group, so whatever was done remains one undo step. Interleaving user edits
//! inside the group would make "undo the AI request" undo user work too, and queueing
//! arbitrary gestures against a project that changes underneath them is fragile.

pub mod archive;
pub mod assets;
pub mod checkpoint;
mod job;
pub mod markdown;
#[cfg(test)]
mod projects;
#[cfg(test)]
mod scenarios;
pub mod secrets;
pub mod settings;
pub(crate) mod targets;
pub mod work;
pub mod worker;

use crate::i18n::{tr, trf};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use cadenza_agent::{AppContext, CancelToken, EngineerBrief, RequestStatus, TuningBrief};
use cadenza_mcp::SharedSession;

use crate::audio::Waker;
use secrets::{KeySource, SecretStore, SystemSecretStore};
use settings::{AiSettings, ProviderKind};
use worker::{Event, Finished, ProviderFactory, Worker, WorkerSetup};

/// One row of the chat.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ChatItem {
	User(String),
	Assistant {
		text: String,
		streaming: bool,
	},
	Thinking {
		text: String,
		streaming: bool,
	},
	Tool {
		#[serde(default, skip_serializing_if = "Option::is_none")]
		agent: Option<cadenza_agent::observer::Subagent>,
		name: String,
		args: String,
		/// Target labels and names before the tool edited the project.
		targets: Vec<(String, String)>,
		/// `None` while running.
		ok: Option<bool>,
		summary: String,
		/// Compact successful MCP JSON when the summary doesn't already contain it.
		result: Option<String>,
	},
	Notice(String),
	/// A failure the user can act on; `settings` offers the AI settings.
	Error {
		text: String,
		settings: bool,
	},
	/// End of a request: what it cost and how it ended.
	Footer {
		provider: ProviderKind,
		status: String,
		cost_usd: f64,
		estimated: bool,
		total_usd: f64,
		undo_label: Option<String>,
	},
}

/// The request in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
	pub provider: ProviderKind,
	pub request: String,
	pub started: Instant,
	pub cost_usd: f64,
	pub estimated: bool,
	/// Stop was pressed.
	pub stopping: bool,
}

pub struct AiChat {
	pub(crate) team: super::activity::TeamActivity,
	pub work: work::Work,
	storage: work::Storage,
	pub settings: AiSettings,
	/// Shared with the active Codex session so a decision affects pending audio requests.
	pub listening: cadenza_agent::listen::AudioAccess,
	pub preset_access: cadenza_agent::session::PresetAccess,
	preset_saved: bool,
	pub items: Vec<ChatItem>,
	/// The input box.
	pub input: String,
	/// Spending of this app session's conversation.
	pub total_usd: f64,
	pub running: Option<Running>,
	/// Where the current provider's key comes from (after a check).
	pub key_source: Option<KeySource>,
	/// Outcome of the last key save/removal.
	pub key_message: Option<Result<String, String>>,
	/// The AI settings dialog is open.
	pub settings_open: bool,
	/// A key typed into the settings dialog (cleared once handed to the worker).
	pub key_input: String,
	conversation_id: u64,
	session_dir: PathBuf,
	env_dir: PathBuf,
	worker: Option<Worker>,
	cancel: CancelToken,
	factory: ProviderFactory,
	store: Arc<dyn SecretStore>,
	waker: Option<Waker>,
}

/// `sessions` in the state folder (`$XDG_STATE_HOME/cadenza` or `~/.local/state/cadenza` on
/// Linux; see [`cadenza_core::paths`]).
pub fn sessions_dir() -> PathBuf {
	cadenza_core::paths::state_dir().join("sessions")
}

fn next_conversation_id() -> u64 {
	static NEXT: AtomicU64 = AtomicU64::new(1);
	NEXT.fetch_add(1, Ordering::Relaxed)
}

impl AiChat {
	/// The app's chat: real providers, the OS secret store, a new session folder.
	pub fn new(waker: Option<Waker>) -> Self {
		let stamp = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map(|d| d.as_secs())
			.unwrap_or_default();
		let dir = sessions_dir().join(format!("chat-{stamp}-{}", std::process::id()));
		Self::with_parts(
			worker::default_factory(),
			Arc::new(SystemSecretStore::new()),
			dir,
			std::env::current_dir().unwrap_or_default(),
			waker,
		)
	}

	/// A chat with injected parts (tests: scripted providers, in-memory keys).
	pub fn with_parts(
		factory: ProviderFactory,
		store: Arc<dyn SecretStore>,
		session_dir: PathBuf,
		env_dir: PathBuf,
		waker: Option<Waker>,
	) -> Self {
		Self {
			team: Default::default(),
			work: work::Work::new(),
			storage: work::Storage::default(),
			settings: AiSettings::default(),
			listening: cadenza_agent::listen::AudioAccess::default(),
			preset_access: Default::default(),
			preset_saved: false,
			items: Vec::new(),
			input: String::new(),
			total_usd: 0.0,
			running: None,
			key_source: None,
			key_message: None,
			settings_open: false,
			key_input: String::new(),
			conversation_id: next_conversation_id(),
			session_dir,
			env_dir,
			worker: None,
			cancel: CancelToken::new(),
			factory,
			store,
			waker,
		}
	}

	/// Only the last completed reply in this conversation may offer follow-ups.
	pub fn suggestions(&self) -> &[String] {
		if self.busy() || self.work.paused {
			return &[];
		}
		self.work.suggestions.labels()
	}

	pub fn busy(&self) -> bool {
		self.running.is_some()
	}

	/// Process-local identity for UI state tied to the current conversation.
	pub(crate) fn conversation_id(&self) -> u64 {
		self.conversation_id
	}

	/// This chat session's folder (transcript, files of unsaved projects).
	pub fn session_dir(&self) -> &Path {
		&self.session_dir
	}

	/// The JSONL transcript (written once the first request runs).
	pub fn transcript_path(&self) -> PathBuf {
		self.session_dir.join("transcript.jsonl")
	}

	fn worker(&mut self, session: &SharedSession) -> &Worker {
		if self.worker.is_none() {
			self.worker = Some(Worker::start(WorkerSetup {
				session: session.clone(),
				factory: self.factory.clone(),
				store: self.store.clone(),
				env_dir: self.env_dir.clone(),
				session_dir: self.session_dir.clone(),
				cancel: self.cancel.clone(),
				waker: self.waker.clone(),
			}));
		}
		self.worker.as_ref().expect("started above")
	}

	/// Sends a request (ignored while one runs or when empty). Returns whether it was sent.
	pub fn send(&mut self, request: &str, context: AppContext, session: &SharedSession) -> bool {
		if cadenza_agent::session::is_advice_request(request) {
			// Keep the read-only capability if a paused job is resumed with feedback.
			return self.send_explain(request, request.to_owned(), context, session);
		}
		self.send_with(request, worker::Pass::Chat, context, session)
	}

	/// Sends a read-only explain request (`text`, see `prompt::explain_request`), shown
	/// in the chat as `label`: the agent may only read, so it leaves no undo step.
	pub fn send_explain(
		&mut self,
		label: &str,
		text: String,
		context: AppContext,
		session: &SharedSession,
	) -> bool {
		self.send_with(label, worker::Pass::Explain(text), context, session)
	}

	/// Runs a sound-engineer mix pass (one undo step "AI mix pass"); shown in the chat as
	/// `label`. Returns whether it was sent.
	pub fn send_mix_pass(
		&mut self,
		label: &str,
		brief: EngineerBrief,
		context: AppContext,
		session: &SharedSession,
	) -> bool {
		self.send_with(label, worker::Pass::Engineer(brief), context, session)
	}

	/// Runs a tuning pass on one audio clip (one undo step "AI tuning pass"); shown in the
	/// chat as `label`. Returns whether it was sent.
	pub fn send_tuning_pass(
		&mut self,
		label: &str,
		brief: TuningBrief,
		context: AppContext,
		session: &SharedSession,
	) -> bool {
		self.send_with(label, worker::Pass::Tuning(brief), context, session)
	}

	fn send_with(
		&mut self,
		request: &str,
		pass: worker::Pass,
		mut context: AppContext,
		session: &SharedSession,
	) -> bool {
		let request = request.trim().to_owned();
		if request.is_empty() || self.busy() {
			return false;
		}
		if self.work.paused && !self.work.continuing {
			return false;
		}
		let job = match self.prepare_job(&request, &pass, &mut context) {
			Ok(job) => job,
			Err(e) => {
				self.work.continuing = false;
				self.work.notice = Some(e);
				return false;
			}
		};
		self.cancel.reset();
		self.items.push(ChatItem::User(request.clone()));
		self.team = Default::default();
		self.running = Some(Running {
			provider: self.settings.provider,
			request: request.clone(),
			started: Instant::now(),
			cost_usd: 0.0,
			estimated: false,
			stopping: false,
		});
		if !self.persist() {
			self.running = None;
			self.work.active = false;
			self.work.paused = true;
			self.release_job();
			return false;
		}
		let settings = self.settings.clone();
		self.listening.set_mode(self.settings.audio_permission);
		let listening = self.listening.clone();
		let preset_access = self.preset_access.clone();
		let sent = self.worker(session).send(worker::Command::Run {
			job: Box::new(job),
			request,
			pass,
			context: Box::new(context),
			settings,
			listening,
			preset_access,
		});
		if !sent {
			self.worker = None;
			self.running = None;
			self.end_job(&RequestStatus::Failed(String::new()));
			self.items.push(ChatItem::Error {
				text: tr("Interrupted. Check the project before resuming.").into(),
				settings: false,
			});
		}
		sent
	}

	/// Stops the running request at the next tool boundary.
	pub fn stop(&mut self) {
		if let Some(r) = &mut self.running {
			self.work.stop();
			r.stopping = true;
			self.cancel.cancel();
		}
	}

	/// Starts a new conversation (not while a request runs).
	pub fn clear(&mut self) {
		if self.busy() {
			return;
		}
		self.new_chat();
	}

	/// Asks the worker where the selected provider's key comes from.
	pub fn check_key(&mut self, session: &SharedSession) {
		let settings = self.settings.clone();
		self.worker(session)
			.send(worker::Command::CheckKey(settings));
	}

	/// Stores the typed key (`Some`) or removes the stored one (`None`).
	pub fn store_key(&mut self, key: Option<String>, session: &SharedSession) {
		self.key_input.clear();
		let settings = self.settings.clone();
		self.worker(session)
			.send(worker::Command::StoreKey { settings, key });
	}

	/// Applies the worker's events to the chat; returns the requests that finished.
	pub fn poll(&mut self) -> Vec<Finished> {
		self.draft_changed();
		let mut finished = Vec::new();
		let Some(w) = &self.worker else {
			return finished;
		};
		let mut events = Vec::new();
		let disconnected = loop {
			match w.try_poll() {
				Ok(e) => events.push(e),
				Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
				Err(std::sync::mpsc::TryRecvError::Empty) => break false,
			}
		};
		if disconnected {
			self.worker = None;
		}
		for event in events {
			if let Some(f) = self.apply(event) {
				finished.push(f);
			}
		}
		if disconnected && self.busy() {
			self.interrupted();
			let error = tr("Interrupted. Check the project before resuming.").to_owned();
			if let Some(f) = self.apply(Event::Finished(worker::failure(error))) {
				finished.push(f);
			}
		}
		finished
	}

	/// Only rows in the current request can receive updates. Search newest first.
	fn current_request_rev(&mut self) -> impl Iterator<Item = &mut ChatItem> {
		self.items
			.iter_mut()
			.rev()
			.take_while(|item| !matches!(item, ChatItem::User(_) | ChatItem::Footer { .. }))
	}

	fn apply(&mut self, event: Event) -> Option<Finished> {
		match event {
			Event::Plan(steps, completed) => {
				self.work.plan = steps;
				self.work.completed = completed;
			}
			Event::Ledger(ledger) => self.ledger(*ledger),
			Event::TextDelta(t) => match self.items.last_mut() {
				Some(ChatItem::Assistant {
					text,
					streaming: true,
				}) => text.push_str(&t),
				_ => self.items.push(ChatItem::Assistant {
					text: t,
					streaming: true,
				}),
			},
			Event::ThinkingDelta(t) => match self.items.last_mut() {
				Some(ChatItem::Thinking {
					text,
					streaming: true,
				}) => text.push_str(&t),
				_ => self.items.push(ChatItem::Thinking {
					text: t,
					streaming: true,
				}),
			},
			Event::Thinking(full) => self.finish_streamed(full, true),
			Event::Text(full) => self.finish_streamed(full, false),
			Event::Edit(edit) => self.team.record(*edit),
			Event::MemberPlan(agent, plan) => {
				if let Some(ChatItem::Tool { result, .. }) = self.current_request_rev().find(|row|
					matches!(row, ChatItem::Tool { agent: Some(a), name, .. } if a == &agent && name == cadenza_agent::session::RUN_SUBAGENTS)
				) {
					*result = Some(plan);
				}
			}
			Event::ToolCall {
				agent,
				name,
				args,
				targets,
			} => {
				self.close_streams();
				if name == cadenza_agent::session::RUN_SUBAGENTS && agent.is_some() {
					self.team.active = true;
				}
				self.items.push(ChatItem::Tool {
					agent,
					name,
					args,
					targets,
					ok: None,
					summary: String::new(),
					result: None,
				});
			}
			Event::ToolResult {
				agent,
				name,
				ok,
				summary,
				result,
			} => {
				self.preset_saved |= ok && name == "save_preset";
				let slot = self.current_request_rev().find_map(|item| match item {
					ChatItem::Tool {
						agent: a,
						name: n,
						ok: o @ None,
						summary: s,
						result: r,
						..
					} if *n == name && *a == agent => Some((o, s, r)),
					_ => None,
				});
				match slot {
					Some((o, s, r)) => {
						*o = Some(ok);
						*s = summary;
						if result.is_some() {
							*r = result;
						}
					}
					None => self.items.push(ChatItem::Tool {
						agent,
						name,
						args: String::new(),
						targets: Vec::new(),
						ok: Some(ok),
						summary,
						result,
					}),
				}
			}
			Event::Cost {
				request_usd,
				estimated,
			} => {
				if let Some(r) = &mut self.running {
					r.cost_usd = request_usd;
					r.estimated |= estimated;
				}
			}
			Event::Retry(reason) => {
				// The turn starts over: its partial text would be repeated.
				if matches!(
					self.items.last(),
					Some(
						ChatItem::Assistant {
							streaming: true,
							..
						} | ChatItem::Thinking {
							streaming: true,
							..
						}
					)
				) {
					self.items.pop();
				}
				self.items.push(ChatItem::Notice(trf(
					"retrying: {reason}",
					&[("reason", &reason)],
				)));
			}
			Event::Notice(text) if self.work.pausing && text.starts_with("stopped:") => (),
			Event::Notice(text) => self.items.push(ChatItem::Notice(text)),
			Event::KeyStatus(source) => self.key_source = Some(source),
			Event::KeyStored(result) => self.key_message = Some(result),
			Event::Finished(f) => {
				self.close_streams();
				if f.status == RequestStatus::Completed
					&& self.running.as_ref().is_some_and(|r| !r.stopping)
					&& f.suggestions
						.labels()
						.iter()
						.all(|s| archive::safe_text(s) == s)
				{
					self.work.suggestions = f.suggestions.clone();
				}
				let provider = self
					.running
					.take()
					.map_or(self.settings.provider, |r| r.provider);
				self.total_usd += f.cost_usd;
				if let Some(text) = &f.error {
					self.items.push(ChatItem::Error {
						text: text.clone(),
						settings: f.needs_settings,
					});
					if f.needs_settings {
						self.settings_open = true;
					}
				}
				let status = match &f.status {
					RequestStatus::Completed => "done",
					RequestStatus::Cancelled if self.work.pausing => tr("Paused"),
					RequestStatus::Cancelled => "stopped",
					RequestStatus::BudgetExhausted => tr("budget reached"),
					RequestStatus::MaxTurns => tr("turn limit reached"),
					RequestStatus::Refused => "declined",
					RequestStatus::Failed(_) => "failed",
				};
				self.items.push(ChatItem::Footer {
					provider,
					status: status.into(),
					cost_usd: f.cost_usd,
					estimated: f.estimated,
					total_usd: self.total_usd,
					undo_label: f.edited.then(|| f.undo_label.clone()),
				});
				self.end_job(&f.status);
				return Some(f);
			}
		}
		None
	}

	/// The complete text of a turn replaces what streamed in (or is added if nothing did).
	fn finish_streamed(&mut self, full: String, thinking: bool) {
		let slot = self.current_request_rev().find(|item| match item {
			ChatItem::Thinking { streaming, .. } if thinking => *streaming,
			ChatItem::Assistant { streaming, .. } if !thinking => *streaming,
			_ => false,
		});
		let item = if thinking {
			ChatItem::Thinking {
				text: full,
				streaming: false,
			}
		} else {
			ChatItem::Assistant {
				text: full,
				streaming: false,
			}
		};
		if let Some(slot) = slot {
			*slot = item;
		} else {
			self.items.push(item);
		}
	}

	fn close_streams(&mut self) {
		for item in self.current_request_rev() {
			if let ChatItem::Assistant { streaming, .. } | ChatItem::Thinking { streaming, .. } =
				item
			{
				*streaming = false;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::state::tests::ai_chat::{chat_state, wait};
	use cadenza_agent::scripted::ScriptedTurn;

	#[test]
	fn conversation_id_changes_on_creation_and_only_when_clear_succeeds() {
		let mut chat = chat_state(vec![ScriptedTurn::text("Done")], 0, true);
		let state = &mut chat.state;
		let id = state.ai.conversation_id();
		let other = AiChat::new(None).conversation_id();
		assert_ne!(id, other);

		assert!(state.send_ai("Hello"));
		state.ai.clear();
		assert_eq!(state.ai.conversation_id(), id);
		wait(state);
		assert_eq!(state.ai.conversation_id(), id);
		state.ai.clear();
		assert!(state.ai.items.is_empty());
		assert_ne!(state.ai.conversation_id(), id);
		assert_ne!(state.ai.conversation_id(), other);
	}

	#[test]
	fn events_leave_unfinished_rows_from_previous_requests_alone() {
		let mut chat = AiChat::new(None);
		chat.items.push(ChatItem::User("First".into()));
		chat.apply(Event::ToolCall {
			agent: None,
			name: "get_project".into(),
			args: "{}".into(),
			targets: Vec::new(),
		});
		chat.apply(Event::TextDelta("Partial".into()));
		chat.apply(Event::ThinkingDelta("Partial thought".into()));
		let history = chat.items.clone();

		chat.items.push(ChatItem::User("Second".into()));
		chat.apply(Event::Text("Answer".into()));
		chat.apply(Event::ToolResult {
			agent: None,
			name: "get_project".into(),
			ok: true,
			summary: "OK".into(),
			result: Some("{}".into()),
		});
		chat.apply(Event::ThinkingDelta("New thought".into()));
		chat.close_streams();
		assert_eq!(chat.items[..history.len()], history);
		assert!(matches!(
			&chat.items[history.len()..],
			[
				ChatItem::User(_),
				ChatItem::Assistant {
					streaming: false,
					..
				},
				ChatItem::Tool { ok: Some(true), result: Some(value), .. },
				ChatItem::Thinking {
					streaming: false,
					..
				},
			] if value == "{}"
		));
	}
}
