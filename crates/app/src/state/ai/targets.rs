//! Resolve tool targets while their names still exist, before the worker dispatches the edit.

use std::collections::HashMap;

use cadenza_core::{ClipId, DeviceId, ParamAddress, ParamTarget, Tick, TrackId};
use cadenza_mcp::SharedSession;
use serde::Deserialize;
use serde::de::IgnoredAny;

// Deserialize just the references. In particular serde skips notes, controller events,
// plugin parameters and automation points without building a second JSON tree.
#[derive(Deserialize)]
struct Args {
	track_id: Option<TrackId>,
	clip_id: Option<ClipId>,
	device_id: Option<DeviceId>,
	send_id: Option<DeviceId>,
	address: Option<ParamAddress>,
	folder_id: Option<TrackId>,
	#[serde(alias = "bus_id")]
	bus_track_id: Option<TrackId>,
	output: Option<Output>,
	#[serde(alias = "sidechain_track_id")]
	source_track_id: Option<TrackId>,
	reference_track_id: Option<TrackId>,
	reference_clip_id: Option<ClipId>,
	beat: Option<f64>,
	name: Option<IgnoredAny>,
	#[serde(default)]
	track_ids: Vec<TrackId>,
	#[serde(default, alias = "routes")]
	moves: Vec<Move>,
}

#[derive(Deserialize)]
struct Move {
	track_id: Option<TrackId>,
	#[serde(alias = "bus_track_id")]
	bus_id: Option<TrackId>,
}

// create_track takes a bus ID, set_channel takes {"bus": id} or "master",
// and sampler pads use an unrelated numeric output.
#[derive(Deserialize)]
#[serde(untagged)]
enum Output {
	Track(TrackId),
	Channel { bus: TrackId },
	Other(IgnoredAny),
}

pub(super) fn capture(session: &SharedSession, args: &str) -> Vec<(String, String)> {
	if !args.trim_start().starts_with('{') {
		return Vec::new();
	}
	let Ok(mut args) = serde_json::from_str::<Args>(args) else {
		return Vec::new();
	};
	if let Some(address) = args.address {
		args.track_id = address.track;
		match address.target {
			ParamTarget::Device { device, .. } => args.device_id = Some(device),
			ParamTarget::Send { send } => args.send_id = Some(send),
			ParamTarget::Volume | ParamTarget::Pan => {}
		}
	}

	// Deduplicate batch edits before taking the lock. Display in project order.
	let mut batch = HashMap::new();
	for id in args.track_ids {
		batch.insert(id, "Track");
	}
	for item in args.moves {
		if let Some(id) = item.track_id {
			batch.entry(id).or_insert("Track");
		}
		if let Some(id) = item.bus_id {
			batch.insert(id, "Bus");
		}
	}

	let Ok(session) = session.try_lock() else {
		return Vec::new();
	};
	let project = session.document().project();
	let mut names = Vec::new();
	let mut add = |key: &str, name: &str| names.push((key.to_owned(), name.to_owned()));
	let track = args.track_id.and_then(|id| project.track(id));
	if let Some((owner, clip)) = args.clip_id.and_then(|id| project.find_clip(id)) {
		add("Track", &owner.name);
		add("Clip", &clip.name);
		// Moving, duplicating or converting a clip can specify a different track.
		if let Some(dest) = track.filter(|t| t.id != owner.id) {
			add("Target", &dest.name);
		}
	} else if let Some(track) = track {
		add("Track", &track.name);
	}
	if let Some(device) = args
		.device_id
		.and_then(|id| project.device(args.track_id, id))
	{
		add("Device", &device.name);
	}
	// A send has no name of its own. Identify it by the receiving bus.
	let bus = match args.output {
		Some(Output::Track(bus) | Output::Channel { bus }) => Some(bus),
		_ => args.bus_track_id.or_else(|| {
			let send = args.send_id?;
			Some(track?.channel.sends.iter().find(|s| s.id == send)?.target)
		}),
	};
	for (key, id) in [
		("Bus", bus),
		("Folder", args.folder_id),
		("Input", args.source_track_id),
		("Reference", args.reference_track_id),
	] {
		if let Some(track) = id.and_then(|id| project.track(id)) {
			add(key, &track.name);
		}
	}
	if let Some((_, clip)) = args.reference_clip_id.and_then(|id| project.find_clip(id)) {
		add("Reference", &clip.name);
	}
	// remove_marker takes just a beat. add_marker also supplies a new name.
	if let (Some(beat), None) = (args.beat, args.name)
		&& let Ok(i) = project
			.markers
			.binary_search_by_key(&Tick::from_beats(beat), |m| m.tick)
	{
		add("Markers", &project.markers[i].name);
	}
	if !batch.is_empty() {
		for track in &project.tracks {
			if let Some(key) = batch.get(&track.id) {
				add(key, &track.name);
			}
		}
	}
	drop(session);
	names.retain(|(_, name)| displayable(name));
	names
}

// Imported project names can themselves contain paths, structured data or IDs.
fn displayable(name: &str) -> bool {
	!name.trim().is_empty()
		&& !name.contains(['/', '\\', ':', '{', '}', '[', ']', '"'])
		&& !name.chars().any(char::is_control)
		&& !name.char_indices().any(|(i, _)| {
			[32, 36].into_iter().any(|len| {
				name.get(i..i + len)
					.is_some_and(|s| s.parse::<TrackId>().is_ok())
			})
		})
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_mcp::Session;
	use cadenza_model::{Clip, Command, Device, Document, Marker, Project, Send, Track, TrackKind};
	use serde_json::json;

	fn session(project: Project) -> SharedSession {
		let mut session = Session::new();
		session.reset(Document::new(project), None);
		session.into_shared()
	}

	#[test]
	fn keeps_original_names_after_deletion() {
		let mut project = Project::new("Song");
		let mut track = Track::new("Piano", TrackKind::Instrument);
		let remove = Command::RemoveTrack { track: track.id };
		let clip = Clip::midi("Chorus", Tick::ZERO, Tick::from_beats(4.0));
		let args = json!({
			"clip_id": clip.id, "notes": [{"pitch": "C4", "start": 0, "length": 1}]
		})
		.to_string();
		track.clips.push(clip);
		project.tracks.push(track);
		let session = session(project);
		let names = capture(&session, &args);
		session
			.lock()
			.unwrap()
			.document_mut()
			.execute(remove)
			.unwrap();
		assert_eq!(
			names,
			[
				("Track".into(), "Piano".into()),
				("Clip".into(), "Chorus".into())
			]
		);
		assert!(capture(&session, &args).is_empty());
		session.lock().unwrap().document_mut().undo().unwrap();
		assert_eq!(capture(&session, &args), names);
	}

	#[test]
	fn captures_listening_sources_from_the_requested_ids() {
		let mut project = Project::new("Song");
		let mut track = Track::new("Piano", TrackKind::Instrument);
		let clip = Clip::midi("Chorus", Tick::ZERO, Tick::from_beats(4.0));
		let bus = Track::new("Room", TrackKind::Bus);
		let piano = json!({"track_id": track.id, "start_beat": 0, "end_beat": 4});
		let chorus = json!({"clip_id": clip.id, "start_beat": 0, "end_beat": 4});
		let room = json!({"bus_id": bus.id, "start_beat": 0, "end_beat": 4});
		track.clips.push(clip);
		project.tracks.extend([track, bus]);
		let session = session(project);
		let names = [
			("Track".into(), "Piano".into()),
			("Clip".into(), "Chorus".into()),
		];
		assert_eq!(capture(&session, &piano.to_string()), names[..1]);
		assert_eq!(capture(&session, &chorus.to_string()), names);
		assert_eq!(
			capture(&session, &room.to_string()),
			[("Bus".into(), "Room".into())]
		);
	}

	#[test]
	fn uses_project_names_for_track_and_device() {
		let mut project = Project::new("Song");
		let mut track = Track::new("Bass", TrackKind::Audio);
		let source = Track::new("Kick", TrackKind::Audio);
		let device = Device::builtin("compressor", "Compressor");
		let rename = json!({"track_id": track.id, "name": "New bass"});
		let sidechain = json!({
			"track_id": track.id, "device_id": device.id, "source_track_id": source.id
		});
		track.channel.inserts.push(device);
		project.tracks.extend([track, source]);
		let session = session(project);
		let expected = [
			("Track".into(), "Bass".into()),
			("Device".into(), "Compressor".into()),
			("Input".into(), "Kick".into()),
		];
		assert_eq!(capture(&session, &rename.to_string()), expected[..1]);
		assert_eq!(capture(&session, &sidechain.to_string()), expected);
	}

	#[test]
	fn resolves_sends_and_parameter_addresses() {
		let mut project = Project::new("Song");
		let mut track = Track::new("Vocal", TrackKind::Audio);
		let bus = Track::new("Hall", TrackKind::Bus);
		let send = Send::new(bus.id, -6.0);
		let remove = json!({"track_id": track.id, "send_id": send.id});
		let level = json!({"address": ParamAddress::send(track.id, send.id)});
		let add = json!({"track_id": track.id, "bus_track_id": bus.id, "level_db": -6.0});
		let channel = json!({"track_id": track.id, "output": {"bus": bus.id}});
		let routes = json!({"track_id": track.id, "routes": [{"port": 1, "bus_track_id": bus.id}]});
		let moves = json!({"moves": [
			{"move": "gain", "track_id": track.id, "db": -3.0},
			{"move": "send", "track_id": track.id, "bus_id": bus.id, "level_db": -6.0}
		]});
		let device = Device::builtin("eq", "Equalizer");
		let master = json!({"address": ParamAddress::device(None, device.id, "gain")});
		project.master.inserts.push(device);
		track.channel.sends.push(send);
		project.tracks.extend([track, bus]);
		let session = session(project);
		for args in [remove, level, add, channel, routes, moves] {
			assert_eq!(
				capture(&session, &args.to_string()),
				[
					("Track".into(), "Vocal".into()),
					("Bus".into(), "Hall".into()),
				]
			);
		}
		assert_eq!(
			capture(&session, &master.to_string()),
			[("Device".into(), "Equalizer".into())]
		);
	}

	#[test]
	fn skips_unsafe_names_and_unresolved_references() {
		let mut project = Project::new("Song");
		for name in [
			format!("Take_{}", TrackId::new()),
			"/private/song".into(),
			r#"{"id":123}"#.into(),
		] {
			project.tracks.push(Track::new(name, TrackKind::Audio));
		}
		project
			.markers
			.push(Marker::new(Tick::from_beats(1.5), "Intro"));
		let ids: Vec<_> = project.tracks.iter().map(|t| t.id).collect();
		let session = session(project);
		assert!(capture(&session, &json!({"track_ids": ids}).to_string()).is_empty());
		assert!(capture(&session, r#"{"track_id":"bad","name":"Secret"}"#).is_empty());
		assert_eq!(
			capture(&session, r#"{"beat":1.5}"#),
			[("Markers".into(), "Intro".into())]
		);
	}
}
