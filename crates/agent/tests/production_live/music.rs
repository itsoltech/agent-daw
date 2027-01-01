use super::*;

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn music_preview_word_stress_then_apply_only_the_approved_velocities() {
	let mut live = Live::new();
	let beats = Tick::from_beats;
	let notes = [
		(60, 0.0, 0.375, 0.5),
		(64, 0.5, 0.75, 0.625),
		(62, 1.5, 0.25, 0.5625),
		(67, 2.0, 0.875, 0.6875),
		(64, 3.0, 0.5, 0.75),
	];
	let clip = Clip::midi("Phrase", beats(4.0), beats(4.0)).with_notes(notes.map(
		|(pitch, start, length, velocity)| Note::new(pitch, beats(start), beats(length), velocity),
	));
	let mut track = Track::new("Guide", TrackKind::Instrument);
	track.clips.push(clip);
	let mut before = Project::new("Word accents");
	before.tracks.push(track);
	live.start(before.clone());

	let preview = live
		.ask(
			"Preview how the English phrase “remember music” fits the five MIDI notes on Guide, \
		one syllable per note. Use natural word stress at 25% strength with no extra phrase \
		emphasis. Show me the proposed velocities for each syllable and wait for approval. \
		Leave the project unchanged.",
		)
		.await;
	assert!(!preview.edited);
	assert_eq!(preview.project, before);
	assert!(
		!preview
			.calls
			.iter()
			.any(|c| c.name == "map_stress" && c.args["apply"] == true)
	);
	let proposal = preview.result("map_stress");
	assert_eq!(proposal["applied"], false);
	assert_eq!(proposal["changed"], 0);
	assert_eq!(proposal["proposed_changes"], 5);
	let token = proposal["preview_id"]
		.as_str()
		.expect("missing preview confirmation");
	assert!(!token.is_empty());
	let rows = proposal["syllables"].as_array().unwrap();
	assert_eq!(rows.len(), 5);

	// All velocities and the requested strength are binary fractions. Check
	// the proposal independently before using the expected project for apply.
	let mut expected = before.clone();
	let ClipContent::Midi { notes, .. } = &mut expected.tracks[0].clips[0].content else {
		unreachable!()
	};
	let accents = [
		("re", false, 0.4375_f32),
		("mem", true, 0.71875),
		("ber", false, 0.4921875),
		("mu", true, 0.765625),
		("sic", false, 0.65625),
	];
	for ((row, note), (text, stressed, velocity)) in rows.iter().zip(notes).zip(accents) {
		assert_eq!(row["text"], text);
		assert_eq!(row["stressed"], stressed);
		assert_eq!(row["note_id"], json!(note.id));
		assert_eq!(row["velocity_before"], json!(note.velocity));
		assert_eq!(row["velocity_after"], json!(velocity));
		note.velocity = velocity;
	}

	let applied = live
		.ask(
			"I approve that preview. Apply exactly those five velocity changes to Guide now. \
		Keep every pitch, start time, duration and all other project settings unchanged.",
		)
		.await;
	assert!(applied.edited);
	let commits: Vec<_> = applied
		.calls
		.iter()
		.filter(|c| {
			c.name == "map_stress" && c.result.as_ref().is_some_and(|v| v["applied"] == true)
		})
		.collect();
	assert_eq!(commits.len(), 1);
	assert_eq!(commits[0].args["apply"], true);
	assert_eq!(commits[0].args["preview_id"], token);
	assert_eq!(commits[0].result.as_ref().unwrap()["changed"], 5);
	assert_eq!(applied.project, expected);
	live.check_undo(&before);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn music_identify_an_applied_dominant_and_its_resolution_without_editing() {
	let mut live = Live::new();
	let beats = Tick::from_beats;
	let clip = Clip::midi("Cadence", beats(0.0), beats(4.0))
		.with_notes([52, 56, 59, 62].map(|p| Note::new(p, beats(0.0), beats(2.0), 0.6)))
		.with_notes([57, 60, 64].map(|p| Note::new(p, beats(2.0), beats(2.0), 0.6)));
	let mut track = Track::new("Keys", TrackKind::Instrument);
	track.clips.push(clip);
	let mut before = Project::new("Harmonic motion");
	before.tracks.push(track);
	live.start(before.clone());

	let turn = live
		.ask(
			"Analyze the two existing chords on Keys in C major. What does the first chord \
		resolve to? Give both chord symbols in order, then explain the first chord's \
		function using Roman numerals. Leave the project untouched.",
		)
		.await;
	assert!(!turn.edited);
	assert_eq!(turn.project, before);
	let report = turn.result("analyze_harmony");
	assert_eq!(report["key"], "C major");
	let segments = report["segments"].as_array().unwrap();
	assert_eq!(segments.len(), 2);
	assert_eq!(segments[0]["chord"], "E7");
	assert_eq!(segments[0]["function"], "applied_dominant");
	assert_eq!(segments[0]["roman"], "V7/vi");
	assert_eq!(segments[0]["resolves_to"], "vi");
	assert_eq!(segments[1]["start_beat"], 2.0);
	assert_eq!(segments[1]["chord"], "Am");
	assert_eq!(segments[1]["roman"], "vi");
	assert_eq!(segments[1]["resolution_of"], "V7/vi");

	let answer = turn
		.reply
		.to_ascii_lowercase()
		.replace('⁷', "7")
		.replace("a minor", "am");
	let mut words = answer.split(|c: char| !c.is_ascii_alphanumeric());
	assert!(
		words.any(|w| w == "e7") && words.any(|w| w == "am"),
		"The reply must identify E7 resolving to Am"
	);
	assert!(
		answer.contains("v7/vi")
			|| answer.contains("secondary dominant")
			|| answer.contains("applied dominant"),
		"The reply must explain the applied function"
	);
}
