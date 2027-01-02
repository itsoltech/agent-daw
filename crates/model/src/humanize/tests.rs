use std::collections::BTreeSet;

use cadenza_core::{ClipId, LinkId, MeterChange, NoteId, PPQ, TempoMap, Tick};
use uuid::Uuid;

use crate::humanize::{Plan, Profile, Settings, plan};
use crate::{Clip, Document, Note, NoteBendPoint, NoteValuePoint, Project, Track, TrackKind};

#[path = "pocket_tests.rs"]
mod pocket_tests;

fn controls() -> Settings {
	Settings {
		timing_ms: 0.0,
		velocity: 0,
		accents: 0.0,
		length_pct: 0.0,
		..Settings::default()
	}
}

fn note(pitch: u8, at: i64, len: i64) -> Note {
	Note::new(pitch, Tick(at), Tick(len), 0.6)
}

fn song(notes: impl IntoIterator<Item = Note>) -> Project {
	let mut p = Project::new("Test");
	p.tempo = TempoMap::constant(125.0); // 2 ticks/ms
	let mut track = Track::new("Piano", TrackKind::Instrument);
	track
		.clips
		.push(Clip::midi("Clip", Tick::ZERO, Tick(4 * PPQ)).with_notes(notes));
	p.tracks.push(track);
	p
}

fn clip(p: &Project) -> &Clip {
	&p.tracks[0].clips[0]
}

fn all(p: &Project, s: Settings) -> Plan {
	plan(p, clip(p).id, &BTreeSet::new(), &s).unwrap()
}

fn apply(p: &Project, edits: &Plan) -> Project {
	let mut doc = Document::new(p.clone());
	if let Some(command) = edits.command(clip(p).id) {
		doc.execute(command).unwrap();
	}
	doc.into_project()
}

#[test]
fn zero_amount_is_exact_and_stale_selection_never_falls_back_to_all() {
	let mut quiet = note(36, 0, 100);
	quiet.velocity = 0.0;
	let mut p = song([quiet]);
	for profile in Profile::ALL {
		let s = Settings {
			amount: 0.0,
			..Settings::preset(profile)
		};
		let result = all(&p, s);
		assert_eq!(result.stats.selected, 1);
		assert_eq!(result.stats.changed, 0);
		assert!(result.command(clip(&p).id).is_none());
	}
	let ids = BTreeSet::from([clip(&p).notes()[0].id, NoteId::new()]);
	assert!(plan(&p, clip(&p).id, &ids, &controls()).is_err());
	assert!(plan(&p, ClipId::new(), &BTreeSet::new(), &controls()).is_err());
	p.tracks[0].clips[0] = Clip::audio("Audio", Tick(0), Tick(PPQ), "test.wav");
	assert!(plan(&p, clip(&p).id, &BTreeSet::new(), &controls()).is_err());
	assert!(all(&song([]), controls()).patches.is_empty());
}

#[test]
fn stable_per_id_across_selections_seeds_and_independent_controls() {
	let p = song((1..=4).map(|i| {
		let mut n = note(64, i * 720, 400);
		n.id = NoteId(Uuid::from_u128(i as u128));
		n
	}));
	let s = Settings {
		timing_ms: 30.0,
		velocity: 15,
		length_pct: 20.0,
		group_chords: false,
		..controls()
	};
	let a = all(&p, s).patches;
	assert_eq!(a, all(&p, s).patches);
	assert_ne!(
		a,
		all(
			&p,
			Settings {
				seed: u64::MAX,
				..s
			}
		)
		.patches
	);
	assert_eq!(a.len(), 4);
	for e in &a {
		let ids = BTreeSet::from([e.id]);
		let only = plan(&p, clip(&p).id, &ids, &s).unwrap();
		assert_eq!(only.patches, std::slice::from_ref(e));
		let no_timing = plan(
			&p,
			clip(&p).id,
			&ids,
			&Settings {
				timing_ms: 0.0,
				..s
			},
		)
		.unwrap();
		assert_eq!(no_timing.patches[0].velocity, e.velocity);
		assert_eq!(no_timing.patches[0].length, e.length);
		let timing = plan(
			&p,
			clip(&p).id,
			&ids,
			&Settings {
				velocity: 0,
				length_pct: 0.0,
				..s
			},
		)
		.unwrap();
		assert_eq!(timing.patches.first().and_then(|p| p.start), e.start);
	}
}

#[test]
fn signed_milliseconds_cross_tempo_change_at_absolute_song_time() {
	for (from, bias_ms, to) in [(940, 30.0, 980), (980, -30.0, 940)] {
		let mut p = song([note(60, from, 100)]);
		p.tracks[0].clips[0].start = Tick(PPQ);
		p.tempo.set_point(Tick(2 * PPQ), 62.5);
		let edits = all(
			&p,
			Settings {
				bias_ms,
				..controls()
			},
		);
		assert_eq!(edits.patches[0].start, Some(Tick(to)));
		assert_eq!(edits.stats.max_shift_ms, 30.0);
		assert_eq!(edits.stats.rms_shift_ms, 30.0);
		assert_eq!(edits.stats.lengths_changed, 0);
	}
}

#[test]
fn swing_delays_only_exact_odd_sixteenths_and_never_stacks() {
	let mut p = song([
		note(42, 0, 240),
		note(42, 240, 240),
		note(42, 480, 240),
		note(42, 746, 240),
	]);
	p.tempo = TempoMap::constant(92.67);
	let s = Settings {
		swing: 0.22,
		..controls()
	};
	let edits = all(&p, s);
	assert_eq!(edits.patches.len(), 1);
	assert_eq!(edits.patches[0].start, Some(Tick(266)));
	assert_eq!(edits.patches[0].length, Some(Tick(214)));
	assert_eq!(edits.stats.lengths_changed, 1);
	assert_eq!(edits.stats.constrained, 1);
	assert!((edits.stats.max_shift_ms - 17.8).abs() < 0.35);
	assert_eq!(edits.stats.rms_shift_ms, edits.stats.max_shift_ms / 2.0);
	assert!(all(&apply(&p, &edits), s).patches.is_empty());
}

#[test]
fn boom_bap_respects_meter_kicks_snares_hats_and_ghost_dynamics() {
	let mut ghost = note(40, 720, 120);
	ghost.velocity = 0.3;
	let mut p = song([
		note(36, 0, 100),
		note(42, 0, 100),
		note(44, 240, 100),
		note(46, 480, 100),
		ghost,
		note(38, 960, 100),
		note(35, 2880, 100),
	]);
	p.tracks[0].clips[0].start = Tick(4 * PPQ);
	p.time_signature_changes.push(MeterChange {
		bar: 1,
		numerator: 3,
		denominator: 4,
	});
	let s = Settings {
		profile: Profile::BoomBap,
		bias_ms: 4.0,
		snare_ms: 16.0,
		protect_downbeat: true,
		accents: 1.0,
		group_chords: false,
		..controls()
	};
	let after = apply(&p, &all(&p, s));
	let notes = clip(&after).notes();
	assert_eq!(
		notes.iter().map(|n| n.start.0).collect::<Vec<_>>(),
		[0, 8, 248, 488, 760, 1000, 2880]
	);
	assert!(notes[1].velocity > notes[3].velocity && notes[3].velocity > notes[2].velocity);
	assert!(notes[4].velocity < 0.3 && notes[5].velocity > 0.6);
	let pitched = apply(
		&p,
		&all(
			&p,
			Settings {
				profile: Profile::Keys,
				..s
			},
		),
	);
	assert!(
		clip(&pitched)
			.notes()
			.iter()
			.zip(clip(&p).notes())
			.all(|(a, b)| a.start.0 - b.start.0 == 8)
	);
}

#[test]
fn chord_draw_depends_on_original_onset_and_strum_reverses() {
	let p = song([note(60, 480, 120), note(67, 480, 120), note(72, 480, 120)]);
	let s = Settings {
		bias_ms: 15.0,
		timing_ms: 10.0,
		..controls()
	};
	let edits = all(&p, s);
	let start = edits.patches[0].start.unwrap().0;
	assert!(edits.patches.iter().all(|e| e.start == Some(Tick(start))));
	let single = song([note(72, 480, 120)]);
	assert_eq!(all(&single, s).patches[0].start, Some(Tick(start)));
	for (strum_ms, offsets) in [(24.0, [0, 24, 48]), (-24.0, [48, 24, 0])] {
		let strum = all(&p, Settings { strum_ms, ..s });
		for (patch, offset) in strum.patches.iter().zip(offsets) {
			assert_eq!(patch.start, Some(Tick(start + offset)));
		}
	}
}

#[test]
fn linked_visibility_preserved_hidden_notes_rejected_and_one_undo_restores_both() {
	let mut p = song([note(60, 470, 10), note(64, 490, 10)]);
	let link = LinkId::new();
	let clips = &mut p.tracks[0].clips;
	clips[0].link = Some(link);
	clips.push(Clip {
		id: ClipId::new(),
		start: Tick(4 * PPQ),
		length: Tick(480),
		..clips[0].clone()
	});
	let short = p.tracks[0].clips[1].id;
	let hidden = clip(&p).notes()[1].id;
	let s = Settings {
		bias_ms: 20.0,
		..controls()
	};
	assert!(plan(&p, short, &BTreeSet::from([hidden]), &s).is_err());
	assert_eq!(
		plan(&p, short, &BTreeSet::new(), &s)
			.unwrap()
			.stats
			.selected,
		1
	);
	let early = all(
		&p,
		Settings {
			bias_ms: -20.0,
			..s
		},
	);
	assert_eq!(early.patches[1].start, Some(Tick(480)));
	let edits = all(&p, s);
	assert_eq!(edits.patches[0].start, Some(Tick(479)));
	let mut doc = Document::new(p.clone());
	doc.execute(edits.command(clip(&p).id).unwrap()).unwrap();
	let changed = doc.project();
	assert!(clip(changed).same_midi_content(&changed.tracks[0].clips[1]));
	doc.undo().unwrap();
	assert_eq!(doc.project(), &p);
	assert!(!doc.can_undo());
}

#[test]
fn quiet_notes_and_overlaps_with_hidden_linked_notes_survive() {
	let mut quiet = note(36, 0, 100);
	quiet.velocity = 0.0;
	let mut p = song([quiet, note(60, 470, 50), note(60, 490, 10)]);
	let link = LinkId::new();
	let clips = &mut p.tracks[0].clips;
	clips[0].link = Some(link);
	let short = ClipId::new();
	clips.push(Clip {
		id: short,
		start: Tick(4 * PPQ),
		length: Tick(480),
		..clips[0].clone()
	});
	let s = Settings {
		bias_ms: 20.0,
		length_pct: 40.0,
		..Settings::default()
	};
	let edits = plan(&p, short, &BTreeSet::new(), &s).unwrap();
	let mut doc = Document::new(p.clone());
	doc.execute(edits.command(short).unwrap()).unwrap();
	let after = clip(doc.project()).notes();
	assert_eq!(after[0].velocity, 0.0);
	assert_eq!((after[1].start, after[1].length), (Tick(470), Tick(50)));
	assert_eq!(after[2], clip(&p).notes()[2]);
}

#[test]
fn batch_validation_and_undo_are_identical_with_and_without_an_id_index() {
	use crate::{Command, ModelError};
	let p = song((0..10).map(|i| note(60, 120 * i, 80)));
	let mut edits = all(
		&p,
		Settings {
			bias_ms: 10.0,
			..controls()
		},
	);
	edits.patches.reverse();
	for size in [8, 9] {
		let mut doc = Document::new(p.clone());
		let mut patches = edits.patches[..size].to_vec();
		patches[0].bend = Some(vec![NoteBendPoint {
			tick: Tick(0),
			semitones: 2.0,
		}]);
		patches[0].pressure = Some(vec![NoteValuePoint {
			tick: Tick(0),
			value: 0.25,
		}]);
		let update = |notes| Command::UpdateNotes {
			clip: clip(&p).id,
			notes,
		};
		let mut invalid = patches.clone();
		invalid[size - 1].id = patches[0].id;
		assert!(matches!(
			doc.execute(update(invalid.clone())),
			Err(ModelError::DuplicateNoteId { .. })
		));
		invalid[size - 1].id = NoteId::new();
		assert!(matches!(
			doc.execute(update(invalid)),
			Err(ModelError::NoteNotFound { .. })
		));
		assert_eq!(doc.project(), &p);
		assert!(!doc.can_undo());
		doc.execute(update(patches)).unwrap();
		let after = doc.project().clone();
		for (i, n) in clip(&after).notes().iter().enumerate() {
			let expected = clip(&p).notes()[i].start.0 + if i >= 10 - size { 20 } else { 0 };
			assert_eq!(n.start.0, expected);
		}
		assert_eq!(clip(&after).notes()[9].bend[0].semitones, 2.0);
		assert_eq!(clip(&after).notes()[9].pressure[0].value, 0.25);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &p);
		doc.redo().unwrap();
		assert_eq!(doc.project(), &after);
	}
}

#[test]
fn keep_expression_gates_and_respect_fixed_neighbours() {
	let fixed = note(60, 50, 100);
	let mut n = note(60, 160, 100);
	n.bend.push(NoteBendPoint {
		tick: Tick(99),
		semitones: 2.0,
	});
	n.pressure.push(NoteValuePoint {
		tick: Tick(75),
		value: 0.5,
	});
	n.timbre.push(NoteValuePoint {
		tick: Tick(95),
		value: 0.8,
	});
	let ids = BTreeSet::from([n.id]);
	let p = song([fixed, n, note(60, 270, 100)]);
	for (bias_ms, expected) in [(50.0, 170), (-50.0, 150)] {
		let edits = plan(
			&p,
			clip(&p).id,
			&ids,
			&Settings {
				bias_ms,
				length_pct: 40.0,
				..controls()
			},
		)
		.unwrap();
		assert_eq!(edits.patches.len(), 1);
		assert_eq!(edits.stats.constrained, 1);
		let mut reference = clip(&p).notes().to_vec();
		reference[1].start = Tick(expected);
		let after = apply(&p, &edits);
		assert_eq!(clip(&after).notes(), reference);
	}
}

#[test]
fn nested_and_coincident_overlaps_stay_intact() {
	let p = song([
		note(60, 100, 500),
		note(60, 100, 20),
		note(60, 200, 30),
		note(60, 550, 100),
		note(60, 670, 100),
	]);
	let edits = all(
		&p,
		Settings {
			bias_ms: -60.0,
			length_pct: 30.0,
			..controls()
		},
	);
	assert_eq!(edits.patches.len(), 1);
	assert_eq!(edits.patches[0].start, Some(Tick(650)));
	assert_eq!(edits.stats.constrained, 5);
}

#[test]
fn velocity_floor_and_stats_count_only_actual_edits() {
	let mut n = note(42, 240, 120);
	n.velocity = 0.01;
	let mut loud = note(42, 0, 120);
	loud.velocity = 1.0;
	let p = song([loud, n]);
	let s = Settings {
		profile: Profile::BoomBap,
		accents: 1.0,
		..controls()
	};
	let edits = all(&p, s);
	assert_eq!(edits.stats.selected, 2);
	assert_eq!(edits.stats.changed, 1);
	assert_eq!(edits.stats.constrained, 2);
	assert_eq!(edits.patches[0].velocity, Some(1.0 / 127.0));
	assert!((edits.stats.max_velocity - 0.27).abs() < 0.00001);
	assert!((edits.stats.rms_velocity - 0.27 / 2.0_f64.sqrt()).abs() < 0.00001);
}

#[test]
fn first_chord_strums_from_zero_and_next_attack_cannot_cross_it() {
	let p = song([
		note(60, 0, 120),
		note(64, 0, 120),
		note(67, 0, 120),
		note(70, 50, 120),
	]);
	let s = Settings {
		bias_ms: -10.0,
		strum_ms: -24.0,
		..controls()
	};
	let after = apply(&p, &all(&p, s));
	let notes = clip(&after).notes();
	assert_eq!(
		notes
			.iter()
			.map(|n| (n.pitch, n.start.0))
			.collect::<Vec<_>>(),
		[(67, 0), (64, 24), (60, 48), (70, 49)]
	);
}

#[test]
fn all_profiles_keep_dense_partial_selections_in_order_and_in_bounds() {
	let p = song((0..32).flat_map(|i| {
		[35, 38, 42, 60, 67].into_iter().map(move |pitch| {
			let mut n = note(pitch, i * 120, 120);
			n.id = NoteId(Uuid::from_u128((i * 128 + i64::from(pitch)) as u128));
			n
		})
	}));
	let original = clip(&p).notes();
	let ids = original
		.iter()
		.enumerate()
		.filter(|(i, _)| i % 7 != 0)
		.map(|(_, n)| n.id)
		.collect();
	for profile in Profile::ALL {
		for sign in [-1.0, 1.0] {
			let s = Settings {
				timing_ms: 60.0,
				bias_ms: 80.0 * sign,
				length_pct: 40.0,
				velocity: 40,
				strum_ms: 100.0 * sign,
				accents: 1.0,
				swing: 0.75,
				..Settings::preset(profile)
			};
			let edits = plan(&p, clip(&p).id, &ids, &s).unwrap();
			let after = apply(&p, &edits);
			let mut releases = [0; 128];
			let mut floor = 0;
			for group in original.as_chunks::<5>().0 {
				let mut following = floor;
				for old in group {
					let n = clip(&after)
						.notes()
						.iter()
						.find(|n| n.id == old.id)
						.unwrap();
					if !ids.contains(&n.id) {
						assert_eq!(n, old);
					}
					assert!(n.start.0 >= floor);
					assert!(n.start.0 >= releases[n.pitch as usize]);
					assert!(n.length.0 > 0 && n.start + n.length <= clip(&p).length);
					assert!((1.0 / 127.0..=1.0).contains(&n.velocity));
					releases[n.pitch as usize] = n.start.0 + n.length.0;
					following = following.max(n.start.0 + 1);
				}
				floor = following;
			}
		}
	}
}

#[test]
fn expression_only_and_existing_overhangs_survive_velocity_edits() {
	let mut n = note(70, 3 * PPQ, 2 * PPQ);
	n.timbre.push(NoteValuePoint {
		tick: Tick(100),
		value: 0.9,
	});
	let p = song([n, note(72, 3 * PPQ, 2 * PPQ)]);
	let s = Settings {
		accents: 1.0,
		..controls()
	};
	let edits = all(&p, s);
	assert_eq!(edits.stats.changed, 2);
	assert!(
		edits
			.patches
			.iter()
			.all(|e| e.length.is_none() && e.start.is_none())
	);
	let varied = all(
		&p,
		Settings {
			length_pct: 40.0,
			..s
		},
	);
	assert!(varied.patches[0].length.is_none());
}

#[test]
fn profile_phrasing_changes_voicing_and_articulation_without_timing_noise() {
	let p = song((0..4).flat_map(|i| [note(60, i * PPQ, 480), note(67, i * PPQ, 480)]));
	let perform = |profile| {
		apply(
			&p,
			&all(
				&p,
				Settings {
					profile,
					accents: 1.0,
					length_pct: 30.0,
					..controls()
				},
			),
		)
	};
	let keys = perform(Profile::Keys);
	let strings = perform(Profile::Strings);
	let guitar = perform(Profile::Guitar);
	let melody = perform(Profile::Melody);
	assert!(clip(&keys).notes()[1].velocity > clip(&keys).notes()[0].velocity);
	assert!(clip(&guitar).notes()[1].velocity < clip(&guitar).notes()[0].velocity);
	assert!(clip(&strings).notes()[4].velocity > clip(&strings).notes()[0].velocity);
	for (i, n) in clip(&strings).notes().iter().enumerate() {
		assert!(n.length.0 >= 480);
		assert!(n.length >= clip(&guitar).notes()[i].length);
		assert!(n.length >= clip(&melody).notes()[i].length);
		assert_eq!(n.start, clip(&p).notes()[i].start);
	}
}
