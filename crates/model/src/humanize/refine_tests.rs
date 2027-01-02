use super::*;
use crate::{Arpeggiator, Device};

#[test]
fn anchor_preserves_order_and_keeps_a_group_behind_a_fixed_gate() {
	let settings = Settings {
		bias_ms: -20.,
		anchor: 1.,
		..controls()
	};
	let p = song([note(60, 960, 300), note(64, 980, 240)]);
	let played = apply(&p, &all(&p, settings));
	let notes = clip(&played).notes();
	assert_eq!((notes[0].pitch, notes[0].start), (60, Tick(960)));
	assert!(notes[1].start > notes[0].start);

	let mut fixed = note(60, 960, 480);
	fixed.pressure.push(NoteValuePoint {
		tick: Tick(300),
		value: 0.6,
	});
	let p = song([fixed, note(60, 1440, 240), note(64, 1440, 240)]);
	assert_eq!(apply(&p, &all(&p, settings)), p);
}

#[test]
fn preserve_does_not_quantize_played_notes_or_lock_triplets() {
	let p = song([
		note(60, 960, 80),
		note(62, 1120, 80),
		note(60, 1221, 80),
		note(64, 1320, 80),
	]);
	let s = Settings {
		anchor: 1.,
		preserve: 1.,
		bias_ms: 12.,
		..controls()
	};
	let played = apply(&p, &all(&p, s));
	let starts: Vec<_> = clip(&played).notes().iter().map(|n| n.start.0).collect();
	assert_eq!(starts, [960, 1144, 1221, 1344]);
	let mut p = song([note(60, 480, 100), note(60, 1440, 100)]);
	p.time_signature.numerator = 6;
	p.time_signature.denominator = 8;
	let played = apply(&p, &all(&p, s));
	let notes = clip(&played).notes();
	assert_eq!((notes[0].start, notes[1].start), (Tick(504), Tick(1440)));
}

#[test]
fn phrase_uses_whole_context_and_restarts_after_a_rest() {
	let s = Settings {
		phrase: 1.,
		..controls()
	};
	let p = song([0, 240, 480, 720, 1920, 2160, 2400, 2640].map(|start| note(60, start, 200)));
	let full = all(&p, s);
	let played = apply(&p, &full);
	for phrase in clip(&played).notes().as_chunks::<4>().0 {
		assert!(phrase[2].velocity > phrase[0].velocity && phrase[0].velocity > phrase[3].velocity);
	}
	let id = clip(&p).notes()[2].id;
	let part = plan(&p, clip(&p).id, &BTreeSet::from([id]), &s).unwrap();
	assert_eq!(part.patches, [full.patches[2].clone()]);
	assert_eq!(part.stats.max_shift_ms, 0.);
}

#[test]
fn existing_gestures_arp_and_linked_kits_are_protected() {
	let s = Settings {
		expression: 1.,
		..controls()
	};
	let mut existing = note(62, 1080, 960);
	existing.bend.push(NoteBendPoint {
		tick: Tick(12),
		semitones: 0.1,
	});
	let mut p = song([note(60, 0, 960), existing, note(60, 2160, 400)]);
	let edits = all(&p, s);
	assert_eq!(
		(edits.stats.changed, edits.stats.expression_changed),
		(1, 1)
	);
	let played = apply(&p, &edits);
	assert_eq!(clip(&played).notes()[1..], clip(&p).notes()[1..]);
	assert!(all(&played, s).patches.is_empty());
	p.tracks[0].arpeggiator = Some(Box::new(Arpeggiator::default()));
	assert!(all(&p, s).patches.is_empty());
	p.tracks[0].arpeggiator = None;
	p.tracks[0].clips[0].link = Some(LinkId::new());
	let mut kit = Track::new("Kit", TrackKind::Instrument)
		.with_instrument(Device::builtin("drum_machine", "Kit"));
	kit.clips.push(Clip {
		id: ClipId::new(),
		..clip(&p).clone()
	});
	p.tracks.push(kit);
	assert!(all(&p, s).patches.is_empty());
}

#[test]
fn linked_expression_respects_the_tempo_at_each_copy() {
	let mut p = song([note(60, 0, 960)]);
	p.tracks[0].clips[0].link = Some(LinkId::new());
	let copy = Clip {
		id: ClipId::new(),
		start: Tick(4 * PPQ),
		..clip(&p).clone()
	};
	p.tracks[0].clips.push(copy);
	let settings = Settings {
		expression: 1.,
		..controls()
	};
	assert_eq!(all(&p, settings).stats.expression_changed, 1);
	p.tempo.set_point(Tick(4 * PPQ), 240.);
	assert!(all(&p, settings).patches.is_empty());
}

#[test]
fn pocket_expression_follows_the_score_not_generated_ids() {
	let render = || {
		let p = song([note(64, 0, 1200)]);
		let s = Settings {
			expression: 1.,
			profile: Profile::PocketMelody,
			..controls()
		};
		let mut edits = all(&p, s);
		assert_eq!(edits.stats.expression_changed, 1);
		edits.patches.remove(0).bend.unwrap()
	};
	assert_eq!(render(), render());
}

#[test]
fn old_settings_keep_their_sound_and_invalid_new_amounts_are_rejected() {
	let s = Settings::preset(Profile::Guitar);
	let mut v = serde_json::to_value(s).unwrap();
	for field in ["anchor", "preserve", "phrase", "expression"] {
		v.as_object_mut().unwrap().remove(field);
		for bad in [-0.1, 1.1] {
			let mut invalid = v.clone();
			invalid[field] = bad.into();
			assert!(
				serde_json::from_value::<Settings>(invalid)
					.unwrap()
					.validate()
					.is_err()
			);
		}
	}
	assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), s);
}
