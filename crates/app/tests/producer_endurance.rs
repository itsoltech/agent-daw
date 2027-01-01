//! Accelerated, offline producer workflow through AppState and the desktop worker.
//! Review every clip, measure each section twice and reload the project and chat
//! after each batch. The scripted replies never access a model or the audio device.
//! Build with `RUSTUP_TOOLCHAIN=1.98.1 ./scripts/cargo-linux test --locked -p cadenza-app --test producer_endurance --no-run`.
//! Run the printed test binary with `--ignored --nocapture` outside the Cargo lock.
//! Set TMPDIR to a fast local directory for the project, chat archive and checkpoints.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cadenza_agent::SessionBackend;
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn};
use cadenza_app::state::AppState;
use cadenza_app::state::ai::{
	AiChat, ChatItem, archive, checkpoint, secrets::MemorySecretStore, settings::ProviderKind,
};
use cadenza_core::Tick;
use cadenza_model::{Clip, Device, Note, Project, Track, TrackKind};
use serde_json::{Value, json};

const TRACKS: usize = 24;
const SECTIONS: usize = 48;
const BATCH: usize = 16;
const MEMORY: &str = "Keep the keys wide and leave room for the vocal.";
const STEPS: [&str; 3] = ["Inspect parts", "Balance and filter", "Verify master"];
const TOOLS_PER_REQUEST: usize = TRACKS + 6;

fn arrangement() -> Project {
	let mut song = Project::new("After hours");
	for index in 0..TRACKS {
		let mut track = Track::new(format!("Keys {index}"), TrackKind::Instrument)
			.with_instrument(Device::builtin("electric_piano", "Electric piano"));
		track.channel.volume_db = -24.0;
		for section in 0..SECTIONS {
			let notes = (0..8).map(|beat| {
				let pitch = 36 + 12 * (index % 4) + [0, 3, 7, 10][(beat + index + section) % 4];
				Note::new(
					pitch as u8,
					Tick::from_beats(beat as f64),
					Tick::from_beats(0.75),
					0.6,
				)
			});
			track.clips.push(
				Clip::midi(
					format!("Part {section}"),
					Tick::from_beats((section * 8) as f64),
					Tick::from_beats(8.0),
				)
				.with_notes(notes),
			);
		}
		song.tracks.push(track);
	}
	song.validate().unwrap();
	song
}

fn request(section: usize) -> String {
	format!(
		"Review part {section}, balance Keys {} and check the master again.",
		section % TRACKS
	)
}

fn tools(calls: impl IntoIterator<Item = (&'static str, Value)>) -> ScriptedTurn {
	ScriptedTurn::Reply {
		text: None,
		tool_calls: calls
			.into_iter()
			.map(|(name, args)| (name.to_owned(), args.to_string()))
			.collect(),
		cost_usd: 0.0,
	}
}

fn script(song: &Project, section: usize) -> [ScriptedTurn; 5] {
	let plan = |completed: usize| {
		(
			"update_plan",
			json!({"steps": STEPS, "completed":completed}),
		)
	};
	let measure = || {
		(
			"analyze_mix",
			json!({
				"start_beat": section * 8, "end_beat": section * 8 + 4, "sample_rate": 24000
			}),
		)
	};
	let parts = song
		.tracks
		.iter()
		.map(|t| ("get_clip_notes", json!({"clip_id":t.clips[section].id})));
	let selected = section % TRACKS;
	let id = song.tracks[selected].id;
	let balance = json!({"moves":[
		{"move":"gain", "track_id":id, "db":if section < TRACKS { -21 } else { -18 }},
		{"move":"pan", "track_id":id, "pan":if selected.is_multiple_of(2) { -0.35 } else { 0.35 }},
		{"move":"eq", "track_id":id, "kind":"high_pass", "freq_hz":65 + section},
		{"move":"compressor", "track_id":id, "threshold_db":-22, "ratio":2.5},
		{"move":"limiter", "ceiling_db":-1.5, "input_gain_db":2},
	]});
	[
		tools(
			[
				plan(0),
				("get_project", json!({})),
				("mix_targets", json!({})),
			]
			.into_iter()
			.chain(parts),
		),
		tools([measure(), plan(1)]),
		tools([("apply_mix_moves", balance), plan(2)]),
		tools([measure(), ("history", json!({})), plan(3)]),
		ScriptedTurn::text(format!(
			"Checked part {section} after the fader, EQ and compressor adjustments. Keep the master ceiling at -1.5 dB."
		)),
	]
}

fn open(dir: &Path, provider: ScriptedProvider) -> AppState {
	let mut state = AppState::headless();
	state.ai = AiChat::with_parts(
		Arc::new(move |_| Ok(SessionBackend::Chat(Box::new(provider.clone())))),
		Arc::new(MemorySecretStore::default()),
		dir.join("session"),
		dir.to_owned(),
		None,
	);
	state.ai.settings.provider = ProviderKind::OpenAiCompatible;
	state.enable_safety(dir.join("state"));
	assert!(state.open(&dir.join("session.cdz")));
	state
}

fn run_pair(state: &mut AppState, first: usize) {
	let undo = state.document().history_labels().len();
	let start_row = state.ai.items.len();
	let labels = [request(first), request(first + 1)];
	for label in &labels {
		assert!(state.submit_producer(label, "", false));
	}
	// No UI tick between submissions. The second request always enters the queue.
	assert_eq!(state.ai.work.queue.len(), 1);
	assert_eq!(state.ai.work.queue[0].text, labels[1]);
	let deadline = Instant::now() + Duration::from_secs(60);
	while state.ai.busy() {
		state.tick(Instant::now());
		assert!(Instant::now() < deadline, "stalled at part {first}");
		std::thread::sleep(Duration::from_millis(2));
	}
	assert!(state.ai.work.queue.is_empty() && !state.ai.work.paused);
	assert_eq!(state.ai.work.plan, STEPS);
	assert_eq!(state.ai.work.completed, STEPS.len());
	assert!(!state.session().document().in_group());
	assert_eq!(state.document().history_labels().len(), undo + 2);
	let mut users = Vec::new();
	let mut calls = 0;
	let mut measurements = 0;
	let mut done = 0;
	for item in &state.ai.items[start_row..] {
		match item {
			ChatItem::User(text) => users.push(text.as_str()),
			ChatItem::Tool {
				name,
				ok,
				summary,
				result,
				..
			} => {
				assert_eq!(*ok, Some(true), "part {first}: {name} {summary}");
				if name == "analyze_mix" {
					let report: Value = serde_json::from_str(result.as_ref().unwrap()).unwrap();
					assert!(report["master"]["lufs_integrated"].as_f64().unwrap() > -80.0);
					measurements += 1;
				}
				calls += 1;
			}
			ChatItem::Footer {
				status, undo_label, ..
			} => {
				assert_eq!(status, "done");
				assert!(undo_label.is_some());
				done += 1;
			}
			ChatItem::Error { text, .. } => panic!("part {first}: {text}"),
			_ => {}
		}
	}
	assert_eq!(users, labels);
	assert_eq!(done, 2);
	assert_eq!(measurements, 4);
	assert_eq!(calls, 2 * TOOLS_PER_REQUEST);
	for section in first..first + 2 {
		let channel = &state.project().tracks[section % TRACKS].channel;
		assert_eq!(
			channel.volume_db,
			if section < TRACKS { -21.0 } else { -18.0 }
		);
		assert_eq!(channel.inserts.len(), 2);
	}
}

/// Inspect the committed blocks once per shutdown. The manifest could restore
/// perfectly while abandoned versions of the last block accumulate on disk.
fn check_storage(dir: &Path, id: &str, rows: usize, checkpoints: usize) {
	let manifest = format!("chat-{id}.json");
	let root = std::fs::read_dir(dir.join("state/producer"))
		.unwrap()
		.map(|e| e.unwrap().path())
		.find(|p| p.join(&manifest).is_file())
		.expect("saved chat archive");
	let saved: Value =
		serde_json::from_slice(&std::fs::read(root.join(manifest)).unwrap()).unwrap();
	assert_eq!(saved["count"], rows);
	let count = |path: &Path, extension: &str| {
		std::fs::read_dir(path)
			.unwrap()
			.map(|e| e.unwrap().path())
			.filter(|p| p.extension().is_some_and(|ext| ext == extension))
			.count()
	};
	assert_eq!(
		count(&root, "rows"),
		saved["blocks"].as_array().unwrap().len()
	);
	assert_eq!(count(&root.join("checkpoints"), "jsonl"), checkpoints);
}

fn check_transcript(path: &Path) {
	let file = std::fs::File::open(path).unwrap();
	let mut tools = 0;
	let mut plans = 0;
	let mut requests = 0;
	for line in BufReader::new(file).lines() {
		let record: Value = serde_json::from_str(&line.unwrap()).unwrap();
		match record["kind"].as_str().unwrap() {
			"tool_result" => {
				assert_eq!(record["ok"], true);
				tools += 1;
			}
			"plan" => {
				assert_eq!(record["completed"], plans % 4);
				plans += 1;
			}
			"request_outcome" => {
				assert_eq!(record["status"], "Completed");
				requests += 1;
			}
			_ => {}
		}
	}
	assert_eq!(tools, BATCH * TOOLS_PER_REQUEST);
	assert_eq!(plans, BATCH * 4);
	assert_eq!(requests, BATCH);
}

#[test]
#[ignore = "renders 96 real mix excerpts and exercises the desktop archive on disk"]
fn producer_endurance() {
	let start = Instant::now();
	let tmp = tempfile::tempdir().unwrap();
	let dir = tmp.path();
	let song = arrangement();
	song.save_json(dir.join("session.cdz")).unwrap();
	let mut state = open(
		dir,
		ScriptedProvider::new((0..BATCH).flat_map(|i| script(&song, i))),
	);
	let id = state.ai.work.id.clone();
	assert!(state.save_producer_memory(MEMORY));
	assert!(state.producer_checkpoint());
	let oldest = state.producer_checkpoints().remove(0);

	for begin in (0..SECTIONS).step_by(BATCH) {
		let end = begin + BATCH;
		for first in (begin..end).step_by(2) {
			run_pair(&mut state, first);
		}
		check_transcript(&state.ai.transcript_path());
		let checkpoints = state.producer_checkpoints();
		// The next task reuses the last checkpoint when the project hasn't
		// changed. A batch produces one unique image per actual mix edit.
		assert_eq!(checkpoints.len(), (1 + end).min(32));
		assert_eq!(checkpoints.contains(&oldest), end < 32);
		let fingerprint = checkpoint::fingerprint(state.project());
		assert!(checkpoints.iter().any(|c| c.fingerprint == fingerprint));
		assert!(state.save());
		state.shutdown();
		let rows = std::mem::take(&mut state.ai.items);
		drop(state);
		check_storage(dir, &id, rows.len(), checkpoints.len());

		// A new worker and provider, with only the next batch of responses.
		let next = (end..(end + BATCH).min(SECTIONS)).flat_map(|i| script(&song, i));
		state = open(dir, ScriptedProvider::new(next));
		assert_eq!(state.ai.work.id, id);
		assert_eq!(state.ai.work.memory, MEMORY);
		assert_eq!(state.ai.work.completed, STEPS.len());
		assert!(!state.ai.busy() && state.ai.work.queue.is_empty());
		assert_eq!(state.producer_conversations().len(), 1);
		assert_eq!(checkpoint::fingerprint(state.project()), fingerprint);
		assert_eq!(state.producer_checkpoints(), checkpoints);
		assert_eq!(state.ai.items.len(), rows.len());
		for (index, (current, saved)) in state.ai.items.iter().zip(&rows).enumerate() {
			assert!(current == saved, "chat row {index} changed across restart");
		}
		let handoff = archive::handoff(&state.ai.items);
		assert!(handoff.len() <= 8192);
		assert!(handoff.contains(&request(0)) && handoff.contains(&request(end - 1)));
		eprintln!(
			"elapsed={:.2}s requests={end} tools={} rows={} handoff_bytes={} checkpoints={} restarts={}",
			start.elapsed().as_secs_f64(),
			end * TOOLS_PER_REQUEST,
			rows.len(),
			handoff.len(),
			checkpoints.len(),
			end / BATCH
		);
	}

	let final_mix = state.project().clone();
	let final_fingerprint = checkpoint::fingerprint(&final_mix);
	let earlier = state
		.producer_checkpoints()
		.into_iter()
		.find(|c| c.fingerprint != final_fingerprint)
		.unwrap();
	assert!(state.producer_restore(&earlier.id));
	assert_eq!(
		checkpoint::fingerprint(state.project()),
		earlier.fingerprint
	);
	assert_eq!(state.producer_checkpoints().len(), 32);
	state.undo();
	assert!(state.project() == &final_mix);
	state.shutdown();
}
