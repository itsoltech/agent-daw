//! Native tool contract for editable sounds, including Rack sample zones.
use cadenza_mcp::{CadenzaServer, Session};
use serde_json::{Value, json};

async fn call(server: &CadenzaServer, tool: &str, args: Value) -> Value {
	server
		.call_tool_json(tool, args)
		.await
		.unwrap_or_else(|e| panic!("{tool}: {e}"))
}

#[tokio::test]
async fn playing_controls_are_editable_on_instruments_and_rack_layers() {
	let server = CadenzaServer::with_session(Session::new());
	for (device, layer, controls) in [
		(
			"drum_designer",
			"drum",
			&["hands", "position", "rebound"][..],
		),
		(
			"hybrid_synth",
			"synth",
			&[
				"sympathy",
				"action",
				"key_off",
				"pluck",
				"palm_mute",
				"slide",
			][..],
		),
	] {
		for (instrument, prefix) in [
			(device, String::new()),
			("instrument_rack", format!("{layer}_")),
		] {
			let mut params = json!({});
			for key in controls {
				let id = format!("{prefix}{key}");
				let page = call(
					&server,
					"get_device_info",
					json!({"device":instrument, "param_query":id}),
				)
				.await;
				let param = page["params"]
					.as_array()
					.unwrap()
					.iter()
					.find(|p| p["id"] == id)
					.unwrap();
				assert_eq!(param["default"], 0.);
				assert_eq!(param["min"], 0.);
				assert_eq!(param["max"], 100.);
				assert_eq!(param["stepped"], false);
				assert_eq!(param["automatable"], true);
				if !prefix.is_empty() {
					assert!(param["macro_target_code"].is_u64());
				}
				params[id] = json!(32.5);
			}
			let track = call(
				&server,
				"create_track",
				json!({
					"name":instrument,"kind":"instrument","instrument":{"device":instrument}
				}),
			)
			.await;
			call(
				&server,
				"set_device_params",
				json!({
					"track_id":track["track_id"],"device_id":track["instrument_device_id"],"params":params
				}),
			)
			.await;
			let project = call(&server, "get_project", json!({})).await;
			let last = project["tracks"].as_array().unwrap().last().unwrap();
			for (key, value) in params.as_object().unwrap() {
				assert_eq!(last["instrument"]["params"][key], *value);
			}
		}
	}
}

#[tokio::test]
async fn discover_map_and_edit_a_layer() {
	let dir = tempfile::tempdir().unwrap();
	let mut session = Session::new();
	session.set_preset_dir(dir.path().join("presets"));
	let server = CadenzaServer::with_session(session);
	let found = call(
		&server,
		"list_devices",
		json!({
			"query":"rack warm keys", "source":"builtin", "compact":true
		}),
	)
	.await;
	let rack = found["devices"]
		.as_array()
		.unwrap()
		.iter()
		.find(|d| d["id"] == "instrument_rack")
		.unwrap();
	assert!(
		rack["matching_presets"]
			.as_array()
			.unwrap()
			.contains(&json!("Warm Keys"))
	);
	assert!(rack.get("params").is_none());
	let detail = call(
		&server,
		"get_device_info",
		json!({
			"device":"instrument_rack","param_query":"ep_level"
		}),
	)
	.await;
	let code = detail["params"][0]["macro_target_code"].as_u64().unwrap();
	let sample = call(
		&server,
		"get_device_info",
		json!({
			"device":"instrument_rack","param_query":"sample_mode"
		}),
	)
	.await;
	assert_eq!(sample["params"][0]["stepped"], true);
	let track = call(
		&server,
		"create_track",
		json!({"kind":"instrument","name":"Verse",
		"instrument":{"device":"instrument_rack","preset":"Warm Keys"}}),
	)
	.await;
	let id = &track["track_id"];
	let device = &track["instrument_device_id"];
	let grid = call(
		&server,
		"write_drum_pattern",
		json!({"track_id":id,"start_beat":0,"bars":1,"lanes":{"kick":"X...x..."}}),
	)
	.await;
	assert!(grid["warnings"].to_string().contains("drum_mute"));
	call(&server, "undo", json!({})).await;
	let mut edit = json!({"track_id":id,"device_id":device,"params":{
		"ep_level":-20,"macro2_target":code,"macro2_min":-5,"macro2_max":8,"macro2":30
	}});
	call(&server, "set_device_params", edit.clone()).await;
	let key = || server.shared_session().lock().unwrap().change_key();
	let before = key();
	let mut next = 1;
	let gap = cadenza_dsp::instruments::instrument_rack::macro_targets()
		.find_map(|(n, _)| {
			let missing = (n != next).then_some(next);
			next = n + 1;
			missing
		})
		.unwrap();
	edit["params"]["ep_level"] = json!(-12);
	edit["params"]["macro2_target"] = json!(gap);
	let error = server
		.call_tool_json("set_device_params", edit)
		.await
		.unwrap_err();
	assert!(error.contains("macro_target_code"), "{error}");
	assert_eq!(key(), before);

	let path = dir.path().join("Attack C4.wav");
	let mut sample = hound::WavWriter::create(
		&path,
		hound::WavSpec {
			channels: 1,
			sample_rate: 44100,
			bits_per_sample: 16,
			sample_format: hound::SampleFormat::Int,
		},
	)
	.unwrap();
	for i in 0..4410 {
		sample
			.write_sample((8000.0 * (i as f32 * 0.037).sin()) as i16)
			.unwrap();
	}
	sample.finalize().unwrap();
	let loaded = call(
		&server,
		"load_sample",
		json!({
			"track_id":id,"device_id":device,"path":path,"keys":"C3-B5"
		}),
	)
	.await;
	let zone = loaded["zones"].as_array().unwrap().len() - 1;
	assert_eq!(loaded["zones"][zone]["keys"], "C3..B5");
	let mapping = call(
		&server,
		"set_zone",
		json!({
			"track_id":id,"zone":zone,"key_high":"C5","vel_low":0.55
		}),
	)
	.await;
	assert_eq!(mapping["zones"][zone]["keys"], "C3..C5");
	let before = key();
	for (tool, args) in [
		("set_zone", json!({"track_id":id,"zone":zone,"output":2})),
		(
			"load_sample",
			json!({"track_id":id,"path":path,"layer":true}),
		),
		(
			"load_sample",
			json!({"track_id":id,"path":path,"pad":"snare"}),
		),
		("set_pad", json!({"track_id":id,"pad":"kick","clear":true})),
	] {
		assert!(server.call_tool_json(tool, args).await.is_err());
	}
	assert_eq!(before, key());
	let shared = server.shared_session();
	let guard = shared.lock().unwrap();
	let rack = guard.document().project().tracks[0]
		.instrument
		.as_ref()
		.unwrap();
	assert_eq!(rack.zones[zone].vel_low, 0.55);
	assert_eq!(rack.params["ep_level"], -20.);
	assert_eq!(rack.params["macro2_target"], code as f32);
}

#[tokio::test]
async fn instrument_replacement_checks_identity_retains_notes_and_is_undoable() {
	let server = CadenzaServer::with_session(Session::new());
	let track = call(
		&server,
		"create_track",
		json!({"kind":"instrument","name":"Beat"}),
	)
	.await;
	let id = &track["track_id"];
	let drums = call(
		&server,
		"update_track",
		json!({
			"track_id":id, "instrument":{"device":"drum_designer","preset":"Warm Break"}
		}),
	)
	.await;
	let pattern = call(
		&server,
		"write_drum_pattern",
		json!({
			"track_id":id,"start_beat":0,"bars":1,
			"lanes":{"kick":"X...x...", "snare":"..x...X.", "90":"x......."}
		}),
	)
	.await;
	let warnings = pattern["warnings"].to_string();
	assert!(
		warnings.contains("90") && !warnings.contains("snare"),
		"{warnings}"
	);
	let mix = call(&server, "analyze_mix", json!({})).await;
	assert!(mix["master"]["peak_db"].as_f64().unwrap() > -40.);
	let mut swap = json!({"track_id":id,"name":"Bass",
		"instrument":{"device":"hybrid_synth","preset":"Phase Bass","params":{"glide":75}}
	});
	assert!(
		server
			.call_tool_json("update_track", swap.clone())
			.await
			.is_err()
	);
	swap["replace_device_id"] = drums["instrument_device_id"].clone();
	let synth = call(&server, "update_track", swap.clone()).await;
	assert_ne!(drums["instrument_device_id"], synth["instrument_device_id"]);
	assert!(server.call_tool_json("update_track", swap).await.is_err());
	let shared = server.shared_session();
	{
		let session = shared.lock().unwrap();
		let track = &session.document().project().tracks[0];
		assert_eq!(track.name, "Bass");
		assert_eq!(track.clips.len(), 1);
		assert_eq!(track.instrument.as_ref().unwrap().params["glide"], 75.);
	}
	call(&server, "undo", json!({})).await;
	let session = shared.lock().unwrap();
	let track = &session.document().project().tracks[0];
	assert_eq!(track.name, "Beat");
	assert_eq!(track.clips.len(), 1);
	assert_eq!(
		track.instrument.as_ref().unwrap().builtin_id(),
		Some("drum_designer")
	);
}
