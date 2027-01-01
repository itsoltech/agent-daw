//! Project lifecycle through the editor, without a provider or a real user profile.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{ChatItem, assets::Assets};
use crate::state::{AppState, safety};
use cadenza_core::Tick;
use cadenza_model::Project;

const MEMORY: &str = "Keep the vocals dry.";
const DRAFT: &str = "Try another harmony";
const NEXT: &str = "Check the second verse";

fn editor(dir: &Path) -> AppState {
	let mut state = AppState::headless();
	state.enable_safety(dir.join("state"));
	state
}

fn imports(state: &AppState) -> PathBuf {
	PathBuf::from(state.ai_context().files_root).join("Audio/Imports")
}

fn dialogue() -> Vec<ChatItem> {
	vec![
		ChatItem::User("Measure the vocal".into()),
		ChatItem::Tool {
			agent: None,
			name: "analyze_mix".into(),
			args: "{}".into(),
			targets: vec![("Track".into(), "Vocal".into())],
			ok: Some(true),
			summary: "-15 LUFS".into(),
			result: Some(r#"{"master":{"lufs_integrated":-15}}"#.into()),
		},
		ChatItem::Assistant {
			text: "The peak is below the ceiling.".into(),
			streaming: false,
		},
	]
}

// Use the editor's queue path, which persists the conversation without starting
// a worker. Type the draft afterwards to exercise the lifecycle's final flush.
fn paused_chat(state: &mut AppState) -> String {
	assert!(state.save_producer_memory(MEMORY));
	state.ai.items = dialogue();
	state.ai.total_usd = 0.125;
	state.ai.work.paused = true;
	assert!(state.submit_producer(NEXT, "", false));
	state.ai.input = DRAFT.into();
	state.ai.work.id.clone()
}

fn assert_chat(state: &AppState, id: &str) {
	assert_eq!(state.ai.work.id, id);
	assert_eq!(state.ai.items, dialogue());
	assert_eq!(state.ai.total_usd, 0.125);
	assert_eq!(state.ai.work.memory, MEMORY);
	assert_eq!(state.ai.input, DRAFT);
	assert!(state.ai.work.paused);
	assert_eq!(state.ai.work.queue.len(), 1);
	assert_eq!(state.ai.work.queue[0].text, NEXT);
}

#[test]
fn new_untitled_project_invalidates_the_previous_chat_and_mentions() {
	let dir = tempfile::tempdir().unwrap();
	let mut state = editor(dir.path());
	let first = imports(&state);
	fs::create_dir_all(&first).unwrap();
	fs::write(first.join("Vocal.wav"), b"first take").unwrap();
	state.mix.reference = Some(first.join("Vocal.wav"));
	assert!(state.ai_context().reference_file.is_some());
	let id = paused_chat(&mut state);
	let generation = state.ai.conversation_id();
	// Master is always indexed synchronously and exists in both projects.
	let mut assets = Assets::default();
	let master = assets.search(&state, "master").pop().unwrap();
	assert!(master.context(&state).is_ok());

	state.new_project();
	let second = imports(&state);
	assert_ne!(first, second);
	assert!(state.ai_context().reference_file.is_none());
	assert!(!second.join("Vocal.wav").exists());
	assert_ne!(state.ai.conversation_id(), generation);
	assert!(master.context(&state).is_err());
	assert!(assets.search(&state, "master")[0].context(&state).is_ok());
	assert!(state.producer_conversations().is_empty());
	assert!(state.ai.items.is_empty() && state.ai.input.is_empty());
	assert!(state.ai.work.memory.is_empty() && state.ai.work.queue.is_empty());
	assert!(!state.ai.work.paused);
	assert!(!state.switch_producer(&id));
	let another = editor(dir.path());
	assert_ne!(imports(&another), first);
	assert_ne!(imports(&another), second);
}

#[test]
fn save_as_copies_all_chats_then_same_named_projects_diverge() {
	let dir = tempfile::tempdir().unwrap();
	let original = dir.path().join("mix/Song.cdz");
	let copy = dir.path().join("alternate/Song.cdz");
	let mut state = editor(dir.path());
	let earlier = state.ai.work.id.clone();
	let first = vec![ChatItem::User("Arrange the intro".into())];
	state.ai.items = first.clone();
	state.ai.clear();
	let current = paused_chat(&mut state);
	assert!(state.save_as(original.clone()));
	assert!(state.save_as(copy.clone()));
	// Reopen before shutdown can write the active conversation a second time.
	drop(state);

	let mut state = editor(dir.path());
	assert!(state.open(&copy));
	assert_chat(&state, &current);
	assert_eq!(state.producer_conversations().len(), 2);
	assert!(state.switch_producer(&earlier));
	assert_eq!(state.ai.items, first);
	assert_eq!(state.ai.work.memory, MEMORY);
	assert!(state.ai.input.is_empty() && state.ai.work.queue.is_empty());
	assert!(state.switch_producer(&current));
	assert_chat(&state, &current);

	assert!(state.save_producer_memory("More room sound."));
	state.producer_dequeue(0);
	state.ai.input = "New ending".into();
	state
		.ai
		.items
		.push(ChatItem::User("Extend the outro".into()));
	let revised = state.ai.items.clone();
	// Both projects retain the same durable conversation ID after Save As.
	// The panel must still invalidate its cached rows on a project switch.
	let generation = state.ai.conversation_id();
	assert!(state.open(&original));
	assert_chat(&state, &current);
	assert_ne!(state.ai.conversation_id(), generation);
	assert!(state.open(&copy));
	assert_eq!(state.ai.items, revised);
	assert_eq!(state.ai.work.memory, "More room sound.");
	assert_eq!(state.ai.input, "New ending");
	assert!(state.ai.work.queue.is_empty());
}

#[test]
fn launcher_alias_follows_the_session_across_working_copies() {
	let dir = tempfile::tempdir().unwrap();
	let key = dir.path().join("session/Song.cdz");
	let first = dir.path().join("launch-1/Song.cdz");
	let second = dir.path().join("launch-2/Song.cdz");
	let project = Project::new("Song");
	for file in [&key, &first, &second] {
		project.save_json(file).unwrap();
	}
	let mut state = editor(dir.path());
	assert!(state.open(&first));
	state.producer_alias(first.clone(), key.clone());
	let id = paused_chat(&mut state);
	let folder = imports(&state);
	fs::create_dir_all(&folder).unwrap();
	fs::write(folder.join("voice.wav"), b"take").unwrap();
	state.shutdown();
	drop(state);

	let mut next = editor(dir.path());
	assert!(next.open(&second));
	assert!(next.producer_conversations().is_empty());
	next.producer_alias(second.clone(), key);
	assert_chat(&next, &id);
	assert_eq!(imports(&next), folder);
	assert_eq!(fs::read(imports(&next).join("voice.wav")).unwrap(), b"take");
	assert!(next.open(&first));
	assert!(next.producer_conversations().is_empty());
	assert!(next.ai.work.memory.is_empty());
}

#[test]
fn recovering_an_untitled_autosave_reattaches_its_chat_and_imports() {
	let dir = tempfile::tempdir().unwrap();
	let mut state = editor(dir.path());
	state.set_tempo_at_playhead(97.0);
	let id = paused_chat(&mut state);
	assert!(state.ai.persist());
	let folder = imports(&state);
	fs::create_dir_all(&folder).unwrap();
	fs::write(folder.join("Vocal.wav"), b"take 2").unwrap();

	let now = Instant::now();
	state.tick_autosave(now);
	state.tick_autosave(now + state.autosave_policy().interval.unwrap());
	let saved = state.wait_autosave().unwrap().unwrap();
	drop(state);
	// Move the entire real autosave to a definitely inactive process's slot.
	// This exercises startup discovery without depending on OS process timing.
	let dead = safety::untitled_dir(&dir.path().join("state"), 0);
	fs::rename(saved.parent().unwrap(), &dead).unwrap();
	let mut recovered = editor(dir.path());
	assert_ne!(imports(&recovered), folder);
	recovered.check_untitled_recovery();
	assert!(recovered.recover());
	assert!(recovered.path().is_none());
	assert_eq!(recovered.project().tempo.bpm_at(Tick::ZERO), 97.0);
	assert_chat(&recovered, &id);
	assert_eq!(imports(&recovered), folder);
	assert_eq!(fs::read(folder.join("Vocal.wav")).unwrap(), b"take 2");
	assert!(!dead.exists());
}
