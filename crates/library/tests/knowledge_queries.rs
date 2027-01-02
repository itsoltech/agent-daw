//! Offline relevance checks for the embedded English music research.

use cadenza_library::knowledge::{GetArgs, Kind, SearchArgs, get, search};

fn top_three(query: &str, kind: Option<Kind>) -> Vec<String> {
	let response = search(SearchArgs {
		query: query.into(),
		kind,
		limit: Some(3),
	})
	.unwrap_or_else(|err| panic!("{query:?}: {err}"));
	let hits = response["results"].as_array().unwrap();
	assert!(hits.len() <= 3, "{query:?} exceeded the requested limit");
	hits.iter()
		.map(|hit| hit["id"].as_str().unwrap().to_owned())
		.collect()
}

#[test]
fn production_questions_surface_a_relevant_technique_or_decision_guide() {
	// A symptom may lead to a decision guide or a suitable first trial.
	let cases: &[(&str, &[&str])] = &[
		("kick bass sidechain pumping", &["T001"]),
		("sidechian", &["T001", "T002", "T010"]),
		("sibilant vocal", &["T019"]),
		("My vocals sound harsh and sibilant", &["T019"]),
		("bass is inaudible on phone speakers", &["T083"]),
		(
			"kick buried under a long sub-bass note",
			&["G001", "T004", "T001", "T002"],
		),
		("bass tail lasts too long after Note Off", &["T004"]),
		("dynamic EQ for kick and bass masking", &["T002"]),
		(
			"give rigid hi hats velocity accents without changing timing",
			&["G002", "T026"],
		),
		("16th note hi-hat swing", &["T024"]),
		("echo on the last word of the verse", &["T017"]),
		("harsh consonants after vocal compression", &["T019"]),
		("vocal reverb ducking between phrases", &["T081"]),
		(
			"make a repeated chorus motif less predictable",
			&["G004", "T033", "T034"],
		),
		("borrow a chord from the parallel minor", &["T036"]),
		(
			"how do I get smoother chord changes with voice leading?",
			&["T037"],
		),
		(
			"EDM drop loses energy after the build",
			&["G005", "T067", "T012", "T094"],
		),
		("bass disappears in mono", &["G019", "T073", "T074", "T075"]),
		("mix bus compressor pumping from sub bass", &["T065"]),
		("wide saw stack unison detune", &["T044"]),
		("open and closed hi-hat choke group", &["T057"]),
		("keep vibrato while correcting vocal pitch drift", &["T110"]),
	];
	let mut misses = Vec::new();
	for &(query, expected) in cases {
		let ids = top_three(query, None);
		if !ids.iter().any(|id| expected.contains(&id.as_str())) {
			misses.push(format!(
				"{query:?}: expected one of {expected:?}, got {ids:?}"
			));
		}
	}
	assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn vocal_arrangement_queries_find_the_guide_and_its_exercise() {
	for (query, guide, exercise) in [
		("monotonous rap verse", "G040", "P109"),
		("hip hop arrangement", "G040", "P109"),
		("rap vocal pocket", "G041", "P110"),
		("beat dropout before hook", "G042", "P111"),
		("call and response ad libs", "G043", "P112"),
		("second hook variation", "G044", "P113"),
		("reference energy contrast", "G045", "P114"),
	] {
		for (kind, expected) in [
			(None, guide),
			(Some(Kind::Guide), guide),
			(Some(Kind::Prompt), exercise),
		] {
			let hits = top_three(query, kind);
			assert!(
				hits.iter().any(|id| id == expected),
				"{query:?} {kind:?}: expected {expected}, got {hits:?}"
			);
		}
		let card = get(GetArgs {
			id: exercise.into(),
		})
		.unwrap();
		assert!(
			card["review"].as_str().unwrap().contains(guide),
			"{exercise}"
		);
		assert!(card.get("round").is_none());
	}
}

#[test]
fn filtered_search_leads_to_usable_examples_and_guidance() {
	for (kind, query, expected) in [
		(Kind::Prompt, "producer chat song sketch", "P108"),
		(Kind::Prompt, "bossa nova nylon guitar", "P010"),
		(Kind::Prompt, "dry female lead vocal", "P015"),
		(Kind::Guide, "stem separation and reconstruction", "G032"),
		(Kind::Plugin, "FM synth bells", "V002"),
	] {
		let ids = top_three(query, Some(kind));
		assert!(
			ids.iter().any(|id| id == expected),
			"{query:?}: expected {expected}, got {ids:?}"
		);
		let card = get(GetArgs {
			id: expected.into(),
		})
		.unwrap();
		assert_eq!(card["kind"], serde_json::json!(kind));
		assert!(
			card["body"]
				.as_str()
				.is_some_and(|body| !body.trim().is_empty()),
			"{expected}"
		);
	}
}

#[test]
fn sound_design_questions_pair_editable_controls_with_listening_tests() {
	for (query, guide, exercise, topic) in [
		("warm piano tape", "G046", "P115", "instrument_rack"),
		("drum designer ghost notes", "G047", "P116", "drum_designer"),
		("layer bass sub phase", "G048", "P117", "instrument_rack"),
		(
			"fm additive string resonator",
			"G049",
			"P118",
			"hybrid_synth",
		),
		("vintage wow flutter bit depth", "G050", "P119", "vintage"),
		(
			"rack sampler velocity split macro",
			"G051",
			"P120",
			"instrument_rack",
		),
		("mono legato glide", "G052", "P121", "hybrid_synth"),
		("live pocket snare rebound", "G053", "P122", "drum_designer"),
		(
			"felt upright sympathetic resonance",
			"G054",
			"P123",
			"hybrid_synth",
		),
		(
			"finger bass palm mute slide",
			"G055",
			"P124",
			"hybrid_synth",
		),
		(
			"organic drums velocity layers",
			"G056",
			"P125",
			"instrument_rack",
		),
		(
			"room keys electric piano",
			"G057",
			"P126",
			"instrument_rack",
		),
		("studio room shared return", "G058", "P127", "studio_room"),
		(
			"humanize pocket shared seed",
			"G059",
			"P128",
			"humanize_notes",
		),
		("virtual instruments live band", "G060", "P129", "G059"),
		("poly synth supersaw width", "G061", "P130", "poly_synth"),
		("poly synth mono legato", "G062", "P131", "poly_synth"),
		("wavetable morph", "G063", "P132", "osc1_position"),
		("drawn LFO curve", "G064", "P133", "set_modulators"),
		("arpeggiator pattern", "G065", "P134", "set_arpeggiator"),
		("volume shaper beat", "G066", "P135", "volume_shaper"),
		("volume shaper sidechain", "G067", "P136", "volume_shaper"),
	] {
		for (kind, expected) in [
			(None, guide),
			(Some(Kind::Guide), guide),
			(Some(Kind::Prompt), exercise),
		] {
			let hits = top_three(query, kind);
			assert_eq!(
				hits.first().map(String::as_str),
				Some(expected),
				"{query:?} {kind:?}: {hits:?}"
			);
		}
		for (id, field, term) in [(guide, "body", topic), (exercise, "review", guide)] {
			let entry = get(GetArgs { id: id.into() }).unwrap();
			assert!(entry[field].as_str().unwrap().contains(term), "{id}");
			assert!(entry.get("round").is_none());
		}
	}
}

#[test]
fn performance_queries_find_guides_by_symptom_or_control_name() {
	for (query, guide, exercise) in [
		("robotic repeated snare hits", "G053", "P122"),
		("piano key release noise", "G054", "P123"),
		("muted fingerstyle bass", "G055", "P124"),
		("drum_rebound", "G056", "P125"),
		("synth_key_off", "G057", "P126"),
		("intimate studio early reflections", "G058", "P127"),
		("pocket_drums", "G059", "P128"),
		("pocket_keys", "G059", "P128"),
		("pocket_bass", "G059", "P128"),
		("pocket_melody", "G059", "P128"),
		("stiff mechanical ensemble", "G060", "P129"),
		("unison_width", "G061", "P130"),
		("phase_spread", "G061", "P130"),
		("honey slide last key", "G062", "P131"),
		("osc1_table", "G063", "P132"),
		("triplet maw growl", "G064", "P133"),
		("arpeggio gate rests", "G065", "P134"),
		("four to the floor pump", "G066", "P135"),
		("missed double kick triggers", "G067", "P136"),
	] {
		let hits = top_three(query, Some(Kind::Guide));
		assert!(hits.iter().any(|id| id == guide), "{query:?}: {hits:?}");
		let card = get(GetArgs { id: guide.into() }).unwrap();
		let body = card["body"].as_str().unwrap();
		assert!(
			body.contains(exercise),
			"{guide} should point to {exercise}"
		);
		if query.contains('_') {
			// A partial word match can rank well even when the exact control is missing.
			assert!(body.contains(query), "{guide} should name {query}");
		}
	}
}
