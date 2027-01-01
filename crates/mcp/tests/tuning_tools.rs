//! NE-7b: the tuning engineer's tools on a synthetic take sung sharp in E Phrygian.

use std::path::Path;

use cadenza_core::ClipId;
use cadenza_mcp::Session;
use cadenza_mcp::convert::PitchInput;
use cadenza_mcp::tools::{audio, clips, tracks, tuning};
use cadenza_model::{ClipContent, NoteEdits, TrackKind};
use cadenza_notes::eval::synth::{self, Phrase, SynthNote, Vibrato, Vowel};

/// E F G A G F B E: E Phrygian, the singer 30 cents sharp, vibrato on the last note.
const MELODY: [(f64, f64); 8] = [
	(64.0, 0.5),
	(65.0, 0.4),
	(67.0, 0.5),
	(69.0, 0.6),
	(67.0, 0.4),
	(65.0, 0.4),
	(71.0, 0.6),
	(64.0, 1.0),
];
const SHARP: f64 = 30.0;

fn write_take(dir: &Path) -> std::path::PathBuf {
	let notes = MELODY
		.iter()
		.enumerate()
		.map(|(i, &(p, d))| SynthNote {
			detune_cents: SHARP + if i % 2 == 0 { 6.0 } else { -6.0 },
			vibrato: (i == MELODY.len() - 1).then_some(Vibrato {
				rate_hz: 5.5,
				depth_cents: 40.0,
				delay: 0.2,
			}),
			..SynthNote::new(p, d).rest(0.2)
		})
		.collect();
	let rendered = synth::render(&Phrase {
		notes,
		vowel: Vowel::A,
		sample_rate: 44_100,
		snr_db: None,
		reverb: None,
		seed: 7,
	});
	let path = dir.join("take.wav");
	let spec = hound::WavSpec {
		channels: 1,
		sample_rate: 44_100,
		bits_per_sample: 32,
		sample_format: hound::SampleFormat::Float,
	};
	let mut w = hound::WavWriter::create(&path, spec).unwrap();
	for s in &rendered.samples {
		w.write_sample(*s).unwrap();
	}
	w.finalize().unwrap();
	path
}

fn setup(dir: &Path) -> (Session, ClipId) {
	let mut session = Session::new();
	let path = write_take(dir);
	let clip = audio::import_audio(
		&mut session,
		audio::ImportAudioArgs {
			path: path.display().to_string(),
			track_id: None,
			at_beats: Some(4.0),
			name: Some("Vox".into()),
			gain_db: None,
		},
	)
	.unwrap()
	.clip_id;
	(session, clip)
}

fn notes_of(session: &Session, clip: ClipId) -> NoteEdits {
	let (_, c) = session.document().project().find_clip(clip).unwrap();
	match &c.content {
		ClipContent::Audio { notes: Some(n), .. } => (**n).clone(),
		_ => panic!("no notes"),
	}
}

fn detect(session: &mut Session, clip: ClipId) -> tuning::DetectAudioNotesOutput {
	tuning::detect_audio_notes(
		session,
		tuning::DetectAudioNotesArgs {
			clip_id: clip,
			sensitivity: None,
		},
	)
	.unwrap()
}

fn analyze(session: &Session, clip: ClipId, targets: tuning::TargetArgs) -> tuning::VocalReport {
	tuning::analyze_vocal(
		session,
		tuning::AnalyzeVocalArgs {
			clip_id: clip,
			targets,
		},
	)
	.unwrap()
}

fn tune(clip: ClipId) -> tuning::TuneAudioNotesArgs {
	tuning::TuneAudioNotesArgs {
		clip_id: clip,
		notes: None,
		targets: tuning::TargetArgs::default(),
		overrides: Vec::new(),
		center_pct: None,
		drift_pct: None,
		vibrato_pct: None,
		threshold_cents: None,
	}
}

#[test]
fn the_engineer_reads_the_scale_and_tunes_the_offset_out_keeping_the_vibrato() {
	let dir = tempfile::tempdir().unwrap();
	let (mut session, clip) = setup(dir.path());
	let err = tuning::analyze_vocal(
		&session,
		tuning::AnalyzeVocalArgs {
			clip_id: clip,
			targets: tuning::TargetArgs::default(),
		},
	)
	.unwrap_err()
	.to_string();
	assert!(err.contains("detect_audio_notes"), "{err}");

	let found = detect(&mut session, clip);
	assert_eq!(found.notes, MELODY.len());
	assert!(!found.again);
	assert_eq!(
		*session.document().history_labels().last().unwrap(),
		"Detect notes"
	);

	let report = analyze(&session, clip, tuning::TargetArgs::default());
	assert_eq!(report.scale.as_deref(), Some("E phrygian"), "{report:?}");
	assert!((20.0..=40.0).contains(&report.offset_cents), "{report:?}");
	assert!(report.sung_error_cents > 20.0, "{report:?}");
	assert_eq!(report.on_target, 0);
	assert_eq!(report.range, "E4-B4");

	let listed = tuning::get_audio_notes(
		&session,
		tuning::GetAudioNotesArgs {
			clip_id: clip,
			start_beat: None,
			end_beat: None,
			limit: Some(3),
			targets: tuning::TargetArgs::default(),
		},
	)
	.unwrap();
	assert_eq!(listed.total, MELODY.len());
	assert_eq!(listed.notes.len(), 3);
	assert_eq!(listed.more, MELODY.len() - 3);
	assert_eq!(listed.notes[1].target, "F4");
	assert!(
		listed.notes[0].beat >= 4.0,
		"song beats: {:?}",
		listed.notes[0]
	);

	let tuned = tuning::tune_audio_notes(&mut session, tune(clip)).unwrap();
	assert_eq!(tuned.changed, MELODY.len());
	assert!(tuned.error_after_cents < 1.0, "{tuned:?}");
	assert_eq!(tuned.undo_label.as_deref(), Some("Tune notes"));
	let edits = notes_of(&session, clip);
	for (n, &(p, _)) in edits.notes.iter().zip(&MELODY) {
		assert!((n.result_pitch() - p).abs() < 1e-6, "{n:?}");
		assert_eq!(n.modulation, 1.0, "the vibrato stays");
	}
	let after = analyze(&session, clip, tuning::TargetArgs::default());
	assert_eq!(after.on_target, MELODY.len());
	assert!(after.now_error_cents < 1.0);
	assert_eq!(after.edited, MELODY.len());

	// Nothing left to do: no undo step.
	let again = tuning::tune_audio_notes(&mut session, tune(clip)).unwrap();
	assert_eq!(again.changed, 0);
	assert!(again.undo_label.is_none());
}

#[test]
fn overrides_hand_edits_splits_merges_and_a_reference_melody() {
	let dir = tempfile::tempdir().unwrap();
	let (mut session, clip) = setup(dir.path());
	detect(&mut session, clip);

	// The engineer decides note 2 is an F#, keeps 60 % of the vibrato, tunes at 80 %.
	let tuned = tuning::tune_audio_notes(
		&mut session,
		tuning::TuneAudioNotesArgs {
			overrides: vec![tuning::ToneOverride {
				note: 2,
				pitch: PitchInput(66),
			}],
			center_pct: Some(80.0),
			vibrato_pct: Some(60.0),
			notes: Some(vec![2, 8]),
			..tune(clip)
		},
	)
	.unwrap();
	assert_eq!(tuned.notes_considered, 2);
	let edits = notes_of(&session, clip);
	let two = &edits.notes[1];
	let expected = two.center + 0.8 * (66.0 - two.center);
	assert!((two.result_pitch() - expected).abs() < 1e-6, "{two:?}");
	assert!((edits.notes[7].modulation - 0.6).abs() < 1e-6);
	assert!(edits.notes[0].pitch.is_none(), "not in `notes`");

	let edited = tuning::edit_audio_notes(
		&mut session,
		tuning::EditAudioNotesArgs {
			clip_id: clip,
			edits: vec![
				tuning::NoteEditArgs {
					note: 1,
					pitch: Some(PitchInput(64)),
					cents: Some(-10.0),
					drift_pct: None,
					vibrato_pct: None,
					formant_cents: None,
					gain_db: Some(-3.0),
					blend_ms: Some(40.0),
					as_sung: false,
				},
				tuning::NoteEditArgs {
					note: 2,
					pitch: None,
					cents: None,
					drift_pct: None,
					vibrato_pct: None,
					formant_cents: None,
					gain_db: None,
					blend_ms: None,
					as_sung: true,
				},
			],
		},
	)
	.unwrap();
	assert_eq!(edited.changed, 2);
	let edits = notes_of(&session, clip);
	assert!((edits.notes[0].result_pitch() - 63.9).abs() < 1e-6);
	assert_eq!(edits.notes[0].gain_db, -3.0);
	assert_eq!(edits.notes[0].blend_ms, 40.0);
	assert!(edits.notes[1].pitch.is_none());
	let bad = tuning::edit_audio_notes(
		&mut session,
		tuning::EditAudioNotesArgs {
			clip_id: clip,
			edits: vec![tuning::NoteEditArgs {
				note: 42,
				pitch: None,
				cents: Some(5.0),
				drift_pct: None,
				vibrato_pct: None,
				formant_cents: None,
				gain_db: None,
				blend_ms: Some(900.0),
				as_sung: false,
			}],
		},
	)
	.unwrap_err()
	.to_string();
	assert!(bad.contains("numbered 1..8"), "{bad}");

	// Split the long last note in two, then join it back.
	let last = &edits.notes[7];
	let project = session.document().project();
	let vocal = tuning::VocalClip::find(project, clip).unwrap();
	let mid = vocal.beat(project, 0.5 * (last.start + last.end));
	let split = tuning::split_audio_note(
		&mut session,
		tuning::SplitAudioNoteArgs {
			clip_id: clip,
			note: 8,
			at_beat: mid,
		},
	)
	.unwrap();
	assert_eq!(split.notes, 9);
	assert!(!split.around.is_empty());
	let merged = tuning::merge_audio_notes(
		&mut session,
		tuning::MergeAudioNotesArgs {
			clip_id: clip,
			note: 8,
		},
	)
	.unwrap();
	assert_eq!(merged.notes, 8);
	let edits = notes_of(&session, clip);
	assert_eq!(edits.notes[0].gain_db, -3.0, "reshaping keeps the edits");

	// A MIDI melody says the 4th note is a G#, not the A sung.
	let track = tracks::create_track(
		&mut session,
		tracks::CreateTrackArgs {
			name: "Melody".into(),
			kind: TrackKind::Instrument,
			instrument: None,
			color: None,
			output: None,
		},
	)
	.unwrap()
	.track_id;
	let project = session.document().project();
	let vocal = tuning::VocalClip::find(project, clip).unwrap();
	let notes: Vec<clips::NoteInput> = edits
		.notes
		.iter()
		.zip(&MELODY)
		.enumerate()
		.map(|(i, (n, &(p, _)))| clips::NoteInput {
			pitch: PitchInput(if i == 3 { 56 } else { p as u8 - 12 }),
			start: vocal.beat(project, n.start) - 4.0,
			length: vocal.beat(project, n.end) - vocal.beat(project, n.start),
			velocity: None,
			bend: None,
			pressure: None,
			timbre: None,
		})
		.collect();
	let reference = clips::add_midi_clip(
		&mut session,
		clips::AddMidiClipArgs {
			track_id: track,
			start_beat: 4.0,
			length_beats: 16.0,
			name: Some("Melody".into()),
			notes,
		},
	)
	.unwrap()
	.clip_id;
	let report = analyze(
		&session,
		clip,
		tuning::TargetArgs {
			reference_clip_id: Some(reference),
			..tuning::TargetArgs::default()
		},
	);
	assert!(
		report.targets_from.starts_with("reference 'Melody'"),
		"{report:?}"
	);
	let listed = tuning::get_audio_notes(
		&session,
		tuning::GetAudioNotesArgs {
			clip_id: clip,
			start_beat: None,
			end_beat: None,
			limit: None,
			targets: tuning::TargetArgs {
				reference_clip_id: Some(reference),
				..tuning::TargetArgs::default()
			},
		},
	)
	.unwrap();
	assert_eq!(listed.notes[3].target, "G#4", "octave of the singer");
	assert_eq!(listed.notes[3].reason, "reference");
	assert_eq!(listed.notes[0].target, "E4");

	// A detection again keeps the edits.
	let again = detect(&mut session, clip);
	assert!(again.again);
	assert!(again.edited_kept >= 1);
	assert_eq!(notes_of(&session, clip).notes[0].gain_db, -3.0);
}

#[test]
fn cached_agent_and_fresh_editor_analysis_measure_the_same_cut() {
	use cadenza_core::AudioNoteId;
	let dir = tempfile::tempdir().unwrap();
	let file = write_take(dir.path());
	let fresh = tuning::analyze_file(&file, dir.path()).unwrap();
	let cached = tuning::analyze_file(&file, dir.path()).unwrap();
	let edits = cadenza_notes::clip::detect(&fresh, 1.0, None, &mut AudioNoteId::new);
	let last = edits.notes.last().unwrap();
	let id = AudioNoteId::new();
	let split = |a| {
		cadenza_notes::clip::split(
			a,
			&edits,
			last.id,
			(last.start + last.end) * 0.5,
			&mut || id,
		)
		.unwrap()
	};
	assert_eq!(split(&fresh), split(&cached));
}

// Exercise the same JSON boundary used by the app's agent.
#[tokio::test]
async fn moving_a_fragment_is_local_atomic_and_invalidates_old_note_numbers() {
	use serde_json::json;
	let dir = tempfile::tempdir().unwrap();
	let (mut s, clip) = setup(dir.path());
	detect(&mut s, clip);
	let before = notes_of(&s, clip);
	let shared = s.into_shared();
	let server = cadenza_mcp::CadenzaServer::with_shared_session(shared.clone());
	let list = || server.call_tool_json("get_audio_notes", json!({"clip_id":clip}));
	let version = list().await.unwrap()["notes_version"].clone();
	let original = shared.lock().unwrap().change_key();
	let call = |mut args: serde_json::Value| {
		args["clip_id"] = json!(clip);
		server.call_tool_json("move_audio_notes", args)
	};
	for args in [
		json!({"notes":[],"pitch":"A4"}),
		json!({"notes":[1,1],"steps":1}),
		json!({"notes":[1,9],"semitones":2}),
		json!({"notes":[2],"pitch":"C4","steps":1}),
		json!({"notes":[2],"key":"A minor","semitones":1}),
		json!({"notes":[3],"time_ms":450}),
		json!({"notes":[3],"steps":100}),
		json!({"notes":[8],"from_pct":98.9,"pitch":"C4"}),
		json!({"notes":[1,2],"from_pct":50,"pitch":"C4"}),
		json!({"notes":[8],"from_pct":50,"to_pct":49,"pitch":"C4"}),
		json!({"notes":[8],"from_pct":50,"pitch":"C8"}),
		json!({"notes":[2],"time_ms":10,"pitcch":"A4"}),
	] {
		assert!(call(args.clone()).await.is_err(), "{args}");
	}
	let unchanged = call(json!({"notes":[8],"from_pct":50,"semitones":0}))
		.await
		.unwrap();
	assert_eq!(unchanged["changed"], 0);
	assert_eq!(unchanged["splits"], 0);
	assert_eq!(shared.lock().unwrap().change_key(), original);
	let args = json!({"notes":[8],"notes_version":version,"from_pct":25,"to_pct":75,"pitch":"G4","blend_ms":18});
	let result = call(args.clone()).await.unwrap();
	assert_eq!(result["changed"], 1);
	assert_eq!(result["splits"], 2);
	let after = list().await.unwrap();
	assert_eq!(result["notes_version"], after["notes_version"]);
	assert_ne!(version, after["notes_version"]);
	assert_eq!(after["notes"][8]["now"], "G4 +0 c");
	assert!(
		call(args)
			.await
			.unwrap_err()
			.contains("stale notes_version")
	);
	let mut guard = shared.lock().unwrap();
	let current = notes_of(&guard, clip);
	assert_eq!(current.notes.len(), 10);
	assert_eq!(current.notes[..7], before.notes[..7]);
	assert!(current.notes[7].pitch.is_none() && current.notes[9].pitch.is_none());
	assert_eq!(current.notes[8].blend_ms, 18.0);
	assert_eq!(guard.document_mut().undo().unwrap(), "Move audio notes");
	assert_eq!(notes_of(&guard, clip), before);
	guard.document_mut().redo().unwrap();
	assert_eq!(notes_of(&guard, clip), current);
}

#[test]
fn moving_by_scale_degrees_and_timing_uses_the_current_heard_note() {
	use serde_json::json;
	let dir = tempfile::tempdir().unwrap();
	let (mut s, clip) = setup(dir.path());
	detect(&mut s, clip);
	let before = notes_of(&s, clip);
	let args = |mut payload: serde_json::Value| {
		payload["clip_id"] = json!(clip);
		serde_json::from_value(payload).unwrap()
	};
	let result = tuning::move_audio_notes(
		&mut s,
		args(json!({
			"notes":[3,1],"steps":1,"key":"C major","time_ms":50
		})),
	)
	.unwrap();
	assert_eq!(result.changed, 2);
	let moved = notes_of(&s, clip);
	assert_eq!(moved.notes[0].pitch, Some(65.0));
	assert_eq!(moved.notes[1], before.notes[1]);
	assert_eq!(moved.notes[2].pitch, Some(69.0));
	let first = &moved.notes[0];
	let (a, b) = first.output_span();
	assert!((a - first.start - 0.05).abs() < 1e-8);
	let project = s.document().project();
	let vocal = tuning::VocalClip::find(project, clip).unwrap();
	let mid = vocal.beat(project, 0.5 * (a + b));
	let listed =
		tuning::get_audio_notes(&s, serde_json::from_value(json!({"clip_id":clip})).unwrap())
			.unwrap();
	assert_eq!(listed.notes[0].beat, vocal.beat(project, a));
	tuning::split_audio_note(
		&mut s,
		tuning::SplitAudioNoteArgs {
			clip_id: clip,
			note: 1,
			at_beat: mid,
		},
	)
	.unwrap();
	let cut = notes_of(&s, clip);
	assert!((cut.notes[0].output_span().1 - 0.5 * (a + b)).abs() < 0.005);
	assert_eq!(cut.notes[1].output_span().1, b);
	assert_eq!(cut.notes[2..], moved.notes[1..]);
	tuning::move_audio_notes(&mut s, args(json!({"notes":[4],"semitones":-1.25}))).unwrap();
	assert_eq!(notes_of(&s, clip).notes[3].pitch, Some(67.75));
}

#[test]
fn trimmed_and_frozen_takes_cannot_be_edited_by_invisible_note_number() {
	use serde_json::json;
	let dir = tempfile::tempdir().unwrap();
	let (mut s, clip) = setup(dir.path());
	detect(&mut s, clip);
	let before = notes_of(&s, clip);
	let mut project = s.document().project().clone();
	let last = &before.notes[7];
	let offset = last.start + 0.2;
	if let ClipContent::Audio { offset_seconds, .. } = &mut project.tracks[0].clips[0].content {
		*offset_seconds = offset;
	}
	s.reset(cadenza_model::Document::new(project.clone()), None);
	let args = |id| {
		serde_json::from_value(json!({"clip_id":clip,"notes":[id],"pitch":"A4","from_pct":50}))
			.unwrap()
	};
	assert!(tuning::move_audio_notes(&mut s, args(1)).is_err());
	assert!(
		tuning::tune_audio_notes(
			&mut s,
			tuning::TuneAudioNotesArgs {
				notes: Some(vec![]),
				..tune(clip)
			}
		)
		.is_err()
	);
	tuning::move_audio_notes(&mut s, args(8)).unwrap();
	let cut = notes_of(&s, clip);
	assert!((cut.notes[8].start - (offset + last.end) / 2.0).abs() < 1e-8);
	assert_eq!(cut.notes[8].pitch, Some(69.0));
	assert_eq!(cut.notes[0..7], before.notes[..7]);
	project.tracks[0].freeze = Some(Box::new(cadenza_model::Freeze {
		file: "frozen.wav".into(),
		source: None,
	}));
	s.reset(cadenza_model::Document::new(project), None);
	assert!(
		tuning::move_audio_notes(&mut s, args(8))
			.unwrap_err()
			.to_string()
			.contains("unfreeze")
	);
	assert_eq!(notes_of(&s, clip), before);
}
