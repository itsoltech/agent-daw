use super::*;
use crate::Device;

const BAR: i64 = 4 * PPQ;

#[test]
fn shared_motion_uses_song_time_and_meter_not_clip_start_pitch_or_uuid() {
	// Before the response and away from any kick, the keys and bass follow
	// exactly the same pulse. Even a clip cut on an offbeat joins the phrase.
	let part = |profile, pitch, start, bar, seed, change| {
		let mut p = song([note(pitch, PPQ - start, 300)]);
		p.tracks[0].clips[0].start = Tick(bar * BAR + start);
		if change {
			p.time_signature_changes.push(MeterChange {
				bar: 1,
				numerator: 3,
				denominator: 4,
			});
		}
		let s = Settings {
			profile,
			seed,
			timing_ms: 30.,
			..controls()
		};
		let after = apply(&p, &all(&p, s));
		clip(&after).notes()[0].start.0 + start - PPQ
	};
	let phrase = |profile, pitch, start, seed, change| {
		(0..8)
			.map(|i| part(profile, pitch, start, i, seed, change))
			.collect::<Vec<_>>()
	};
	let keys = phrase(Profile::PocketKeys, 64, 0, 7, false);
	assert_eq!(keys, phrase(Profile::PocketBass, 32, 453, 7, false));
	assert_eq!(keys, phrase(Profile::PocketDrums, 45, 217, 7, false));
	assert_ne!(keys, phrase(Profile::PocketKeys, 64, 0, 7, true));
	assert_ne!(keys, phrase(Profile::PocketKeys, 64, 0, 42, false));
	assert_ne!(keys[..4], keys[4..]);
	assert!(keys[..4].iter().collect::<BTreeSet<_>>().len() >= 3);
}

#[test]
fn compound_meter_anchors_kicks_accents_dotted_beats_and_preserves_played_swing() {
	let mut ghost = note(38, 720, 100);
	ghost.velocity = 0.26;
	let mut p = song([
		note(36, 0, 100),
		note(42, 0, 100),
		note(42, 240 + 34, 100),
		ghost,
		note(35, 960, 100),
		note(42, 1440, 100),
		note(40, 1457, 100),
		note(35, 2880, 100),
	]);
	p.tracks[0].clips[0].start = Tick(BAR);
	p.time_signature_changes.push(MeterChange {
		bar: 1,
		numerator: 6,
		denominator: 8,
	});
	let s = Settings {
		profile: Profile::PocketDrums,
		bias_ms: 5.,
		swing: 0.7,
		accents: 1.,
		snare_ms: 7.,
		protect_downbeat: true,
		..controls()
	};
	let after = apply(&p, &all(&p, s));
	let n = clip(&after).notes();
	// Only the straight ghost at tick 720 gets the additional 84 swing ticks.
	assert_eq!(
		n.iter().map(|n| n.start.0).collect::<Vec<_>>(),
		[0, 10, 284, 828, 970, 1450, 1481, 2880]
	);
	assert!(n[2].velocity < n[1].velocity && n[2].velocity < n[5].velocity);
	assert!(n[3].velocity < 0.35 && n[6].velocity > 0.5);
	let free = apply(
		&p,
		&all(
			&p,
			Settings {
				protect_downbeat: false,
				..s
			},
		),
	);
	assert_eq!(clip(&free).notes()[7].start, Tick(2890));
}

#[test]
fn keys_reshape_existing_rolls_and_answer_with_varying_block_chords() {
	let mut p = song((0..4).flat_map(|bar| {
		let at = bar * BAR;
		[
			note(48, at + 260, 1000),
			note(60, at + 275, 1000),
			note(63, at + 290, 1000),
			note(67, at + 305, 1000),
			note(60, at + 2460, 420),
			note(63, at + 2460, 420),
			note(67, at + 2460, 420),
		]
	}));
	p.tracks[0].clips[0].length = Tick(4 * BAR);
	p.tempo = TempoMap::constant(96.);
	let s = Settings::preset(Profile::PocketKeys);
	let edits = all(&p, s);
	let after = apply(&p, &edits);
	let mut spans = Vec::new();
	for (i, bar) in clip(&after).notes().as_chunks::<7>().0.iter().enumerate() {
		assert_eq!(
			bar[..4].iter().map(|n| n.pitch).collect::<Vec<_>>(),
			[48, 60, 63, 67]
		);
		let span = (bar[3].start - bar[0].start).0;
		spans.push(span);
		assert!((12..65).contains(&span), "{span}");
		assert!(((bar[1].start - bar[0].start).0 * 3 - span).abs() <= 2);
		assert!(bar[3].velocity > bar[0].velocity && bar[3].velocity > bar[1].velocity);
		assert!(bar[3].length > bar[0].length);
		assert_eq!(bar[4].pitch, if i % 2 == 0 { 67 } else { 60 });
		assert!(bar[6].start > bar[4].start);
	}
	assert!(spans[0] < 45 && spans[1] > 45 && spans[2] < 45);
	assert!(spans.iter().collect::<BTreeSet<_>>().len() >= 3);
	let top = clip(&p).notes()[3].id;
	let one = plan(&p, clip(&p).id, &BTreeSet::from([top]), &s).unwrap();
	assert_eq!(one.patches.len(), 1);
	assert_eq!(
		one.patches[0],
		*edits.patches.iter().find(|e| e.id == top).unwrap()
	);
}

#[test]
fn signed_roll_is_controllable_and_does_not_absorb_a_short_run() {
	let p = song([
		note(60, 300, 240),
		note(64, 320, 240),
		note(67, 340, 240),
		note(68, 960, 15),
		note(69, 980, 15),
		note(70, 1000, 15),
	]);
	let s = Settings {
		profile: Profile::PocketKeys,
		strum_ms: -20.,
		..controls()
	};
	let after = apply(&p, &all(&p, s));
	let n = clip(&after).notes();
	assert_eq!([n[0].pitch, n[1].pitch, n[2].pitch], [67, 64, 60]);
	assert_eq!(n[3..], clip(&p).notes()[3..]);
	assert!(all(&p, Settings { strum_ms: 0., ..s }).patches.is_empty());
	assert!(
		all(
			&p,
			Settings {
				group_chords: false,
				..s
			}
		)
		.patches
		.is_empty()
	);
}

#[test]
fn rolled_keys_share_the_strongest_anchor_or_preserve_setting() {
	// At 125 BPM a -30 ms bias moves the right hand 60 ticks earlier.
	// Protecting only C used to put the other two fingers ahead of it.
	for start in [960, 940] {
		let p = song([
			note(60, start, 480),
			note(64, start + 20, 480),
			note(67, start + 40, 480),
		]);
		for (anchor, preserve, shift) in [
			(0.0, 0.0, -60),
			(1.0, 0.0, 0),
			(0.0, 1.0, 0),
			(0.5, 0.25, -30),
			(0.25, 0.75, -15),
		] {
			let settings = Settings {
				profile: Profile::PocketKeys,
				bias_ms: -30.0,
				anchor,
				preserve,
				..controls()
			};
			let after = apply(&p, &all(&p, settings));
			for (old, new) in clip(&p).notes().iter().zip(clip(&after).notes()) {
				assert_eq!(new.pitch, old.pitch);
				assert_eq!(new.start.0, old.start.0 + shift);
			}
		}
	}
}

#[test]
fn partially_protected_roll_reserves_space_between_fixed_fingers() {
	let p = song([note(60, 960, 480), note(64, 980, 480), note(67, 1000, 480)]);
	let middle = clip(&p).notes()[1].id;
	for (bias_ms, expected) in [(-30.0, 961), (30.0, 999)] {
		let settings = Settings {
			profile: Profile::PocketKeys,
			anchor: 0.5,
			bias_ms,
			..controls()
		};
		let take = plan(&p, clip(&p).id, &BTreeSet::from([middle]), &settings).unwrap();
		assert_eq!(take.patches.len(), 1);
		assert_eq!(take.patches[0].start, Some(Tick(expected)));
		assert_eq!(take.stats.constrained, 1);
	}
}

#[test]
fn protected_roll_still_allows_explicit_reversal_and_keeps_grid_attacks_free() {
	let p = song([
		note(60, 960, 480),
		note(64, 980, 480),
		note(67, 1000, 480),
		note(60, 2040, 480),
		note(64, 2080, 480),
		note(67, 2080, 480),
	]);
	let s = Settings {
		profile: Profile::PocketKeys,
		anchor: 0.1,
		strum_ms: -20.,
		..controls()
	};
	let reversed = apply(&p, &all(&p, s));
	let notes = clip(&reversed).notes();
	assert_eq!(
		[notes[0].pitch, notes[1].pitch, notes[2].pitch],
		[67, 64, 60]
	);
	let moved = apply(
		&p,
		&all(
			&p,
			Settings {
				preserve: 1.0,
				bias_ms: 20.0,
				strum_ms: 0.0,
				..s
			},
		),
	);
	// Straight 32nd and sixteenth-triplet positions do not trigger Preserve.
	let starts = clip(&moved)
		.notes()
		.iter()
		.map(|n| n.start.0)
		.collect::<Vec<_>>();
	assert_eq!(starts, [960, 980, 1000, 2080, 2120, 2120]);
}

#[test]
fn selected_finger_of_a_roll_stays_between_fixed_repeated_notes() {
	let mut middle = note(64, 340, 140);
	middle.bend.push(NoteBendPoint {
		tick: Tick(139),
		semitones: 1.0,
	});
	let ids = BTreeSet::from([middle.id]);
	let p = song([
		note(64, 120, 214),
		note(60, 320, 130),
		middle,
		note(67, 360, 130),
		note(64, 490, 85),
	]);
	for bias_ms in [-80.0, 80.0] {
		let s = Settings {
			bias_ms,
			..Settings::preset(Profile::PocketKeys)
		};
		let take = plan(&p, clip(&p).id, &ids, &s).unwrap();
		assert_eq!(take.patches.len(), 1);
		let changed = &take.patches[0];
		assert_eq!(changed.length, None);
		assert_eq!(
			changed.start,
			Some(Tick(if bias_ms < 0. { 334 } else { 350 }))
		);
		let after = apply(&p, &take);
		assert_eq!(clip(&after).notes()[2].bend, clip(&p).notes()[2].bend);
	}
}

#[test]
fn bass_responds_to_the_actual_kit_but_ignores_muted_layers_and_pitched_tracks() {
	let mut p = song([
		note(40, 24, 980),
		note(45, 1600, 300),
		note(47, 1860, 400),
		note(40, 2470, 840),
	]);
	let s = Settings::preset(Profile::PocketBass);
	let alone = all(&p, s);
	let mut track = Track::new("Kit", TrackKind::Instrument);
	track
		.clips
		.push(Clip::midi("Hits", Tick(12), Tick(BAR)).with_notes([
			note(36, 0, 100),
			note(36, 940, 100),
			note(36, 2410, 100),
		]));
	p.tracks.push(track);
	let kit = Device::builtin("drum_designer", "Kit");
	p.tracks[1].instrument = Some(kit);
	let played = all(&p, s);
	let after = apply(&p, &played);
	let n = clip(&after).notes();
	assert!(n[0].start.0 + n[0].length.0 <= 952 - 40);
	assert!(n[1].length.0 < 260 && n[2].length.0 < 400);
	assert!(n[3].velocity > clip(&apply(&p, &alone)).notes()[3].velocity);
	assert_eq!(
		all(
			&p,
			Settings {
				length_pct: 0.,
				..s
			}
		)
		.stats
		.lengths_changed,
		0
	);
	p.tracks[1].clips[0].muted = true;
	assert_eq!(all(&p, s).patches, alone.patches);
	p.tracks[1].clips[0].muted = false;
	let rack = Device::builtin("instrument_rack", "Rack");
	let drums = rack.clone().with_param("drum_mute", 0.);
	for device in [
		Device::builtin("hybrid_synth", "Sub"),
		rack,
		drums.clone().with_param("ep_solo", 1.),
		drums.clone().with_param("drum_key_low", 40.),
		drums.clone().with_param("drum_vel_high", 0.5),
		drums.clone().with_param("drum_shift", 12.),
	] {
		p.tracks[1].instrument = Some(device);
		assert_eq!(all(&p, s).patches, alone.patches);
	}
	p.tracks[1].instrument = Some(drums.with_param("drum_shift", -1.));
	assert_eq!(all(&p, s).patches, played.patches);
}

#[test]
fn melody_breathes_between_phrases_and_keeps_context_when_selected() {
	let p = song([
		note(68, 240, 180),
		note(74, 490, 180),
		note(65, 742, 180),
		note(72, 2540, 180),
		note(69, 2810, 180),
	]);
	let s = Settings::preset(Profile::PocketMelody);
	let edits = all(&p, s);
	let after = apply(&p, &edits);
	let n = clip(&after).notes();
	for (call, reply) in [(0, 2), (3, 4)] {
		assert!(n[call].length.0 < 180 && n[reply].length.0 > 180);
		assert!(n[call].velocity > n[reply].velocity);
		let only = plan(&p, clip(&p).id, &BTreeSet::from([n[reply].id]), &s).unwrap();
		assert_eq!(only.patches, [edits.patches[reply].clone()]);
	}
}

#[test]
fn rolled_voices_keep_expression_and_link_visibility_through_one_undo_redo() {
	let mut top = note(67, 470, 240);
	top.bend.push(NoteBendPoint {
		tick: Tick(239),
		semitones: 2.,
	});
	top.pressure.push(NoteValuePoint {
		tick: Tick(239),
		value: 0.8,
	});
	top.timbre.push(NoteValuePoint {
		tick: Tick(239),
		value: 0.2,
	});
	let mut p = song([
		note(60, 430, 240),
		note(64, 450, 240),
		top.clone(),
		note(72, 490, 240),
	]);
	let clips = &mut p.tracks[0].clips;
	clips[0].link = Some(LinkId::new());
	clips.push(Clip {
		id: ClipId::new(),
		start: Tick(BAR),
		length: Tick(480),
		..clips[0].clone()
	});
	let s = Settings {
		bias_ms: 60.,
		..Settings::preset(Profile::PocketKeys)
	};
	let mut doc = Document::new(p.clone());
	doc.execute(all(&p, s).command(clip(&p).id).unwrap())
		.unwrap();
	let after = doc.project().clone();
	let n = clip(&after).notes();
	assert_eq!(n.iter().filter(|n| n.start.0 < 480).count(), 3);
	let moved = n.iter().find(|n| n.id == top.id).unwrap();
	top.start = moved.start;
	top.velocity = moved.velocity;
	assert_eq!(moved, &top);
	assert!(clip(&after).same_midi_content(&after.tracks[0].clips[1]));
	doc.undo().unwrap();
	assert!(!doc.can_undo());
	assert_eq!(doc.project(), &p);
	doc.redo().unwrap();
	assert_eq!(doc.project(), &after);
}
