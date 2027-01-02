//! Exercise the real session and stdio transport against a local Codex app-server double.
#![cfg(unix)]

#[path = "mock/duo.rs"]
mod duo;

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use std::{env, fs};

use cadenza_agent::codex::{CodexConfig, list_models};
use cadenza_agent::listen::{AudioAccess, AudioPermission, AudioRequest};
use cadenza_agent::observer::NullObserver;
use cadenza_agent::session::PresetAccess;
use cadenza_agent::{
	AgentEvent, AgentObserver, AppContext, CancelToken, ProviderConfig, RequestStatus,
	SessionAgent, SessionBackend, SessionConfig,
};
use cadenza_core::Tick;
use cadenza_mcp::{Session, SharedSession};
use cadenza_model::{Clip, Command, Device, Document, Note, Project, Track, TrackKind};

const MOCK_CODEX: &str = include_str!("mock/codex.py");

fn python3() -> PathBuf {
	env::split_paths(&env::var_os("PATH").unwrap())
		.map(|dir| dir.join("python3"))
		.find(|path| path.is_file())
		.expect("the fake Codex app-server needs python3")
		.canonicalize()
		.unwrap()
}

fn write_executable(path: &Path, script: &str) {
	fs::write(path, script).unwrap();
	fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

// Only the child gets a different PATH. Even a failed exec cannot fall back to a real
// Codex installation, and the child inherits no credentials or user configuration.
async fn in_fixture(test: &str) -> bool {
	if env::var_os("CADENZA_TEST_CODEX").is_some() {
		assert_eq!(env::var_os("PATH").unwrap(), env::current_dir().unwrap());
		return true;
	}
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path().canonicalize().unwrap();
	symlink(python3(), root.join("python3")).unwrap();
	write_executable(&root.join("codex"), MOCK_CODEX);
	run_fixture(test, &root, &root, root.as_os_str()).await;
	false
}

async fn run_fixture(test: &str, root: &Path, bin: &Path, path: &std::ffi::OsStr) {
	let child = tokio::process::Command::new(env::current_exe().unwrap())
		.args(["--exact", test, "--nocapture"])
		.current_dir(root)
		.env_clear()
		.env("CADENZA_TEST_CODEX", "1")
		.env("PATH", path)
		.env("HOME", root)
		.env("CODEX_HOME", root)
		.kill_on_drop(true)
		.output();
	let output = tokio::time::timeout(Duration::from_secs(15), child)
		.await
		.expect("Codex session hung")
		.unwrap();
	let errors = fs::read_to_string(bin.join("server-errors")).unwrap_or_default();
	assert!(
		output.status.success() && bin.join("wire").exists() && errors.is_empty(),
		"{test}: {output:?}\n{errors}"
	);
}

fn fixture(model: &str) -> (SessionAgent, SharedSession, AppContext) {
	fixture_with_access(model, None)
}

fn listening_backend(config: &SessionConfig, access: &AudioAccess) -> SessionBackend {
	let mut backend = SessionBackend::build(&config.provider).unwrap();
	let SessionBackend::Codex(codex) = &mut backend else {
		unreachable!()
	};
	codex.set_audio_access(access.clone());
	backend
}

fn fixture_with_access(
	model: &str,
	access: Option<&AudioAccess>,
) -> (SessionAgent, SharedSession, AppContext) {
	let root = env::current_dir().unwrap();
	let session = Session::with_plugin_cache(root.join("plugins.json")).into_shared();
	let provider = ProviderConfig::Codex(CodexConfig {
		model: model.into(),
		effort: Some("medium".into()),
	});
	let config = SessionConfig::new(provider, root.join("transcript.jsonl"));
	let agent = if let Some(access) = access {
		let backend = listening_backend(&config, access);
		// Silence until beat 2, then 16 seconds of music at 120 BPM. The peer
		// checks both the start of the excerpt and the number of frames.
		let mut song = Project::new("Arpeggio");
		let mut keys = Track::new("Keys", TrackKind::Instrument)
			.with_instrument(Device::builtin("poly_synth", "Synth"));
		let beats = Tick::from_beats;
		let notes =
			(0..32).map(|i| Note::new([60, 64, 67, 72][i % 4], beats(i as f64), beats(0.8), 0.8));
		keys.clips
			.push(Clip::midi("Arp", beats(2.0), beats(32.0)).with_notes(notes));
		song.tracks.push(keys);
		session.lock().unwrap().reset(Document::new(song), None);
		SessionAgent::with_backend(config, backend, session.clone()).unwrap()
	} else {
		SessionAgent::new(config, session.clone()).unwrap()
	};
	let context = AppContext {
		files_root: root.join("song").display().to_string(),
		..Default::default()
	};
	(agent, session, context)
}

#[derive(Default)]
struct Stream {
	text: Mutex<String>,
	stop: Option<CancelToken>,
}

impl AgentObserver for Stream {
	fn on_event(&self, event: &AgentEvent<'_>) {
		if let AgentEvent::TextDelta(delta) = event {
			self.text.lock().unwrap().push_str(delta);
			if let Some(stop) = &self.stop {
				stop.cancel();
			}
		}
	}
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn finder_path_discovers_bun_codex_and_local_node_for_catalog_and_chat() {
	const FINDER_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
	if env::var_os("CADENZA_TEST_CODEX").is_none() {
		let parent_path = env::var_os("PATH");
		let dir = tempfile::tempdir().unwrap();
		let home = dir.path().canonicalize().unwrap();
		let bin = home.join(".bun/bin");
		let local = home.join(".local/bin");
		fs::create_dir_all(&bin).unwrap();
		fs::create_dir_all(&local).unwrap();
		// Mirror Bun's CLI symlink and env-based Node lookup using the Python peer.
		symlink(python3(), local.join("node")).unwrap();
		let body = MOCK_CODEX.strip_prefix("#!/usr/bin/env python3").unwrap();
		write_executable(&bin.join("codex.js"), &format!("#!/usr/bin/env node{body}"));
		symlink("codex.js", bin.join("codex")).unwrap();
		run_fixture(
			"finder_path_discovers_bun_codex_and_local_node_for_catalog_and_chat",
			&home,
			&bin,
			FINDER_PATH.as_ref(),
		)
		.await;
		assert_eq!(env::var_os("PATH"), parent_path);
		return;
	}
	let home = env::current_dir().unwrap();
	assert_eq!(env::var_os("HOME").unwrap(), home);
	assert_eq!(env::var_os("CODEX_HOME").unwrap(), home);
	assert_eq!(env::var("PATH").unwrap(), FINDER_PATH);
	for dir in env::split_paths(FINDER_PATH) {
		assert!(!dir.join("codex").exists() && !dir.join("node").exists());
	}

	fs::write(".bun/bin/catalog-mode", "normal").unwrap();
	let models = list_models().await.unwrap();
	assert_eq!(models[0].id, "studio");
	assert_eq!(env::var("PATH").unwrap(), FINDER_PATH);
	let (mut agent, _, ctx) = fixture(&models[0].id);
	let cancel = CancelToken::new();
	let edit = agent
		.run_request("Add Bass and Intro", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(edit.status, RequestStatus::Completed);
	assert!(edit.edited);
	assert_eq!(edit.final_message.as_deref(), Some("Added both."));
	assert_eq!(env::var("PATH").unwrap(), FINDER_PATH);
	assert_eq!(
		fs::read_to_string(".bun/bin/wire").unwrap(),
		"catalog\ncatalog\ncatalog-closed\nstudio\nturn\n"
	);
}

#[tokio::test]
async fn catalog_is_visible_paginated_and_independent_of_the_editing_thread() {
	if !in_fixture("catalog_is_visible_paginated_and_independent_of_the_editing_thread").await {
		return;
	}
	let (mut agent, _, ctx) = fixture("studio");
	let cancel = CancelToken::new();
	let request = "List the tracks";
	let first = agent
		.run_request(request, &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(first.status, RequestStatus::Completed);
	fs::write("catalog-mode", "normal").unwrap();
	let models = list_models().await.unwrap();
	assert_eq!(models.len(), 2);
	assert_eq!(models[0].id, "studio");
	assert_eq!(models[0].name, "Studio");
	assert!(models[0].is_default);
	assert_eq!(models[0].efforts, ["low", "max", "persistent"]);
	assert_eq!(models[0].default_effort.as_deref(), Some("max"));
	assert_eq!(models[1].id, "no-default");
	assert_eq!(models[1].name, "no-default");
	assert!(!models[1].is_default);
	assert!(models[1].efforts.is_empty() && models[1].default_effort.is_none());
	let second = agent
		.run_request(request, &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(second.status, RequestStatus::Completed);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"studio\nturn\ncatalog\ncatalog\ncatalog-closed\nturn\n"
	);
}

#[tokio::test]
async fn catalog_rejects_bad_pages_and_reaps_the_cli() {
	if !in_fixture("catalog_rejects_bad_pages_and_reaps_the_cli").await {
		return;
	}
	for (mode, expected_pages) in [
		("invalid", 1),
		("oversized", 1),
		("cycle", 2),
		("many", 5),
		("empty", 1),
	] {
		fs::write("wire", "").unwrap();
		fs::write("catalog-mode", mode).unwrap();
		let result = list_models().await;
		if mode == "empty" {
			assert!(result.unwrap().is_empty());
		} else {
			assert!(result.is_err(), "{mode}");
		}
		assert_eq!(
			fs::read_to_string("wire").unwrap(),
			format!("{}catalog-closed\n", "catalog\n".repeat(expected_pages)),
			"{mode}"
		);
	}
}

#[tokio::test]
async fn effort_changes_reuse_the_thread_and_restore_the_original_effort() {
	if !in_fixture("effort_changes_reuse_the_thread_and_restore_the_original_effort").await {
		return;
	}
	let (mut agent, _, ctx) = fixture("effort-aware");
	for (model, effort, expected) in [
		("effort-aware", None, "omitted"),
		("effort-aware", Some("high"), "high"),
		("effort-aware", Some("xhigh"), "xhigh"),
		("effort-aware", None, "low"),
		("effort-aware", None, "omitted"),
		("unknown-effort", Some("high"), "high"),
		("unknown-effort", Some("max"), "max"),
		("unknown-effort", None, "omitted"),
		("unknown-effort", None, "omitted"),
	] {
		let mut config = agent.config().clone();
		config.provider = ProviderConfig::Codex(CodexConfig {
			model: model.into(),
			effort: effort.map(str::to_owned),
		});
		let backend = SessionBackend::build(&config.provider).unwrap();
		agent.reconfigure(config, backend).unwrap();
		// Explain gets its own fresh thread. It must leave the pending
		// restoration on the original editing thread intact.
		if expected == "low" {
			let explain = agent
				.run_explain("Report effort", &ctx, &NullObserver, &CancelToken::new())
				.await
				.unwrap();
			assert_eq!(explain.final_message.as_deref(), Some("omitted"));
		}
		let outcome = agent
			.run_request("Report effort", &ctx, &NullObserver, &CancelToken::new())
			.await
			.unwrap();
		assert_eq!(outcome.status, RequestStatus::Completed);
		assert_eq!(outcome.final_message.as_deref(), Some(expected));
	}
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"effort-aware\nturn\nturn\nturn\neffort-aware\nturn\nturn\nturn\nunknown-effort\nturn\nturn\nunknown-effort\nturn\nturn\n"
	);
}

#[tokio::test]
async fn effort_reset_rechecks_audio_capability_and_current_consent() {
	if !in_fixture("effort_reset_rechecks_audio_capability_and_current_consent").await {
		return;
	}
	let access = AudioAccess::default();
	access.set_mode(AudioPermission::AllowAll);
	let (mut agent, _, ctx) = fixture_with_access("", Some(&access));
	let cancel = CancelToken::new();
	fs::write("text-default", "").unwrap();
	let first = agent
		.run_request(
			"Report effort and play blocked",
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(first.final_message.as_deref(), Some("medium"));
	// No thread/start default was reported. When Codex resolves a fresh
	// thread's model, the previous text-only capability must not survive.
	fs::remove_file("text-default").unwrap();
	for (effort, permission, prompt, expected) in [
		(
			None,
			AudioPermission::AllowAll,
			"Report effort and play allowed",
			"omitted",
		),
		(
			Some("high"),
			AudioPermission::Block,
			"Report effort and play blocked",
			"high",
		),
		(
			Some("max"),
			AudioPermission::AllowAll,
			"Report effort and play allowed",
			"max",
		),
	] {
		let mut config = agent.config().clone();
		config.provider = ProviderConfig::Codex(CodexConfig {
			model: String::new(),
			effort: effort.map(str::to_owned),
		});
		let gate = AudioAccess::default();
		gate.set_mode(permission);
		let backend = listening_backend(&config, &gate);
		agent.reconfigure(config, backend).unwrap();
		let outcome = agent
			.run_request(prompt, &ctx, &NullObserver, &cancel)
			.await
			.unwrap();
		assert_eq!(outcome.status, RequestStatus::Completed);
		assert_eq!(outcome.final_message.as_deref(), Some(expected));
	}
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"text-only\nmodel/list\nturn\naudio-model\nmodel/list\nturn\nturn\nturn\n"
	);
}

#[tokio::test]
async fn edits_stream_and_share_a_thread_until_clear() {
	if !in_fixture("edits_stream_and_share_a_thread_until_clear").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	let before = session.lock().unwrap().document().project().clone();
	let stream = Stream::default();
	let cancel = CancelToken::new();
	let edit = agent
		.run_request("Add Bass and Intro", &ctx, &stream, &cancel)
		.await
		.unwrap();
	assert_eq!(edit.status, RequestStatus::Completed);
	assert!(edit.edited);
	assert_eq!(edit.final_message.as_deref(), Some("Added both."));
	assert_eq!(*stream.text.lock().unwrap(), "Added both.");

	// The desktop worker supplies fresh settings and a backend before each request.
	let config = agent.config().clone();
	let backend = SessionBackend::build(&config.provider).unwrap();
	agent.reconfigure(config, backend).unwrap();
	let follow_up = agent
		.run_request("List the tracks", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(follow_up.status, RequestStatus::Completed);
	assert!(!follow_up.edited);
	assert_eq!(follow_up.final_message.as_deref(), Some("Bass"));
	{
		let mut session = session.lock().unwrap();
		let doc = session.document_mut();
		assert_eq!(doc.project().tracks[0].name, "Bass");
		assert_eq!(doc.project().markers[0].name, "Intro");
		assert_eq!(doc.history_labels(), [edit.undo_label]);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &before);
	}

	agent.clear();
	let fresh = agent
		.run_request("List the tracks", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(fresh.status, RequestStatus::Completed);
	assert_eq!(fresh.final_message.as_deref(), Some("No tracks."));
	session
		.lock()
		.unwrap()
		.reset(Document::new(Project::new("Another song")), None);
	let new_project = agent
		.run_request("List the tracks", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(new_project.status, RequestStatus::Completed);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"studio\nturn\nturn\nstudio\nturn\nstudio\nturn\n"
	);
}

#[tokio::test]
async fn arrangement_advice_reads_the_matching_guide_without_an_edit() {
	if !in_fixture("arrangement_advice_reads_the_matching_guide_without_an_edit").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("arrangement");
	let mut project = Project::new("Verse");
	let mut track = Track::new("Pulse", TrackKind::Instrument);
	track.clips.push(
		Clip::midi("Beat", Tick::ZERO, Tick::from_beats(4.0)).with_notes([Note::new(
			36,
			Tick::ZERO,
			Tick::from_beats(0.5),
			0.8,
		)]),
	);
	project.tracks.push(track);
	session
		.lock()
		.unwrap()
		.reset(Document::new(project.clone()), None);
	for (intent, guide) in [
		("The whole verse feels like one long loop.", "G040"),
		("The keys are drowning out the vocal.", "G041"),
		("Where could the beat drop out before the hook?", "G042"),
		("What could answer the lead between lines?", "G043"),
		("The second hook needs a change.", "G044"),
		("How does the reference build energy into the hook?", "G045"),
	] {
		let result = agent
			.run_request(intent, &ctx, &NullObserver, &CancelToken::new())
			.await
			.unwrap();
		assert_eq!(result.status, RequestStatus::Completed);
		assert_eq!(result.final_message.as_deref(), Some(guide));
		assert!(!result.edited);
		let session = session.lock().unwrap();
		assert_eq!(session.document().project(), &project);
		assert!(session.document().history_labels().is_empty());
	}
}

#[tokio::test]
async fn explain_allows_inspection_and_rejects_edits() {
	if !in_fixture("explain_allows_inspection_and_rejects_edits").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	let before = session.lock().unwrap().document().project().clone();
	let explain = agent
		.run_explain("Explain the mix", &ctx, &NullObserver, &CancelToken::new())
		.await
		.unwrap();
	assert_eq!(explain.status, RequestStatus::Completed);
	assert!(!explain.edited);
	let session = session.lock().unwrap();
	let doc = session.document();
	assert_eq!(doc.project(), &before);
	assert!(!doc.in_group());
	assert!(doc.history_labels().is_empty());
}

#[tokio::test]
async fn advice_does_not_close_or_revert_another_editors_group() {
	if !in_fixture("advice_does_not_close_or_revert_another_editors_group").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	let before = {
		let mut guard = session.lock().unwrap();
		let doc = guard.document_mut();
		doc.begin_group("Set tempo");
		doc.execute(Command::SetTempo {
			tick: Tick::ZERO,
			bpm: 83.,
		})
		.unwrap();
		doc.project().clone()
	};
	let cancel = CancelToken::new();
	assert!(
		agent
			.run_request("Add a bass", &ctx, &NullObserver, &cancel)
			.await
			.is_err()
	);
	let advice = agent
		.run_request("/advice Explain the mix", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(advice.status, RequestStatus::Completed);
	assert!(!advice.edited);
	let mut guard = session.lock().unwrap();
	let doc = guard.document_mut();
	assert_eq!(doc.project(), &before);
	assert!(doc.end_group());
	assert_eq!(doc.history_labels(), ["Set tempo"]);
}

#[tokio::test]
async fn no_turn_without_explicit_isolation_and_ephemerality() {
	if !in_fixture("no_turn_without_explicit_isolation_and_ephemerality").await {
		return;
	}
	let models = [
		"legacy",
		"unisolated",
		"persistent",
		"missing-ephemeral",
		"approvals",
		"writable",
		"network",
		"missing-network",
		"environment",
	];
	for model in models {
		let (mut agent, session, ctx) = fixture(model);
		let outcome = agent
			.run_request("Private request", &ctx, &NullObserver, &CancelToken::new())
			.await
			.unwrap();
		assert!(
			matches!(outcome.status, RequestStatus::Failed(_)),
			"{model}"
		);
		assert!(!session.lock().unwrap().document().in_group());
	}
	// Each handshake reached the fake. It would also log any turn/start before replying.
	assert_eq!(
		fs::read_to_string("wire")
			.unwrap()
			.lines()
			.collect::<Vec<_>>(),
		models
	);
}

#[tokio::test]
async fn codex_suggestions_are_part_of_one_turn_and_never_appear_in_prose() {
	if !in_fixture("codex_suggestions_are_part_of_one_turn_and_never_appear_in_prose").await {
		return;
	}
	let (mut agent, _, ctx) = fixture("follow-ups");
	let mut config = agent.config().clone();
	config.suggestions = true;
	let backend = SessionBackend::build(&config.provider).unwrap();
	agent.reconfigure(config, backend).unwrap();
	let stream = Stream::default();
	let result = agent
		.run_request("Check the lead level", &ctx, &stream, &CancelToken::new())
		.await
		.unwrap();
	assert_eq!(result.status, RequestStatus::Completed);
	assert_eq!(
		result.suggestions.labels(),
		["Sprawdź sybilanty", "Porównaj refreny"]
	);
	assert_eq!(
		result.final_message.as_deref(),
		Some("Wokal jest czytelny.")
	);
	assert_eq!(*stream.text.lock().unwrap(), "Wokal jest czytelny.");
	assert_eq!(fs::read_to_string("wire").unwrap(), "follow-ups\nturn\n");
	assert!(
		!fs::read_to_string(agent.transcript_path())
			.unwrap()
			.contains("DAW_NEXT")
	);
}

#[tokio::test]
async fn reconnects_once_before_tools_with_the_same_catalog() {
	if !in_fixture("reconnects_once_before_tools_with_the_same_catalog").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	agent.enable_planning();
	let result = agent
		.run_request(
			"Reconnect before tools",
			&ctx,
			&NullObserver,
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert_eq!(result.status, RequestStatus::Completed);
	assert_eq!(session.lock().unwrap().document().project().tracks.len(), 1);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"studio\nturn\nstudio\nturn\n"
	);
}

#[tokio::test]
async fn disconnect_never_replays_an_edit_and_the_next_request_reconnects() {
	if !in_fixture("disconnect_never_replays_an_edit_and_the_next_request_reconnects").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	let cancel = CancelToken::new();
	let outcome = agent
		.run_request("Disconnect after edit", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert!(matches!(outcome.status, RequestStatus::Failed(_)));
	assert!(outcome.edited);
	{
		let guard = session.lock().unwrap();
		assert!(!guard.document().in_group());
		assert_eq!(guard.document().project().tracks.len(), 1);
		assert_eq!(guard.document().history_labels(), [outcome.undo_label]);
	}
	let next = agent
		.run_request("List the tracks", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(next.final_message.as_deref(), Some("Bass"));
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"studio\nturn\nstudio\nturn\n"
	);
}

#[tokio::test]
async fn cancellation_interrupts_an_active_turn_and_keeps_undo() {
	if !in_fixture("cancellation_interrupts_an_active_turn_and_keeps_undo").await {
		return;
	}
	let (mut agent, session, ctx) = fixture("studio");
	let cancel = CancelToken::new();
	let stream = Stream {
		stop: Some(cancel.clone()),
		..Default::default()
	};
	let outcome = agent
		.run_request("Start a long edit", &ctx, &stream, &cancel)
		.await
		.unwrap();
	assert_eq!(outcome.status, RequestStatus::Cancelled);
	assert!(outcome.edited);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"studio\nturn\ninterrupt\n"
	);
	let mut session = session.lock().unwrap();
	let doc = session.document_mut();
	assert!(!doc.in_group());
	assert_eq!(doc.project().tracks[0].name, "Bass");
	doc.undo().unwrap();
	assert!(doc.project().tracks.is_empty());
}

async fn pending_audio(access: &AudioAccess) -> AudioRequest {
	tokio::time::timeout(Duration::from_secs(5), async {
		loop {
			if let Some(request) = access.pending() {
				return request;
			}
			tokio::time::sleep(Duration::from_millis(5)).await;
		}
	})
	.await
	.expect("expected a listening prompt")
}

#[tokio::test]
async fn isolated_producer_plays_and_auditions_a_shared_room() {
	if !in_fixture("isolated_producer_plays_and_auditions_a_shared_room").await {
		return;
	}
	let audio = AudioAccess::default();
	audio.set_mode(AudioPermission::AllowAll);
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&audio));
	let before = duo::project();
	session
		.lock()
		.unwrap()
		.reset(Document::new(before.clone()), None);
	let cancel = CancelToken::new();
	let advice = agent
		.run_request(
			"/advice How could the duo play in a shared pocket and one room?",
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(advice.status, RequestStatus::Completed);
	assert!(!advice.edited);
	assert_eq!(session.lock().unwrap().document().project(), &before);
	let edit = agent
		.run_request(
			"Load Organic Drums and Room Keys. Give the duo a shared pocket with seed 41. \
		 Send both to one Intimate Studio return and audition the return.",
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(edit.status, RequestStatus::Completed);
	assert!(edit.edited);
	duo::check_one_edit(&session, &before);
	let guard = session.lock().unwrap();
	let tracks = &guard.document().project().tracks;
	let kit = tracks[0].instrument.as_ref().unwrap();
	assert!(!kit.zones.is_empty());
	assert!(kit.params["drum_hands"] > 0.);
	let keys = tracks[1].instrument.as_ref().unwrap();
	assert!(keys.params["synth_sympathy"] > 0. && keys.params["ep_level"] < 0.);
}

#[tokio::test]
async fn sound_design_advice_variants_and_confirmed_saves() {
	if !in_fixture("sound_design_advice_variants_and_confirmed_saves").await {
		return;
	}
	let audio = AudioAccess::default();
	audio.set_mode(AudioPermission::AllowAll);
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&audio));
	let presets = PresetAccess::default();
	let folder = env::current_dir().unwrap().join("presets");
	session.lock().unwrap().set_preset_dir(&folder);
	agent.enable_preset_save(presets.clone());
	let cancel = CancelToken::new();
	let goal = "warm piano with subtle tape drift, quiet electric keys and space for a rap vocal";
	let read = || session.lock().unwrap().document().project().clone();
	let mut original = read();
	// A pitched timing guide lets the A/B cover a second part without using
	// a recorded voice. It must not be changed by the keys request.
	let mut guide = Track::new("Vocal guide", TrackKind::Instrument)
		.with_instrument(Device::builtin("poly_synth", "Guide").with_param("gain", -18.));
	let beat = Tick::from_beats;
	guide
		.clips
		.push(Clip::midi("Verse", beat(2.), beat(4.)).with_notes([
			Note::new(55, Tick::ZERO, beat(0.5), 0.7),
			Note::new(57, beat(1.25), beat(0.75), 0.8),
		]));
	original.tracks.push(guide);
	session
		.lock()
		.unwrap()
		.reset(Document::new(original.clone()), None);
	let advice = agent
		.run_request(
			&format!("/advice Suggest {goal}."),
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(advice.status, RequestStatus::Completed);
	assert!(!advice.edited && !folder.exists());
	assert_eq!(read(), original);
	let edit = agent
		.run_request(
			&format!("Replace the instrument on Keys with {goal}. Keep all MIDI."),
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(edit.status, RequestStatus::Completed);
	assert!(edit.edited);
	let a = read();
	let keys = &a.tracks[0];
	assert_eq!(a.tracks[1], original.tracks[1]);
	assert_eq!(keys.clips, original.tracks[0].clips);
	assert_eq!(
		keys.instrument.as_ref().unwrap().builtin_id(),
		Some("instrument_rack")
	);
	assert_eq!(keys.instrument.as_ref().unwrap().params["ep_level"], -18.);
	assert_eq!(keys.channel.inserts[0].builtin_id(), Some("vintage"));
	let comparison = agent
		.run_request(
			"Compare the softer keys of B with A and leave B active.",
			&ctx,
			&NullObserver,
			&cancel,
		)
		.await
		.unwrap();
	assert_eq!(comparison.status, RequestStatus::Completed);
	assert!(comparison.edited && comparison.final_message.unwrap().contains("dBFS"));
	let b = read();
	assert_eq!(b.tracks[1], original.tracks[1]);
	assert_eq!(
		b.tracks[0].instrument.as_ref().unwrap().params["macro4"],
		20.
	);
	assert_eq!(b.tracks[0].clips, original.tracks[0].clips);
	assert_eq!(
		b.tracks[0].instrument.as_ref().unwrap().params["ep_level"],
		-24.
	);
	assert_eq!(b.tracks[0].channel.inserts[0].params["wow"], 4.);
	let approve = async {
		for (device, name) in [("instrument_rack", "Verse Keys"), ("vintage", "Verse Tape")] {
			let request = tokio::time::timeout(Duration::from_secs(3), async {
				loop {
					if let Some(r) = presets.pending() {
						break r;
					}
					tokio::time::sleep(Duration::from_millis(5)).await;
				}
			})
			.await
			.expect("expected a preset dialog");
			assert_eq!(request.name, name);
			assert_eq!(request.device, device);
			assert_eq!(request.track.as_deref(), Some("Keys"));
			let patch = b.tracks[0]
				.devices()
				.find(|d| d.builtin_id() == Some(device))
				.unwrap();
			assert_eq!(request.zones, patch.zones.len());
			assert!(presets.answer(request.id, true));
			assert!(!presets.answer(request.id, true));
		}
	};
	let (saved, ()) = tokio::join!(
		agent.run_request(
			"Save the chosen keys and tape as two new presets.",
			&ctx,
			&NullObserver,
			&cancel
		),
		approve
	);
	let saved = saved.unwrap();
	assert_eq!(saved.status, RequestStatus::Completed);
	assert!(!saved.edited);
	assert_eq!(read(), b);
	for (file, param, value) in [
		("instrument_rack/Verse Keys.json", "ep_level", -24.),
		("vintage/Verse Tape.json", "wow", 4.),
	] {
		let patch: cadenza_mcp::tools::presets::UserPreset =
			serde_json::from_slice(&fs::read(folder.join(file)).unwrap()).unwrap();
		assert_eq!(patch.params[param], value);
	}
	assert!(
		!fs::read_to_string("transcript.jsonl")
			.unwrap()
			.contains(&folder.display().to_string())
	);
	let mut guard = session.lock().unwrap();
	let doc = guard.document_mut();
	assert_eq!(doc.history_labels().len(), 2);
	doc.undo().unwrap();
	assert_eq!(doc.project(), &a);
	doc.undo().unwrap();
	assert_eq!(doc.project(), &original);
}

#[tokio::test]
async fn sharing_and_permission_changes_keep_the_same_thread() {
	if !in_fixture("sharing_and_permission_changes_keep_the_same_thread").await {
		return;
	}
	let access = AudioAccess::default();
	// Leave the model unset so permission and capability checks must use
	// the model resolved by thread/start.
	let (mut agent, session, ctx) = fixture_with_access("", Some(&access));
	let cancel = CancelToken::new();
	let decide = async {
		let first = pending_audio(&access).await;
		assert_eq!((first.start_beat, first.end_beat), (2.0, 6.0));
		assert_eq!(first.project, "Arpeggio");
		assert_eq!(first.model, "audio-model");
		assert_eq!(first.provider, "openai");
		assert!(access.answer(first.id, true));

		let second = pending_audio(&access).await;
		assert_eq!((second.start_beat, second.end_beat), (6.0, 10.0));
		assert!(!access.answer(first.id, true));
		assert!(access.answer(second.id, false));
	};
	let (outcome, ()) = tokio::join!(
		agent.run_request("Compare two excerpts", &ctx, &NullObserver, &cancel),
		decide
	);
	let outcome = outcome.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert!(!outcome.edited);
	assert!(access.pending().is_none());

	for (mode, prompt) in [
		(AudioPermission::Block, "Check blocked listening"),
		(AudioPermission::AllowAll, "Check listening limits"),
		(AudioPermission::Ask, "List the tracks"),
	] {
		access.set_mode(mode);
		let config = agent.config().clone();
		let backend = listening_backend(&config, &access);
		agent.reconfigure(config, backend).unwrap();
		let result = agent
			.run_request(prompt, &ctx, &NullObserver, &cancel)
			.await
			.unwrap();
		assert_eq!(result.status, RequestStatus::Completed);
		assert!(!result.edited);
		assert!(access.pending().is_none());
	}
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"audio-model\nmodel/list\nturn\nturn\nturn\nturn\n"
	);
	let transcript = fs::read_to_string("transcript.jsonl").unwrap();
	assert!(transcript.contains("listen_to_mix"));
	assert!(!transcript.contains("data:audio") && !transcript.contains("UklGR"));
	let guard = session.lock().unwrap();
	assert!(guard.document().history_labels().is_empty());
}

#[tokio::test]
async fn unsupported_model_and_explain_cannot_receive_audio_even_with_allow_all() {
	if !in_fixture("unsupported_model_and_explain_cannot_receive_audio_even_with_allow_all").await {
		return;
	}
	let access = AudioAccess::default();
	access.set_mode(AudioPermission::AllowAll);
	let cancel = CancelToken::new();
	let (mut agent, _, ctx) = fixture_with_access("text-only", Some(&access));
	let unsupported = agent
		.run_request("Check blocked listening", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(unsupported.status, RequestStatus::Completed);

	let (mut agent, _, ctx) = fixture_with_access("audio-model", Some(&access));
	let explain = agent
		.run_explain("Explain without audio", &ctx, &NullObserver, &cancel)
		.await
		.unwrap();
	assert_eq!(explain.status, RequestStatus::Completed);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"text-only\nmodel/list\nturn\naudio-model\nturn\n"
	);
}

#[tokio::test]
async fn consent_for_an_earlier_project_revision_cannot_share_the_new_mix() {
	if !in_fixture("consent_for_an_earlier_project_revision_cannot_share_the_new_mix").await {
		return;
	}
	let access = AudioAccess::default();
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&access));
	let cancel = CancelToken::new();
	let edit_before_approval = async {
		let request = pending_audio(&access).await;
		assert_eq!(request.seconds, 2.0);
		session
			.lock()
			.unwrap()
			.document_mut()
			.execute(Command::SetTempo {
				tick: Tick::ZERO,
				bpm: 60.0,
			})
			.unwrap();
		assert!(access.answer(request.id, true));
	};
	let (outcome, ()) = tokio::join!(
		agent.run_request("Check outdated mix", &ctx, &NullObserver, &cancel),
		edit_before_approval
	);
	assert_eq!(outcome.unwrap().status, RequestStatus::Completed);
	assert!(access.pending().is_none());
}

#[tokio::test]
async fn stop_with_a_pending_audio_prompt_revokes_the_request() {
	if !in_fixture("stop_with_a_pending_audio_prompt_revokes_the_request").await {
		return;
	}
	let access = AudioAccess::default();
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&access));
	let cancel = CancelToken::new();
	let stop = async {
		let request = pending_audio(&access).await;
		cancel.cancel();
		request.id
	};
	let (outcome, id) = tokio::join!(
		agent.run_request("Stop before permission", &ctx, &NullObserver, &cancel),
		stop
	);
	assert_eq!(outcome.unwrap().status, RequestStatus::Cancelled);
	assert!(access.pending().is_none());
	assert!(!access.answer(id, true));
	assert!(!session.lock().unwrap().document().in_group());
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"audio-model\nmodel/list\nturn\ninterrupt\n"
	);
}

fn reference(path: &std::path::Path, value: i16) {
	fs::create_dir_all(path.parent().unwrap()).unwrap();
	let mut writer = hound::WavWriter::create(
		path,
		hound::WavSpec {
			channels: 2,
			sample_rate: 44_100,
			bits_per_sample: 16,
			sample_format: hound::SampleFormat::Int,
		},
	)
	.unwrap();
	for i in 0..3 * 44_100 {
		let level = if i < 44_100 { 0 } else { value };
		writer.write_sample(level).unwrap();
		writer.write_sample(-level).unwrap();
	}
	writer.finalize().unwrap();
}

#[tokio::test]
async fn each_source_gets_separate_consent_and_the_selection_is_turn_local() {
	if !in_fixture("each_source_gets_separate_consent_and_the_selection_is_turn_local").await {
		return;
	}
	let access = AudioAccess::default();
	let (mut agent, session, mut ctx) = fixture_with_access("audio-model", Some(&access));
	let root = env::current_dir().unwrap();
	let chosen = root.join("private/selected.wav");
	let secret = root.join("private/secret.wav");
	reference(&chosen, 8192);
	reference(&secret, 1024);
	reference(&root.join("song/Audio/Imports/mix.wav"), 4096);
	symlink(&secret, root.join("song/link.wav")).unwrap();
	ctx.reference_file = Some(chosen.display().to_string());
	let mut song = session.lock().unwrap().document().project().clone();
	ctx.selected_clip_ids = vec![song.tracks[0].clips[0].id];
	let bus = Track::new("Keys bus", TrackKind::Bus);
	song.tracks[0].channel.output = cadenza_model::Output::Bus(bus.id);
	song.tracks.push(bus);
	session
		.lock()
		.unwrap()
		.reset(Document::new(song.clone()), None);

	let cancel = CancelToken::new();
	let approve = async {
		for source in [
			"Track · Keys",
			"Clip · Arp",
			"Bus · Keys bus",
			"Selection · 1",
			"Reference · selected.wav",
			"Reference · mix.wav",
		] {
			let prompt = pending_audio(&access).await;
			assert_eq!(prompt.source, source);
			assert_eq!(
				(prompt.start_beat, prompt.end_beat, prompt.seconds),
				(2., 6., 2.)
			);
			assert!(access.answer(prompt.id, true));
		}
	};
	let (outcome, ()) = tokio::join!(
		agent.run_request("Listen to individual sources", &ctx, &NullObserver, &cancel),
		approve
	);
	let outcome = outcome.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert!(!outcome.edited);
	assert!(!root.join("song/missing").exists());
	ctx.selected_clip_ids.clear();
	ctx.reference_file = None;
	ctx.loop_beats = Some((2.0, 6.0));
	let approve = async {
		let prompt = pending_audio(&access).await;
		assert_eq!(prompt.source, "Loop");
		assert!(access.answer(prompt.id, true));
	};
	let (outcome, ()) = tokio::join!(
		agent.run_request("Listen to the loop", &ctx, &NullObserver, &cancel),
		approve
	);
	assert_eq!(outcome.unwrap().status, RequestStatus::Completed);
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"audio-model\nmodel/list\nturn\nturn\n"
	);
	assert!(access.pending().is_none());
	let transcript = fs::read_to_string("transcript.jsonl").unwrap();
	for name in [
		"listen_to_track",
		"listen_to_clip",
		"listen_to_bus",
		"listen_to_selection",
		"listen_to_reference",
	] {
		assert!(transcript.contains(name));
	}
	assert!(!transcript.contains("data:audio") && !transcript.contains("UklGR"));
	let guard = session.lock().unwrap();
	assert!(guard.document().history_labels().is_empty());
	assert_eq!(guard.document().project(), &song);
}

#[tokio::test]
async fn compare_audio_matches_the_actual_before_and_after_and_sends_only_an_approved_pair() {
	if !in_fixture(
		"compare_audio_matches_the_actual_before_and_after_and_sends_only_an_approved_pair",
	)
	.await
	{
		return;
	}
	for approved in [true, false] {
		let access = AudioAccess::default();
		let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&access));
		let cancel = CancelToken::new();
		let decide = async {
			let a = pending_audio(&access).await;
			assert_eq!(a.source, "A · Before");
			assert!(access.answer(a.id, true));
			let b = pending_audio(&access).await;
			assert_eq!(b.source, "B · After");
			assert_eq!((a.seconds, b.seconds), (2., 2.));
			assert!(!access.answer(a.id, true));
			assert!(access.answer(b.id, approved));
		};
		let prompt = if approved {
			"Compare the change"
		} else {
			"Decline the comparison"
		};
		let (outcome, ()) = tokio::join!(
			agent.run_request(prompt, &ctx, &NullObserver, &cancel),
			decide
		);
		let outcome = outcome.unwrap();
		assert_eq!(outcome.status, RequestStatus::Completed);
		assert!(outcome.edited && access.pending().is_none());
		let guard = session.lock().unwrap();
		assert_eq!(guard.document().project().master.volume_db, -12.);
		assert_eq!(guard.document().history_labels(), [outcome.undo_label]);
		let transcript = fs::read_to_string("transcript.jsonl").unwrap();
		assert!(transcript.contains("compare_audio"));
		assert!(!transcript.contains("data:audio") && !transcript.contains("UklGR"));
	}
}

#[tokio::test]
async fn repeated_audio_requests_count_toward_the_same_loop_guard() {
	if !in_fixture("repeated_audio_requests_count_toward_the_same_loop_guard").await {
		return;
	}
	let access = AudioAccess::default();
	access.set_mode(AudioPermission::Block);
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&access));
	let outcome = agent
		.run_request(
			"Loop on blocked audio",
			&ctx,
			&NullObserver,
			&CancelToken::new(),
		)
		.await
		.unwrap();
	assert!(
		matches!(outcome.status, RequestStatus::Failed(s) if s.contains("Repeated tool cycle at listen_to_mix"))
	);
	assert!(!outcome.edited && access.pending().is_none());
	assert!(!session.lock().unwrap().document().in_group());
	assert_eq!(
		fs::read_to_string("wire").unwrap(),
		"audio-model\nmodel/list\nturn\n"
	);
}

#[tokio::test]
async fn isolated_subagents_overlap_and_share_consent_history_and_undo() {
	if !in_fixture("isolated_subagents_overlap_and_share_consent_history_and_undo").await {
		return;
	}
	let access = AudioAccess::default();
	let (mut agent, session, ctx) = fixture_with_access("audio-model", Some(&access));
	let before = session.lock().unwrap().document().project().clone();
	agent.enable_planning();
	agent.enable_subagents(std::sync::Arc::new(|cfg| {
		SessionBackend::build(cfg).map_err(|e| e.to_string())
	}));
	let stream = Stream::default();
	let cancel = CancelToken::new();
	let decide = async {
		let first = pending_audio(&access).await;
		tokio::time::sleep(Duration::from_millis(50)).await;
		assert!(access.answer(first.id, false));
		let second = pending_audio(&access).await;
		assert_ne!(first.id, second.id);
		assert!(!access.answer(first.id, true));
		assert!(access.answer(second.id, false));
	};
	let (outcome, ()) = tokio::join!(
		agent.run_request("Parallel arrangement", &ctx, &stream, &cancel),
		decide
	);
	let outcome = outcome.unwrap();
	assert_eq!(outcome.status, RequestStatus::Completed);
	assert_eq!(outcome.turns, 3);
	assert_eq!(*stream.text.lock().unwrap(), "Combined.");
	assert!(access.pending().is_none());
	let transcript = fs::read_to_string("transcript.jsonl").unwrap();
	assert_eq!(transcript.matches("subagent_start").count(), 2);
	assert_eq!(transcript.matches("subagent_end").count(), 2);
	assert!(!transcript.contains("data:audio"));
	let mut guard = session.lock().unwrap();
	let doc = guard.document_mut();
	assert_eq!(doc.history_labels(), [outcome.undo_label]);
	assert_eq!(doc.project().tracks.len(), 3);
	assert_eq!(doc.project().markers.len(), 1);
	doc.undo().unwrap();
	assert_eq!(*doc.project(), before);
}
