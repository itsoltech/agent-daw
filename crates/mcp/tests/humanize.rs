//! The embedded producer and native MCP dispatch the same humanize_notes tool.
use cadenza_core::{ClipId, LinkId, Tick};
use cadenza_mcp::{CadenzaServer, Session, tools::clips};
use cadenza_model::{
	Clip, Device, Document, Freeze, Note, Project, Track, TrackKind,
	humanize::{Profile, Settings, plan},
};
use serde_json::json;

const TOOL: &str = "humanize_notes";

fn quartet() -> Project {
	let mut project = Project::new("Quartet");
	let beats = Tick::from_beats;
	for (name, pitches) in [
		("Kit", [36, 42, 38]),
		("Keys", [60, 64, 67]),
		("Bass", [36, 43, 41]),
		("Lead", [72, 74, 76]),
	] {
		let mut track = Track::new(name, TrackKind::Instrument);
		if name == "Kit" {
			track = track.with_instrument(Device::builtin("drum_designer", "Kit"));
		}
		let notes = pitches
			.into_iter()
			.enumerate()
			.map(|(i, pitch)| Note::new(pitch, beats(i as f64 * 0.5), beats(0.35), 0.7));
		track
			.clips
			.push(Clip::midi(name, Tick::ZERO, beats(4.)).with_notes(notes));
		project.tracks.push(track);
	}
	project
}

fn server(project: &Project) -> CadenzaServer {
	let mut session = Session::new();
	session.reset(Document::new(project.clone()), None);
	CadenzaServer::with_session(session)
}

#[tokio::test]
async fn one_seed_drives_all_profiles_from_the_original_performance() {
	let project = quartet();
	let server = server(&project);
	let schema = server
		.tool_definitions()
		.into_iter()
		.find(|t| t.name == TOOL)
		.unwrap()
		.input_schema;
	assert_eq!(schema["type"], "object");
	assert_eq!(schema["required"], json!(["seed"]));
	let mut expected = Document::new(project.clone());
	let mut parts = Vec::new();
	for (track, (profile, amount)) in project.tracks.iter().zip([
		(Profile::PocketDrums, 0.6),
		(Profile::PocketKeys, 0.55),
		(Profile::PocketBass, 0.45),
		(Profile::PocketMelody, 0.65),
	]) {
		assert!(schema.to_string().contains(profile.id()));
		let id = track.clips[0].id;
		parts.push(json!({"clip_id":id,"profile":profile,"amount":amount}));
		let settings = Settings {
			seed: 41,
			amount,
			..Settings::preset(profile)
		};
		let plan = plan(&project, id, &Default::default(), &settings).unwrap();
		expected.execute(plan.command(id).unwrap()).unwrap();
	}
	let shared = server.shared_session();
	for _ in 0..2 {
		server
			.call_tool_json(TOOL, json!({"parts":parts,"seed":41}))
			.await
			.unwrap();
		let mut session = shared.lock().unwrap();
		let doc = session.document_mut();
		assert_eq!(doc.project(), expected.project());
		assert_eq!(doc.history_labels().len(), 1);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &project);
		parts.reverse();
	}
}

#[tokio::test]
async fn invalid_parts_and_zero_strength_leave_no_history() {
	let mut project = quartet();
	let empty = Clip::midi("Empty", Tick::from_beats(4.), Tick::from_beats(4.));
	let empty_id = empty.id;
	project.tracks[0].clips.push(empty);
	let server = server(&project);
	let kit = project.tracks[0].clips[0].id;
	let keys = project.tracks[1].clips[0].id;
	let part = json!({"clip_id":kit,"profile":"pocket_drums","amount":0.5});
	for bad in [
		json!({"seed":41,"parts":[]}),
		json!({"seed":41,"parts":[part,part]}),
		json!({"seed":41,"parts":[part,{"clip_id":keys,"profile":"pocket_keys","amount":1.1}]}),
		json!({"seed":41,"parts":[part,{"clip_id":empty_id,"profile":"pocket_keys","amount":1}]}),
		json!({"seed":41,"parts":[part],"clip_id":keys}),
		json!({"seed":41,"clip_id":kit,"profile":"pocket_drums"}),
		json!({"seed":41,"clip_id":kit,"profile":"pocket_unknown","amount":0.5}),
		json!({"seed":41,"clip_id":kit,"profile":"pocket_drums","amount":0.5,"velocity":0.1}),
		json!({"seed":41,"clip_id":kit,"profile":"pocket_drums","amount":0.5,"note_ids":[]}),
	] {
		assert!(
			server.call_tool_json(TOOL, bad.clone()).await.is_err(),
			"{bad}"
		);
	}
	server
		.call_tool_json(
			TOOL,
			json!({"seed":41,"clip_id":keys,"profile":"pocket_keys","amount":0}),
		)
		.await
		.unwrap();
	let shared = server.shared_session();
	let guard = shared.lock().unwrap();
	assert_eq!(guard.document().project(), &project);
	assert!(guard.document().history_labels().is_empty());
}

#[tokio::test]
async fn linked_copies_require_explicit_scope_and_cannot_be_processed_twice() {
	let mut project = quartet();
	let kit = &mut project.tracks[0].clips[0];
	kit.link = Some(LinkId::new());
	let mut copy = kit.clone();
	copy.id = ClipId::new();
	let source = json!({"clip_id":kit.id,"profile":"pocket_drums","amount":0.5});
	let target = json!({"clip_id":copy.id,"profile":"pocket_keys","amount":0.4});
	project.tracks[1].clips[0] = copy;
	let live = server(&project);
	let mut request = source.clone();
	request["seed"] = json!(41);
	assert!(
		live.call_tool_json(TOOL, request.clone())
			.await
			.unwrap_err()
			.contains("linked")
	);
	let both = json!({"seed":41,"parts":[source,target],"include_linked":true});
	assert!(
		live.call_tool_json(TOOL, both)
			.await
			.unwrap_err()
			.contains("already targeted")
	);
	request["include_linked"] = json!(true);
	live.call_tool_json(TOOL, request.clone()).await.unwrap();
	let shared = live.shared_session();
	{
		let mut guard = shared.lock().unwrap();
		let doc = guard.document_mut();
		let tracks = &doc.project().tracks;
		assert_eq!(tracks[0].clips[0].notes(), tracks[1].clips[0].notes());
		assert_ne!(
			tracks[0].clips[0].notes(),
			project.tracks[0].clips[0].notes()
		);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &project);
	}
	project.tracks[1].freeze = Some(Box::new(Freeze {
		file: "frozen.wav".into(),
		source: None,
	}));
	assert!(
		server(&project)
			.call_tool_json(TOOL, request)
			.await
			.unwrap_err()
			.contains("unfreeze")
	);
}

#[tokio::test]
async fn simple_jitter_matches_the_original_helper() {
	let project = quartet();
	let server = server(&project);
	let mut expected = Session::new();
	expected.reset(Document::new(project.clone()), None);
	let clip_id = project.tracks[0].clips[0].id;
	clips::humanize_notes(
		&mut expected,
		clips::HumanizeNotesArgs {
			clip_id,
			timing_beats: 0.01,
			velocity: 0.03,
			seed: 41,
		},
	)
	.unwrap();
	let legacy = json!({"clip_id":clip_id,"timing_beats":0.01,"velocity":0.03,"seed":41});
	let result = server.call_tool_json(TOOL, legacy).await.unwrap();
	assert_eq!(result, json!({"ok":true}));
	assert_eq!(
		server.shared_session().lock().unwrap().document().project(),
		expected.document().project()
	);
}
