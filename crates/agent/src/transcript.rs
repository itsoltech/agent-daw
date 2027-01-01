//! `session.jsonl`: one JSON object per line recording requests (metadata only), responses
//! (finish reason, usage, cost), tool calls, retries and the outcome — for debugging and
//! cost audits. Never contains credentials.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::error::AgentError;
use crate::observer::{AgentEvent, AgentObserver, clip};
use crate::session::suggestions;

pub struct Transcript {
	path: PathBuf,
	file: Arc<Mutex<File>>,
	agent: Option<usize>,
}

impl Transcript {
	/// Creates (truncates) the transcript file.
	pub fn create(path: &Path) -> Result<Self, AgentError> {
		let file = File::create(path).map_err(|e| AgentError::io(path, e))?;
		Ok(Self {
			path: path.to_path_buf(),
			file: Arc::new(Mutex::new(file)),
			agent: None,
		})
	}

	pub fn path(&self) -> &Path {
		&self.path
	}

	/// One append stream per conversation, including concurrent model calls.
	pub(crate) fn for_agent(&self, id: usize) -> Self {
		Self {
			path: self.path.clone(),
			file: self.file.clone(),
			agent: Some(id),
		}
	}

	fn record_tool_result(&self, name: &str, ok: bool, summary: &str) {
		self.record(
			"tool_result",
			json!({ "name": name, "ok": ok, "summary": summary }),
		);
	}

	/// Appends one record. Write failures are ignored: the transcript is diagnostic and
	/// must never abort a session that is otherwise working.
	pub fn record(&self, kind: &str, mut data: Value) {
		let ts = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map(|d| d.as_secs_f64())
			.unwrap_or_default();
		if let Value::Object(map) = &mut data {
			map.insert("ts".into(), json!(ts));
			map.insert("kind".into(), json!(kind));
			if let Some(id) = self.agent {
				map.insert("agent".into(), json!(id));
			}
		} else {
			data = json!({ "ts": ts, "kind": kind, "data": data });
		}
		let mut line = data.to_string();
		line.push('\n');
		let mut file = self.file.lock().unwrap_or_else(|p| p.into_inner());
		let _ = file.write_all(line.as_bytes());
		let _ = file.flush();
	}
}

/// Forwards events to the caller's observer and records the auditable ones.
pub(crate) struct TeeObserver<'a> {
	pub user: &'a dyn AgentObserver,
	pub transcript: &'a Transcript,
	pub suggestions: Option<Mutex<suggestions::Stream>>,
}

impl AgentObserver for TeeObserver<'_> {
	fn before_tool(&self, call: &crate::types::ToolCall) -> Result<(), String> {
		self.user.before_tool(call)
	}

	fn on_plan(&self, steps: &[String], completed: usize) -> Result<(), String> {
		self.user.on_plan(steps, completed)?;
		self.transcript
			.record("plan", json!({"steps":steps, "completed":completed}));
		Ok(())
	}

	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&Value>) {
		self.transcript
			.record_tool_result(name, result.is_some(), summary);
		self.user.on_tool_result(name, summary, result);
	}

	fn on_event(&self, event: &AgentEvent<'_>) {
		// Filter before both the desktop stream and the diagnostic transcript.
		let clean;
		let event = match (&self.suggestions, event) {
			(Some(stream), AgentEvent::TextDelta(delta)) => {
				let visible = stream.lock().unwrap_or_else(|e| e.into_inner()).push(delta);
				if !visible.is_empty() {
					self.user.on_event(&AgentEvent::TextDelta(&visible));
				}
				return;
			}
			(Some(stream), AgentEvent::Text(text)) => {
				*stream.lock().unwrap_or_else(|e| e.into_inner()) = suggestions::Stream::default();
				clean = AgentEvent::Text(suggestions::split(text).0);
				&clean
			}
			(Some(stream), AgentEvent::Retry { .. } | AgentEvent::TurnStarted { .. }) => {
				*stream.lock().unwrap_or_else(|e| e.into_inner()) = suggestions::Stream::default();
				event
			}
			_ => event,
		};
		match event {
			AgentEvent::ToolCall { name, args } => self.transcript.record(
				"tool_call",
				json!({ "name": name, "args": clip(args, 4000) }),
			),
			AgentEvent::ToolResult { name, ok, summary } => {
				self.transcript.record_tool_result(name, *ok, summary);
			}
			AgentEvent::Retry {
				attempt,
				wait_ms,
				reason,
			} => self.transcript.record(
				"retry",
				json!({ "attempt": attempt, "wait_ms": wait_ms, "reason": reason }),
			),
			AgentEvent::Notice(text) => self.transcript.record("notice", json!({ "text": text })),
			AgentEvent::Thinking(text) => self
				.transcript
				.record("reasoning", json!({ "text": clip(text, 4000) })),
			AgentEvent::Text(text) => self.transcript.record("text", json!({ "text": text })),
			AgentEvent::Final(text) => self.transcript.record("final", json!({ "text": text })),
			AgentEvent::TurnStarted { .. }
			| AgentEvent::Usage { .. }
			| AgentEvent::TextDelta(_)
			| AgentEvent::ThinkingDelta(_) => {}
		}
		self.user.on_event(event);
	}
}
