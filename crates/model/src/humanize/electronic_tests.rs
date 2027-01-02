use std::collections::BTreeSet;

use cadenza_core::{ClipId, LinkId, MeterChange, NoteId, PPQ, TempoMap, Tick};
use uuid::Uuid;

use crate::humanize::{Profile, Settings, plan};
use crate::{Clip, Document, Note, Project, Track, TrackKind};

const PROFILES: [Profile; 6] = [
	Profile::ClubDrums,
	Profile::SubBass,
	Profile::Pulse,
	Profile::Pads,
	Profile::Lead,
	Profile::Percussion,
];

fn preset(profile: Profile) -> Settings {
	Settings {
		anchor: 0.0,
		preserve: 0.0,
		phrase: 0.0,
		expression: 0.0,
		..Settings::preset(profile)
	}
}

fn articulated(profile: Profile) -> Settings {
	Settings {
		timing_ms: 0.0,
		velocity: 0,
		accents: 1.0,
		..preset(profile)
	}
}

fn note(pitch: u8, at: i64, length: i64) -> Note {
	Note::new(pitch, Tick(at), Tick(length), 0.6)
}

fn song(notes: impl IntoIterator<Item = Note>) -> Project {
	let mut p = Project::new("Performance");
	p.tempo = TempoMap::constant(125.0); // Two ticks per millisecond.
	let mut track = Track::new("Part", TrackKind::Instrument);
	let notes = notes.into_iter().enumerate().map(|(i, mut n)| {
		n.id = NoteId(Uuid::from_u128(i as u128 + 1));
		n
	});
	track
		.clips
		.push(Clip::midi("Part", Tick::ZERO, Tick(4 * PPQ)).with_notes(notes));
	p.tracks.push(track);
	p
}

fn play(p: &Project, s: Settings) -> Vec<Note> {
	let clip = p.tracks[0].clips[0].id;
	let take = plan(p, clip, &BTreeSet::new(), &s).unwrap();
	let mut doc = Document::new(p.clone());
	if let Some(command) = take.command(clip) {
		doc.execute(command).unwrap();
	}
	doc.project().tracks[0].clips[0].notes().to_vec()
}

#[test]
fn club_protects_every_kick_and_tracks_hat_sticking_independently_of_the_fill() {
	let mut ghost = note(40, 1200, 100);
	ghost.velocity = 0.3;
	let p = song([
		note(35, 0, 100),
		note(42, 0, 100),
		note(36, 240, 100),
		note(44, 480, 100),
		note(35, 773, 100),
		note(38, 960, 100),
		note(46, 960, 100),
		ghost,
		note(50, 2880, 100),
		note(47, 3120, 100),
		note(45, 3360, 100),
		note(41, 3600, 100),
	]);
	let s = Settings {
		bias_ms: 8.0,
		swing: 0.5,
		..articulated(Profile::ClubDrums)
	};
	let kicks = |notes: &[Note]| {
		notes
			.iter()
			.filter(|n| matches!(n.pitch, 35 | 36))
			.map(|n| n.start.0)
			.collect::<Vec<_>>()
	};
	let notes = play(&p, s);
	assert_eq!(kicks(&notes), [0, 240, 773]);
	assert_eq!(
		kicks(&play(
			&p,
			Settings {
				protect_downbeat: false,
				..s
			}
		)),
		[16, 316, 789]
	);
	let hit = |pitch| notes.iter().find(|n| n.pitch == pitch).unwrap();
	assert!(hit(42).velocity > hit(44).velocity && hit(46).velocity > hit(44).velocity);
	assert_eq!(hit(38).start, Tick(982));
	assert!(hit(38).velocity > 0.6 && hit(40).velocity < 0.3);
	assert!(
		notes[8..]
			.windows(2)
			.all(|pair| pair[0].velocity < pair[1].velocity)
	);
}

#[test]
fn sub_locks_only_exact_dotted_beats_after_the_pickup_and_clears_the_next_attack() {
	let mut p = song([
		note(32, 480, 480),
		note(34, 960, 960),
		note(32, 1920, 240),
		note(34, 2173, 240),
	]);
	p.tracks[0].clips[0].start = Tick(4 * PPQ - 480);
	p.time_signature_changes.push(MeterChange {
		bar: 1,
		numerator: 6,
		denominator: 8,
	});
	let s = Settings {
		bias_ms: 10.0,
		..articulated(Profile::SubBass)
	};
	let notes = play(&p, s);
	assert_eq!(
		notes.iter().map(|n| n.start.0).collect::<Vec<_>>(),
		[480, 980, 1920, 2193]
	);
	assert!(notes[0].velocity > notes[1].velocity);
	assert!(notes.windows(2).all(|pair| pair[0].end() < pair[1].start));
	assert_eq!(
		play(
			&p,
			Settings {
				protect_downbeat: false,
				..s
			}
		)[2]
		.start,
		Tick(1940)
	);
}

#[test]
fn repeated_pulse_has_a_lighter_velocity_and_a_clearer_release_than_a_pitch_change() {
	let part = |pitch| song([note(60, 0, 240), note(pitch, 240, 240), note(67, 480, 240)]);
	let s = articulated(Profile::Pulse);
	let repeated = play(&part(60), s);
	let moving = play(&part(64), s);
	assert!(repeated[1].velocity < moving[1].velocity);
	assert!(repeated[0].length < moving[0].length);
	assert!(repeated[1].length < moving[1].length);
	assert!(repeated[1].length.0 <= 214);
	assert!(moving[0].velocity > moving[1].velocity && moving[1].velocity < moving[2].velocity);
}

#[test]
fn pad_roll_follows_the_tempo_across_voices_and_leaves_played_rolls_alone() {
	let mut p = song([
		note(48, 0, 960),
		note(55, 0, 960),
		note(64, 0, 960),
		note(48, 1440, 960),
		note(55, 1450, 960),
		note(64, 1460, 960),
	]);
	p.tracks[0].clips[0].start = Tick(PPQ);
	p.tempo.set_point(Tick(PPQ + 10), 62.5);
	for strum_ms in [20.0, -20.0] {
		let notes = play(
			&p,
			Settings {
				strum_ms,
				..articulated(Profile::Pads)
			},
		);
		// 5 ms at two ticks/ms followed by 7 and 15 ms at one tick/ms.
		assert_eq!(
			notes.iter().map(|n| n.start.0).collect::<Vec<_>>(),
			[0, 17, 25, 1440, 1450, 1460]
		);
		assert_eq!(notes[0].pitch, if strum_ms > 0.0 { 48 } else { 64 });
		assert!(notes[1].velocity < notes[0].velocity && notes[1].velocity < notes[2].velocity);
		assert!(notes.iter().all(|n| (961..=1005).contains(&n.length.0)));
	}
}

#[test]
fn lead_connects_small_intervals_but_breathes_on_repeats_and_restarts_after_a_pause() {
	let mut p = song([
		note(60, 0, 460),
		note(62, 480, 480),
		note(65, 960, 480),
		note(65, 1440, 480),
		note(67, 2640, 480),
	]);
	let s = articulated(Profile::Lead);
	let notes = play(&p, s);
	assert!((480..=492).contains(&notes[0].length.0));
	assert!((481..=492).contains(&notes[1].length.0));
	assert!(notes[2].length.0 < 480 && notes[3].length.0 < 480);
	assert!(notes[3].velocity < 0.6 && notes[4].velocity > 0.6);
	// The same written gap now lasts 20 ms, too long for a slur.
	p.tempo.set_point(Tick(460), 62.5);
	assert!(play(&p, s)[0].length.0 < 460);
}

#[test]
fn mallets_alternate_then_restart_after_silence_even_in_the_gm_drum_range() {
	let p = song([
		note(35, 0, 160),
		note(38, 240, 160),
		note(36, 480, 160),
		note(40, 1920, 160),
	]);
	let notes = play(
		&p,
		Settings {
			bias_ms: 5.0,
			snare_ms: 50.0,
			protect_downbeat: true,
			..articulated(Profile::Percussion)
		},
	);
	assert_eq!(
		notes.iter().map(|n| n.start.0).collect::<Vec<_>>(),
		[10, 250, 490, 1930]
	);
	for (i, n) in notes.iter().enumerate() {
		assert_eq!(n.velocity < 0.6, i == 1);
		assert_eq!(n.length.0 < 160, i == 1);
	}
}

#[test]
fn a_partial_take_keeps_its_context_and_respects_shorter_linked_instances() {
	let mut p = song([
		note(42, 0, 120),
		note(44, 240, 120),
		note(46, 470, 120),
		note(60, 490, 120),
		note(64, 960, 120),
		note(67, 960, 120),
		note(72, 960, 120),
	]);
	let clips = &mut p.tracks[0].clips;
	clips[0].link = Some(LinkId::new());
	clips.push(Clip {
		id: ClipId::new(),
		start: Tick(4 * PPQ),
		length: Tick(480),
		..clips[0].clone()
	});
	let c = &p.tracks[0].clips[0];
	let ids = [1, 2, 6]
		.map(|i| c.notes()[i].id)
		.into_iter()
		.collect::<BTreeSet<_>>();
	for profile in PROFILES {
		let s = Settings {
			bias_ms: 30.0,
			..preset(profile)
		};
		let full = plan(&p, c.id, &BTreeSet::new(), &s).unwrap();
		let partial = plan(&p, c.id, &ids, &s).unwrap();
		assert_eq!(
			partial.patches,
			full.patches
				.into_iter()
				.filter(|e| ids.contains(&e.id))
				.collect::<Vec<_>>()
		);
		assert_eq!(partial.patches, plan(&p, c.id, &ids, &s).unwrap().patches);
		assert_ne!(
			partial.patches,
			plan(&p, c.id, &ids, &Settings { seed: 9, ..s })
				.unwrap()
				.patches
		);
		let mut doc = Document::new(p.clone());
		doc.execute(partial.command(c.id).unwrap()).unwrap();
		let copies = &doc.project().tracks[0].clips;
		assert!(copies[0].same_midi_content(&copies[1]));
		assert_eq!(copies[0].notes()[2].start, Tick(479));
		assert_eq!(copies[0].notes()[3], c.notes()[3]);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &p);
	}
}

#[test]
fn disabling_controls_is_exact_and_grouped_timing_remains_one_bounded_draw() {
	let p = song(
		[240, 720, 1200, 1920]
			.into_iter()
			.flat_map(|at| [35, 38, 42, 60, 67].map(|pitch| note(pitch, at, 120))),
	);
	let clip = &p.tracks[0].clips[0];
	for profile in PROFILES {
		let silent = Settings {
			accents: 0.0,
			strum_ms: 0.0,
			snare_ms: 0.0,
			length_pct: 0.0,
			group_chords: true,
			protect_downbeat: false,
			..articulated(profile)
		};
		assert!(
			plan(&p, clip.id, &BTreeSet::new(), &silent)
				.unwrap()
				.patches
				.is_empty()
		);
		let notes = play(
			&p,
			Settings {
				timing_ms: 20.0,
				..silent
			},
		);
		for (chord, original) in notes
			.as_chunks::<5>()
			.0
			.iter()
			.zip(clip.notes().as_chunks::<5>().0)
		{
			assert!(chord.iter().all(|n| n.start == chord[0].start));
			assert!(chord[0].start.0.abs_diff(original[0].start.0) <= 40);
		}
	}
}
