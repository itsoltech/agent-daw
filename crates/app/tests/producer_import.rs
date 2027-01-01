//! A real producer session and tool bridge, with only the model scripted offline.

use std::fs;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cadenza_agent::listen::AudioPermission;
use cadenza_agent::provider::{
	Capabilities, ChatRequest, ChatResponse, ProviderError, RequestPreview,
};
use cadenza_agent::scripted::{ScriptedProvider, ScriptedTurn};
use cadenza_agent::types::Message;
use cadenza_agent::{AgentObserver, LlmProvider, SessionBackend};
use cadenza_app::state::AppState;
use cadenza_app::state::ai::{
	AiChat, ChatItem, assets::Assets, secrets::MemorySecretStore, settings::ProviderKind,
};
use cadenza_core::{Tick, paths::real_path};
use cadenza_model::{ClipContent, Project, TrackKind};
use serde_json::{Value, json};

const VOCAL: &str = "Audio/Imports/Lead Vocal.wav";

fn wav(path: &Path) {
	let spec = hound::WavSpec {
		channels: 1,
		sample_rate: 48_000,
		bits_per_sample: 16,
		sample_format: hound::SampleFormat::Int,
	};
	let mut out = hound::WavWriter::create(path, spec).unwrap();
	// One beat at 120 BPM. The positive half-cycle also gives us a recognizable
	// run of 0x41 bytes to detect raw or base64-encoded PCM in model input.
	for i in 0..24_000 {
		out.write_sample(if i % 200 < 100 { 0x4141_i16 } else { -0x4141 })
			.unwrap();
	}
	out.finalize().unwrap();
}

fn editor(dir: &Path, provider: impl LlmProvider + Clone + 'static) -> AppState {
	let root = dir.join("Song");
	fs::create_dir_all(root.join("Audio/Imports")).unwrap();
	wav(&root.join(VOCAL));
	wav(&dir.join("Private.wav"));
	let project = root.join("Song.cdz");
	Project::new("Song").save_json(&project).unwrap();
	let mut state = AppState::headless();
	state.ai = AiChat::with_parts(
		Arc::new(move |_| Ok(SessionBackend::Chat(Box::new(provider.clone())))),
		Arc::new(MemorySecretStore::default()),
		dir.join("session"),
		dir.to_owned(),
		None,
	);
	state.ai.settings.provider = ProviderKind::OpenAiCompatible;
	state.ai.settings.audio_permission = AudioPermission::Block;
	state.enable_safety(dir.join("state"));
	assert!(state.open(&project));
	state
}

fn submit(state: &mut AppState, text: &str, context: &str) {
	assert!(state.submit_producer(text, context, false));
	let deadline = Instant::now() + Duration::from_secs(15);
	while state.ai.busy() {
		state.tick(Instant::now());
		assert!(state.ai.listening.pending().is_none());
		assert!(
			Instant::now() < deadline,
			"producer stalled: {:?}",
			state.ai.items
		);
		std::thread::sleep(Duration::from_millis(2));
	}
	state.tick(Instant::now());
	assert!(!state.session().document().in_group());
	assert!(!state.ai.work.paused, "{:?}", state.ai.items);
}

/// Fill in the two dynamic tool arguments using only data that reached the
/// provider. The script has no access to the project, the picker or the file.
#[derive(Clone)]
struct MixScript {
	script: ScriptedProvider,
	requests: Arc<Mutex<Vec<Value>>>,
}

impl LlmProvider for MixScript {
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
		self.requests.lock().unwrap().push(json!({
			"system": request.system,
			"messages": request.messages,
			"tools": request.tools,
		}));
		Box::pin(async move {
			let mut reply = self.script.complete(request, observer).await?;
			if let Some(call) = reply.turn.tool_calls.first_mut() {
				let missing = || ProviderError::Decode(format!("missing input for {}", call.name));
				let args = match (call.name.as_str(), request.messages.last()) {
					("import_audio", Some(Message::User { content })) => {
						let target = content
							.lines()
							.find_map(|line| {
								let data: Value =
									serde_json::from_str(&line[line.find('{')?..]).ok()?;
								(data["type"] == "audio_file").then_some(data)
							})
							.ok_or_else(missing)?;
						json!({"path": target["path"], "at_beats": 4})
					}
					("set_channel", Some(Message::ToolResults { results })) => {
						let imported = results
							.iter()
							.find(|r| r.name == "import_audio" && !r.is_error)
							.ok_or_else(missing)?;
						let data: Value =
							serde_json::from_str(&imported.content).map_err(|_| missing())?;
						json!({"track_id": data["track_id"].as_str().ok_or_else(missing)?, "volume_db": -6})
					}
					_ => return Err(missing()),
				};
				call.arguments = args.to_string();
			}
			Ok(reply)
		})
	}
}

#[test]
fn mentioned_wav_is_imported_and_mixed_locally_in_one_undo_step() {
	let dir = tempfile::tempdir().unwrap();
	let requests = Arc::default();
	let mut state = editor(
		dir.path(),
		MixScript {
			script: ScriptedProvider::new([
				ScriptedTurn::tools(None, &[("import_audio", "{}")]),
				ScriptedTurn::tools(None, &[("set_channel", "{}")]),
				ScriptedTurn::text("Mixed the vocal."),
			]),
			requests: Arc::clone(&requests),
		},
	);
	let original = state.project().clone();
	let source = real_path(dir.path().join("Song").join(VOCAL)).unwrap();
	let bytes = fs::read(&source).unwrap();
	let mut assets = Assets::default();
	let deadline = Instant::now() + Duration::from_secs(5);
	let vocal = loop {
		if let Some(hit) = assets.search(&state, "@Lead Vocal").into_iter().next() {
			break hit;
		}
		assert!(Instant::now() < deadline, "missing WAV in project index");
		std::thread::sleep(Duration::from_millis(2));
	};
	assert!(assets.search(&state, "Private.wav").is_empty());
	assert_eq!(vocal.mention(), "@Lead Vocal.wav");
	let context = vocal.context(&state).unwrap();
	assert_eq!(
		serde_json::from_str::<Value>(&context).unwrap()["path"],
		VOCAL
	);
	let text = format!(
		"Import {} at beat 4 and set its level to -6 dB.",
		vocal.mention()
	);
	submit(&mut state, &text, &context);
	assert!(
		state.ai.items.iter().any(|row| matches!(row,
			ChatItem::Assistant { text, streaming: false } if text == "Mixed the vocal."
		)),
		"{:?}",
		state.ai.items
	);
	assert_eq!(state.document().history_labels().len(), 1);
	let mixed = state.project().clone();
	assert_eq!(mixed.tracks.len(), 1);
	let track = &mixed.tracks[0];
	assert_eq!(track.kind, TrackKind::Audio);
	assert_eq!(track.channel.volume_db, -6.);
	assert_eq!(track.clips.len(), 1);
	let clip = &track.clips[0];
	assert_eq!(clip.start, Tick::from_beats(4.));
	assert_eq!(clip.length, Tick::from_beats(1.));
	assert!(matches!(&clip.content, ClipContent::Audio { file, .. } if file == &source));

	state.undo();
	assert_eq!(state.project(), &original);
	assert!(!state.document().can_undo());
	state.redo();
	assert_eq!(
		state.project(),
		&mixed,
		"redo must preserve the exact track and clip IDs"
	);
	state.undo();
	assert_eq!(state.project(), &original);
	assert_eq!(fs::read(source).unwrap(), bytes);

	let requests = requests.lock().unwrap();
	assert_eq!(requests.len(), 3, "undo and redo must not rerun the model");
	let user = requests[0]["messages"][0]["content"].as_str().unwrap();
	let sent = cadenza_app::state::ai::assets::model_context(&context);
	assert!(user.contains(&text) && user.contains(&sent));
	assert!(!user.contains("_target_v1"));
	for request in &*requests {
		let payload = request.to_string();
		for forbidden in [
			"Private.wav",
			"data:audio",
			"UklGR",
			"QUFBQUFBQUFB",
			"AAAAAAAAAAAA",
		] {
			assert!(
				!payload.contains(forbidden),
				"unexpected {forbidden} in model input"
			);
		}
	}
}

#[test]
fn a_script_cannot_import_a_valid_wav_outside_the_project() {
	let dir = tempfile::tempdir().unwrap();
	let absolute = json!({"path": dir.path().join("Private.wav")}).to_string();
	let script = ScriptedProvider::new([
		ScriptedTurn::tools(
			None,
			&[
				("import_audio", r#"{"path":"../Private.wav"}"#),
				("import_audio", &absolute),
			],
		),
		ScriptedTurn::text("Choose a project file."),
	]);
	let mut state = editor(dir.path(), script);
	let original = state.project().clone();
	submit(&mut state, "Import my other recording.", "");
	let denied = state
		.ai
		.items
		.iter()
		.filter(|row| {
			matches!(row,
				ChatItem::Tool { name, ok: Some(false), .. } if name == "import_audio"
			)
		})
		.count();
	assert_eq!(denied, 2, "{:?}", state.ai.items);
	assert_eq!(state.project(), &original);
	assert!(!state.document().can_undo());
}
