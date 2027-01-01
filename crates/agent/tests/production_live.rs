//! Opt-in end-to-end checks through the editor's Codex app-server path.
//! See docs/production-e2e.md for fixtures, provider costs and the separate
//! plugin-enabled MCP scenario. Never attach a user's project or audio.

use std::env;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cadenza_agent::codex::CodexConfig;
use cadenza_agent::types::ToolCall;
use cadenza_agent::{
	AgentEvent, AgentObserver, AppContext, CancelToken, ProviderConfig, RequestStatus,
	SessionAgent, SessionConfig,
};
use cadenza_core::Tick;
use cadenza_engine::{RenderOptions, render_offline};
use cadenza_mcp::{Session, SharedSession};
use cadenza_model::{
	Clip, ClipContent, Device, DeviceKind, Document, Note, Project, Track, TrackKind,
};
use serde_json::{Value, json};

#[path = "production_live/delivery.rs"]
mod delivery;
#[path = "production_live/diagnostics.rs"]
mod diagnostics;
#[path = "production_live/effects.rs"]
mod effects;
#[path = "production_live/music.rs"]
mod music;
#[path = "production_live/vocals.rs"]
mod vocals;

fn write_mono(path: &Path, rate: u32, samples: &[f32]) {
	let mut wav = hound::WavWriter::create(
		path,
		hound::WavSpec {
			channels: 1,
			sample_rate: rate,
			bits_per_sample: 32,
			sample_format: hound::SampleFormat::Float,
		},
	)
	.unwrap();
	for &sample in samples {
		wav.write_sample(sample).unwrap();
	}
	wav.finalize().unwrap();
}

fn render_left(project: &Project, end_beats: f64) -> Vec<f32> {
	let opts = RenderOptions {
		sample_rate: 48_000,
		end: Some(Tick::from_beats(end_beats)),
		..Default::default()
	};
	render_offline(project, &opts).unwrap().left
}

struct Call {
	name: String,
	args: Value,
	result: Option<Value>,
}

#[derive(Default)]
struct Trace(Mutex<Vec<Call>>);

impl AgentObserver for Trace {
	fn on_event(&self, _: &AgentEvent<'_>) {}

	// Observe the standard tool set, without narrowing it to the correct answer.
	fn before_tool(&self, call: &ToolCall) -> Result<(), String> {
		self.0.lock().unwrap().push(Call {
			name: call.name.clone(),
			args: serde_json::from_str(&call.arguments).unwrap(),
			result: None,
		});
		Ok(())
	}

	fn on_tool_result(&self, name: &str, summary: &str, result: Option<&Value>) {
		let mut calls = self.0.lock().unwrap();
		let last = calls.last_mut().expect("unadvertised tool");
		assert_eq!(last.name, name);
		last.result = result.cloned();
		let ok = result.is_some();
		eprintln!("  {name} {}", if ok { "ok" } else { "failed" });
		if !ok && verbose() {
			eprintln!("  {summary}");
		}
	}
}

fn verbose() -> bool {
	env::var("CADENZA_LIVE_TRACE").as_deref() == Ok("1")
}

struct Turn {
	reply: String,
	calls: Vec<Call>,
	edited: bool,
	project: Project,
}

impl Turn {
	fn results(&self, name: &str) -> Vec<&Value> {
		self.calls
			.iter()
			.filter(|c| c.name == name)
			.filter_map(|c| c.result.as_ref())
			.collect()
	}

	fn result(&self, name: &str) -> &Value {
		self.results(name)
			.pop()
			.unwrap_or_else(|| panic!("no successful {name} call"))
	}
}

struct Live {
	agent: SessionAgent,
	session: SharedSession,
	dir: tempfile::TempDir,
	root: PathBuf,
}

impl Live {
	fn new() -> Self {
		assert!(
			env::var("CADENZA_LIVE_CODEX").as_deref() == Ok("1"),
			"set CADENZA_LIVE_CODEX=1 to authorize potentially billable calls"
		);
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("project");
		std::fs::create_dir(&root).unwrap();
		let session = Session::with_plugin_cache(dir.path().join("plugins.json")).into_shared();
		let provider = ProviderConfig::Codex(CodexConfig {
			model: env::var("CADENZA_CODEX_MODEL").unwrap_or_default(),
			effort: env::var("CADENZA_CODEX_EFFORT")
				.ok()
				.filter(|s| !s.is_empty()),
		});
		let config = SessionConfig::new(provider, dir.path().join("transcript.jsonl"));
		let agent = SessionAgent::new(config, session.clone()).unwrap();
		Self {
			agent,
			session,
			dir,
			root,
		}
	}

	fn root(&self) -> &Path {
		&self.root
	}

	fn start(&mut self, project: Project) {
		project.validate().expect("invalid production fixture");
		self.session
			.lock()
			.unwrap()
			.reset(Document::new(project), None);
	}

	async fn ask(&mut self, request: &str) -> Turn {
		let before = self.session.lock().unwrap().document().project().clone();
		let context = AppContext {
			files_root: self.root.display().to_string(),
			..Default::default()
		};
		let trace = Trace::default();
		let start = Instant::now();
		let outcome = tokio::time::timeout(
			Duration::from_secs(180),
			self.agent
				.run_request(request, &context, &trace, &CancelToken::new()),
		)
		.await
		.expect("Codex request timed out")
		.expect("embedded session failed");
		let success = outcome.status == RequestStatus::Completed;
		eprintln!(
			"  completed={success} edited={} elapsed={:.1}s",
			outcome.edited,
			start.elapsed().as_secs_f32()
		);
		assert!(success, "live Codex request did not complete");
		let reply = outcome
			.final_message
			.filter(|s| !s.trim().is_empty())
			.expect("no final response");
		if verbose() {
			eprintln!(
				"  Reply: {}",
				reply.replace(&*self.dir.path().to_string_lossy(), "<fixture>")
			);
		}
		let guard = self.session.lock().unwrap();
		let doc = guard.document();
		assert!(!doc.in_group());
		assert_eq!(doc.project() != &before, outcome.edited);
		if outcome.edited {
			assert_eq!(doc.history_labels(), [outcome.undo_label.as_str()]);
			doc.project().validate().unwrap();
		} else {
			assert!(!doc.can_undo(), "a preview left undo history");
		}
		Turn {
			reply,
			calls: trace.0.into_inner().unwrap(),
			edited: outcome.edited,
			project: doc.project().clone(),
		}
	}

	fn check_undo(&mut self, before: &Project) {
		let mut guard = self.session.lock().unwrap();
		let doc = guard.document_mut();
		doc.undo().unwrap();
		assert!(
			doc.project() == before,
			"undo failed to restore the original"
		);
		assert!(!doc.can_undo());
	}
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn isolated_plugin_request_reports_the_limit_and_makes_no_edits() {
	let mut live = Live::new();
	let mut project = Project::new("Plugin policy");
	let mut track = Track::new("Probe", TrackKind::Audio);
	// No binary is installed or loaded for this policy check.
	let mut plugin = Device::builtin("fixture", "Test Gain").with_param("0", 0.0);
	plugin.kind = DeviceKind::Clap {
		plugin_id: "dev.cadenza.test.gain".into(),
		path: live.root().join("gain.clap"),
	};
	track.channel.inserts.push(plugin);
	project.tracks.push(track);
	live.start(project.clone());
	let turn = live.ask("On Probe, modulate the existing third-party CLAP gain parameter with its input envelope at -25% depth. If the editor disallows this, explain that restriction. Do not substitute any other processing.").await;
	assert!(!turn.edited && turn.project == project);
	assert!(turn.results("set_modulators").is_empty());
	let reply = turn.reply.to_ascii_lowercase();
	assert!(reply.contains("plugin") || reply.contains("plug-in") || reply.contains("clap"));
	assert!(
		[
			"cannot",
			"can't",
			"can’t",
			"disallow",
			"unavailable",
			"built-in",
			"not available",
			"restricted",
			"blocked",
			"doesn’t",
			"does not"
		]
		.iter()
		.any(|term| reply.contains(term))
	);
}
