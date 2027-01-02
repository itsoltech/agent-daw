//! The in-app producer ([`SessionAgent`]) against the scripted mock: it edits a session the
//! "app" shares, folds each request into one undo step, keeps the conversation across
//! requests, and stops, fails and condenses cleanly. No network, no cost.

#[path = "mock/duo.rs"]
mod duo;
mod mock;

use std::sync::Mutex;

use cadenza_agent::config::ProviderConfig;
use cadenza_agent::http::RetryPolicy;
use cadenza_agent::observer::{AgentEvent, AgentObserver};
use cadenza_agent::prompt::{SESSION_HANDOFF_REQUEST, SESSION_SYSTEM_PROMPT};
use cadenza_agent::session::actionable_error;
use cadenza_agent::{
	AppContext, CancelToken, OpenRouterConfig, RequestStatus, SessionAgent, SessionConfig,
};
use cadenza_mcp::{Session, SharedSession};
use cadenza_model::{Command, Project, Track, TrackKind};
use mock::{MockServer, Recorded, Recorder, Reply, assert_append_only, streamed, usage};
use serde_json::json;

const MODEL: &str = "anthropic/claude-haiku-5.5";

struct Fixture {
	agent: SessionAgent,
	session: SharedSession,
	dir: tempfile::TempDir,
}

fn provider_config(server: &MockServer, openai: bool) -> ProviderConfig {
	let retry = RetryPolicy {
		max_retries: 1,
		base_delay: std::time::Duration::from_millis(10),
		max_delay: std::time::Duration::from_millis(50),
	};
	if openai {
		let mut c = OpenRouterConfig::openai_compatible(server.base_url(), "local/model", None);
		c.retry = retry;
		ProviderConfig::OpenAiCompatible(c)
	} else {
		let mut c = OpenRouterConfig::new(MODEL, Some("test-key".into()));
		c.base_url = server.base_url();
		c.retry = retry;
		ProviderConfig::OpenRouter(c)
	}
}

/// A shared session holding a project with one instrument track "Keys" (as the app would
/// have it open), and an agent over it.
fn fixture(server: &MockServer, tweak: impl FnOnce(&mut SessionConfig)) -> Fixture {
	fixture_with(server, false, tweak)
}

fn fixture_with(
	server: &MockServer,
	openai: bool,
	tweak: impl FnOnce(&mut SessionConfig),
) -> Fixture {
	let dir = tempfile::tempdir().unwrap();
	let mut session = Session::with_plugin_cache(dir.path().join("plugins.json"));
	let mut project = Project::new("Demo");
	project
		.tracks
		.push(Track::new("Keys", TrackKind::Instrument));
	session.reset(cadenza_model::Document::new(project), None);
	let session = session.into_shared();
	let mut config = SessionConfig::new(
		provider_config(server, openai),
		dir.path().join("state/transcript.jsonl"),
	);
	tweak(&mut config);
	let agent = SessionAgent::new(config, session.clone()).unwrap();
	Fixture {
		agent,
		session,
		dir,
	}
}

fn context(f: &Fixture) -> AppContext {
	AppContext {
		files_root: f.dir.path().join("project").display().to_string(),
		selected_tracks: vec!["Keys (instrument)".into()],
		playhead_beats: 8.0,
		..AppContext::default()
	}
}

fn first_user_text(request: &Recorded) -> String {
	let user = request
		.messages()
		.iter()
		.rev()
		.find(|m| m["role"] == "user")
		.unwrap();
	Recorded::text_of(user)
}

fn track_names(session: &SharedSession) -> Vec<String> {
	session
		.lock()
		.unwrap()
		.document()
		.project()
		.tracks
		.iter()
		.map(|t| t.name.clone())
		.collect()
}

#[tokio::test]
async fn live_requests_reject_a_volume_root_before_contacting_the_provider() {
	let server = MockServer::start(|_, _| unreachable!("unexpected request")).await;
	let mut f = fixture(&server, |_| {});
	let mut ctx = context(&f);
	let volume = f.dir.path().canonicalize().unwrap();
	let volume = volume.ancestors().last().unwrap();
	let mut roots = vec![String::new()];
	#[cfg(unix)]
	{
		let link = f.dir.path().join("redirect");
		std::os::unix::fs::symlink(volume, &link).unwrap();
		roots.push(link.display().to_string());
	}
	roots.push(volume.display().to_string());
	for root in roots {
		ctx.files_root = root;
		assert!(
			f.agent
				.run_request(
					"check files",
					&ctx,
					&Recorder::default(),
					&CancelToken::new()
				)
				.await
				.is_err()
		);
	}
	assert!(server.requests().is_empty());
}

#[tokio::test]
async fn follow_ups_use_one_completion_and_do_not_become_conversation_history() {
	let server = MockServer::start(|_, index| {
		streamed(
			None,
			Some(if index == 0 {
				"The piano is bright.\nDAW_NEXT: [\"Soften the piano\",\"Compare verse levels\"]"
			} else {
				"Done."
			}),
			&[],
			"stop",
			usage(120, 35, 0, 0.001),
		)
	})
	.await;
	let mut f = fixture(&server, |c| c.suggestions = true);
	let ctx = context(&f);
	let events = Recorder::default();
	let cancel = CancelToken::new();
	let first = f
		.agent
		.run_request("Check the piano", &ctx, &events, &cancel)
		.await
		.unwrap();
	assert_eq!(first.final_message.as_deref(), Some("The piano is bright."));
	assert_eq!(
		first.suggestions.labels(),
		["Soften the piano", "Compare verse levels"]
	);
	assert_eq!(server.requests().len(), 1);
	assert!(Recorded::text_of(&server.requests()[0].messages()[0]).contains("DAW_NEXT:"));
	assert!(events.lines().iter().all(|s| !s.contains("DAW_NEXT")));
	let second = f
		.agent
		.run_request("Check the bass", &ctx, &events, &cancel)
		.await
		.unwrap();
	assert!(second.suggestions.labels().is_empty());
	let requests = server.requests();
	assert_eq!(requests.len(), 2);
	let history = &requests[1].messages()[1..];
	assert!(
		history
			.iter()
			.all(|m| !Recorded::text_of(m).contains("Soften the piano"))
	);
	assert!(
		history
			.iter()
			.any(|m| Recorded::text_of(m) == "The piano is bright.")
	);
}

#[tokio::test]
async fn requests_edit_the_shared_session_as_one_undo_step_each() {
	let server = MockServer::start(|_, index| match index {
		0 => streamed(
			Some("Bass under the keys."),
			Some("Adding a bass track and a bridge marker."),
			&[
				(
					"c1",
					"create_track",
					r#"{"name":"Bass","kind":"instrument","instrument":{"device":"poly_synth"}}"#,
				),
				("c2", "add_marker", r#"{"beat":32,"name":"Bridge"}"#),
			],
			"tool_calls",
			usage(3000, 100, 0, 0.002),
		),
		1 => streamed(
			None,
			Some("Added **Bass** and a Bridge marker at beat 32."),
			&[],
			"stop",
			usage(3300, 40, 2900, 0.001),
		),
		2 => streamed(
			None,
			Some("Nothing to change."),
			&[],
			"stop",
			usage(3500, 10, 3200, 0.001),
		),
		_ => streamed(
			None,
			Some("Seen."),
			&[],
			"stop",
			usage(3700, 10, 3400, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let recorder = Recorder::default();
	let cancel = CancelToken::new();
	let ctx = context(&f);

	let outcome = f
		.agent
		.run_request("add a bass", &ctx, &recorder, &cancel)
		.await
		.unwrap();
	assert_eq!(
		outcome.status,
		RequestStatus::Completed,
		"{:?}",
		recorder.lines()
	);
	assert!(outcome.edited);
	assert_eq!(outcome.undo_label, "AI: add a bass");
	assert_eq!(
		outcome.final_message.as_deref(),
		Some("Added **Bass** and a Bridge marker at beat 32.")
	);
	assert!((outcome.budget.spent_usd - 0.003).abs() < 1e-9);
	assert_eq!(track_names(&f.session), vec!["Keys", "Bass"]);
	{
		let session = f.session.lock().unwrap();
		let doc = session.document();
		assert_eq!(doc.history_labels(), vec!["AI: add a bass"]);
		assert!(!doc.in_group());
		assert!(!session.is_clean(), "edited, not saved");
	}

	// The wire: session system prompt, app context + project summary in the request
	// message, document-replacing and playback tools hidden.
	let requests = server.requests();
	let first = &requests[0];
	assert_eq!(
		Recorded::text_of(&first.messages()[0]),
		SESSION_SYSTEM_PROMPT
	);
	let message = first_user_text(first);
	assert!(message.starts_with("Request: add a bass"), "{message}");
	assert!(message.contains("Selected tracks: Keys (instrument)"));
	assert!(message.contains("Playhead: beat 8.00"));
	assert!(
		message.contains("\"Keys\""),
		"project summary included: {message}"
	);
	let tools: Vec<&str> = first.body["tools"]
		.as_array()
		.unwrap()
		.iter()
		.map(|t| t["function"]["name"].as_str().unwrap())
		.collect();
	for hidden in ["new_project", "open_project", "play", "stop"] {
		assert!(!tools.contains(&hidden), "{hidden} offered");
	}
	assert!(tools.contains(&"get_project") && tools.contains(&"undo"));

	// Second request: the conversation continues; the project is unchanged since the
	// model's own edits, so no summary is resent.
	let outcome = f
		.agent
		.run_request("anything else?", &ctx, &recorder, &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert!(!outcome.edited);
	assert!(first_user_text(&server.requests()[2]).contains("unchanged since your last reply"));

	// The user edits in between: the next request carries the fresh summary.
	{
		let mut session = f.session.lock().unwrap();
		let track = session.document().project().tracks[0].id;
		session
			.document_mut()
			.execute(Command::UpdateTrack {
				track,
				patch: cadenza_model::TrackPatch {
					name: Some("Rhodes".into()),
					..Default::default()
				},
			})
			.unwrap();
	}
	f.agent
		.run_request("and now?", &ctx, &recorder, &cancel)
		.await
		.unwrap();
	let requests = server.requests();
	assert!(first_user_text(&requests[3]).contains("\"Rhodes\""));
	assert_append_only(&requests);
	assert!((f.agent.total().spent_usd - 0.005).abs() < 1e-9);

	// One Ctrl+Z takes the whole first request back.
	let mut session = f.session.lock().unwrap();
	let doc = session.document_mut();
	assert_eq!(doc.history_labels().len(), 2);
	assert_eq!(doc.history_labels()[0], "AI: add a bass");
	doc.undo().unwrap();
	doc.undo().unwrap();
	assert_eq!(doc.project().tracks.len(), 1);
	assert!(doc.project().markers.is_empty());

	// The transcript records the conversation without secrets.
	let transcript = std::fs::read_to_string(f.agent.transcript_path()).unwrap();
	assert!(transcript.contains("\"request_outcome\""));
	assert!(!transcript.contains("test-key"));
}

#[tokio::test]
async fn shared_pocket_and_room_use_one_editor_undo_step() {
	let before = duo::project();
	let kit = before.tracks[0].id;
	let keys = before.tracks[1].id;
	let play = json!({"seed":41,"parts":[
		{"clip_id":before.tracks[0].clips[0].id,"profile":"pocket_drums","amount":0.6},
		{"clip_id":before.tracks[1].clips[0].id,"profile":"pocket_keys","amount":0.5}
	]})
	.to_string();
	let server = MockServer::start(move |request, index| match index {
		0 => streamed(
			None,
			None,
			&[
				("p", "humanize_notes", &play),
				("bus", "create_track", r#"{"kind":"bus","name":"Room"}"#),
			],
			"tool_calls",
			usage(3000, 100, 0, 0.001),
		),
		1 => {
			let output: serde_json::Value =
				serde_json::from_str(&request.tool_result("bus")).unwrap();
			let bus = &output["track_id"];
			let insert = json!({
				"track_id":bus, "device":"studio_room",
				"preset":"Intimate Studio", "params":{"mix":100}
			});
			let send = |id| json!({"track_id":id,"bus_track_id":bus,"level_db":-18}).to_string();
			streamed(
				None,
				None,
				&[
					("fx", "insert_device", &insert.to_string()),
					("kit", "add_send", &send(kit)),
					("keys", "add_send", &send(keys)),
				],
				"tool_calls",
				usage(3200, 100, 0, 0.001),
			)
		}
		_ => streamed(
			None,
			Some("One shared room."),
			&[],
			"stop",
			usage(3400, 20, 0, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	f.session
		.lock()
		.unwrap()
		.reset(cadenza_model::Document::new(before.clone()), None);
	let result = f
		.agent
		.run_request(
			"Humanize the kit and keys together with seed 41. Add a shared Studio Room return.",
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(result.status, RequestStatus::Completed);
	assert!(result.edited);
	let requests = server.requests();
	let tool = requests[0].body["tools"]
		.as_array()
		.unwrap()
		.iter()
		.find(|t| t["function"]["name"] == "humanize_notes")
		.unwrap();
	let schema = &tool["function"]["parameters"];
	assert_eq!(schema["type"], "object");
	assert!(
		schema["properties"]["parts"]
			.to_string()
			.contains("pocket_bass")
	);
	assert!(Recorded::text_of(&requests[0].messages()[0]).contains("pocket_melody"));
	duo::check_one_edit(&f.session, &before);
}

#[tokio::test]
async fn producer_can_vary_drum_playback_and_shape_held_notes_in_one_edit() {
	use cadenza_core::Tick;
	use cadenza_model::{Clip, Note};

	let mut before = duo::project();
	let beats = Tick::from_beats;
	before.tracks[1].clips[0] = Clip::midi("Pad", beats(2.), beats(4.)).with_notes([
		Note::new(60, Tick::ZERO, beats(1.5), 0.7),
		Note::new(64, beats(2.03), beats(1.5), 0.7),
	]);
	let variation = json!({"track_id":before.tracks[0].id,"velocity_variation":20}).to_string();
	let play = json!({
		"seed":41,"clip_id":before.tracks[1].clips[0].id,"profile":"pads","amount":0.35,
		"anchor":1,"preserve":1,"phrase":0.4,"expression":0.3
	})
	.to_string();
	let server = MockServer::start(move |_, index| match index {
		0 => streamed(
			None,
			None,
			&[
				("v", "update_track", &variation),
				("p", "humanize_notes", &play),
			],
			"tool_calls",
			usage(3000, 100, 0, 0.001),
		),
		_ => streamed(None, Some("Done."), &[], "stop", usage(3200, 20, 0, 0.001)),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	f.session
		.lock()
		.unwrap()
		.reset(cadenza_model::Document::new(before.clone()), None);
	let result = f
		.agent
		.run_request(
			"Vary kit playback and give the pad a gentle swell. Keep the timing.",
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(result.status, RequestStatus::Completed);
	assert!(result.edited);

	let requests = server.requests();
	let tools = requests[0].body["tools"].as_array().unwrap();
	let properties = |name: &str| {
		let tool = tools
			.iter()
			.find(|t| t["function"]["name"] == name)
			.unwrap();
		&tool["function"]["parameters"]["properties"]
	};
	assert!(properties("update_track")["velocity_variation"].is_object());
	let fields = properties("humanize_notes");
	let parts = fields["parts"].to_string();
	for control in ["anchor", "preserve", "phrase", "expression"] {
		assert!(fields[control].is_object() && parts.contains(&format!("\"{control}\"")));
	}
	let prompt = Recorded::text_of(&requests[0].messages()[0]);
	assert!(prompt.contains("velocity_variation"));
	for role in [
		"club_drums",
		"sub_bass",
		"pulse",
		"pads",
		"lead",
		"percussion",
	] {
		assert!(parts.contains(role) && prompt.contains(role), "{role}");
	}

	let mut session = f.session.lock().unwrap();
	let doc = session.document_mut();
	assert_eq!(doc.history_labels().len(), 1);
	let tracks = &doc.project().tracks;
	assert_eq!(tracks[0].velocity_variation, 20);
	assert_eq!(tracks[0].clips, before.tracks[0].clips);
	let dry = before.tracks[1].clips[0].notes();
	let notes = tracks[1].clips[0].notes();
	assert_eq!(notes.len(), dry.len());
	for (note, original) in notes.iter().zip(dry) {
		assert_eq!(note.start, original.start);
		assert!(!note.pressure.is_empty() && !note.timbre.is_empty() && !note.bend.is_empty());
	}
	doc.undo().unwrap();
	assert_eq!(doc.project(), &before);
}

/// Cancels the token as soon as the first tool result arrives.
struct StopAfterFirstTool {
	cancel: CancelToken,
	seen: Mutex<Vec<String>>,
}

impl AgentObserver for StopAfterFirstTool {
	fn on_event(&self, event: &AgentEvent<'_>) {
		if let AgentEvent::ToolResult { name, .. } = event {
			self.seen.lock().unwrap().push(name.to_string());
			self.cancel.cancel();
		}
	}
}

#[tokio::test]
async fn an_old_request_cannot_put_its_instrument_in_a_new_project() {
	struct Switch(SharedSession);
	impl AgentObserver for Switch {
		fn on_event(&self, event: &AgentEvent<'_>) {
			if let AgentEvent::ToolResult {
				name: "get_project",
				..
			} = event
			{
				let mut session = self.0.lock().unwrap();
				session.reset(cadenza_model::Document::new(Project::new("New song")), None);
				session.document_mut().begin_group("New edit");
			}
		}
	}
	let server = MockServer::start(|_, _| streamed(
		None, None,
		&[
			("c1","get_project","{}"),
			("c2","create_track",r#"{"name":"Keys","kind":"instrument","instrument":{"device":"instrument_rack","preset":"Warm Keys"}}"#),
		],
		"tool_calls", usage(3000, 50, 0, 0.001)
	)).await;
	let mut f = fixture(&server, |_| {});
	let observer = Switch(f.session.clone());
	let outcome = f
		.agent
		.run_request(
			"Add Warm Keys",
			&context(&f),
			&observer,
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Cancelled);
	assert!(!outcome.edited);
	let guard = f.session.lock().unwrap();
	assert_eq!(guard.document().project().name, "New song");
	assert!(guard.document().project().tracks.is_empty());
	assert!(guard.document().in_group());
}

#[tokio::test]
async fn stop_ends_at_the_next_tool_boundary_and_keeps_one_undo_step() {
	let server = MockServer::start(|_, index| match index {
		0 => streamed(
			None,
			None,
			&[
				("c1", "add_marker", r#"{"beat":0,"name":"Intro"}"#),
				("c2", "add_marker", r#"{"beat":16,"name":"Verse"}"#),
			],
			"tool_calls",
			usage(3000, 50, 0, 0.001),
		),
		_ => streamed(None, Some("ok"), &[], "stop", usage(3100, 5, 0, 0.001)),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let cancel = CancelToken::new();
	let observer = StopAfterFirstTool {
		cancel: cancel.clone(),
		seen: Mutex::new(Vec::new()),
	};
	let outcome = f
		.agent
		.run_request("mark the sections", &context(&f), &observer, &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Cancelled);
	assert_eq!(*observer.seen.lock().unwrap(), vec!["add_marker"]);
	assert!(outcome.edited);
	{
		let session = f.session.lock().unwrap();
		assert_eq!(session.document().project().markers.len(), 1);
		assert_eq!(
			session.document().history_labels(),
			vec!["AI: mark the sections"]
		);
		assert!(!session.document().in_group());
	}

	// The next request carries a result for the skipped call and continues normally.
	cancel.reset();
	let outcome = f
		.agent
		.run_request("go on", &context(&f), &Recorder::default(), &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	let requests = server.requests();
	assert!(requests[1].tool_result("c2").contains("stopped"));
	assert_append_only(&requests);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_the_model_call_aborts_it() {
	let server = MockServer::start(|_, _| {
		// The handler runs on a runtime worker: hand its duties (timers, the stopper task)
		// to another thread while it sleeps, or the stop can be delayed past the deadline.
		tokio::task::block_in_place(|| std::thread::sleep(std::time::Duration::from_millis(1500)));
		streamed(None, Some("late"), &[], "stop", usage(10, 1, 0, 0.0))
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let cancel = CancelToken::new();
	let stopper = cancel.clone();
	tokio::spawn(async move {
		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
		stopper.cancel();
	});
	let started = std::time::Instant::now();
	let outcome = f
		.agent
		.run_request("slow", &context(&f), &Recorder::default(), &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Cancelled);
	assert!(started.elapsed() < std::time::Duration::from_millis(1400));
	assert!(!outcome.edited);
	assert!(!f.session.lock().unwrap().document().in_group());
}

#[tokio::test]
async fn failures_are_actionable_and_the_conversation_survives_them() {
	let server = MockServer::start(|_, index| match index {
		0 => Reply::status(
			401,
			&[],
			json!({"error": {"code": 401, "message": "bad key"}}),
		),
		_ => streamed(None, Some("Hello."), &[], "stop", usage(100, 5, 0, 0.0001)),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let cancel = CancelToken::new();
	let outcome = f
		.agent
		.run_request("hi", &context(&f), &Recorder::default(), &cancel)
		.await
		.unwrap();
	assert!(matches!(outcome.status, RequestStatus::Failed(_)));
	let message = actionable_error(outcome.error.as_ref().unwrap());
	assert!(message.contains("API key"), "{message}");
	assert!(!f.session.lock().unwrap().document().in_group());

	let outcome = f
		.agent
		.run_request("hi again", &context(&f), &Recorder::default(), &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	// roles still alternate: user, assistant placeholder, user
	let roles: Vec<String> = server.requests()[1]
		.messages()
		.iter()
		.map(|m| m["role"].as_str().unwrap().to_owned())
		.collect();
	assert_eq!(roles, vec!["system", "user", "assistant", "user"]);
}

#[tokio::test]
async fn the_request_budget_stops_runaway_requests() {
	let server = MockServer::start(|_, index| {
		let args = format!(r#"{{"beat":{},"name":"M{index}"}}"#, index * 4);
		streamed(
			None,
			None,
			&[("c", "add_marker", &args)],
			"tool_calls",
			usage(3000, 50, 0, 0.1),
		)
	})
	.await;
	let mut f = fixture(&server, |c| c.max_cost_usd = 0.25);
	let recorder = Recorder::default();
	let outcome = f
		.agent
		.run_request("loop forever", &context(&f), &recorder, &CancelToken::new())
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::BudgetExhausted);
	assert_eq!(outcome.turns, 3);
	assert!(recorder.lines().iter().any(|l| l.contains("budget")));
	assert_eq!(
		f.session.lock().unwrap().document().history_labels(),
		vec!["AI: loop forever"]
	);
}

#[tokio::test]
async fn long_conversations_are_condensed_between_requests() {
	let server = MockServer::start(|request, _| {
		let last = mock::Recorded::text_of(request.messages().last().unwrap());
		if last.contains("Context checkpoint") {
			streamed(
				None,
				Some("NOTE: keys track exists."),
				&[],
				"stop",
				usage(500, 20, 0, 0.001),
			)
		} else {
			streamed(
				None,
				Some("Done."),
				&[],
				"stop",
				usage(80_000, 10, 0, 0.001),
			)
		}
	})
	.await;
	let mut f = fixture(&server, |c| c.compact_at_input_tokens = Some(50_000));
	let cancel = CancelToken::new();
	for request in ["one", "two"] {
		let outcome = f
			.agent
			.run_request(request, &context(&f), &Recorder::default(), &cancel)
			.await
			.unwrap();
		assert_eq!(outcome.status, RequestStatus::Completed);
	}
	let requests = server.requests();
	assert_eq!(requests.len(), 3, "one, checkpoint, two");
	assert!(first_user_text(&requests[1]).contains(SESSION_HANDOFF_REQUEST));
	let resumed = first_user_text(&requests[2]);
	assert!(resumed.contains("NOTE: keys track exists."));
	assert!(resumed.contains("Request: two"));
	assert_eq!(
		requests[2].messages().len(),
		2,
		"system + the condensed request"
	);
}

#[tokio::test]
async fn the_openai_compatible_flavor_speaks_plain_chat_completions() {
	let server =
		MockServer::start(|_, _| streamed(None, Some("Hi."), &[], "stop", usage(100, 5, 0, 0.0)))
			.await;
	let mut f = fixture_with(&server, true, |c| {
		c.price = Some(cadenza_agent::budget::Price {
			input: 0.0,
			output: 0.0,
		})
	});
	let outcome = f
		.agent
		.run_request(
			"hello",
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	let request = &server.requests()[0];
	assert!(request.header("authorization").is_none());
	assert!(request.body.get("provider").is_none() && request.body.get("usage").is_none());
	assert_eq!(request.body["stream_options"]["include_usage"], true);
	assert_eq!(request.body["model"], "local/model");
}

#[tokio::test]
async fn an_engineer_pass_mixes_as_one_undo_step() {
	let server = MockServer::start(|_, index| match index {
		0 => streamed(
			None,
			Some("Limiting the master."),
			&[(
				"c1",
				"apply_mix_moves",
				r#"{"moves":[{"move":"limiter","ceiling_db":-1.5,"input_gain_db":3}]}"#,
			)],
			"tool_calls",
			usage(3000, 60, 0, 0.002),
		),
		_ => streamed(
			None,
			Some("-16.0 -> -13.1 LUFS, true peak -1.5 dBTP."),
			&[],
			"stop",
			usage(3200, 20, 2900, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let reference = f.dir.path().join("ref.wav");
	std::fs::write(&reference, b"x").unwrap();
	let mut ctx = context(&f);
	ctx.reference_file = Some(reference.display().to_string());
	let brief = cadenza_agent::EngineerBrief {
		target_lufs: Some(-13.0),
		reference: ctx.reference_file.clone(),
		notes: None,
	};
	let outcome = f
		.agent
		.run_engineer_pass(&brief, &ctx, &Recorder::default(), &CancelToken::new())
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert_eq!(outcome.undo_label, cadenza_agent::ENGINEER_UNDO_LABEL);
	{
		let session = f.session.lock().unwrap();
		let doc = session.document();
		assert_eq!(doc.history_labels(), vec!["AI mix pass"]);
		let limiter = &doc.project().master.inserts[0];
		assert_eq!(limiter.builtin_id(), Some("limiter"));
	}
	let message = first_user_text(&server.requests()[0]);
	assert!(message.starts_with("Request: Mix pass:"), "{message}");
	assert!(message.contains("target_lufs -13.0"), "{message}");
	assert!(message.contains("Reference track:"), "{message}");
}

#[tokio::test]
async fn a_tuning_pass_retunes_the_clip_as_one_undo_step() {
	use cadenza_core::{AudioNoteId, Tick};
	use cadenza_model::{AudioNote, Clip, ClipContent, NoteEdits};

	// Six notes of C major sung 30 c sharp (the file is never read: notes are stored).
	let mut clip = Clip::audio("Vox", Tick::ZERO, Tick::from_beats(8.0), "/takes/vox.wav");
	let edits = NoteEdits {
		notes: [60.3, 62.3, 64.3, 65.3, 67.3, 60.3]
			.iter()
			.enumerate()
			.map(|(i, &p)| {
				let t = i as f64 * 0.5;
				AudioNote::new(AudioNoteId::new(), t, t + 0.4, p)
			})
			.collect(),
		sibilants: Vec::new(),
		sibilant_gain_db: 0.0,
		sensitivity: 1.0,
		user_splits: Vec::new(),
		user_merges: Vec::new(),
	};
	if let ClipContent::Audio { notes, .. } = &mut clip.content {
		*notes = Some(Box::new(edits));
	}
	let clip_id = clip.id.to_string();
	let analyze = format!(r#"{{"clip_id":"{clip_id}"}}"#);
	let tune = format!(r#"{{"clip_id":"{clip_id}","center_pct":90}}"#);
	let server = MockServer::start(move |_, index| match index {
		0 => streamed(
			None,
			Some("Reading the take."),
			&[("c1", "analyze_vocal", analyze.as_str())],
			"tool_calls",
			usage(3000, 40, 0, 0.002),
		),
		1 => streamed(
			None,
			None,
			&[("c2", "tune_audio_notes", tune.as_str())],
			"tool_calls",
			usage(3300, 40, 2900, 0.001),
		),
		_ => streamed(
			None,
			Some("C major, sung +30 c: 30 -> 3 c."),
			&[],
			"stop",
			usage(3500, 20, 3200, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	{
		let mut project = Project::new("Demo");
		let mut track = Track::new("Vox", TrackKind::Audio);
		track.clips.push(clip);
		project.tracks.push(track);
		f.session
			.lock()
			.unwrap()
			.reset(cadenza_model::Document::new(project), None);
	}
	let brief = cadenza_agent::TuningBrief {
		clip: format!("Vox (clip {clip_id}, track Vox)"),
		..Default::default()
	};
	let outcome = f
		.agent
		.run_tuning_pass(
			&brief,
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert_eq!(outcome.undo_label, cadenza_agent::TUNING_UNDO_LABEL);
	{
		let session = f.session.lock().unwrap();
		let doc = session.document();
		assert_eq!(doc.history_labels(), vec!["AI tuning pass"]);
		let clip = &doc.project().tracks[0].clips[0];
		let ClipContent::Audio { notes: Some(n), .. } = &clip.content else {
			panic!("notes kept");
		};
		// 90 % of the way from +30 c: +3 c.
		assert!(
			(n.notes[0].result_pitch() - 60.03).abs() < 1e-6,
			"{:?}",
			n.notes[0]
		);
	}
	let requests = server.requests();
	let message = first_user_text(&requests[0]);
	assert!(message.starts_with("Request: Tuning pass:"), "{message}");
	assert!(message.contains(&clip_id), "{message}");
	let report = requests[1].body.to_string();
	assert!(
		report.contains("c major") || report.contains("C major"),
		"{report}"
	);
}

#[tokio::test]
async fn an_explain_request_is_read_only_and_leaves_no_undo_step() {
	let server = MockServer::start(|_, index| match index {
		0 => streamed(
			None,
			None,
			&[
				("c1", "get_project", "{}"),
				("c2", "create_track", r#"{"name":"Sneaky","kind":"audio"}"#),
			],
			"tool_calls",
			usage(2000, 40, 0, 0.001),
		),
		_ => streamed(
			None,
			Some("The compressor evens out the keys; try a slower attack."),
			&[],
			"stop",
			usage(2100, 30, 1900, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let before = f.session.lock().unwrap().document().project().clone();
	let request = cadenza_agent::prompt::explain_request("Compressor \"Comp\" on track \"Keys\"");
	let outcome = f
		.agent
		.run_explain(
			&request,
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert!(!outcome.edited);
	assert!(outcome.final_message.unwrap().contains("slower attack"));
	{
		let session = f.session.lock().unwrap();
		let doc = session.document();
		assert!(doc.history_labels().is_empty(), "no undo step");
		assert_eq!(doc.project(), &before, "nothing changed");
	}
	// The editing call was refused with an actionable message; the read went through.
	let second = &server.requests()[1];
	let results: Vec<&serde_json::Value> = second.body["messages"]
		.as_array()
		.unwrap()
		.iter()
		.filter(|m| m["role"] == "tool")
		.collect();
	assert_eq!(results.len(), 2);
	let refused = results[1]["content"].to_string();
	assert!(refused.contains("read-only explain request"), "{refused}");
	assert!(cadenza_agent::EXPLAIN_TOOLS.contains(&"get_device_info"));
	let message = first_user_text(&server.requests()[0]);
	assert!(message.contains("Explain this device"), "{message}");
}

#[tokio::test]
async fn producer_can_review_an_arrangement_in_advice_mode_without_an_edit() {
	let server = MockServer::start(|_, index| match index {
		0 => streamed(
			None,
			None,
			&[("read", "review_production", r#"{"end_beat":1}"#)],
			"tool_calls",
			usage(2000, 40, 0, 0.001),
		),
		_ => streamed(
			None,
			Some("There is no signal in this bar."),
			&[],
			"stop",
			usage(2100, 30, 1900, 0.001),
		),
	})
	.await;
	let mut f = fixture(&server, |_| {});
	let before = f.session.lock().unwrap().change_key();
	let outcome = f
		.agent
		.run_explain(
			"Check the first beat.",
			&context(&f),
			&Recorder::default(),
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert!(!outcome.edited);
	assert_eq!(f.session.lock().unwrap().change_key(), before);
	let requests = server.requests();
	let results = requests[1].messages();
	let report = results.iter().find(|m| m["role"] == "tool").unwrap()["content"].to_string();
	assert!(
		report.contains("bass_mono_loss_db") && report.contains("sections"),
		"{report}"
	);
	assert!(SESSION_SYSTEM_PROMPT.contains("review_production"));
	assert!(cadenza_agent::EXPLAIN_TOOLS.contains(&"review_production"));
}
