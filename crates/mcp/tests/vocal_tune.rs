//! Exercise the embedded agent's actual tool schema, argument decoding and undo history.

use cadenza_mcp::CadenzaServer;
use serde_json::json;

#[tokio::test]
async fn vocal_tune_applies_native_units_and_reuses_the_effect() {
	let server = CadenzaServer::new();
	let tool = server
		.tool_definitions()
		.into_iter()
		.find(|tool| tool.name == "set_vocal_tune")
		.unwrap();
	assert_eq!(tool.input_schema["required"], json!(["track_id"]));
	for field in ["amount_pct", "humanize_pct"] {
		let prop = &tool.input_schema["properties"][field];
		assert_eq!(prop["minimum"].as_f64(), Some(0.0));
		assert_eq!(prop["maximum"].as_f64(), Some(100.0));
	}

	let track = server
		.call_tool_json("create_track", json!({"name": "Lead", "kind": "audio"}))
		.await
		.unwrap();
	let id = &track["track_id"];
	let initial = server
		.call_tool_json("set_vocal_tune", json!({"track_id": id}))
		.await
		.unwrap();
	assert_eq!(initial["inserted"], true);
	assert_eq!(initial["changed"], true);
	assert_eq!(
		initial["params"],
		json!({"retune": 50.0, "humanize": 40.0, "amount": 100.0, "tolerance": 0.0})
	);

	let args = json!({
		"track_id": id, "style": "trap tune", "key": "Bb", "scale": "harmonic minor",
		"live": true, "retune_ms": 19.5, "amount_pct": 72.5, "humanize_pct": 33.0,
		"tolerance_cents": 12.0, "formant_semitones": -1.5
	});
	let edit = server
		.call_tool_json("set_vocal_tune", args.clone())
		.await
		.unwrap();
	assert_eq!(edit["track_id"], *id);
	assert_eq!(edit["device_id"], initial["device_id"]);
	assert_eq!(edit["inserted"], false);
	assert_eq!(edit["changed"], true);
	assert_eq!(
		edit["params"],
		json!({
			"key": 10.0, "scale": 3.0, "live": 1.0, "retune": 19.5, "amount": 72.5,
			"humanize": 33.0, "tolerance": 12.0, "formant": -1.5
		})
	);
	let shared = server.shared_session();
	let revision = shared.lock().unwrap().change_key();
	for request in [args, json!({"track_id": id})] {
		let same = server
			.call_tool_json("set_vocal_tune", request)
			.await
			.unwrap();
		assert_eq!(same["changed"], false);
		assert_eq!(same["params"], edit["params"]);
	}
	let mut session = shared.lock().unwrap();
	assert_eq!(session.change_key(), revision);
	let inserts = &session.document().project().tracks[0].channel.inserts;
	assert_eq!(inserts.len(), 1);
	assert_eq!(inserts[0].builtin_id(), Some("pitch_correct"));
	assert_eq!(json!(inserts[0].params), edit["params"]);
	session.document_mut().undo().unwrap();
	let restored = &session.document().project().tracks[0].channel.inserts[0];
	assert_eq!(json!(restored.params), initial["params"]);
	session.document_mut().undo().unwrap();
	assert!(
		session.document().project().tracks[0]
			.channel
			.inserts
			.is_empty()
	);
}

#[tokio::test]
async fn invalid_vocal_tune_arguments_leave_the_project_untouched() {
	let server = CadenzaServer::new();
	let track = server
		.call_tool_json("create_track", json!({"name": "Lead", "kind": "audio"}))
		.await
		.unwrap();
	let shared = server.shared_session();
	let revision = shared.lock().unwrap().change_key();
	for mut request in [
		json!({"style": "Octave Up"}),
		json!({"key": "G4"}),
		json!({"scale": "whole tone"}),
		json!({"live": "on"}),
		json!({"amount": 80}),
		json!({"retune_ms": -1}),
		json!({"amount_pct": 101}),
		json!({"humanize_pct": -1}),
		json!({"tolerance_cents": 51}),
		json!({"formant_semitones": 4.1}),
	] {
		request["track_id"] = track["track_id"].clone();
		assert!(
			server
				.call_tool_json("set_vocal_tune", request.clone())
				.await
				.is_err(),
			"{request}"
		);
	}
	assert_eq!(shared.lock().unwrap().change_key(), revision);
}
