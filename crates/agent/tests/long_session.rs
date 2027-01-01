//! Offline endurance test of the desktop editor's SessionAgent and real in-process tools.
//! Run from the repository root on Linux. Build once so Cargo releases its lock.
//!
//! ```sh
//! export RUSTUP_TOOLCHAIN=1.98.1
//! exe=$(./scripts/cargo-linux test --locked -p cadenza-agent --test long_session \
//!   --no-run --message-format=json-render-diagnostics | python3 -c '
//! import json, sys
//! for artifact in map(json.loads, sys.stdin):
//!     if artifact.get("executable") and artifact["target"]["name"] == "long_session":
//!         print(artifact["executable"])')
//! "$exe" --ignored --exact accelerated --nocapture
//! CADENZA_SOAK_SECONDS=7200 "$exe" --ignored --exact wall_clock --nocapture
//! ```
//!
//! Both runs use the same 120 passes, with identical analysis, edits and history.
//! CADENZA_SOAK_PASSES overrides the count (minimum 120 for wall_clock).
//! Only wall_clock spaces the requests over at least two hours of real time.
//! One pass measures a one-second loop, edits the pair and measures again.
//! Every sixth pass stops after balance and resumes the remaining work in the
//! same conversation. This tests the editor agent, excluding GUI and transport.

#[path = "long_session/project.rs"]
mod project;

use std::io::{BufRead, BufReader};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cadenza_agent::prompt::{NOT_EXECUTED_STOPPED, SESSION_HANDOFF_REQUEST};
use cadenza_agent::provider::{
	Capabilities, ChatRequest, ChatResponse, ProviderError, RequestPreview,
};
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn};
use cadenza_agent::types::Message;
use cadenza_agent::{
	AgentEvent, AgentObserver, AppContext, CancelToken, ENGINEER_UNDO_LABEL, EngineerBrief,
	LlmProvider, OpenRouterConfig, ProviderConfig, RequestStatus, SessionAgent, SessionConfig,
};
use cadenza_mcp::Session;
use cadenza_model::{Document, Project};
use project::{BARS, RATE, STEMS};
use serde_json::{Value, json};

const PASSES: usize = 120;
const TWO_HOURS: u64 = 7200;
const HANDOFF: &str =
	"Keep the stem balance. Finish any skipped EQ and dynamics, then measure again.";

/// ScriptedProvider normally reports a fixed 1,000 tokens. Use the actual growing
/// message payload to exercise the editor's automatic context checkpoints.
struct Offline(ScriptedProvider);

#[async_trait::async_trait]
impl LlmProvider for Offline {
	fn name(&self) -> &str {
		self.0.name()
	}

	fn model(&self) -> &str {
		self.0.model()
	}

	fn capabilities(&self) -> Capabilities {
		self.0.capabilities()
	}

	fn preview(&self, request: &ChatRequest<'_>) -> RequestPreview {
		self.0.preview(request)
	}

	async fn complete(
		&self,
		request: &ChatRequest<'_>,
		observer: &dyn AgentObserver,
	) -> Result<ChatResponse, ProviderError> {
		if matches!(request.messages.last(), Some(Message::User { content }) if content == SESSION_HANDOFF_REQUEST)
		{
			return ScriptedProvider::new([ScriptedTurn::text(HANDOFF)])
				.complete(request, observer)
				.await;
		}
		let mut reply = self.0.complete(request, observer).await?;
		reply.usage.input_tokens = serde_json::to_vec(request.messages).unwrap().len() as u64 / 4;
		Ok(reply)
	}
}

fn interrupt(pass: usize) -> bool {
	pass.is_multiple_of(6)
}

fn gain(pass: usize) -> f32 {
	if (pass / STEMS).is_multiple_of(2) {
		-15.0
	} else {
		-18.0
	}
}

fn script(project: &Project, passes: usize) -> Vec<ScriptedTurn> {
	let mut turns = Vec::new();
	for pass in 0..passes {
		let bar = pass % BARS;
		let stem = &project.tracks[pass % STEMS];
		let keys = &project.tracks[STEMS + pass % STEMS];
		let range = json!({"start_beat": bar * 4, "end_beat": bar * 4 + 2, "sample_rate": RATE})
			.to_string();
		turns.push(ScriptedTurn::tools(
			Some("Inspecting the selected parts."),
			&[
				(
					"get_audio_info",
					&json!({"clip_id": stem.clips[bar].id}).to_string(),
				),
				(
					"get_clip_notes",
					&json!({"clip_id": keys.clips[bar / 4].id}).to_string(),
				),
				("mix_targets", r#"{"target_lufs":-14}"#),
			],
		));
		turns.push(ScriptedTurn::tools(None, &[("analyze_mix", &range)]));
		turns.push(ScriptedTurn::text("Measured the loop before processing."));

		let balance = json!({"moves":[
			{"move":"gain", "track_id":stem.id, "db":gain(pass)},
			{"move":"pan", "track_id":keys.id, "pan":if pass.is_multiple_of(2) { -0.35 } else { 0.35 }},
		]})
		.to_string();
		let polish = json!({"moves":[
			{"move":"eq", "track_id":keys.id, "kind":"high_pass", "freq_hz":80 + pass % 31},
			{"move":"compressor", "track_id":keys.id, "threshold_db":-24, "ratio":2.5, "attack_ms":12},
			{"move":"limiter", "ceiling_db":-1.5, "input_gain_db":2},
		]})
		.to_string();
		turns.push(ScriptedTurn::tools(
			Some("Balancing and processing the pair."),
			&[("apply_mix_moves", &balance), ("apply_mix_moves", &polish)],
		));
		if interrupt(pass) {
			turns.push(ScriptedTurn::tools(
				Some("Resuming after balance."),
				&[("apply_mix_moves", &polish)],
			));
		}
		turns.push(ScriptedTurn::text(
			"Balanced the stem and processed the keys and master.",
		));
		turns.push(ScriptedTurn::tools(
			None,
			&[("analyze_mix", &range), ("history", "{}")],
		));
		turns.push(ScriptedTurn::text(
			"Verified the same loop after processing.",
		));
	}
	turns
}

#[derive(Default)]
struct Monitor {
	stop: Option<CancelToken>,
	reports: Mutex<Vec<Value>>,
}

impl AgentObserver for Monitor {
	fn on_event(&self, _: &AgentEvent<'_>) {}

	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&Value>) {
		let value = result.unwrap_or_else(|| panic!("{name} failed: {summary}"));
		if name == "analyze_mix" {
			assert!(value.get("warnings").is_none(), "{:?}", value["warnings"]);
			assert_eq!(value["tracks"].as_array().unwrap().len(), 2 * STEMS);
			assert!(value["master"]["lufs_integrated"].as_f64().unwrap() > -80.0);
			self.reports.lock().unwrap().push(value.clone());
		} else if name == "apply_mix_moves"
			&& let Some(stop) = &self.stop
		{
			stop.cancel();
		}
	}
}

/// Start the last reanalysis after the deadline, keeping the same editor,
/// transcript and undo stack alive for the entire run.
async fn pace(start: Instant, duration: Duration, stage: usize, passes: usize) {
	let due = duration.mul_f64(stage as f64 / (3 * passes - 1) as f64);
	if let Some(wait) = due.checked_sub(start.elapsed()) {
		tokio::time::sleep(wait).await;
	}
}

async fn exercise(duration: Duration) {
	let passes = std::env::var("CADENZA_SOAK_PASSES").map_or(PASSES, |n| n.parse().unwrap());
	assert!(passes > 0 && (duration.is_zero() || passes >= PASSES));
	let dir = tempfile::tempdir().unwrap();
	let initial = project::arrangement(dir.path());
	let mut editor = Session::with_plugin_cache(dir.path().join("plugins.json"));
	editor.set_library(Default::default());
	editor.reset(Document::new(initial.clone()), None);
	let session = editor.into_shared();
	let config = SessionConfig::new(
		ProviderConfig::OpenAiCompatible(OpenRouterConfig::openai_compatible(
			"scripted://offline",
			"scripted",
			None,
		)),
		dir.path().join("session.jsonl"),
	);
	let turns = script(&initial, passes);
	let expected_turns = turns.len() as u64;
	let provider = ScriptedProvider::new(turns);
	let mut agent =
		SessionAgent::with_provider(config, Box::new(Offline(provider.clone())), session.clone())
			.unwrap();
	let cancel = CancelToken::new();
	let mut stops = 0;
	let start = Instant::now();
	eprintln!(
		"duration={duration:?} passes={passes} tracks={} clips={} notes={}",
		initial.tracks.len(),
		initial.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
		initial
			.tracks
			.iter()
			.flat_map(|t| &t.clips)
			.map(|c| c.notes().len())
			.sum::<usize>()
	);
	for pass in 0..passes {
		let index = pass % STEMS;
		let beat = (pass % BARS * 4) as f64;
		let ctx = AppContext {
			files_root: dir.path().display().to_string(),
			selected_tracks: vec![
				initial.tracks[index].name.clone(),
				initial.tracks[STEMS + index].name.clone(),
			],
			playhead_beats: beat,
			loop_beats: Some((beat, beat + 2.0)),
			..Default::default()
		};
		let monitor = Monitor::default();
		pace(start, duration, pass * 3, passes).await;
		let inspect = agent
			.run_explain(
				"Check the selected parts and measure this loop.",
				&ctx,
				&monitor,
				&cancel,
			)
			.await
			.unwrap();
		assert_eq!(inspect.status, RequestStatus::Completed);
		assert!(!inspect.edited);
		let before = session.lock().unwrap().document().project().clone();
		let brief = EngineerBrief {
			target_lufs: Some(-14.0),
			notes: Some("Balance the pair, filter and compress the keys, limit the master.".into()),
			..Default::default()
		};
		let mut edits = Monitor {
			stop: interrupt(pass).then(|| cancel.clone()),
			..Default::default()
		};
		pace(start, duration, pass * 3 + 1, passes).await;
		let mix = agent
			.run_engineer_pass(&brief, &ctx, &edits, &cancel)
			.await
			.unwrap();
		assert!(mix.edited);
		assert_eq!(mix.undo_label, ENGINEER_UNDO_LABEL);
		if interrupt(pass) {
			stops += 1;
			assert_eq!(mix.status, RequestStatus::Cancelled);
			let Some(Message::ToolResults { results }) = agent.history().last() else {
				panic!("missing interrupted batch")
			};
			assert_eq!(results.len(), 2);
			assert!(!results[0].is_error && results[1].is_error);
			assert_eq!(results[1].content, NOT_EXECUTED_STOPPED);
			{
				let editor = session.lock().unwrap();
				let doc = editor.document();
				assert!(!doc.in_group());
				assert_eq!(doc.project().tracks[index].channel.volume_db, gain(pass));
				assert_eq!(
					doc.project().tracks[STEMS + index].channel.inserts,
					before.tracks[STEMS + index].channel.inserts
				);
			}
			cancel.reset();
			edits.stop = None;
			let resume = agent
				.run_request(
					"Resume the skipped EQ and dynamics only.",
					&ctx,
					&edits,
					&cancel,
				)
				.await
				.unwrap();
			assert_eq!(resume.status, RequestStatus::Completed);
			assert!(resume.edited);
		} else {
			assert_eq!(mix.status, RequestStatus::Completed);
		}
		pace(start, duration, pass * 3 + 2, passes).await;
		let verify = agent
			.run_explain(
				"Measure the same loop again and check the edit history.",
				&ctx,
				&monitor,
				&cancel,
			)
			.await
			.unwrap();
		assert_eq!(verify.status, RequestStatus::Completed);
		assert!(!verify.edited);
		let reports = monitor.reports.into_inner().unwrap();
		assert_eq!(reports.len(), 2);
		let peak = |report: &Value| report["tracks"][index]["peak_db"].as_f64().unwrap();
		let delta = peak(&reports[1]) - peak(&reports[0]);
		let expected = gain(pass) - before.tracks[index].channel.volume_db;
		assert!(
			(delta - f64::from(expected)).abs() < 0.2,
			"pass {pass}, delta {delta}"
		);
		let editor = session.lock().unwrap();
		let doc = editor.document();
		assert!(!doc.in_group());
		assert_eq!(doc.history_labels().len(), pass + 1 + stops);
		assert_eq!(doc.project().tracks[STEMS + index].channel.inserts.len(), 2);
		assert_eq!(
			doc.project().master.inserts[0].builtin_id(),
			Some("limiter")
		);
		eprintln!(
			"elapsed={:.2}s pass={}/{} requests={} stops={} undo={} history={} peak_delta={delta:.1}dB",
			start.elapsed().as_secs_f64(),
			pass + 1,
			passes,
			3 * (pass + 1) + stops,
			stops,
			doc.history_labels().len(),
			agent.history().len()
		);
	}
	assert!(start.elapsed() >= duration);
	assert_eq!(provider.calls(), expected_turns);
	let transcript = std::fs::File::open(agent.transcript_path()).unwrap();
	let mut outcomes = 0;
	let mut tools = 0;
	let mut checkpoints = 0;
	for line in BufReader::new(transcript).lines() {
		let record: Value = serde_json::from_str(&line.unwrap()).unwrap();
		match record["kind"].as_str().unwrap() {
			"request_outcome" => outcomes += 1,
			"tool_result" => {
				assert_eq!(record["ok"], true);
				tools += 1;
			}
			"checkpoint" => checkpoints += 1,
			_ => {}
		}
	}
	assert_eq!(outcomes, 3 * passes + stops);
	assert_eq!(tools, 8 * passes);
	if passes >= PASSES {
		assert!(checkpoints > 1);
	}
	let mut editor = session.lock().unwrap();
	let doc = editor.document_mut();
	let path = dir.path().join("mix.cdz");
	doc.project().save_json(&path).unwrap();
	let saved = Project::load_json(&path).unwrap();
	assert!(doc.project() == &saved, "round trip lost edits");
	for _ in 0..passes + stops {
		doc.undo().unwrap();
	}
	assert!(
		doc.project() == &initial,
		"undo failed to restore the original"
	);
	for _ in 0..passes + stops {
		doc.redo().unwrap();
	}
	assert!(
		doc.project() == &saved,
		"redo failed to restore the saved mix"
	);
	eprintln!(
		"verified elapsed={:.2}s requests={outcomes} tools={tools} checkpoints={checkpoints} stops={stops}",
		start.elapsed().as_secs_f64()
	);
}

#[tokio::test]
#[ignore = "renders and verifies hundreds of real mix passes"]
async fn accelerated() {
	exercise(Duration::ZERO).await;
}

#[tokio::test]
#[ignore = "at least two hours of real wall-clock time"]
async fn wall_clock() {
	let seconds = std::env::var("CADENZA_SOAK_SECONDS").map_or(TWO_HOURS, |n| n.parse().unwrap());
	assert!(seconds >= TWO_HOURS);
	exercise(Duration::from_secs(seconds)).await;
}
