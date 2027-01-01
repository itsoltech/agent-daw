//! Offline editor scenarios with a real worker, document and per-project storage.

use std::future::{Future, pending};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{AiChat, ChatItem, secrets::MemorySecretStore, settings::ProviderKind};
use crate::state::AppState;
use cadenza_agent::provider::{
	Capabilities, ChatRequest, ChatResponse, ProviderError, RequestPreview,
};
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn};
use cadenza_agent::types::Message;
use cadenza_agent::{AgentObserver, LlmProvider, SessionBackend};
use cadenza_core::Tick;
use cadenza_model::{Clip, Command, Device, Note, Project, Track, TrackKind, TrackPatch};
use serde_json::Value;

#[derive(Default)]
struct Trace {
	requests: Vec<String>,
	plan_schema: Option<Value>,
	block_after_edit: bool,
	panic_after_edit: bool,
	plan_results: Vec<bool>,
}

/// Interrupt the worker after a confirmed edit, leaving the scripted follow-up
/// unconsumed even when the editor takes a long time to poll.
#[derive(Clone)]
struct Producer {
	script: ScriptedProvider,
	trace: Arc<Mutex<Trace>>,
}

impl LlmProvider for Producer {
	fn name(&self) -> &str {
		self.script.name()
	}

	fn model(&self) -> &str {
		self.script.model()
	}

	fn capabilities(&self) -> Capabilities {
		self.script.capabilities()
	}

	fn preview(&self, request: &ChatRequest<'_>) -> RequestPreview {
		self.script.preview(request)
	}

	// The boxed signature of LlmProvider::complete (async_trait in cadenza-agent).
	fn complete<'a, 'b, 'c, 'd, 'f>(
		&'a self,
		request: &'b ChatRequest<'c>,
		observer: &'d dyn AgentObserver,
	) -> Pin<Box<dyn Future<Output = Result<ChatResponse, ProviderError>> + Send + 'f>>
	where
		'a: 'f,
		'b: 'f,
		'c: 'f,
		'd: 'f,
		Self: 'f,
	{
		let mut trace = self.trace.lock().unwrap();
		match request.messages.last() {
			Some(Message::User { content }) => {
				trace.requests.push(content.clone());
				trace.plan_schema = request
					.tools
					.iter()
					.find(|t| t.name == "update_plan")
					.map(|t| t.parameters.clone());
			}
			Some(Message::ToolResults { results }) => {
				trace.plan_results.extend(
					results
						.iter()
						.filter(|r| r.name == "update_plan")
						.map(|r| !r.is_error),
				);
				if results
					.iter()
					.any(|r| r.name == "add_marker" && !r.is_error)
				{
					if std::mem::take(&mut trace.panic_after_edit) {
						drop(trace);
						panic!("simulated provider panic after a confirmed edit");
					}
					if std::mem::take(&mut trace.block_after_edit) {
						return Box::pin(pending());
					}
				}
			}
			_ => {}
		}
		self.script.complete(request, observer)
	}
}

const TASK: &str = "Mark the bridge, then limit the master.";
const MEMORY: &str = "Leave space for the acoustic guitar.";
const TARGET: &str = "Backing parts, bars 5–8";
const MARK: (&str, &str) = ("add_marker", r#"{"beat":16,"name":"Bridge"}"#);
const REFRESH: (&str, &str) = ("get_project", "{}");
const LIMIT: (&str, &str) = (
	"apply_mix_moves",
	r#"{"moves":[{"move":"limiter","ceiling_db":-1.5,"input_gain_db":2}]}"#,
);

fn editor(
	root: &Path,
	turns: impl IntoIterator<Item = ScriptedTurn>,
) -> (AppState, Arc<Mutex<Trace>>) {
	let trace = Arc::new(Mutex::new(Trace::default()));
	let producer = Producer {
		script: ScriptedProvider::new(turns),
		trace: trace.clone(),
	};
	let mut s = AppState::headless();
	s.ai = AiChat::with_parts(
		Arc::new(move |_| Ok(SessionBackend::Chat(Box::new(producer.clone())))),
		Arc::new(MemorySecretStore::default()),
		root.join("session"),
		root.to_owned(),
		None,
	);
	s.ai.settings.provider = ProviderKind::OpenAiCompatible;
	s.enable_safety(root.join("state"));
	let path = root.join("Guitars.cdz");
	if !path.exists() {
		let mut song = Project::new("Guitars");
		song.tracks.push(Track::new("Acoustic", TrackKind::Audio));
		let mut keys = Track::new("Backing", TrackKind::Instrument)
			.with_instrument(Device::builtin("electric_piano", "Electric piano"));
		keys.clips.push(
			Clip::midi("Chords", Tick::from_beats(16.0), Tick::from_beats(4.0)).with_notes(
				[57, 60, 64].map(|pitch| Note::new(pitch, Tick::ZERO, Tick::from_beats(3.0), 0.7)),
			),
		);
		song.tracks.push(keys);
		song.save_json(&path).unwrap();
	}
	assert!(s.open(&path));
	(s, trace)
}

fn tick_until(s: &mut AppState, condition: impl Fn(&AppState) -> bool) {
	let deadline = Instant::now() + Duration::from_secs(15);
	loop {
		s.tick(Instant::now());
		if condition(s) {
			return;
		}
		assert!(
			Instant::now() < deadline,
			"timed out: {:?}, {:?}",
			s.ai.running,
			s.ai.items
		);
		std::thread::sleep(Duration::from_millis(2));
	}
}

fn finish(s: &mut AppState) {
	tick_until(s, |s| !s.ai.busy());
	s.tick(Instant::now());
	assert!(!s.ai.busy());
	assert!(!s.session().document().in_group());
}

fn start_until_marker(s: &mut AppState, trace: &Mutex<Trace>) {
	trace.lock().unwrap().block_after_edit = true;
	assert!(s.submit_producer(TASK, TARGET, false));
	tick_until(s, |s| {
		!trace.lock().unwrap().block_after_edit || !s.ai.busy()
	});
	assert!(
		s.ai.busy(),
		"worker finished before it could be interrupted"
	);
	s.tick(Instant::now());
	assert_eq!(s.project().markers.len(), 1);
}

fn assert_limited(s: &AppState) {
	assert_eq!(s.project().markers.len(), 1, "the bridge was repeated");
	let inserts = &s.project().master.inserts;
	assert_eq!(inserts.len(), 1);
	assert_eq!(inserts[0].builtin_id(), Some("limiter"));
}

#[test]
fn sound_design_advice_is_read_only_and_saved_settings_appear_in_the_open_editor() {
	use crate::state::selection::DeviceRef;
	use serde_json::json;
	let dir = tempfile::tempdir().unwrap();
	let mut song = Project::new("Verse");
	let keys = Track::new("Keys", TrackKind::Instrument)
		.with_instrument(Device::builtin("instrument_rack", "Instrument Rack"));
	let rack = DeviceRef {
		track: Some(keys.id),
		device: keys.instrument.as_ref().unwrap().id,
	};
	song.tracks.push(keys);
	song.save_json(dir.path().join("Guitars.cdz")).unwrap();
	let load = json!({"track_id":rack.track,"device_id":rack.device,
		"source":"factory","name":"Warm Keys"})
	.to_string();
	let edit = json!({"track_id":rack.track,"device_id":rack.device,
		"params":{"ep_level":-20}})
	.to_string();
	let save = json!({"track_id":rack.track,"device_id":rack.device,
		"name":"Verse Keys"})
	.to_string();
	let (mut s, _) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(
				None,
				&[("set_device_params", &edit), ("save_preset", &save)],
			),
			ScriptedTurn::text("Keep the electric layer low."),
			ScriptedTurn::tools(
				None,
				&[("load_preset", &load), ("set_device_params", &edit)],
			),
			ScriptedTurn::text("The electric layer is at -20 dB."),
			ScriptedTurn::tools(None, &[("save_preset", &save)]),
			ScriptedTurn::text("Saved Verse Keys."),
		],
	);
	let presets = dir.path().join("presets");
	s.session().set_preset_dir(&presets);
	assert!(s.open_device_editor(rack));
	assert!(!s.device_presets(rack).iter().any(|entry| entry.user));
	assert!(s.submit_producer(
		"/advice How can I keep the piano clear of a rap vocal?",
		"",
		false
	));
	finish(&mut s);
	assert_eq!(s.project(), &song);
	assert!(!presets.exists());
	assert!(s.submit_producer(
		"Load Warm Keys and set the electric layer to -20 dB.",
		"",
		false
	));
	finish(&mut s);
	assert_eq!(s.device(rack).unwrap().params["ep_level"], -20.);
	assert!(!s.device_presets(rack).iter().any(|entry| entry.user));
	assert!(s.submit_producer("Save this as Verse Keys.", "", false));
	finish(&mut s);
	assert!(
		s.device_presets(rack)
			.iter()
			.any(|entry| entry.user && entry.name == "Verse Keys")
	);
	assert_eq!(s.document().history_labels().len(), 1);
	s.undo();
	assert_eq!(s.project(), &song);
}

#[test]
fn suggestions_reopen_with_their_chat_and_expire_on_the_next_request() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(Some("Checking.\nDAW_NEXT: [\"Premature\"]"), &[REFRESH]),
			ScriptedTurn::text(
				"Balanced.\nDAW_NEXT: [\"Check guitar dynamics\",\"Compare the two verses\"]",
			),
		],
	);
	assert!(s.send_ai("Check the balance."));
	finish(&mut s);
	assert_eq!(trace.lock().unwrap().requests.len(), 1);
	assert_eq!(
		s.ai.suggestions(),
		["Check guitar dynamics", "Compare the two verses"]
	);
	let id = s.ai.work.id.clone();
	s.ai.clear();
	assert!(s.ai.suggestions().is_empty());
	assert!(s.switch_producer(&id));
	assert_eq!(s.ai.suggestions().len(), 2);
	s.shutdown();
	drop(s);

	let (mut s, trace) = editor(dir.path(), [ScriptedTurn::text("All clear.")]);
	assert_eq!(
		s.ai.suggestions(),
		["Check guitar dynamics", "Compare the two verses"]
	);
	assert!(s.send_ai("Something else."));
	assert!(s.ai.suggestions().is_empty());
	finish(&mut s);
	assert!(s.ai.suggestions().is_empty());
	let trace = trace.lock().unwrap();
	assert_eq!(trace.requests.len(), 1);
	assert!(!trace.requests[0].contains("DAW_NEXT"));
	assert!(!trace.requests[0].contains("Check guitar dynamics"));
}

#[test]
fn pause_and_restart_keep_the_plan_queue_and_original_targets() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[ScriptedTurn::tools(
			None,
			&[
				(
					"update_plan",
					r#"{"steps":["Mark bridge","Limit master"],"completed":0}"#,
				),
				MARK,
				(
					"update_plan",
					r#"{"steps":["Mark bridge","Limit master"],"completed":1}"#,
				),
				// A rejected update must not overwrite progress already shown to the user.
				(
					"update_plan",
					r#"{"steps":["Mark bridge","Limit master"],"completed":3}"#,
				),
			],
		)],
	);
	assert!(s.save_producer_memory(MEMORY));
	start_until_marker(&mut s, &trace);
	let conversation = s.ai.work.id.clone();
	assert!(s.submit_producer("Check the peak.", "Master meter", false));
	s.producer_pause();
	assert!(s.ai.work.pausing);
	finish(&mut s);
	assert!(s.ai.work.paused && !s.ai.work.pausing);
	assert_eq!(s.ai.work.request, TASK);
	assert_eq!(s.ai.work.plan, ["Mark bridge", "Limit master"]);
	assert_eq!(s.ai.work.completed, 1);
	assert_eq!(s.document().history_labels().len(), 1);
	{
		let trace = trace.lock().unwrap();
		let schema = &trace.plan_schema.as_ref().unwrap()["properties"];
		assert_eq!(schema["steps"]["type"], "array");
		assert_eq!(schema["steps"]["items"]["type"], "string");
		assert_eq!(schema["completed"]["type"], "integer");
		assert_eq!(trace.plan_results, [true, true, false]);
		assert_eq!(trace.requests.len(), 1);
	}
	assert!(s.save());
	s.shutdown();
	drop(s);

	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[REFRESH]),
			ScriptedTurn::tools(
				None,
				&[
					LIMIT,
					(
						"update_plan",
						r#"{"steps":["Mark bridge","Limit master"],"completed":2}"#,
					),
				],
			),
			ScriptedTurn::text("Finished the master."),
			ScriptedTurn::tools(
				None,
				&[("analyze_mix", r#"{"start_beat":16,"end_beat":18}"#)],
			),
			ScriptedTurn::text("The meter is clear."),
		],
	);
	finish(&mut s);
	assert_eq!(s.ai.work.id, conversation);
	assert_eq!(s.ai.work.memory, MEMORY);
	assert_eq!(s.ai.work.request, TASK);
	assert!(s.ai.work.paused && !s.ai.work.changed);
	assert_eq!(s.ai.work.plan, ["Mark bridge", "Limit master"]);
	assert_eq!(s.ai.work.completed, 1);
	assert_eq!(s.ai.work.queue[0].text, "Check the peak.");
	assert!(!s.producer_run_next(), "a paused task owns the queue");
	assert!(trace.lock().unwrap().requests.is_empty());
	assert!(s.producer_resume());
	finish(&mut s);
	assert_limited(&s);
	assert!(!s.ai.work.paused && s.ai.work.queue.is_empty());
	assert!(s.ai.items.iter().any(|row| matches!(row, ChatItem::Tool {
		name, ok: Some(true), ..
	} if name == "analyze_mix")));
	let trace = trace.lock().unwrap();
	assert_eq!(trace.requests.len(), 2);
	for retained in [TASK, MEMORY, TARGET, "Limit master", "Bridge"] {
		assert!(trace.requests[0].contains(retained), "missing {retained}");
	}
	assert!(trace.requests[1].contains(MEMORY));
	assert!(trace.requests[1].contains("Check the peak."));
	assert!(trace.requests[1].contains("Master meter"));
	assert_eq!(trace.plan_results, [true]);
}

#[test]
fn steering_interrupts_the_current_turn_before_running_the_queue_in_order() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::tools(None, &[REFRESH]),
			ScriptedTurn::tools(None, &[LIMIT]),
			ScriptedTurn::text("Changed the ceiling."),
			ScriptedTurn::text("Checked the intro."),
			ScriptedTurn::text("Checked the ending."),
		],
	);
	start_until_marker(&mut s, &trace);
	let id = s.ai.work.id.clone();
	for text in ["Check intro", "Export", "Check ending"] {
		assert!(s.submit_producer(text, "", false));
	}
	s.producer_dequeue(1);
	assert_eq!(s.ai.work.queue.len(), 2);
	assert!(!s.producer_run_next());
	assert!(s.submit_producer("Set the ceiling to -1.5 dB.", "Master strip", true));
	assert!(s.ai.work.pausing);
	finish(&mut s);
	assert_limited(&s);
	assert_eq!(s.ai.work.id, id);
	assert!(s.ai.work.queue.is_empty());
	assert_eq!(s.document().history_labels().len(), 2);
	let trace = trace.lock().unwrap();
	assert_eq!(trace.requests.len(), 4);
	for expected in [TASK, TARGET, "Set the ceiling to -1.5 dB.", "Master strip"] {
		assert!(trace.requests[1].contains(expected), "missing {expected}");
	}
	assert!(trace.requests[2].contains("Check intro"));
	assert!(trace.requests[3].contains("Check ending"));
}

#[test]
fn hard_stop_aborts_the_request_and_leaves_the_queue_for_explicit_start() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::tools(None, &[LIMIT]),
			ScriptedTurn::text("Limited the master."),
		],
	);
	start_until_marker(&mut s, &trace);
	assert!(s.submit_producer("Limit the master", "", false));
	s.ai.stop();
	finish(&mut s);
	assert!(!s.ai.work.paused && !s.producer_resume());
	assert_eq!(trace.lock().unwrap().requests.len(), 1);
	assert_eq!(s.ai.work.queue.len(), 1);
	assert!(s.project().master.inserts.is_empty());
	assert_eq!(s.document().history_labels().len(), 1);
	assert!(s.producer_run_next());
	finish(&mut s);
	assert_limited(&s);
	assert!(s.ai.work.queue.is_empty());
	assert_eq!(trace.lock().unwrap().requests.len(), 2);
}

#[test]
fn stop_still_holds_the_queue_if_the_worker_already_closed_the_undo_group() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::text("Bridge is marked."),
		],
	);
	assert!(s.submit_producer("Mark the bridge", "", false));
	assert!(s.submit_producer("Export the song", "", false));
	// Don't poll the UI yet. The worker has committed its last edit, but the
	// request still appears to be running when the user presses Stop.
	let deadline = Instant::now() + Duration::from_secs(15);
	loop {
		{
			let session = s.session();
			let doc = session.document();
			if !doc.project().markers.is_empty() && !doc.in_group() {
				break;
			}
		}
		assert!(Instant::now() < deadline, "worker did not commit the edit");
		std::thread::sleep(Duration::from_millis(2));
	}
	assert!(s.ai.busy());
	s.ai.stop();
	finish(&mut s);
	assert_eq!(s.ai.work.queue[0].text, "Export the song");
	assert_eq!(trace.lock().unwrap().requests.len(), 1);
}

#[test]
fn provider_panic_closes_the_undo_group_and_resume_rejects_a_duplicate_edit() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::tools(None, &[REFRESH]),
			// Retry the confirmed edit to exercise recovery of the original receipt.
			ScriptedTurn::tools(None, &[MARK, LIMIT]),
			ScriptedTurn::text("Finished the master."),
		],
	);
	trace.lock().unwrap().panic_after_edit = true;
	assert!(s.submit_producer(TASK, TARGET, false));
	finish(&mut s);
	assert!(s.ai.work.paused && !s.ai.work.pausing);
	assert_eq!(s.ai.work.request, TASK);
	assert_eq!(s.project().markers.len(), 1);
	assert!(s.project().master.inserts.is_empty());
	assert_eq!(s.document().history_labels().len(), 1);

	assert!(s.producer_resume());
	finish(&mut s);
	assert!(!s.ai.work.paused);
	assert_limited(&s);
	assert_eq!(s.document().history_labels().len(), 2);
	assert_eq!(trace.lock().unwrap().requests.len(), 2);
	let tools: Vec<_> =
		s.ai.items
			.iter()
			.filter_map(|row| match row {
				ChatItem::Tool { name, ok, .. } => Some((name.as_str(), *ok)),
				_ => None,
			})
			.collect();
	assert_eq!(
		tools,
		[
			("add_marker", Some(true)),
			("get_project", Some(true)),
			("add_marker", Some(false)),
			("apply_mix_moves", Some(true)),
		]
	);
}

#[test]
fn disconnect_keeps_edits_and_resume_sees_an_intervening_user_edit() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::Fail(ProviderError::Network("connection reset".into())),
			// A stale edit must fail first. Even after a fresh read, a completed
			// pre-disconnect operation must not be replayed.
			ScriptedTurn::tools(None, &[LIMIT]),
			ScriptedTurn::tools(None, &[REFRESH]),
			ScriptedTurn::tools(None, &[MARK, LIMIT]),
			ScriptedTurn::text("Kept the marker and finished the master."),
		],
	);
	assert!(s.submit_producer(TASK, TARGET, false));
	finish(&mut s);
	assert!(s.ai.work.paused);
	assert!(
		s.ai.items
			.iter()
			.any(|row| matches!(row, ChatItem::Error { .. }))
	);
	assert_eq!(s.project().markers.len(), 1);
	assert_eq!(s.document().history_labels().len(), 1);
	let track = s.project().tracks[0].id;
	assert!(s.apply(Command::UpdateTrack {
		track,
		patch: TrackPatch {
			name: Some("Revised acoustic take".into()),
			..Default::default()
		},
	}));
	s.selection.select_track(track);
	s.tick(Instant::now());
	assert!(s.ai.work.changed);
	assert!(s.producer_resume());
	finish(&mut s);
	assert_limited(&s);
	assert!(!s.ai.work.paused && !s.ai.work.changed);
	let refused: Vec<_> =
		s.ai.items
			.iter()
			.filter_map(|row| match row {
				ChatItem::Tool {
					name,
					ok: Some(false),
					..
				} => Some(name.as_str()),
				_ => None,
			})
			.collect();
	assert_eq!(refused, ["apply_mix_moves", "add_marker"]);
	assert_eq!(s.document().history_labels().len(), 3);
	s.undo();
	assert!(s.project().master.inserts.is_empty());
	assert_eq!(s.project().tracks[0].name, "Revised acoustic take");
	assert_eq!(s.project().markers.len(), 1);
	let trace = trace.lock().unwrap();
	assert_eq!(trace.requests.len(), 2);
	assert!(!trace.requests[0].contains("Revised acoustic take"));
	assert!(trace.requests[1].contains("The project changed"));
	for expected in [TASK, TARGET, "Bridge", "Revised acoustic take"] {
		assert!(trace.requests[1].contains(expected), "missing {expected}");
	}
}

#[test]
fn cancelling_a_paused_task_and_switching_chats_does_not_discard_the_mix() {
	let dir = tempfile::tempdir().unwrap();
	let (mut s, trace) = editor(
		dir.path(),
		[
			ScriptedTurn::tools(None, &[MARK]),
			ScriptedTurn::text("Listening notes."),
		],
	);
	let initial = s.project().clone();
	assert!(s.producer_checkpoint());
	let checkpoint = s.producer_checkpoints().remove(0);
	assert!(s.save_producer_memory(MEMORY));
	start_until_marker(&mut s, &trace);
	assert!(!s.producer_restore(&checkpoint.id));
	s.producer_pause();
	finish(&mut s);
	assert!(s.ai.work.paused);
	s.producer_cancel();
	assert!(!s.ai.work.paused && !s.producer_resume());
	assert!(s.ai.work.request.is_empty());
	let first = s.ai.work.id.clone();
	let edited = s.project().clone();
	s.ai.clear();
	assert_ne!(s.ai.work.id, first);
	assert!(s.ai.items.is_empty());
	assert_eq!(s.ai.work.memory, MEMORY);
	assert!(s.submit_producer("Describe the mood", "", false));
	finish(&mut s);
	let chats = s.producer_conversations();
	assert!(
		chats
			.iter()
			.any(|(id, title)| id == &first && title.contains("Mark the bridge"))
	);
	assert!(chats.iter().any(|(id, _)| id == &s.ai.work.id));
	assert!(s.switch_producer(&first));
	assert!(!s.ai.work.paused && s.ai.work.request.is_empty());
	assert!(
		s.ai.items
			.iter()
			.any(|row| matches!(row, ChatItem::User(t) if t == TASK))
	);
	assert_eq!(s.project(), &edited);
	assert!(s.producer_restore(&checkpoint.id));
	assert_eq!(s.project(), &initial);
	assert_eq!(s.ai.work.id, first);
	s.undo();
	assert_eq!(s.project(), &edited);
}

#[test]
fn same_control_keeps_both_authors_even_if_the_frame_diff_is_empty() {
	use crate::state::activity::Target;
	let dir = tempfile::tempdir().unwrap();
	let (mut s, _) = editor(dir.path(), []);
	let before = s.project().clone();
	let scripts = Mutex::new([
		vec![
			ScriptedTurn::tools(None, &[
				("update_plan", r#"{"steps":["Check master"],"completed":0}"#),
				("run_subagents", r#"{"agents":[{"name":"First","task":"Lower master"},{"name":"Second","task":"Reset master"}]}"#)
			]),
			ScriptedTurn::text("Checked both."),
		],
		vec![
			ScriptedTurn::tools(None, &[
				("update_plan", r#"{"steps":["Adjust"],"completed":0}"#),
				("set_channel", r#"{"volume_db":-3}"#)
			]),
			ScriptedTurn::text("Lowered."),
		],
		vec![
			ScriptedTurn::tools(None, &[("set_channel", r#"{"volume_db":0}"#)]),
			ScriptedTurn::text("Reset."),
		],
	].into_iter());
	s.ai.factory = Arc::new(move |_| {
		let script = scripts.lock().unwrap().next().unwrap();
		Ok(SessionBackend::Chat(Box::new(ScriptedProvider::new(
			script,
		))))
	});
	assert!(s.submit_producer("Check levels", "", false));
	finish(&mut s);
	assert_eq!(s.project(), &before);
	assert_eq!(s.ai.work.plan, ["Check master"]);
	assert!(s.activity.is_none());
	assert!(s.ai.team.active);
	assert_eq!(s.ai.team.edits.len(), 2);
	for (id, name, report) in [(1, "First", "Lowered."), (2, "Second", "Reset.")] {
		let edit = &s.ai.team.edits[&id];
		assert!(edit.targets.contains(&Target::Gain(None)));
		assert_eq!(edit.agent.as_ref().unwrap().name, name);
		assert!(s.ai.items.iter().any(|row| matches!(row, ChatItem::Tool {
			agent: Some(a), name: tool, ok: Some(true), summary, ..
		} if a.id == id && tool == "run_subagents" && summary == report)));
	}
	let rows = s.ai.items.clone();
	let chat = s.ai.work.id.clone();
	s.ai.clear();
	assert!(s.ai.team.edits.is_empty());
	assert!(s.switch_producer(&chat));
	assert_eq!(s.ai.items, rows);
	assert!(
		s.ai.team.edits.is_empty(),
		"reopening the chat cannot replay clicks"
	);
}
