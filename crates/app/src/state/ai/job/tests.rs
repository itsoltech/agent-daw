//! Drop the worker without calling finish or delivering its final ledger to the UI.
//! Reopen the original active conversation to exercise the actual recovery path.

use super::*;
use crate::state::{AppState, ai::worker::Pass};
use cadenza_core::Tick;
use cadenza_mcp::Session;
use cadenza_model::{Command, Marker};
use tempfile::tempdir;

const REQUEST: &str = "Mark the intro and verse";
const INTRO: &str = r#"{"beat":0,"name":"Intro"}"#;
const VERSE: &str = r#"{"beat":8,"name":"Verse"}"#;

fn editor(base: &Path) -> AppState {
	let mut state = AppState::headless();
	state.ai.factory = std::sync::Arc::new(|_| Err("offline test".into()));
	state.enable_producer(base.to_owned());
	state.producer_project(Some("abc".into()));
	state
}

fn start(base: &Path) -> (AppState, Job) {
	let mut state = editor(base);
	let mut context = state.ai_context();
	let mut job = state
		.ai
		.prepare_job(REQUEST, &Pass::Chat, &mut context)
		.unwrap();
	state.ai.items.push(ChatItem::User(REQUEST.into()));
	assert!(state.ai.persist());
	job.start(&state.session, REQUEST).unwrap();
	(state, job)
}

fn marker(id: &str, args: &str) -> ToolCall {
	ToolCall {
		id: id.into(),
		name: "add_marker".into(),
		arguments: args.into(),
	}
}

fn marker_row(args: &str, ok: Option<bool>, summary: &str) -> ChatItem {
	ChatItem::Tool {
		agent: None,
		name: "add_marker".into(),
		args: args.into(),
		targets: vec![],
		ok,
		summary: summary.into(),
		result: None,
	}
}

fn add_intro(state: &AppState, job: &mut Job) {
	state
		.session()
		.document_mut()
		.execute(Command::AddMarker {
			marker: Marker::new(Tick::ZERO, "Intro"),
		})
		.unwrap();
	job.capture_edit(&state.session, "add_marker").unwrap();
}

#[test]
fn intent_is_durable_before_the_edit_and_an_unacknowledged_edit_cannot_resume() {
	let dir = tempdir().unwrap();
	{
		let (state, mut job) = start(dir.path());
		let mut disk = job.ledger.clone();
		let before = state.session().change_key();
		job.before(&state.session, &marker("first", INTRO), None)
			.unwrap();
		// Read from disk before dispatch, while the worker still owns the project.
		disk.recover(job.root.as_deref().unwrap(), &job.id).unwrap();
		assert!(disk.receipts.is_empty());
		let intent = disk.pending.unwrap();
		assert_eq!(intent.seq, 1);
		assert_eq!(intent.revision, before);
		assert_eq!(intent.call_id, "first");
		assert_eq!(intent.name, "add_marker");
		assert_eq!(intent.args, INTRO);
		assert!(intent.result.is_none());
		add_intro(&state, &mut job);
		// Crash between the side effect and after(). The checkpoint cannot prove success.
	}
	let mut reopened = editor(dir.path());
	assert!(reopened.ai.work.paused);
	assert_eq!(reopened.producer_checkpoints().len(), 2);
	assert_eq!(
		reopened.ai.items,
		[
			ChatItem::User(REQUEST.into()),
			marker_row(INTRO, Some(false), tr("Outcome unknown")),
		]
	);
	assert!(!reopened.producer_resume());
	assert_eq!(
		reopened.ai.work.notice.as_deref(),
		Some(tr(
			"Outcome unknown. Check the project and start a new request."
		))
	);
	assert!(!reopened.ai.busy());
}

#[test]
fn unreadable_record_cannot_be_mistaken_for_a_clean_pause() {
	let dir = tempdir().unwrap();
	let record = {
		let (state, mut job) = start(dir.path());
		job.before(&state.session, &marker("first", INTRO), None)
			.unwrap();
		job.root
			.as_ref()
			.unwrap()
			.join(format!("job-{}.json", job.id))
	};
	std::fs::write(record, b"{").unwrap();
	let mut reopened = editor(dir.path());
	assert!(reopened.ai.work.paused);
	assert!(!reopened.producer_resume());
	assert_eq!(
		reopened.ai.work.notice.as_deref(),
		Some(tr(
			"Outcome unknown. Check the project and start a new request."
		))
	);
}

#[test]
fn receipts_complete_in_flight_rows_and_rebuild_missing_ones_once() {
	let dir = tempdir().unwrap();
	{
		let (mut state, mut job) = start(dir.path());
		job.before(&state.session, &marker("first", INTRO), None)
			.unwrap();
		state.ai.items.push(marker_row(INTRO, None, ""));
		assert!(state.ai.persist());
		add_intro(&state, &mut job);
		job.after("add_marker", "Intro added", true).unwrap();
		job.before(&state.session, &marker("second", VERSE), None)
			.unwrap();
		job.after("add_marker", "Verse rejected", false).unwrap();
		// Neither result reached the archived chat. Only the first call did.
	}
	let mut reopened = editor(dir.path());
	assert!(reopened.ai.work.paused);
	let expected = vec![
		ChatItem::User(REQUEST.into()),
		marker_row(INTRO, Some(true), "Intro added"),
		marker_row(VERSE, Some(false), "Verse rejected"),
	];
	assert_eq!(reopened.ai.items, expected);
	assert!(reopened.ai.persist());
	drop(reopened);
	assert_eq!(editor(dir.path()).ai.items, expected);
}

#[test]
fn resume_requires_a_successful_refresh_then_blocks_only_completed_edits() {
	let dir = tempdir().unwrap();
	let session = Session::new().into_shared();
	let mut recovered = Ledger::new();
	let root = Some(dir.path().to_owned());
	{
		let mut job = Job::new(root.clone(), "chat".into(), recovered.clone(), false);
		job.start(&session, REQUEST).unwrap();
		job.before(&session, &marker("first", INTRO), None).unwrap();
		job.after("add_marker", "Intro added", true).unwrap();
		job.before(&session, &marker("second", VERSE), None)
			.unwrap();
		job.after("add_marker", "Verse rejected", false).unwrap();
	}
	recovered.recover(dir.path(), "chat").unwrap();
	let mut disk = recovered.clone();
	let mut resumed = Job::new(root, "chat".into(), recovered, true);
	resumed.start(&session, REQUEST).unwrap();
	let duplicate = marker("new-id", r#"{ "beat": 0, "name": "Intro" }"#);
	let retry = marker("retry", VERSE);
	assert!(
		resumed
			.before(&session, &duplicate, None)
			.unwrap_err()
			.contains("get_project")
	);
	assert!(resumed.before(&session, &retry, None).is_err());
	for (name, ok) in [
		("history", true),
		("knowledge_search", true),
		("knowledge_get", true),
		("get_project", false),
		("get_project", true),
	] {
		let read = ToolCall {
			id: name.into(),
			name: name.into(),
			arguments: "{}".into(),
		};
		resumed.before(&session, &read, None).unwrap();
		resumed.after(name, "read", ok).unwrap();
		if name != "get_project" || !ok {
			assert!(resumed.before(&session, &retry, None).is_err());
		}
	}
	let denied = resumed.before(&session, &duplicate, None).unwrap_err();
	assert!(denied.contains("Intro added"));
	assert!(resumed.ledger.pending.is_none());
	assert_eq!(resumed.ledger.sequence, 2);
	resumed.before(&session, &retry, None).unwrap();
	resumed.after("add_marker", "Verse added", true).unwrap();
	drop(resumed);
	disk.recover(dir.path(), "chat").unwrap();
	let mut rows = vec![ChatItem::User("Resume".into())];
	disk.rebuild(&mut rows);
	assert_eq!(
		rows,
		[
			ChatItem::User("Resume".into()),
			marker_row(VERSE, Some(true), "Verse added")
		]
	);
}

#[test]
fn plan_progress_survives_without_another_tool_receipt_or_a_clean_finish() {
	let dir = tempdir().unwrap();
	let steps = ["Mark intro".to_owned(), "Mark verse".to_owned()];
	let (root, song) = {
		let (state, mut job) = start(dir.path());
		job.plan(&state.session, &steps, 0).unwrap();
		job.before(&state.session, &marker("first", INTRO), None)
			.unwrap();
		add_intro(&state, &mut job);
		job.after("add_marker", "Intro added", true).unwrap();
		let mut stale = job.ledger.clone();
		job.plan(&state.session, &steps, 1).unwrap();
		let root = job.root.clone().unwrap();
		// Plan progress is newer even when the tool sequence is unchanged.
		stale.recover(&root, &job.id).unwrap();
		assert_eq!(stale.completed, 1);
		let song = state.session().document().project().clone();
		assert_eq!(stale.fingerprint, checkpoint::fingerprint(&song));
		(root, song)
	};
	let reopened = editor(dir.path());
	assert_eq!(reopened.ai.work.plan, steps);
	assert_eq!(reopened.ai.work.completed, 1);
	let saved = reopened.producer_checkpoints();
	assert_eq!(saved.len(), 2);
	assert_eq!(saved[0].label, steps[0]);
	assert_eq!(checkpoint::load(&root, &saved[0]).unwrap(), song);
}

#[test]
fn active_job_excludes_other_chats_in_its_root_until_drop() {
	let dir = tempdir().unwrap();
	let other = tempdir().unwrap();
	let session = Session::new().into_shared();
	let job =
		|root: &Path, id: &str| Job::new(Some(root.to_owned()), id.into(), Ledger::new(), false);
	let mut active = job(dir.path(), "first");
	let mut competing = job(dir.path(), "second");
	let mut independent = job(other.path(), "second");
	active.start(&session, REQUEST).unwrap();
	assert!(competing.start(&session, REQUEST).is_err());
	assert!(!dir.path().join("job-second.json").exists());
	assert_eq!(checkpoint::list(dir.path()).len(), 1);
	independent.start(&session, REQUEST).unwrap();
	drop(active);
	competing.start(&session, REQUEST).unwrap();
	assert!(dir.path().join("job-second.json").is_file());
}

#[test]
fn another_window_cannot_replace_the_live_manifest_while_a_task_is_running() {
	let dir = tempdir().unwrap();
	let (state, job) = start(dir.path());
	let mut second = editor(dir.path());
	assert_eq!(second.ai.work.id, state.ai.work.id);
	assert!(second.ai.work.paused);
	assert!(!second.producer_resume());
	assert!(!second.ai.busy());
	let saved = second.producer_checkpoints();
	assert!(!second.producer_checkpoint());
	assert!(!second.producer_restore(&saved[0].id));
	assert_eq!(second.producer_checkpoints(), saved);
	second.ai.input = "a local draft".into();
	assert!(!second.ai.persist());
	assert_eq!(editor(dir.path()).ai.input, "");
	drop(job);
	assert!(!second.ai.persist());
	drop(state);
	assert!(second.ai.persist());
	assert_eq!(editor(dir.path()).ai.input, "a local draft");
}
