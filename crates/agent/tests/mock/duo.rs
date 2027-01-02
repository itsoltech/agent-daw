use cadenza_core::Tick;
use cadenza_mcp::SharedSession;
use cadenza_model::{Clip, Device, Note, Project, Track, TrackKind};

pub fn project() -> Project {
	let mut song = Project::new("Duo");
	let beats = Tick::from_beats;
	for (name, pitches) in [("Kit", [36, 42, 38, 42]), ("Keys", [60, 64, 67, 72])] {
		let mut rack = Device::builtin("instrument_rack", name);
		if name == "Kit" {
			rack = rack.with_param("drum_mute", 0.).with_param("drum_solo", 1.);
		}
		let mut track = Track::new(name, TrackKind::Instrument).with_instrument(rack);
		let notes = pitches
			.into_iter()
			.enumerate()
			.map(|(i, pitch)| Note::new(pitch, beats(i as f64 * 0.5), beats(0.35), 0.75));
		track
			.clips
			.push(Clip::midi(name, beats(2.), beats(2.)).with_notes(notes));
		song.tracks.push(track);
	}
	song
}

pub fn check_one_edit(session: &SharedSession, before: &Project) {
	let mut session = session.lock().unwrap();
	let doc = session.document_mut();
	assert_eq!(doc.history_labels().len(), 1);
	let after = doc.project().clone();
	let [kit, keys, room] = after.tracks.as_slice() else {
		panic!("expected two sources and one shared return")
	};
	assert_eq!(room.kind, TrackKind::Bus);
	assert_eq!(room.channel.inserts.len(), 1);
	let fx = &room.channel.inserts[0];
	assert_eq!(fx.builtin_id(), Some("studio_room"));
	assert_eq!(fx.params["mix"], 100.);
	for (track, original) in [kit, keys].into_iter().zip(&before.tracks) {
		assert_eq!(track.channel.output, original.channel.output);
		assert!(track.channel.inserts.is_empty());
		assert_eq!(track.channel.sends.len(), 1);
		let send = &track.channel.sends[0];
		assert_eq!(send.target, room.id);
		assert!(!send.pre_fader && send.level_db < 0.);
		let notes = track.clips[0].notes();
		let dry = original.clips[0].notes();
		assert_ne!(notes, dry);
		assert!(
			notes
				.iter()
				.map(|n| (n.id, n.pitch))
				.eq(dry.iter().map(|n| (n.id, n.pitch)))
		);
	}
	doc.undo().unwrap();
	assert_eq!(doc.project(), before);
	doc.redo().unwrap();
	assert_eq!(doc.project(), &after);
}
