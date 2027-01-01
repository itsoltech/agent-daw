use cadenza_core::{ClipId, Tick};
use cadenza_mcp::Session;
use cadenza_model::{Clip, Command, Device, Document, Note, Track, TrackKind};

use super::*;

fn request() -> AudioRequest {
	AudioRequest {
		id: 0,
		project: "Song".into(),
		source: "Master".into(),
		model: "Astra".into(),
		provider: "openai".into(),
		start_beat: 0.,
		end_beat: 4.,
		seconds: 2.,
	}
}

#[tokio::test]
async fn one_approval_cannot_authorize_another_call() {
	let access = AudioAccess::default();
	let cancel = CancelToken::new();
	let grant = async {
		let id = access.pending().unwrap().id;
		assert!(access.answer(id, true));
		assert!(!access.answer(id, true));
		id
	};
	let (first, id) = tokio::join!(biased;access.authorize(request(),&cancel),grant);
	assert!(first.is_ok());
	let revoke = async {
		assert_ne!(access.pending().unwrap().id, id);
		assert!(!access.answer(id, true));
		access.set_mode(AudioPermission::Block);
	};
	let (second, ()) = tokio::join!(biased;access.authorize(request(),&cancel),revoke);
	assert!(second.is_err());
	assert!(access.pending().is_none());
	assert!(access.authorize(request(), &cancel).await.is_err());
	access.set_mode(AudioPermission::AllowAll);
	assert_ne!(first, access.authorize(request(), &cancel).await);
}

fn song() -> Project {
	let mut song = Project::new("Duet");
	for pitch in [60, 67] {
		let mut track = Track::new("Keys", TrackKind::Instrument)
			.with_instrument(Device::builtin("poly_synth", "Synth"));
		for note in [pitch, pitch + 4] {
			track.clips.push(
				Clip::midi(format!("Note {note}"), Tick::ZERO, Tick::from_beats(2.))
					.with_notes([Note::new(note, Tick::ZERO, Tick::from_beats(1.), 0.6)]),
			);
		}
		song.tracks.push(track);
	}
	song
}

#[tokio::test]
async fn clip_and_selection_keep_only_the_approved_clips_even_when_they_overlap() {
	let song = song();
	let session = Session::new().into_shared();
	session
		.lock()
		.unwrap()
		.reset(Document::new(song.clone()), None);
	let a = song.tracks[0].clips[0].id;
	let b = song.tracks[1].clips[1].id;
	let mut context = AppContext {
		selected_clip_ids: vec![a, b],
		loop_beats: Some((0., 1.)),
		..Default::default()
	};
	let access = AudioAccess::default();
	access.set_mode(AudioPermission::AllowAll);
	let folder = tempfile::tempdir().unwrap();
	let policy = PathPolicy::new(folder.path(), "song.cdz", "song.wav").unwrap();
	let turn = Turn::new(session.clone(), &access, &context, &policy).unwrap();
	let stop = CancelToken::new();
	let single = turn
		.excerpt(
			CLIP,
			&json!({"clip_id":a,"start_beat":0.0,"end_beat":2.0}),
			"model",
			"provider",
			&stop,
		)
		.await
		.unwrap();
	let selection = turn
		.excerpt(SELECTION, &json!({}), "model", "provider", &stop)
		.await
		.unwrap();
	assert!(turn.valid(&selection, &stop));
	assert_eq!(selection.metadata["seconds"], 1.0);
	let mut expected = song.clone();
	expected.tracks[0].clips.truncate(1);
	expected.tracks[1].clips.remove(0);
	let expected_audio = |p: &Project| {
		url(render::audio(p, Tick::ZERO, Tick::from_beats(2.), None).unwrap()).unwrap()
	};
	assert!(selection.urls == [expected_audio(&expected)]);
	expected.tracks.truncate(1);
	assert!(single.urls == [expected_audio(&expected)]);
	assert_eq!(session.lock().unwrap().document().project(), &song);
	access.set_mode(AudioPermission::Block);
	assert!(!turn.valid(&selection, &stop));
	// One stale ID must abort the complete request, even with a valid loop.
	context.selected_clip_ids.push(ClipId::new());
	assert!(request::Request::new(SELECTION, &json!({}), &song, &song, &context, &policy).is_err());
}

#[tokio::test]
async fn comparison_validates_both_tempo_maps_and_rechecks_after_second_approval() {
	let mut song = song();
	song.tempo.set_point(Tick::ZERO, 60.);
	let session = Session::new().into_shared();
	session.lock().unwrap().reset(Document::new(song), None);
	let access = AudioAccess::default();
	let folder = tempfile::tempdir().unwrap();
	let policy = PathPolicy::new(folder.path(), "song.cdz", "song.wav").unwrap();
	let ctx = AppContext::default();
	let turn = Turn::new(session.clone(), &access, &ctx, &policy).unwrap();
	let tempo = |bpm| {
		session
			.lock()
			.unwrap()
			.document_mut()
			.execute(Command::SetTempo {
				tick: Tick::ZERO,
				bpm,
			})
			.unwrap()
	};
	tempo(120.);
	let stop = CancelToken::new();
	let long = json!({"start_beat":0,"end_beat":16});
	assert!(
		turn.excerpt(COMPARE, &long, "model", "provider", &stop)
			.await
			.is_err()
	);
	assert!(access.pending().is_none());
	let args = json!({"start_beat":0,"end_beat":2});
	let approve = async {
		let a = access.pending().unwrap();
		assert_eq!(a.seconds, 2.);
		assert!(access.answer(a.id, true));
		tokio::task::yield_now().await;
		let b = access.pending().unwrap();
		assert_eq!(b.seconds, 1.);
		tempo(150.);
		assert!(access.answer(b.id, true));
	};
	let (result, ()) =
		tokio::join!(biased;turn.excerpt(COMPARE, &args, "model", "provider", &stop),approve);
	assert!(matches!(result,Err(e) if e == CHANGED));
	assert!(access.pending().is_none());
	session
		.lock()
		.unwrap()
		.reset(Document::new(Project::new("Other")), None);
	assert!(
		matches!(turn.excerpt(NAME,&args,"model","provider",&stop).await, Err(e) if e==CHANGED)
	);
}

#[tokio::test]
async fn replacement_reference_does_not_inherit_the_original_grant() {
	let folder = tempfile::tempdir().unwrap();
	let path = folder.path().join("Reference.wav");
	std::fs::write(&path, render::encode(&[0.4; 32], &[-0.4; 32]).unwrap()).unwrap();
	let policy = PathPolicy::new(folder.path(), "song.cdz", "song.wav").unwrap();
	let access = AudioAccess::default();
	let ctx = AppContext::default();
	let turn = Turn::new(Session::new().into_shared(), &access, &ctx, &policy).unwrap();
	let stop = CancelToken::new();
	let args = json!({"path":"Reference.wav","start_beat":0,"end_beat":1});
	let replace = async {
		let prompt = access.pending().unwrap();
		std::fs::write(
			&path,
			render::encode(&[0.1; 22_050], &[0.2; 22_050]).unwrap(),
		)
		.unwrap();
		assert!(access.answer(prompt.id, true));
	};
	let (result, ()) =
		tokio::join!(biased;turn.excerpt(REFERENCE,&args,"model","provider",&stop),replace);
	assert!(matches!(result,Err(e) if e == "Reference file changed. Audio not sent."));
}
