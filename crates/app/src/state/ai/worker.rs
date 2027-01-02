//! The AI worker: one thread with its own tokio runtime that owns the conversation
//! ([`SessionAgent`]) and everything that may block (model requests, the secret store).
//! The UI talks to it through channels and polls its events once per frame, so it never
//! waits on the network or the keyring. The agent edits the app's shared session one
//! tool call at a time; the app picks those edits up with its per-frame sync.

use super::job::{Job, Ledger};
use crate::i18n::{tr, trf};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use cadenza_agent::observer::{AgentEvent, AgentObserver, Subagent, SubagentEvent};
use cadenza_agent::provider::ProviderError;
use cadenza_agent::session::RUN_SUBAGENTS;
use cadenza_agent::session::{RequestStatus, actionable_error};
use cadenza_agent::{
	AppContext, CancelToken, EngineerBrief, SessionAgent, SessionBackend, TuningBrief,
};
use cadenza_mcp::SharedSession;
use serde_json::{Value, json};

use super::secrets::{KeySource, SecretStore, resolve_key};
use super::settings::AiSettings;
use crate::audio::Waker;

/// The app builds the selected session backend. Tests inject scripted responses.
pub use cadenza_agent::session::BackendFactory as ProviderFactory;

pub fn default_factory() -> ProviderFactory {
	Arc::new(|config| SessionBackend::build(config).map_err(|e| e.to_string()))
}

/// What kind of request a run is.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Pass {
	/// The chat request itself.
	Chat,
	/// A mix pass by the sound engineer.
	Engineer(EngineerBrief),
	/// A read-only explain request (the text sent; the run's `request` is what the chat
	/// shows).
	Explain(String),
	/// A tuning pass by the tuning engineer on one audio clip.
	Tuning(TuningBrief),
}

pub enum Command {
	Run {
		job: Box<Job>,
		request: String,
		pass: Pass,
		context: Box<AppContext>,
		settings: AiSettings,
		listening: cadenza_agent::listen::AudioAccess,
		preset_access: cadenza_agent::session::PresetAccess,
	},
	/// Starts a new conversation.
	Clear,
	/// Stores (`Some`) or forgets (`None`) the key of the settings' provider.
	StoreKey {
		settings: AiSettings,
		key: Option<String>,
	},
	/// Reports where the key of the settings' provider comes from.
	CheckKey(AiSettings),
}

/// How a request ended, for the chat.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
	pub status: RequestStatus,
	pub suggestions: cadenza_agent::session::Suggestions,
	/// Actionable error text (no key, network, budget...).
	pub error: Option<String>,
	/// The error is about credentials: offer the settings.
	pub needs_settings: bool,
	pub edited: bool,
	pub undo_label: String,
	pub cost_usd: f64,
	pub estimated: bool,
	pub total_usd: f64,
}

#[derive(Debug)]
pub(super) enum Event {
	Edit(Box<crate::state::activity::Activity>),
	MemberPlan(Subagent, String),
	Ledger(Box<Ledger>),
	Plan(Vec<String>, usize),
	TextDelta(String),
	ThinkingDelta(String),
	Text(String),
	Thinking(String),
	ToolCall {
		agent: Option<Subagent>,
		name: String,
		args: String,
		targets: Vec<(String, String)>,
	},
	ToolResult {
		agent: Option<Subagent>,
		name: String,
		ok: bool,
		summary: String,
		result: Option<String>,
	},
	/// Spending of the running request so far.
	Cost {
		request_usd: f64,
		estimated: bool,
	},
	/// A retry restarts the turn: drop its partial text.
	Retry(String),
	Notice(String),
	Finished(Finished),
	KeyStatus(KeySource),
	KeyStored(Result<String, String>),
}

/// Forwards agent events to the UI thread.
struct Forward {
	job: Option<Mutex<Box<Job>>>,
	cancel: CancelToken,
	tx: Sender<Event>,
	waker: Option<Waker>,
	session: SharedSession,
}

impl Forward {
	fn record(&self, action: impl FnOnce(&mut Job) -> Result<(), String>) {
		if let Some(job) = &self.job {
			let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
			if let Err(e) = action(&mut job) {
				job.error = Some(e);
				self.cancel.cancel();
			}
		}
	}

	fn tool(&self, agent: Option<Subagent>, name: &str, args: &str) {
		self.send(Event::ToolCall {
			agent,
			name: name.into(),
			args: args.into(),
			targets: super::targets::capture(&self.session, args),
		});
	}

	fn result(&self, agent: Option<Subagent>, name: &str, summary: &str, result: Option<&Value>) {
		self.record(|job| {
			if let Some(mut edit) = job.capture_edit(&self.session, name)? {
				edit.agent = agent.clone();
				self.send(Event::Edit(Box::new(edit)));
			}
			job.after(name, summary, result.is_some())
		});
		self.send(Event::ToolResult {
			agent,
			name: name.to_owned(),
			ok: result.is_some(),
			summary: summary.to_owned(),
			result: result.and_then(|value| chat_result(value, summary)),
		});
	}

	fn send(&self, event: Event) {
		let _ = self.tx.send(event);
		if let Some(w) = &self.waker {
			w();
		}
	}

	fn check_tool(
		&self,
		agent: Option<&Subagent>,
		call: &cadenza_agent::types::ToolCall,
	) -> Result<(), String> {
		if let Some(job) = &self.job {
			let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
			let result = job.before(&self.session, call, agent);
			if job.error.is_some() {
				self.cancel.cancel();
			}
			result?;
		}
		Ok(())
	}
}

impl AgentObserver for Forward {
	fn before_tool(&self, call: &cadenza_agent::types::ToolCall) -> Result<(), String> {
		self.check_tool(None, call)
	}

	fn before_subagent_tool(
		&self,
		agent: &Subagent,
		call: &cadenza_agent::types::ToolCall,
	) -> Result<(), String> {
		self.check_tool(Some(agent), call)
	}

	fn on_plan(&self, steps: &[String], completed: usize) -> Result<(), String> {
		if let Some(job) = &self.job {
			let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
			let prior = &job.ledger;
			if completed < prior.completed
				|| !steps.starts_with(&prior.plan[..prior.completed.min(prior.plan.len())])
			{
				return Err("Keep already completed stages unchanged when continuing.".into());
			}
			if let Err(e) = job.plan(&self.session, steps, completed) {
				job.error = Some(e.clone());
				self.cancel.cancel();
				return Err(e);
			}
		}
		self.send(Event::Plan(steps.to_owned(), completed));
		Ok(())
	}

	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&Value>) {
		self.result(None, name, summary, result);
	}

	fn on_subagent(&self, agent: &Subagent, event: SubagentEvent<'_>) {
		let actor = Some(agent.clone());
		match event {
			SubagentEvent::Started { task, .. } => self.send(Event::ToolCall {
				agent: actor,
				name: RUN_SUBAGENTS.into(),
				args: task.into(),
				targets: Vec::new(),
			}),
			SubagentEvent::Plan { steps, completed } => {
				let plan = steps
					.iter()
					.enumerate()
					.map(|(i, s)| format!("{} {s}", if i < completed { "✔" } else { "○" }))
					.collect::<Vec<_>>()
					.join("\n");
				self.send(Event::MemberPlan(agent.clone(), plan));
			}
			SubagentEvent::ToolCall { name, args } => self.tool(actor, name, args),
			SubagentEvent::ToolResult {
				name,
				summary,
				result,
			} => self.result(actor, name, summary, result),
			SubagentEvent::Finished { status, report } => self.send(Event::ToolResult {
				agent: actor,
				name: RUN_SUBAGENTS.into(),
				ok: *status == RequestStatus::Completed,
				summary: report.into(),
				result: None,
			}),
		}
	}

	fn on_event(&self, event: &AgentEvent<'_>) {
		let e = match event {
			AgentEvent::TextDelta(t) => Event::TextDelta((*t).to_owned()),
			AgentEvent::ThinkingDelta(t) => Event::ThinkingDelta((*t).to_owned()),
			AgentEvent::Text(t) => Event::Text((*t).to_owned()),
			AgentEvent::Thinking(t) => Event::Thinking((*t).to_owned()),
			AgentEvent::ToolCall { name, args } => return self.tool(None, name, args),
			AgentEvent::ToolResult { name, ok, summary } => Event::ToolResult {
				agent: None,
				name: (*name).to_owned(),
				ok: *ok,
				summary: (*summary).to_owned(),
				result: None,
			},
			AgentEvent::Usage {
				total_cost_usd,
				estimated,
				..
			} => Event::Cost {
				request_usd: *total_cost_usd,
				estimated: *estimated,
			},
			AgentEvent::Retry { reason, .. } => Event::Retry((*reason).to_owned()),
			AgentEvent::Notice(t) => Event::Notice((*t).to_owned()),
			AgentEvent::TurnStarted { .. } | AgentEvent::Final(_) => return,
		};
		self.send(e);
	}
}

const RESULT_BYTES: usize = 8 * 1024;

/// Serialize on the worker, stopping as soon as the result exceeds the chat budget.
/// A short JSON summary already gives the UI the entire result.
fn chat_result(value: &Value, summary: &str) -> Option<String> {
	let mut bytes = [0; RESULT_BYTES];
	let mut encode = |value: &Value| {
		let mut remaining = &mut bytes[..];
		serde_json::to_writer(&mut remaining, value).ok()?;
		Some(RESULT_BYTES - remaining.len())
	};
	// If even the names and tempo map overflow, fall back to counts.
	let len = encode(value)
		.or_else(|| encode(&result_fields(value, true)))
		.or_else(|| encode(&result_fields(value, false)))?;
	let text = std::str::from_utf8(&bytes[..len]).ok()?;
	(text != summary).then(|| text.to_owned())
}

/// Retain measurements, names and exact list lengths. Never substitute a
/// prefix of a list, which would undercount tracks, notes or issues.
fn result_fields(value: &Value, keep_lists: bool) -> Value {
	let small = |field: &Value| serde_json::to_writer(&mut [0; 1024][..], field).is_ok();
	let mut out = json!({});
	if let Some(items) = value.as_array() {
		out["count"] = items.len().into();
	} else if let Some(fields) = value.as_object() {
		for (key, field) in fields.iter().take(64) {
			if key.len() > 64 {
				continue;
			}
			match field {
				Value::Array(items) => {
					out[format!("{key}_count")] = items.len().into();
					if !keep_lists {
						continue;
					}
					if key == "tempo" && small(field) {
						out[key] = field.clone();
					} else if matches!(key.as_str(), "tracks" | "markers")
						&& items.len() <= 64
						&& items
							.iter()
							.all(|i| i["name"].as_str().is_some_and(|s| s.len() <= 64))
					{
						out[key] = items.iter().map(|i| json!({"name": i["name"]})).collect();
					}
				}
				Value::Object(_) if key == "report" => {
					out[key] = result_fields(field, keep_lists);
				}
				Value::Object(_)
					if matches!(
						key.as_str(),
						"master" | "file" | "targets" | "translation" | "arrangement"
					) =>
				{
					out[key] = if small(field) {
						field.clone()
					} else {
						result_fields(field, false)
					};
				}
				Value::Object(_) => {}
				Value::String(s) if s.len() > 512 => {}
				_ => out[key] = field.clone(),
			}
		}
	}
	out["truncated"] = true.into();
	out
}

pub struct Worker {
	tx: Sender<Command>,
	rx: Receiver<Event>,
	cancel: CancelToken,
}

impl Drop for Worker {
	fn drop(&mut self) {
		self.cancel.cancel();
	}
}

pub struct WorkerSetup {
	pub session: SharedSession,
	pub factory: ProviderFactory,
	pub store: Arc<dyn SecretStore>,
	/// Where `.env` lookups start.
	pub env_dir: PathBuf,
	/// Folder of this chat session (transcript; files of unsaved projects).
	pub session_dir: PathBuf,
	pub cancel: CancelToken,
	pub waker: Option<Waker>,
}

impl Worker {
	pub fn start(setup: WorkerSetup) -> Self {
		let cancel = setup.cancel.clone();
		let (tx, commands) = channel::<Command>();
		let (events, rx) = channel::<Event>();
		let session = setup.session.clone();
		let wake = setup.waker.clone();
		std::thread::Builder::new()
			.name("cadenza-ai".into())
			.spawn(move || {
				// Keep the receiver connected until a panicking run's undo
				// group has been closed. The editor can then recover the ledger.
				let _guard = events.clone();
				let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
					run(setup, commands, events)
				}));
				if result.is_err() {
					session
						.lock()
						.unwrap_or_else(|e| e.into_inner())
						.document_mut()
						.end_group();
					drop(_guard);
					if let Some(wake) = wake {
						wake();
					}
				}
			})
			.expect("spawning the AI thread");
		Self { tx, rx, cancel }
	}

	pub fn send(&self, command: Command) -> bool {
		self.tx.send(command).is_ok()
	}

	pub(super) fn try_poll(&self) -> Result<Event, std::sync::mpsc::TryRecvError> {
		self.rx.try_recv()
	}
}

fn run(setup: WorkerSetup, commands: Receiver<Command>, events: Sender<Event>) {
	let mut forward = Forward {
		cancel: setup.cancel.clone(),
		job: None,
		tx: events,
		waker: setup.waker.clone(),
		session: setup.session.clone(),
	};
	let runtime = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(r) => r,
		Err(e) => {
			forward.send(Event::Finished(failure(trf(
				"the AI thread could not start: {e}",
				&[("e", &e)],
			))));
			return;
		}
	};
	let transcript = setup.session_dir.join("transcript.jsonl");
	let mut agent: Option<SessionAgent> = None;
	while let Ok(command) = commands.recv() {
		match command {
			Command::Run {
				mut job,
				request,
				pass,
				context,
				settings,
				listening,
				preset_access,
			} => {
				let (key, source) =
					resolve_key(settings.provider, &setup.env_dir, setup.store.as_ref());
				if key.is_none() && settings.provider.needs_key() {
					let mut f = failure(trf(
						"No API key for {name}: add one in AI settings, or set {key_env} in the environment or a .env file.",
						&[
							("name", &settings.provider.name()),
							("key_env", &settings.provider.key_env().unwrap_or_default()),
						],
					));
					f.needs_settings = true;
					forward.send(Event::KeyStatus(source));
					forward.send(Event::Finished(f));
					continue;
				}
				let config = settings.session_config(key, transcript.clone());
				let mut provider = match (setup.factory)(&config.provider) {
					Ok(p) => p,
					Err(e) => {
						forward.send(Event::Finished(failure(trf(
							"Cannot set up the provider: {e}",
							&[("e", &e)],
						))));
						continue;
					}
				};
				if let SessionBackend::Codex(c) = &mut provider {
					c.set_audio_access(listening);
				}
				let ready = match agent.as_mut() {
					Some(a) => a.reconfigure(config, provider).map(|_| ()),
					None => SessionAgent::with_backend(config, provider, setup.session.clone())
						.map(|a| agent = Some(a)),
				};
				if let Err(e) = ready {
					forward.send(Event::Finished(failure(e.to_string())));
					continue;
				}
				let a = agent.as_mut().expect("set above");
				a.enable_planning();
				a.enable_preset_save(preset_access);
				a.enable_subagents(setup.factory.clone());
				if let Err(e) = job.start(&setup.session, tr("Before agent edits")) {
					forward.send(Event::Finished(failure(e)));
					continue;
				}
				forward.job = Some(Mutex::new(job));
				let result = runtime.block_on(async {
					match &pass {
						Pass::Engineer(brief) => {
							a.run_engineer_pass(brief, &context, &forward, &setup.cancel)
								.await
						}
						Pass::Tuning(brief) => {
							a.run_tuning_pass(brief, &context, &forward, &setup.cancel)
								.await
						}
						Pass::Explain(text) => {
							a.run_explain(text, &context, &forward, &setup.cancel).await
						}
						Pass::Chat => {
							a.run_request(&request, &context, &forward, &setup.cancel)
								.await
						}
					}
				});
				let mut finished = match result {
					Ok(outcome) => {
						let needs_settings = matches!(
							outcome.error,
							Some(ProviderError::Credentials(_))
								| Some(ProviderError::Http {
									status: 401 | 403 | 404,
									..
								})
						);
						let error = match (&outcome.status, &outcome.error) {
							(_, Some(err)) => Some(actionable_error(err)),
							(RequestStatus::Failed(why), None) => Some(why.clone()),
							(RequestStatus::Refused, _) => {
								Some(tr("The model declined to continue.").into())
							}
							_ => None,
						};
						Finished {
							status: outcome.status,
							suggestions: outcome.suggestions,
							error,
							needs_settings,
							edited: outcome.edited,
							undo_label: outcome.undo_label,
							cost_usd: outcome.budget.spent_usd,
							estimated: outcome.budget.estimated_usd > 0.0,
							total_usd: outcome.total_usd,
						}
					}
					Err(e) => failure(e.to_string()),
				};
				let mut job = forward
					.job
					.take()
					.expect("active job")
					.into_inner()
					.unwrap_or_else(|e| e.into_inner());
				if let Some(e) = job
					.error
					.take()
					.or_else(|| job.finish(&setup.session).err())
				{
					finished.error = Some(e.clone());
					finished.status = RequestStatus::Failed(e);
				}
				let ledger = std::mem::take(&mut job.ledger);
				drop(job);
				forward.send(Event::Ledger(Box::new(ledger)));
				forward.send(Event::Finished(finished));
			}
			Command::Clear => {
				if let Some(a) = agent.as_mut() {
					a.clear();
				}
			}
			Command::StoreKey { settings, key } => {
				let Some(account) = settings.provider.account() else {
					continue;
				};
				let result = match key {
					Some(k) => setup
						.store
						.set(account, k.trim())
						.map(|_| trf("Key saved in {name}", &[("name", &setup.store.name())])),
					None => setup
						.store
						.delete(account)
						.map(|_| tr("Stored key removed").to_owned()),
				};
				forward.send(Event::KeyStored(result));
				let (_, source) =
					resolve_key(settings.provider, &setup.env_dir, setup.store.as_ref());
				forward.send(Event::KeyStatus(source));
			}
			Command::CheckKey(settings) => {
				let (_, source) =
					resolve_key(settings.provider, &setup.env_dir, setup.store.as_ref());
				forward.send(Event::KeyStatus(source));
			}
		}
	}
}

pub(super) fn failure(message: String) -> Finished {
	Finished {
		status: RequestStatus::Failed(message.clone()),
		suggestions: Default::default(),
		error: Some(message),
		needs_settings: false,
		edited: false,
		undo_label: String::new(),
		cost_usd: 0.0,
		estimated: false,
		total_usd: 0.0,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn chat_reuses_short_summaries_and_keeps_complete_json_up_to_the_byte_limit() {
		let value = json!({"name": "Bäß"});
		assert!(chat_result(&value, &value.to_string()).is_none());
		let exact = json!(["é".repeat((RESULT_BYTES - 4) / 2)]);
		assert_eq!(exact.to_string().len(), RESULT_BYTES);
		assert_eq!(chat_result(&exact, "...").unwrap(), exact.to_string());
		let larger = json!(["é".repeat(RESULT_BYTES / 2)]);
		let result = chat_result(&larger, "...").unwrap();
		assert_eq!(
			serde_json::from_str::<Value>(&result).unwrap(),
			json!({"count": 1, "truncated": true})
		);
	}

	#[test]
	fn chat_preserves_analysis_when_the_report_exceeds_the_model_limit() {
		let master = json!({"lufs_integrated": -14.2, "true_peak_db": -1.0});
		let value = json!({
			"path": "mix.wav",
			"report": {
				"master": master, "duration_seconds": 18.5,
				"tracks": [{"name": "Bass", "data": "x".repeat(32_000)}],
				"issues": vec!["clipping"; 5000]
			}
		});
		let result = chat_result(&value, "-14.2 LUFS, true peak -1.0 dBTP, 18 s").unwrap();
		assert!(result.len() <= RESULT_BYTES);
		let details: Value = serde_json::from_str(&result).unwrap();
		assert_eq!(details["path"], "mix.wav");
		assert_eq!(details["report"]["master"], master);
		assert_eq!(details["report"]["duration_seconds"], 18.5);
		assert_eq!(details["report"]["tracks"][0]["name"], "Bass");
		assert_eq!(details["report"]["issues_count"], 5000);
		assert!(details["report"].get("issues").is_none());
	}

	#[test]
	fn large_name_lists_cannot_displace_the_project_counts() {
		let names = vec![json!({"name": "x".repeat(64)}); 64];
		let value = json!({"name": "Set", "tracks": names, "markers": names});
		let result = chat_result(&value, "...").unwrap();
		assert!(result.len() <= RESULT_BYTES);
		let details: Value = serde_json::from_str(&result).unwrap();
		assert_eq!(details["truncated"], true);
		assert_eq!(details["tracks_count"], 64);
		assert_eq!(details["markers_count"], 64);
		assert!(details.get("tracks").is_none());
		assert!(details.get("markers").is_none());
	}
}
