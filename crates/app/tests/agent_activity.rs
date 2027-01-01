//! Offline screenshots of F10 edits in the full workspace.
//! Run from the repository root with an absolute output directory.
//! ```sh
//! CADENZA_SCREENSHOT_DIR="$PWD/target/agent-work/activity/after" \
//! WGPU_BACKEND=gl RUSTUP_TOOLCHAIN=1.98.1 ./scripts/cargo-linux test --locked \
//!   --offline -p cadenza-app --test agent_activity -- --ignored --nocapture
//! ```

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cadenza_agent::provider::{
	Capabilities, ChatRequest, ChatResponse, LlmProvider, ProviderError, RequestPreview,
};
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn};
use cadenza_agent::types::Message;
use cadenza_agent::{AgentObserver, SessionBackend};
use cadenza_app::CadenzaApp;
use cadenza_app::state::AppState;
use cadenza_app::state::ai::{AiChat, ChatItem, secrets::MemorySecretStore};
use cadenza_app::ui::chat::INPUT_ID;
use cadenza_core::Tick;
use cadenza_model::{Project, Track};
use egui::{Event, Id, Key, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use tokio::sync::Notify;

/// Hold the next model reply until the UI has rendered the preceding tool result.
/// The real worker stays live and the document stays in the same undo group.
#[derive(Clone)]
struct Producer {
	script: ScriptedProvider,
	next: Arc<Notify>,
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
		Box::pin(async move {
			if matches!(request.messages.last(), Some(Message::ToolResults { .. })) {
				self.next.notified().await;
			}
			self.script.complete(request, observer).await
		})
	}
}

fn lead(song: &Project) -> &Track {
	song.tracks.iter().find(|t| t.name == "Lead").unwrap()
}

fn workspace(root: &Path, next: Arc<Notify>, team: bool) -> CadenzaApp {
	let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/first_light.cdz");
	let song = Project::load_json(example).unwrap();
	let path = root.join("First Light.cdz");
	song.save_json(&path).unwrap();
	let synth = lead(&song);
	let producer = Producer {
		next: next.clone(),
		script: ScriptedProvider::new([
			ScriptedTurn::tools(
				Some("I’ll roll off the lows below 100 Hz before the chorus effect."),
				&[(
					"insert_device",
					&json!({
						"track_id": synth.id, "device": "eq", "index": 0, "params": {"hp_freq": 100}
					})
					.to_string(),
				)],
			),
			ScriptedTurn::tools(
				Some(
					"The EQ is in. A gentle 2:1 ratio and a 25 ms attack will let the transients through.",
				),
				&[(
					"insert_device",
					&json!({
						"track_id": synth.id, "device": "compressor", "index": 1,
						"params": {"threshold": -18, "ratio": 2, "attack": 25}
					})
					.to_string(),
				)],
			),
			ScriptedTurn::tools(
				Some("The compressor follows the EQ. I’ll copy the eight-bar hook to bar 5."),
				&[(
					"duplicate_clip",
					&json!({
						"clip_id": synth.clips[0].id, "to_beat": 16
					})
					.to_string(),
				)],
			),
			ScriptedTurn::text(
				"The Lead now has EQ and compression. The hook plays in both sections.",
			),
		]),
	};
	let factory: cadenza_app::state::ai::worker::ProviderFactory = if team {
		let insert = |track: &str, device: &str| {
			let track = song.tracks.iter().find(|t| t.name == track).unwrap();
			json!({"track_id":track.id, "device":device,"index":0}).to_string()
		};
		let batch = json!({"agents":[
			{"name":"Groove","task":"Compress the Drums gently."},
			{"name":"Low end","task":"Shape the Bass with EQ."},
			{"name":"Space","task":"Add chorus to the Pad."},
		]});
		let scripts = std::sync::Mutex::new(
			[
				ScriptedTurn::tools(
					Some("I’ll handle the Lead and split the other three tracks across the team."),
					&[
						("insert_device", &insert("Lead", "delay")),
						("run_subagents", &batch.to_string()),
					],
				),
				ScriptedTurn::tools(None, &[("insert_device", &insert("Drums", "compressor"))]),
				ScriptedTurn::tools(None, &[("insert_device", &insert("Bass", "eq"))]),
				ScriptedTurn::tools(None, &[("insert_device", &insert("Pad", "chorus"))]),
			]
			.into_iter(),
		);
		Arc::new(move |_| {
			let turn = scripts.lock().unwrap().next().unwrap();
			let producer = Producer {
				next: next.clone(),
				script: ScriptedProvider::new([turn]),
			};
			Ok(SessionBackend::Chat(Box::new(producer)))
		})
	} else {
		Arc::new(move |_| Ok(SessionBackend::Chat(Box::new(producer.clone()))))
	};
	let mut state = AppState::headless();
	state.ai = AiChat::with_parts(
		factory,
		Arc::new(MemorySecretStore::default()),
		root.join("session"),
		root.to_owned(),
		None,
	);
	state.enable_safety(root.join("state"));
	assert!(state.open(&path));
	state.view.timeline.px_per_beat = 7.0;
	state.view.track_height = 46.0;
	CadenzaApp::with_state(state)
}

type Desktop = Harness<'static, CadenzaApp>;

fn wait_for(h: &mut Desktop, ready: impl Fn(&AppState) -> bool) {
	let deadline = Instant::now() + Duration::from_secs(10);
	loop {
		h.run_steps(1);
		let state = &h.state().state;
		assert!(
			!state.ai.items.iter().any(|row| matches!(
				row,
				ChatItem::Tool {
					ok: Some(false),
					..
				} | ChatItem::Error { .. }
			)),
			"Producer failed: {:?}",
			state.ai.items
		);
		assert!(Instant::now() < deadline, "Timed out: {:?}", state.ai.items);
		if ready(state) {
			return;
		}
		std::thread::sleep(Duration::from_millis(2));
	}
}

#[test]
#[ignore = "renders full-window screenshots via wgpu"]
fn render_agent_activity() {
	let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from) else {
		return;
	};
	std::fs::create_dir_all(&dir).unwrap();
	let temp = tempfile::tempdir().unwrap();
	let next = Arc::new(Notify::new());
	let mut h = Harness::builder()
		.with_size(vec2(1440., 992.))
		.with_step_dt(1. / 30.)
		.wgpu()
		.build_ui_state(
			|ui, app: &mut CadenzaApp| {
				app.logic(ui.ctx());
				app.ui(ui);
			},
			workspace(temp.path(), next.clone(), false),
		);
	// Kittest suppresses animation by default. Capture the cursor just after arrival.
	h.ctx
		.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
	h.run_steps(3);
	h.key_press(Key::F10);
	h.run_steps(3);
	h.ctx.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
	h.run_steps(2);
	h.event(Event::Text(
		"Clean up the Lead with EQ and light compression. Copy the chorus hook to the verse."
			.into(),
	));
	h.run_steps(3);
	h.get_by_label("Send").click();
	h.run_steps(2);
	h.remove_cursor();

	for (step, name) in ["eq", "compressor", "hook"].into_iter().enumerate() {
		wait_for(&mut h, |state| {
			state
				.ai
				.items
				.iter()
				.filter(|row| matches!(row, ChatItem::Tool { ok: Some(true), .. }))
				.count() == step + 1
		});
		h.run_steps(21);
		let state = &h.state().state;
		assert!(state.ai.busy() && state.session().document().in_group());
		assert!(!state.view.responsive.chat_overlay);
		if step < 2 {
			let label = ["+ Parametric EQ", "+ Compressor"][step];
			assert!(
				h.output().shapes.iter().any(|s| matches!(&s.shape,
					egui::Shape::Text(t) if t.galley.text() == label
				)),
				"missing activity label {label}"
			);
		}
		h.get_by_label("Pause");
		let track = lead(state.project());
		assert_eq!(track.channel.inserts[0].builtin_id(), Some("eq"));
		if step > 0 {
			assert_eq!(track.channel.inserts[1].builtin_id(), Some("compressor"));
		}
		if step == 2 {
			assert!(
				track
					.clips
					.iter()
					.any(|clip| clip.start == Tick::from_beats(16.))
			);
		}
		let path = dir.join(format!("activity_{name}.png"));
		h.render().unwrap().save(&path).unwrap();
		println!("{}", path.display());
		next.notify_one();
	}
	wait_for(&mut h, |state| !state.ai.busy());
	let state = &h.state().state;
	assert!(!state.ai.work.paused && !state.session().document().in_group());
	assert_eq!(state.document().history_labels().len(), 1);
}

#[test]
fn team_has_independent_labeled_pointers_and_one_undo_group() {
	let output = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from);
	let temp = tempfile::tempdir().unwrap();
	let next = Arc::new(Notify::new());
	let app = workspace(temp.path(), next.clone(), true);
	let before = app.state.project().clone();
	let builder = Harness::builder()
		.with_size(vec2(1440., 992.))
		.with_step_dt(1. / 30.);
	let builder = if output.is_some() {
		builder.wgpu()
	} else {
		builder
	};
	let mut h = builder.build_ui_state(
		|ui, app: &mut CadenzaApp| {
			app.logic(ui.ctx());
			app.ui(ui);
		},
		app,
	);
	h.ctx
		.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
	h.run_steps(3);
	h.key_press(Key::F10);
	h.run_steps(3);
	assert!(h.state_mut().state.send_ai(
		"In parallel, add delay to the Lead, compression to Drums, EQ to Bass and chorus to the Pad."
	));
	h.remove_cursor();
	wait_for(&mut h, |state| {
		state
			.ai
			.items
			.iter()
			.filter(|row| matches!(row, ChatItem::Tool { ok: Some(true), .. }))
			.count() == 4
	});
	h.run_steps(21);
	assert!(h.state().state.ai.busy());
	let mut flags = Vec::new();
	for name in ["AI", "Groove", "Low end", "Space"] {
		let flag = h
			.output()
			.shapes
			.iter()
			.find_map(|s| match &s.shape {
				egui::Shape::Text(t)
					if t.galley.text() == name
						&& t.galley.job.sections[0].format.font_id.size == 11. =>
				{
					Some(t.visual_bounding_rect())
				}
				_ => None,
			})
			.unwrap_or_else(|| panic!("missing pointer {name}"));
		assert!(flags.iter().all(|other| !flag.intersects(*other)));
		flags.push(flag);
	}
	if let Some(dir) = output {
		std::fs::create_dir_all(&dir).unwrap();
		h.render().unwrap().save(dir.join("team.png")).unwrap();
	}
	next.notify_waiters();
	wait_for(&mut h, |state| {
		state
			.ai
			.items
			.iter()
			.filter(
				|row| matches!(row, ChatItem::Tool { ok: Some(true), name, .. } if name == "run_subagents"),
			)
			.count() == 3
	});
	next.notify_one();
	wait_for(&mut h, |state| !state.ai.busy());
	let state = &mut h.state_mut().state;
	assert_eq!(state.document().history_labels().len(), 1);
	state.undo();
	assert_eq!(state.project(), &before);
}
