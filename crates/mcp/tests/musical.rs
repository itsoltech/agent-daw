//! Synthetic stress and harmonic-function exercises. No audio files required.

use cadenza_core::{AudioNoteId, Tick};
use cadenza_mcp::tools::musical::{analyze_harmony, map_stress};
use cadenza_mcp::{McpError, Session};
use cadenza_model::{
	AudioNote, Clip, ClipContent, Note, NoteEdits, NoteSpan, Project, Track, TrackKind,
};
use serde_json::{Value, json};

fn beat(b: f64) -> Tick {
	Tick::from_beats(b)
}

fn session(clips: Vec<Clip>) -> Session {
	let mut project = Project::new("Exercise");
	project.tempo.set_point(Tick::ZERO, 120.0);
	for clip in clips {
		let mut track = Track::new(
			"Part",
			if clip.is_midi() {
				TrackKind::Instrument
			} else {
				TrackKind::Audio
			},
		);
		track.clips.push(clip);
		project.tracks.push(track);
	}
	let mut session = Session::new();
	session.reset(project.into(), None);
	session
}

fn melody(count: usize) -> Clip {
	Clip::midi("Guide", beat(4.0), beat(8.0)).with_notes(
		(0..count).map(|i| Note::new(60 + i as u8, beat(i as f64 * 0.5), beat(0.45), 0.64)),
	)
}

fn stress(session: &mut Session, input: &Value) -> Result<Value, McpError> {
	map_stress(session, serde_json::from_value(input.clone()).unwrap())
}

fn harmony(session: &Session, input: Value) -> Result<Value, McpError> {
	analyze_harmony(session, serde_json::from_value(input).unwrap())
}

#[test]
fn annotated_phrases_map_to_onsets_in_both_languages_without_writing() {
	let clip = melody(5);
	let mut s = session(vec![clip.clone()]);
	let initial = s.change_key();
	for (language, text, expected) in [
		(
			"en",
			"re-mem-ber to-night",
			[false, true, false, false, true],
		),
		("pl", "mu-zy-ka pły-nie", [true, false, false, true, false]),
	] {
		let v = stress(
			&mut s,
			&json!({"language":language,"clip_id":clip.id,"text":text}),
		)
		.unwrap();
		assert_eq!(v["applied"], false);
		assert_eq!(v["syllables"][0]["metrical_accent"], "downbeat");
		assert_eq!(v["syllables"][1]["metrical_accent"], "offbeat");
		for (i, accent) in expected.iter().enumerate() {
			let row = &v["syllables"][i];
			assert_eq!(row["stressed"], *accent);
			assert_eq!(row["note_id"], json!(clip.notes()[i].id));
			assert_eq!(row["beat"], 4.0 + i as f64 * 0.5);
			assert_eq!(row["velocity_after"].as_f64().unwrap() > 0.64, *accent);
		}
	}
	assert_eq!(s.change_key(), initial);
	assert_eq!(s.document().project().tracks[0].clips[0], clip);
}

#[test]
fn correction_needs_its_own_approval_and_applies_in_one_undo_step() {
	let clip = melody(3);
	let mut s = session(vec![clip.clone()]);
	let mut input = json!({"clip_id":clip.id,"language":"en","text":"re-cord",
		"note_ids":[clip.notes()[0].id,clip.notes()[2].id]});
	let first = stress(&mut s, &input).unwrap();
	input["overrides"] = json!([{"word":1,"stress":2}]);
	let corrected = stress(&mut s, &input).unwrap();
	assert_eq!(corrected["syllables"][1]["source"], "override");
	assert_eq!(corrected["syllables"][1]["stressed"], true);
	input["apply"] = json!(true);
	assert!(stress(&mut s, &input).is_err());
	input["preview_id"] = first["preview_id"].clone();
	assert!(stress(&mut s, &input).is_err());
	assert!(s.document().history_labels().is_empty());
	input["preview_id"] = corrected["preview_id"].clone();
	// Simulate a CLI restart by reloading the serialized project.
	let original = s.document().project().clone();
	let reloaded: Project =
		serde_json::from_slice(&serde_json::to_vec(&original).unwrap()).unwrap();
	s.reset(reloaded.into(), None);
	let done = stress(&mut s, &input).unwrap();
	assert_eq!(done["applied"], true);
	assert_eq!(done["changed"], 2);
	assert_eq!(s.document().history_labels(), ["Map syllable stress"]);
	let edited = s.document().project().tracks[0].clips[0].notes();
	assert!(edited[0].velocity < clip.notes()[0].velocity);
	assert_eq!(edited[1], clip.notes()[1]);
	assert!(edited[2].velocity > clip.notes()[2].velocity);
	assert!(stress(&mut s, &input).is_err());
	s.document_mut().undo().unwrap();
	assert_eq!(*s.document().project(), original);
}

#[test]
fn clip_data_protects_approval_even_if_the_session_revision_repeats() {
	let mut clip = melody(2);
	let mut s = session(vec![clip.clone()]);
	let mut input = json!({"clip_id":clip.id,"language":"en","text":"today"});
	let preview = stress(&mut s, &input).unwrap();
	input["apply"] = json!(true);
	input["preview_id"] = preview["preview_id"].clone();
	if let ClipContent::Midi { notes, .. } = &mut clip.content {
		notes[0].length = beat(0.375);
	}
	let mut other = session(vec![clip.clone()]);
	assert_eq!(other.change_key(), s.change_key());
	assert!(stress(&mut other, &input).is_err());
	assert_eq!(other.document().project().tracks[0].clips[0], clip);
}

#[test]
fn ambiguous_or_incomplete_alignment_never_offers_apply() {
	let chord = melody(1).with_notes([Note::new(67, Tick::ZERO, beat(1.0), 0.7)]);
	for clip in [melody(3), chord] {
		let mut s = session(vec![clip.clone()]);
		let mut input = json!({"language":"en","clip_id":clip.id,"text":"listen"});
		let report = stress(&mut s, &input).unwrap();
		assert!(report["preview_id"].is_null());
		assert!(!report["warnings"].as_array().unwrap().is_empty());
		input["apply"] = json!(true);
		assert!(stress(&mut s, &input).is_err());
		input["overrides"] = json!([{"word":1,"stress":3}]);
		assert!(stress(&mut s, &input).is_err());
		assert!(s.document().history_labels().is_empty());
	}
}

#[test]
fn harmony_combines_edited_transcription_and_midi_without_touching_either() {
	let backing = Clip::midi("Backing", beat(4.0), beat(4.0))
		.with_notes([52, 59, 62].map(|p| Note::new(p, beat(0.0), beat(2.0), 0.7)))
		.with_notes([57, 60, 64].map(|p| Note::new(p, beat(2.0), beat(2.0), 0.7)));
	let mut voice = Clip::audio("Voice", beat(4.0), beat(4.0), "");
	if let ClipContent::Audio {
		notes,
		offset_seconds,
		..
	} = &mut voice.content
	{
		*offset_seconds = 1.0;
		let mut n = AudioNote::new(AudioNoteId::new(), 1.5, 2.5, 55.0);
		n.pitch = Some(56.1);
		n.time = Some(NoteSpan {
			start: 1.0,
			end: 2.0,
		});
		*notes = Some(Box::new(NoteEdits {
			notes: vec![n],
			sibilants: vec![],
			sibilant_gain_db: 0.0,
			sensitivity: 1.0,
			user_splits: vec![],
			user_merges: vec![],
		}));
	}
	let input =
		json!({"clip_ids":[backing.id,voice.id],"key":"C major","start_beat":4.5,"end_beat":7.5});
	let s = session(vec![backing, voice]);
	let before = s.document().project().clone();
	let v = harmony(&s, input).unwrap();
	assert_eq!(v["transcribed_notes"], 1);
	let chords = v["segments"].as_array().unwrap();
	assert_eq!(chords.len(), 2);
	assert_eq!(chords[0]["start_beat"], 4.5);
	assert_eq!(chords[0]["end_beat"], 6.0);
	assert_eq!(chords[0]["chord"], "E7");
	assert_eq!(chords[0]["roman"], "V7/vi");
	assert_eq!(chords[0]["function"], "applied_dominant");
	assert_eq!(chords[0]["resolves_to"], "vi");
	assert_eq!(chords[1]["resolution_of"], "V7/vi");
	assert_eq!(chords[1]["chord"], "Am");
	assert_eq!(chords[1]["end_beat"], 7.5);
	assert_eq!(s.document().project(), &before);
	assert!(s.document().history_labels().is_empty());
}

#[test]
fn windows_cover_arpeggios_and_preserve_competing_readings() {
	let arpeggio = Clip::midi("Arpeggio", beat(2.0), beat(2.0)).with_notes(
		[60, 64, 67, 69]
			.into_iter()
			.enumerate()
			.map(|(i, p)| Note::new(p, beat(i as f64 * 0.5), beat(0.5), 0.7)),
	);
	let id = arpeggio.id;
	let s = session(vec![arpeggio]);
	let plain = harmony(&s, json!({"clip_id":id})).unwrap();
	assert_eq!(plain["key_source"], "inferred");
	assert_eq!(plain["segments"][0]["evidence"], "insufficient");
	let grouped = harmony(&s, json!({"clip_id":id,"key":"C major","window_beats":2.0})).unwrap();
	let chord = &grouped["segments"][0];
	assert_eq!(chord["chord"], "C6");
	assert_eq!(chord["alternatives"][0]["chord"], "Am7");
	assert_eq!(chord["ambiguous"], true);
	assert!(harmony(&s, json!({"clip_id":id,"window_beats":0.0})).is_err());
	assert!(harmony(&s, json!({"clip_ids":[id,id]})).is_err());
}

#[test]
fn audio_requires_existing_transcription() {
	let audio = Clip::audio("Unanalyzed", Tick::ZERO, beat(4.0), "");
	let id = audio.id;
	let s = session(vec![audio]);
	assert!(
		harmony(&s, json!({"clip_id":id}))
			.unwrap_err()
			.to_string()
			.contains("detect_audio_notes")
	);
	assert!(s.document().history_labels().is_empty());
}

#[tokio::test]
async fn agent_can_review_phrase_focus_and_query_harmony_then_approve() {
	let clip = melody(4);
	let id = clip.id;
	let shared = session(vec![clip]).into_shared();
	let before = shared.lock().unwrap().change_key();
	let server = cadenza_mcp::CadenzaServer::with_shared_session(shared.clone());
	let mut input = json!({
		"clip_id":id, "language":"en", "text":"today tonight", "focus_word":2
	});
	let preview = server
		.call_tool_json("map_stress", input.clone())
		.await
		.unwrap();
	let syllables = &preview["syllables"];
	assert_eq!(syllables[3]["focus"], true);
	assert!(
		syllables[3]["velocity_after"].as_f64().unwrap()
			> syllables[1]["velocity_after"].as_f64().unwrap()
	);
	let report = server
		.call_tool_json("analyze_harmony", json!({"clip_id":id,"key":"C major"}))
		.await
		.unwrap();
	assert_eq!(report["note_count"], 4);
	assert_eq!(shared.lock().unwrap().change_key(), before);
	input["apply"] = json!(true);
	input["preview_id"] = preview["preview_id"].clone();
	let result = server.call_tool_json("map_stress", input).await.unwrap();
	assert_eq!(result["applied"], true);
	assert_eq!(shared.lock().unwrap().document().history_labels().len(), 1);
}

#[test]
fn linked_copies_are_disclosed_and_bound_to_the_preview() {
	let mut first = melody(2);
	first.link = Some(cadenza_core::LinkId::new());
	let mut second = first.clone();
	second.id = cadenza_core::ClipId::new();
	second.start = beat(12.0);
	let mut input = json!({"clip_id":first.id,"text":"listen","language":"en"});
	let mut s = session(vec![first.clone(), second.clone()]);
	let preview = stress(&mut s, &input).unwrap();
	assert_eq!(preview["linked_clip_ids"], json!([second.id]));
	input["preview_id"] = preview["preview_id"].clone();
	input["apply"] = json!(true);
	second.id = cadenza_core::ClipId::new();
	let mut altered = session(vec![first, second]);
	assert!(stress(&mut altered, &input).is_err());
	assert_eq!(stress(&mut s, &input).unwrap()["applied"], true);
	let tracks = &s.document().project().tracks;
	assert_eq!(tracks[0].clips[0].notes(), tracks[1].clips[0].notes());
}
