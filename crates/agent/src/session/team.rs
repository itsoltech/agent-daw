//! Scoped parallel work on the live document. The host owns the roster, model
//! sessions, accounting and tool gate. No provider-native delegation or detached jobs.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::future::join_all;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	AppContext, Budget, CancelToken, ProviderConfig, RequestStatus, SessionAgent, SessionBackend,
	SessionConfig, SessionTools, TeeObserver, ToolCall, ToolOutcome, ToolSpec, Transcript,
};
use crate::listen::AudioAccess;
use crate::observer::{AgentEvent, AgentObserver, Subagent, SubagentEvent, clip};
use crate::tools::Effect;

pub type BackendFactory =
	Arc<dyn Fn(&ProviderConfig) -> Result<SessionBackend, String> + Send + Sync>;

pub const RUN_SUBAGENTS: &str = "run_subagents";
pub const MAX_SUBAGENTS: usize = 6;
const NAME_LIMIT: usize = 24;
const TASK_LIMIT: usize = 4000;

pub(super) fn spec() -> ToolSpec {
	ToolSpec {
		name: RUN_SUBAGENTS.into(),
		description: format!(
			"Run independent tasks in parallel in Agent DAW and wait for all reports. Up to {MAX_SUBAGENTS} agents total per user request, including nested work. Each sees the same live project and user request. Assign disjoint areas in one batch. Check each status and verify the combined project before continuing."
		),
		parameters: json!({"type":"object","properties":{
			"agents":{"type":"array","minItems":1,"maxItems":MAX_SUBAGENTS,"items":{
				"type":"object","properties":{
					"name":{"type":"string","minLength":1,"maxLength":NAME_LIMIT,"description":"Short unique role for the visible cursor, e.g. Bass."},
					"task":{"type":"string","minLength":1,"maxLength":TASK_LIMIT,"description":"Self-contained scope, constraints, targets and expected result."}
				},"required":["name","task"],"additionalProperties":false
			}}
		},"required":["agents"],"additionalProperties":false}),
	}
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
	agents: Vec<Assignment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
	name: String,
	task: String,
}

impl Batch {
	fn parse(args: &str) -> Result<Self, String> {
		let mut batch: Self = serde_json::from_str(args)
			.map_err(|_| "Provide agents with a name and a task.".to_owned())?;
		if !(1..=MAX_SUBAGENTS).contains(&batch.agents.len()) {
			return Err(format!("Provide 1 to {MAX_SUBAGENTS} agents."));
		}
		let mut names = std::collections::HashSet::from(["ai".to_owned()]);
		for a in &mut batch.agents {
			a.name = a.name.trim().to_owned();
			if a.name.is_empty()
				|| a.name.chars().count() > NAME_LIMIT
				|| a.name.contains(char::is_control)
				|| !names.insert(a.name.to_lowercase())
				|| a.task.trim().is_empty()
				|| a.task.chars().count() > TASK_LIMIT
			{
				return Err(format!(
					"Give each agent a distinct single-line name (up to {NAME_LIMIT} characters, AI is reserved) and a task (up to {TASK_LIMIT} characters)."
				));
			}
		}
		Ok(batch)
	}
}

pub(super) struct Team<'a> {
	pub(super) epoch: u64,
	pub(super) factory: Option<BackendFactory>,
	pub(super) preset_access: Option<super::PresetAccess>,
	config: SessionConfig,
	audio: Option<AudioAccess>,
	isolated: bool,
	request: &'a str,
	pub(super) context: &'a AppContext,
	pub(super) cancel: &'a CancelToken,
	observer: &'a dyn AgentObserver,
	transcript: &'a Transcript,
	/// One outstanding edit intent or audio consent at a time. Never held
	/// across a model request or while waiting for children.
	pub(super) gate: tokio::sync::Mutex<()>,
	pub(super) turns: AtomicU32,
	pub(super) budget: Mutex<Budget>,
	roster: Mutex<Vec<String>>,
}

impl<'a> Team<'a> {
	pub(super) fn new(
		lead: &SessionAgent,
		request: &'a str,
		context: &'a AppContext,
		observer: &'a dyn AgentObserver,
		cancel: &'a CancelToken,
		transcript: &'a Transcript,
		epoch: u64,
	) -> Self {
		let isolated = lead.provider.isolated();
		let mut budget = if isolated {
			Budget::default()
		} else {
			Budget::new(lead.config.max_cost_usd)
		};
		budget.price = lead.config.price;
		Self {
			epoch,
			factory: lead.factory.clone(),
			preset_access: lead.preset_access.clone(),
			config: lead.config.clone(),
			audio: match &lead.provider {
				SessionBackend::Codex(c) => c.audio.clone(),
				_ => None,
			},
			isolated,
			request,
			context,
			cancel,
			observer,
			transcript,
			gate: Default::default(),
			turns: Default::default(),
			roster: Default::default(),
			budget: Mutex::new(budget),
		}
	}

	pub(super) fn spending(&self) -> MutexGuard<'_, Budget> {
		self.budget.lock().unwrap_or_else(|e| e.into_inner())
	}

	/// Reserve a response before contacting a completion provider. Already
	/// in-flight responses are charged even if another member reached the cap.
	pub(super) fn next_turn(&self) -> Result<u32, RequestStatus> {
		if self.cancel.is_cancelled() {
			return Err(RequestStatus::Cancelled);
		}
		if self.spending().exhausted() {
			return Err(RequestStatus::BudgetExhausted);
		}
		self.turns
			.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
				(n < self.config.max_turns).then(|| n + 1)
			})
			.map(|n| n + 1)
			.map_err(|_| RequestStatus::MaxTurns)
	}

	pub(super) async fn delegate(&self, tools: &SessionTools<'_>, args: &str) -> ToolOutcome {
		let batch = match Batch::parse(args) {
			Ok(b) => b,
			Err(e) => return tools.bridge.refusal(e),
		};
		let size = batch.agents.len();
		let base = {
			let mut roster = self.roster.lock().unwrap_or_else(|e| e.into_inner());
			let base = roster.len();
			if base + size > MAX_SUBAGENTS {
				return tools.bridge.refusal(format!(
					"There are only {} agent slots left in this request. Finish the remaining work directly.",
					MAX_SUBAGENTS - base
				));
			}
			let names: Vec<_> = batch.agents.iter().map(|a| a.name.to_lowercase()).collect();
			if names.iter().any(|name| roster.contains(name)) {
				return tools.bridge.refusal(
					"Choose distinct roles for the entire request, including nested work.".into(),
				);
			}
			roster.extend(names);
			base
		};

		// Announce the whole batch before polling even an immediately ready model.
		let mut work = Vec::with_capacity(size);
		for (i, assignment) in batch.agents.into_iter().enumerate() {
			let agent = Subagent {
				id: base + i + 1,
				name: assignment.name,
			};
			self.observer.on_subagent(
				&agent,
				SubagentEvent::Started {
					task: &assignment.task,
					parent: tools.actor,
				},
			);
			work.push(self.member(tools, agent, assignment.task));
		}
		let results = join_all(work).await;
		let done = results
			.iter()
			.filter(|r| r["status"] == "completed")
			.count();
		ToolOutcome {
			content: tools.bridge.truncate(json!({"agents":results}).to_string()),
			summary: format!("{done}/{size} agents completed"),
			is_error: done != size,
			effect: Effect::None,
		}
	}

	fn backend(&self, tools: &SessionTools<'_>) -> Result<SessionAgent, String> {
		let factory = self.factory.as_ref().ok_or("Delegation unavailable.")?;
		let mut provider = factory(&self.config.provider)?;
		if provider.isolated() != self.isolated {
			return Err("The delegated session must use the same provider type.".into());
		}
		if let SessionBackend::Codex(c) = &mut provider {
			c.audio = self.audio.clone();
		}
		let mut config = self.config.clone();
		config.suggestions = false;
		let mut agent = SessionAgent::with_backend(config, provider, tools.session())
			.map_err(|e| e.to_string())?;
		agent.tools.set_policy(tools.bridge.policy().clone());
		agent.enable_subagents(factory.clone());
		if tools.specs().any(|s| s.name == super::progress::PLAN) {
			agent.enable_planning();
		}
		Ok(agent)
	}

	async fn member(&self, tools: &SessionTools<'_>, agent: Subagent, task: String) -> Value {
		let transcript = self.transcript.for_agent(agent.id);
		transcript.record(
			"subagent_start",
			json!({"name":agent.name, "task":task,"parent":tools.actor}),
		);
		let member = Member {
			agent: &agent,
			observer: self.observer,
		};
		let tee = TeeObserver {
			user: &member,
			transcript: &transcript,
			suggestions: None,
		};
		let (status, message) = if self.cancel.is_cancelled() {
			(RequestStatus::Cancelled, None)
		} else {
			match self.backend(tools) {
				Err(e) => (RequestStatus::Failed(e), None),
				Ok(mut child) => {
					let request = format!(
						"You are a delegated producer in Agent DAW. Work only on this assignment within the original request. Other producers are editing the same document. Do not undo shared history. Verify your work and give the lead a concise report of changes, IDs and unresolved issues. Do not repeat the entire request.\nOriginal request: {}\nYour assignment ({}): {}",
						self.request, agent.name, task
					);
					let outcome = child.run_turns(&request, false, &tee, self, agent.id).await;
					(outcome.status, outcome.final_message)
				}
			}
		};
		let label = match &status {
			RequestStatus::Completed => "completed",
			RequestStatus::Cancelled => "cancelled",
			RequestStatus::BudgetExhausted => "budget_exhausted",
			RequestStatus::MaxTurns => "turn_limit",
			RequestStatus::Refused => "refused",
			RequestStatus::Failed(_) => "failed",
		};
		let report = match &status {
			RequestStatus::Failed(e) => e.as_str(),
			_ => message.as_deref().unwrap_or(label),
		};
		let report = clip(report, 1800);
		self.observer.on_subagent(
			&agent,
			SubagentEvent::Finished {
				status: &status,
				report: &report,
			},
		);
		let result = json!({"id":agent.id,"name":agent.name,"status":label,"report":report});
		transcript.record("subagent_end", result.clone());
		result
	}
}

/// Child text and reasoning stay out of the lead's stream. Tool checks still
/// go through the outer observer, including write-ahead and resume protection.
struct Member<'a> {
	agent: &'a Subagent,
	observer: &'a dyn AgentObserver,
}

impl AgentObserver for Member<'_> {
	fn on_event(&self, event: &AgentEvent<'_>) {
		match event {
			AgentEvent::ToolCall { name, args } => self
				.observer
				.on_subagent(self.agent, SubagentEvent::ToolCall { name, args }),
			AgentEvent::Usage { .. } => self.observer.on_event(event),
			_ => {}
		}
	}

	fn before_tool(&self, call: &ToolCall) -> Result<(), String> {
		self.observer.before_subagent_tool(self.agent, call)
	}

	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&Value>) {
		self.observer.on_subagent(
			self.agent,
			SubagentEvent::ToolResult {
				name,
				summary,
				result,
			},
		);
	}

	fn on_plan(&self, steps: &[String], completed: usize) -> Result<(), String> {
		self.observer
			.on_subagent(self.agent, SubagentEvent::Plan { steps, completed });
		Ok(())
	}
}
