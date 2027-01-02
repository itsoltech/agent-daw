use std::collections::BTreeSet;

use super::{Plan, Settings, plan};
use crate::{Clip, Device, Note, NoteValuePoint, Project, Track, TrackKind};
use cadenza_core::{ClipId, LinkId, TempoMap, Tick};

fn expression_only(clips: [Clip; 2]) -> Plan {
	let mut project = Project::new("Test");
	project.tempo = TempoMap::constant(125.0); // 2 ticks/ms
	let mut track = Track::new("Lead", TrackKind::Instrument)
		.with_instrument(Device::builtin("poly_synth", "Poly Synth"));
	let target = clips[0].id;
	track.clips.extend(clips);
	project.tracks.push(track);
	let settings = Settings {
		expression: 1.0,
		timing_ms: 0.0,
		velocity: 0,
		accents: 0.0,
		length_pct: 0.0,
		..Settings::default()
	};
	plan(&project, target, &BTreeSet::new(), &settings).unwrap()
}

#[test]
fn same_key_in_another_clip_keeps_its_written_pressure() {
	let note = Note::new(60, Tick::ZERO, Tick(1920), 0.7);
	let target = Clip::midi("Lead", Tick::ZERO, Tick(3840)).with_notes([note]);
	let mut held = Note::new(60, Tick::ZERO, Tick(960), 0.7);
	held.pressure.push(NoteValuePoint {
		tick: Tick::ZERO,
		value: 0.8,
	});
	let mut other = Clip::midi("Gesture", Tick(480), Tick(960)).with_notes([held]);
	let blocked = expression_only([target.clone(), other.clone()]);
	assert!(blocked.patches.is_empty());

	// The clips still overlap, but the notes now meet exactly at note-off.
	other.start = Tick(1920);
	let allowed = expression_only([target, other]);
	assert_eq!(allowed.stats.expression_changed, 1);
	assert!(allowed.patches[0].pressure.is_some());
}

#[test]
fn short_linked_copy_cannot_cut_expression_off_mid_swell() {
	let note = Note::new(60, Tick::ZERO, Tick(960), 0.7);
	let mut target = Clip::midi("Held", Tick::ZERO, Tick(960)).with_notes([note]);
	target.link = Some(LinkId::new());
	let short = Clip {
		id: ClipId::new(),
		start: Tick(3840),
		length: Tick(480), // Only 240 ms audible, below the 300 ms threshold.
		..target.clone()
	};
	assert!(
		expression_only([target.clone(), short.clone()])
			.patches
			.is_empty()
	);

	let enough = Clip {
		length: Tick(720),
		..short
	};
	let performance = expression_only([target, enough]);
	assert_eq!(performance.stats.expression_changed, 1);
	let tail = performance.patches[0]
		.pressure
		.as_ref()
		.unwrap()
		.last()
		.unwrap();
	assert_eq!((tail.tick, tail.value), (Tick(719), 0.0));
}
