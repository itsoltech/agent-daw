//! Offline F10 workflow at drawer width. Only the model replies are scripted.

use std::future::{Future, pending};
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
use cadenza_app::state::AppState;
use cadenza_app::state::ai::{AiChat, secrets::MemorySecretStore};
use cadenza_app::theme;
use cadenza_app::ui::chat::{ChatUi, INPUT_ID};
use cadenza_core::Tick;
use cadenza_model::{ChannelPatch, Clip, Command, Marker, Project, Track, TrackKind};
use egui::{Event, Id, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

const STEPS: [&str; 4] = [
	"Lower the double by 3 dB",
	"Lift the lead by 1.5 dB",
	"Ride the ends of quiet phrases",
	"Check the chorus in mono",
];

/// Hold the next response after the fader edits until the user presses Pause.
/// This makes the screenshots independent of GPU speed.
struct VocalPass(ScriptedProvider);

impl LlmProvider for VocalPass {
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
		if matches!(request.messages.last(), Some(Message::ToolResults { .. })) {
			Box::pin(pending())
		} else {
			self.0.complete(request, observer)
		}
	}
}

fn project(root: &Path) -> AppState {
	let imports = root.join("Audio/Imports");
	std::fs::create_dir_all(&imports).unwrap();
	let mut song = Project::new("Blue Hour");
	let start = Tick::from_beats(32.);
	song.markers.push(Marker::new(start, "Chorus"));
	for (track, file, hz) in [
		("Lead Vocal", "Vocal Main.wav", 220.),
		("Double", "Vocal Double.wav", 219.),
	] {
		let path = imports.join(file);
		let spec = hound::WavSpec {
			channels: 1,
			sample_rate: 16_000,
			bits_per_sample: 16,
			sample_format: hound::SampleFormat::Int,
		};
		let mut wav = hound::WavWriter::create(&path, spec).unwrap();
		for i in 0..8 * spec.sample_rate {
			let phase = std::f32::consts::TAU * hz * i as f32 / spec.sample_rate as f32;
			wav.write_sample((phase.sin() * 6000.) as i16).unwrap();
		}
		wav.finalize().unwrap();
		let mut vocal = Track::new(track, TrackKind::Audio);
		vocal
			.clips
			.push(Clip::audio("Hook", start, Tick::from_beats(16.), path));
		song.tracks.push(vocal);
	}
	let path = root.join("Blue Hour.cdz");
	song.save_json(&path).unwrap();

	let plan = |completed: usize| json!({"steps": STEPS, "completed": completed}).to_string();
	let gain = |i: usize, delta: f32, label: &str| {
		json!({"label": label, "moves": [{
			"move": "gain", "track_id": song.tracks[i].id, "delta_db": delta
		}]})
		.to_string()
	};
	let script = ScriptedProvider::new([
		ScriptedTurn::text(
			"Start with the **balance**. Turn the double down until the lead’s consonants come through.\nDAW_NEXT: [\"Lower the double by 3 dB\",\"Check the chorus in mono\",\"Compare vocal levels\"]",
		),
		ScriptedTurn::tools(
			Some(
				"I’ll ride the quiet words after setting the two faders. I’ll leave the breaths alone.",
			),
			&[
				("update_plan", &plan(0)),
				("apply_mix_moves", &gain(1, -3., "Double −3 dB")),
				("update_plan", &plan(1)),
				("apply_mix_moves", &gain(0, 1.5, "Lead vocal +1.5 dB")),
				("update_plan", &plan(2)),
			],
		),
	]);
	let mut state = AppState::headless();
	state.ai = AiChat::with_parts(
		Arc::new(move |_| Ok(SessionBackend::Chat(Box::new(VocalPass(script.clone()))))),
		Arc::new(MemorySecretStore::default()),
		root.join("session"),
		root.to_owned(),
		None,
	);
	state.enable_safety(root.join("state"));
	assert!(state.open(&path));
	state
}

type Drawer = Harness<'static, (ChatUi, AppState)>;

fn wait_for(h: &mut Drawer, label: &str) {
	let deadline = Instant::now() + Duration::from_secs(10);
	while h.query_by_label_contains(label).is_none() {
		assert!(
			Instant::now() < deadline,
			"Missing {label}. Chat rows: {:?}",
			h.state().1.ai.items
		);
		h.run_steps(2);
		std::thread::sleep(Duration::from_millis(2));
	}
}

fn type_text(h: &mut Drawer, text: &str) {
	h.ctx.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
	h.run_steps(2);
	h.event(Event::Text(text.into()));
	h.run_steps(3);
}

fn click(h: &mut Drawer, label: &str) {
	h.get_by_label(label).click();
	h.run_steps(4);
}

#[test]
#[ignore]
fn render_producer_workflow() {
	let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from) else {
		return;
	};
	std::fs::create_dir_all(&dir).unwrap();
	let temp = tempfile::tempdir().unwrap();
	let mut h = Harness::builder()
		.with_size(vec2(400., 760.))
		.wgpu()
		.build_ui_state(
			|ui, (chat, state): &mut (ChatUi, AppState)| {
				if theme::needs_apply(ui.ctx()) {
					theme::apply(ui.ctx());
					ui.ctx().request_discard("fonts");
					return;
				}
				state.tick(Instant::now());
				// Paint the harness's transparent outer inset like the F10 drawer.
				ui.painter()
					.rect_filled(ui.ctx().content_rect(), 0., theme::BG_PANEL);
				chat.show(ui, state);
			},
			(ChatUi::default(), project(temp.path())),
		);
	let shot = |h: &mut Drawer, name: &str| {
		h.remove_cursor();
		h.run_steps(12);
		let path = dir.join(format!("producer_{name}.png"));
		h.render().unwrap().save(&path).unwrap();
		println!("{}", path.display());
	};
	h.run_steps(3);
	type_text(
		&mut h,
		"The double masks the lead in the chorus. Where would you start?",
	);
	click(&mut h, "Send");
	wait_for(&mut h, "Lower the double by 3 dB");
	shot(&mut h, "suggestions");
	type_text(&mut h, "In @cho");
	h.get_by_label_contains("Chorus · Section").click();
	h.run_steps(3);
	type_text(&mut h, "lift @voc");
	wait_for(&mut h, "Vocal Main.wav · File");
	h.get_by_label_contains("Vocal Double.wav · File");
	shot(&mut h, "mentions");
	h.get_by_label_contains("Lead Vocal · Track").click();
	h.run_steps(3);
	type_text(&mut h, "but keep the breaths.");
	assert_eq!(
		h.state().1.ai.input,
		"In @Chorus lift @Lead Vocal but keep the breaths."
	);
	click(&mut h, "Send");
	wait_for(&mut h, "Plan 2/4");
	let tracks = &h.state().1.project().tracks;
	let lead = tracks[0].id;
	assert_eq!(tracks[0].channel.volume_db, 1.5);
	assert_eq!(tracks[1].channel.volume_db, -3.);
	for request in [
		"Check the last line for sibilance.",
		"Print separate stems for the lead and double.",
	] {
		type_text(&mut h, request);
		click(&mut h, "Queue");
	}
	click(&mut h, "Plan 2/4");
	h.get_by_label_contains(STEPS[3]);
	shot(&mut h, "plan");
	click(&mut h, "Queue 2");
	h.get_by_label("Remove #2");
	shot(&mut h, "queue");
	click(&mut h, "Queue 2");
	click(&mut h, "Pause");
	wait_for(&mut h, "Resume");
	let state = &mut h.state_mut().1;
	assert!(state.ai.work.paused && !state.ai.work.changed);
	assert!(state.apply(Command::SetChannel {
		track: Some(lead),
		patch: ChannelPatch {
			volume_db: Some(2.),
			..Default::default()
		},
	}));
	assert!(state.ai.work.changed);
	type_text(&mut h, "Keep @lea");
	h.get_by_label_contains("Lead Vocal · Track").click();
	h.run_steps(3);
	type_text(&mut h, "at my new fader level.");
	h.get_by_label_contains("project changed");
	shot(&mut h, "paused");
	click(&mut h, "Checkpoints");
	h.get_by_label(STEPS[1]);
	shot(&mut h, "checkpoints");
}
