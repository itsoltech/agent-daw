//! Progress events for whoever is watching a session (CLI, UI, transcript).

use crate::provider::Usage;

/// Assigned by the DAW, unique for the entire request, including nested work.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Subagent {
	pub id: usize,
	pub name: String,
}

/// Keep delegated work separate from the main conversation and its plan.
pub enum SubagentEvent<'a> {
	Started {
		task: &'a str,
		parent: usize,
	},
	Plan {
		steps: &'a [String],
		completed: usize,
	},
	ToolCall {
		name: &'a str,
		args: &'a str,
	},
	ToolResult {
		name: &'a str,
		summary: &'a str,
		result: Option<&'a serde_json::Value>,
	},
	Finished {
		status: &'a crate::RequestStatus,
		report: &'a str,
	},
}

#[derive(Debug, Clone)]
pub enum AgentEvent<'a> {
	TurnStarted {
		turn: u32,
	},
	/// Reasoning text (or its summary) the model shared this turn.
	Thinking(&'a str),
	/// The model's visible text: plans and progress notes (the whole text of a turn).
	Text(&'a str),
	/// A fragment of the turn's text as it streams in (before [`AgentEvent::Text`]).
	TextDelta(&'a str),
	/// A fragment of the turn's reasoning as it streams in (before [`AgentEvent::Thinking`]).
	ThinkingDelta(&'a str),
	ToolCall {
		name: &'a str,
		args: &'a str,
	},
	ToolResult {
		name: &'a str,
		ok: bool,
		summary: &'a str,
	},
	Usage {
		turn: u32,
		usage: &'a Usage,
		turn_cost_usd: f64,
		total_cost_usd: f64,
		/// True when the cost is estimated from a price table rather than reported.
		estimated: bool,
	},
	Retry {
		attempt: u32,
		wait_ms: u64,
		reason: &'a str,
	},
	/// Harness-level notes: budget warnings, context checkpoints, finalization.
	Notice(&'a str),
	/// The model's closing message.
	Final(&'a str),
}

pub trait AgentObserver: Send + Sync {
	fn on_event(&self, event: &AgentEvent<'_>);

	/// Simple hosts can display delegated tools through their existing event
	/// stream. The desktop uses the structured variant for separate rows.
	fn on_subagent(&self, agent: &Subagent, event: SubagentEvent<'_>) {
		match event {
			SubagentEvent::Started { .. } => {
				self.on_event(&AgentEvent::Notice(&format!("{} started", agent.name)))
			}
			SubagentEvent::ToolCall { name, args } => {
				self.on_event(&AgentEvent::ToolCall { name, args })
			}
			SubagentEvent::ToolResult {
				name,
				summary,
				result,
			} => self.on_tool_result(name, summary, result),
			SubagentEvent::Finished { status, .. } => {
				self.on_event(&AgentEvent::Notice(&format!("{} {status:?}", agent.name)))
			}
			SubagentEvent::Plan { .. } => {}
		}
	}

	/// All members pass the same pre-dispatch checks. A host writing receipts
	/// can attach the actor directly, independent of the order of UI events.
	fn before_subagent_tool(
		&self,
		_agent: &Subagent,
		call: &crate::types::ToolCall,
	) -> Result<(), String> {
		self.before_tool(call)
	}

	/// Desktop work management. A failed intent write must prevent dispatch.
	fn before_tool(&self, _call: &crate::types::ToolCall) -> Result<(), String> {
		Ok(())
	}

	fn on_plan(&self, _steps: &[String], _completed: usize) -> Result<(), String> {
		Ok(())
	}

	/// The original MCP value on success, or `None` on error. By default only
	/// the usual summary reaches progress displays and logs.
	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&serde_json::Value>) {
		self.on_event(&AgentEvent::ToolResult {
			name,
			ok: result.is_some(),
			summary,
		});
	}
}

/// Ignores every event.
pub struct NullObserver;

impl AgentObserver for NullObserver {
	fn on_event(&self, _event: &AgentEvent<'_>) {}
}

/// Shortens `text` to at most `max` characters on a char boundary, adding an ellipsis.
pub fn clip(text: &str, max: usize) -> String {
	let flat = text.replace('\n', " ");
	if flat.chars().count() <= max {
		return flat;
	}
	let mut out: String = flat.chars().take(max.saturating_sub(3)).collect();
	out.push_str("...");
	out
}
