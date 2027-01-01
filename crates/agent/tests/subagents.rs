//! Exercise the host scheduler with injected conversations, no provider account.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cadenza_agent::observer::{NullObserver, Subagent, SubagentEvent};
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn as Reply};
use cadenza_agent::session::{MAX_SUBAGENTS, RUN_SUBAGENTS};
use cadenza_agent::types::Message;
use cadenza_agent::{
	AgentEvent, AgentObserver, AppContext, CancelToken, ProviderConfig, RequestStatus,
	SessionAgent, SessionBackend, SessionConfig,
};
use cadenza_mcp::Session;
use serde_json::{Value, json};

fn batch(names: &[&str]) -> Reply {
	let agents: Vec<_> = names
		.iter()
		.map(|name| json!({"name":name, "task":format!("Work on {name}")}))
		.collect();
	Reply::tools(
		None,
		&[(RUN_SUBAGENTS, &json!({"agents":agents}).to_string())],
	)
}

fn context(root: &tempfile::TempDir) -> AppContext {
	AppContext {
		files_root: root.path().join("song").display().to_string(),
		..Default::default()
	}
}

fn config(root: &tempfile::TempDir) -> SessionConfig {
	SessionConfig::new(
		ProviderConfig::OpenAiCompatible(cadenza_agent::OpenRouterConfig::openai_compatible(
			"http://localhost",
			"test",
			None,
		)),
		root.path().join("transcript.jsonl"),
	)
}

fn backend(turns: Vec<Reply>) -> SessionBackend {
	SessionBackend::Chat(Box::new(ScriptedProvider::new(turns)))
}

fn scripted(config: SessionConfig, lead: Vec<Reply>, scripts: Vec<Vec<Reply>>) -> SessionAgent {
	let scripts = Mutex::new(VecDeque::from(scripts));
	let mut agent =
		SessionAgent::with_backend(config, backend(lead), Session::new().into_shared()).unwrap();
	agent.enable_subagents(Arc::new(move |_| {
		Ok(backend(
			scripts
				.lock()
				.unwrap()
				.pop_front()
				.expect("unexpected extra agent"),
		))
	}));
	agent
}

fn result(agent: &SessionAgent) -> &cadenza_agent::types::ToolResult {
	agent
		.history()
		.iter()
		.find_map(|m| match m {
			Message::ToolResults { results } => results.first(),
			_ => None,
		})
		.unwrap()
}

#[tokio::test]
async fn children_share_the_turn_limit_and_spending_even_on_partial_failure() {
	for cost_limit in [false, true] {
		let dir = tempfile::tempdir().unwrap();
		let mut config = config(&dir);
		if cost_limit {
			config.max_cost_usd = 0.045;
		} else {
			config.max_turns = 3;
		}
		let mut agent = scripted(
			config,
			vec![batch(&["Bass", "Keys"]).with_cost(0.01)],
			vec![
				vec![Reply::text("Checked bass").with_cost(0.02)],
				vec![Reply::tools(None, &[("get_project", "{}")]).with_cost(0.02)],
			],
		);
		let outcome = agent
			.run_request("mix", &context(&dir), &NullObserver, &CancelToken::new())
			.await
			.unwrap();
		assert_eq!(
			outcome.status,
			if cost_limit {
				RequestStatus::BudgetExhausted
			} else {
				RequestStatus::MaxTurns
			}
		);
		assert_eq!(outcome.turns, 3);
		assert_eq!(outcome.budget.requests, 3);
		assert_eq!(outcome.budget.input_tokens, 3000);
		assert!((outcome.total_usd - 0.05).abs() < 1e-8);
		let result = result(&agent);
		assert!(result.is_error);
		let value: Value = serde_json::from_str(&result.content).unwrap();
		assert_eq!(value["agents"][0]["report"], "Checked bass");
		assert_eq!(
			value["agents"][1]["status"],
			if cost_limit {
				"budget_exhausted"
			} else {
				"turn_limit"
			}
		);
	}
}

#[tokio::test]
async fn invalid_batches_and_explain_cannot_start_a_provider() {
	for (read_only, names) in [
		(true, vec!["Bass"]),
		(false, vec![]),
		(false, vec!["Bass", " bass "]),
		(false, vec!["AI"]),
		(false, vec!["\n "]),
	] {
		let dir = tempfile::tempdir().unwrap();
		let mut agent = scripted(
			config(&dir),
			vec![batch(&names), Reply::text("No changes")],
			vec![],
		);
		let ctx = context(&dir);
		let token = CancelToken::new();
		let outcome = if read_only {
			agent
				.run_explain("Explain", &ctx, &NullObserver, &token)
				.await
		} else {
			agent.run_request("Mix", &ctx, &NullObserver, &token).await
		}
		.unwrap();
		assert!(!outcome.edited && result(&agent).is_error);
		assert_eq!(outcome.turns, 2);
	}
}

#[tokio::test]
async fn nested_work_gets_real_tools_but_cannot_multiply_the_roster_or_change_roots() {
	let dir = tempfile::tempdir().unwrap();
	let mut scripts = Vec::new();
	for i in 1..=MAX_SUBAGENTS {
		let marker = json!({"name":format!("Part {i}"), "beat":i * 4});
		scripts.push(vec![
			Reply::tools(
				None,
				&[
					("add_marker", &marker.to_string()),
					("save_project", r#"{"path":"../escape.cdz"}"#),
				],
			),
			batch(&[&format!("Part {}", i + 1)]),
			Reply::text(format!("Done {i}")),
		]);
	}
	let mut agent = scripted(
		config(&dir),
		vec![batch(&["Part 1"]), Reply::text("Verified")],
		scripts,
	);
	let outcome = agent
		.run_request(
			"Arrange",
			&context(&dir),
			&NullObserver,
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert_eq!(outcome.turns as usize, 2 + MAX_SUBAGENTS * 3);
	assert!(outcome.edited);
	assert!(!dir.path().join("escape.cdz").exists());
	let log = std::fs::read_to_string(agent.transcript_path()).unwrap();
	assert_eq!(log.matches("subagent_start").count(), MAX_SUBAGENTS);
	assert_eq!(log.matches("subagent_end").count(), MAX_SUBAGENTS);
	assert_eq!(agent.history().len(), 4, "lead history only");
	assert_eq!(outcome.final_message.as_deref(), Some("Verified"));
}

#[derive(Default)]
struct Stops {
	started: tokio::sync::Notify,
	finished: Mutex<Vec<usize>>,
}

impl AgentObserver for Stops {
	fn on_event(&self, _: &AgentEvent<'_>) {}
	fn on_subagent(&self, agent: &Subagent, event: SubagentEvent<'_>) {
		match event {
			SubagentEvent::ToolResult {
				name: "add_marker",
				result: Some(_),
				..
			} => self.started.notify_one(),
			SubagentEvent::Finished { status, .. } => {
				assert_eq!(status, &RequestStatus::Cancelled);
				self.finished.lock().unwrap().push(agent.id);
			}
			_ => {}
		}
	}
}

#[tokio::test]
async fn stop_cancels_the_whole_batch_and_closes_the_only_undo_group() {
	let dir = tempfile::tempdir().unwrap();
	let session = Session::new().into_shared();
	let mut lead = SessionAgent::with_backend(
		config(&dir),
		backend(vec![batch(&["A", "B"])]),
		session.clone(),
	)
	.unwrap();
	let late = Reply::tools(None, &[("add_marker", r#"{"name":"Too late","beat":12}"#)]);
	let slow = ScriptedProvider::new([late.clone()]).with_delay(Duration::from_secs(60));
	let nested = ScriptedProvider::new([
		Reply::tools(None, &[("add_marker", r#"{"name":"Here","beat":8}"#)]),
		late,
	])
	.with_delay(Duration::from_millis(100));
	let providers = Mutex::new(
		[
			backend(vec![batch(&["Nested"])]),
			SessionBackend::Chat(Box::new(nested.clone())),
			SessionBackend::Chat(Box::new(slow.clone())),
		]
		.into_iter(),
	);
	// Stop during concurrent requests. The parent of the editing member
	// is waiting for its own nested batch.
	let token = CancelToken::new();
	let stops = Stops::default();
	lead.enable_subagents(Arc::new(move |_| {
		Ok(providers.lock().unwrap().next().unwrap())
	}));
	let ctx = context(&dir);
	let stop = async {
		stops.started.notified().await;
		token.cancel();
	};
	let outcome = tokio::time::timeout(Duration::from_secs(5), async {
		tokio::join!(biased; stop, lead.run_request("Mark", &ctx, &stops, &token))
			.1
			.unwrap()
	})
	.await
	.unwrap();
	assert_eq!(outcome.status, RequestStatus::Cancelled);
	assert_eq!(stops.finished.lock().unwrap().len(), 3);
	assert_eq!(nested.calls(), 1);
	assert_eq!(slow.calls(), 0);
	let mut guard = session.lock().unwrap();
	let doc = guard.document_mut();
	assert!(!doc.in_group());
	assert_eq!(doc.project().markers.len(), 1);
	assert_eq!(doc.project().markers[0].name, "Here");
	assert_eq!(doc.history_labels(), [outcome.undo_label]);
	doc.undo().unwrap();
	assert!(doc.project().markers.is_empty());
}

#[tokio::test]
async fn failed_member_keeps_prior_edits_and_siblings_can_finish() {
	let dir = tempfile::tempdir().unwrap();
	let mut agent = scripted(
		config(&dir),
		vec![
			batch(&["Drums", "Bass"]),
			Reply::text("Checked partial results."),
		],
		vec![
			vec![
				Reply::tools(None, &[("add_marker", r#"{"name":"Intro","beat":0}"#)]),
				Reply::Fail(cadenza_agent::provider::ProviderError::Network(
					"offline".into(),
				)),
			],
			vec![
				Reply::tools(None, &[("add_marker", r#"{"name":"Bridge","beat":8}"#)]),
				Reply::text("Bridge marked."),
			],
		],
	);
	let outcome = agent
		.run_request(
			"Mark both",
			&context(&dir),
			&NullObserver,
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert!(outcome.edited);
	assert_eq!(outcome.status, RequestStatus::Completed);
	let result = result(&agent);
	assert!(result.is_error);
	let batch: Value = serde_json::from_str(&result.content).unwrap();
	assert_eq!(batch["agents"][0]["status"], "failed");
	assert_eq!(batch["agents"][1]["status"], "completed");
	assert_eq!(batch["agents"][1]["report"], "Bridge marked.");
	let log = std::fs::read_to_string(agent.transcript_path()).unwrap();
	assert_eq!(log.matches("\"kind\":\"tool_result\"").count(), 2);
	assert_eq!(log.matches("\"ok\":true").count(), 2);
}
