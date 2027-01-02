//! Scheduled MIDI, live MIDI and an offline bounce all use the same arpeggiator.
mod common;

use cadenza_dsp::MidiEvent;
use cadenza_engine::{RenderOptions, compile, render_offline};
use cadenza_model::{ArpMode, ArpStep, Arpeggiator, Project};
use common::*;

#[test]
fn custom_table_survives_moving_the_song_without_the_source_wav() {
	let song = chord();
	let track = &song.tracks[0];
	let id = track.id;
	let device = track.instrument.as_ref().unwrap();
	let source = write_sine_wav(
		"cycle.wav",
		48000,
		2,
		(hound::SampleFormat::Int, 16),
		48000. / 2048.,
		0.75,
		2048. / 48000.,
	);
	let before = render_offline(&song, &opts(1.)).unwrap();
	let cmd = cadenza_engine::wavetable::import(device, Some(id), 0, &source).unwrap();
	let mut doc = cadenza_model::Document::new(song);
	doc.execute(cmd).unwrap();
	std::fs::remove_file(source).unwrap();
	let path = tmp_path("embedded-table.cdz");
	doc.project().save_json(&path).unwrap();
	let loaded = Project::load_json(&path).unwrap();
	assert!(compile(&loaded, 48000, 256).unwrap().warnings().is_empty());
	let custom = render_offline(&loaded, &opts(1.)).unwrap();
	assert!(rms(&custom.left) > 0.01);
	assert!(max_diff(&before, &custom) > 0.01);
	doc.undo().unwrap();
	assert_eq!(
		max_diff(&before, &render_offline(doc.project(), &opts(1.)).unwrap()),
		0.
	);
	doc.redo().unwrap();
	assert_eq!(
		max_diff(&custom, &render_offline(doc.project(), &opts(1.)).unwrap()),
		0.
	);
}

#[test]
fn inconsistent_or_nonfinite_wavetables_are_rejected_before_editing() {
	let device = synth();
	for (len, value) in [
		(255, 0.1),
		(64, 0.),
		(2048, 0.5),
		(128, f32::NAN),
		(256, f32::INFINITY),
	] {
		let file = tmp_path("invalid-cycle.wav");
		let mut writer = hound::WavWriter::create(
			&file,
			hound::WavSpec {
				channels: 1,
				sample_rate: 48000,
				bits_per_sample: 32,
				sample_format: hound::SampleFormat::Float,
			},
		)
		.unwrap();
		for _ in 0..len {
			writer.write_sample(value).unwrap();
		}
		writer.finalize().unwrap();
		assert!(cadenza_engine::wavetable::import(&device, None, 1, &file).is_err());
	}
	assert!(cadenza_engine::wavetable::decode("bad").is_err());
	assert!(cadenza_engine::wavetable::decode(&"A".repeat(200_000)).is_err());
}

#[test]
fn shaper_follows_a_muted_pre_fader_key_in_either_track_order() {
	let mut key = synth_track("Ghost kick", &[(48, 1., 0.125)], 2.);
	key.channel.mute = true;
	let mut pad = synth_track("Hold", &[(55, 0., 2.)], 2.);
	let dry = render_offline(&project(vec![pad.clone()]), &opts(2.)).unwrap();
	pad.channel.inserts.push(
		cadenza_model::Device::builtin("volume_shaper", "Pump")
			.with_param("mode", 1.)
			.with_param("threshold", -48.)
			.with_param("time", 200.)
			.with_param("depth", 100.)
			.with_param("smooth", 0.)
			.with_sidechain(key.id, true),
	);
	let mut p = project(vec![pad, key]);
	let wet = render_offline(&p, &opts(2.)).unwrap();
	assert_eq!(&wet.left[..24000], &dry.left[..24000]);
	let early = 24050..24500;
	assert!(rms(&wet.left[early.clone()]) < rms(&dry.left[early]) * 0.1);
	assert_eq!(&wet.left[36000..], &dry.left[36000..]);
	p.tracks.reverse();
	let reversed = render_offline(
		&p,
		&RenderOptions {
			block_size: 173,
			..opts(2.)
		},
	)
	.unwrap();
	assert_eq!(max_diff(&wet, &reversed), 0.);
	let insert = &mut p.tracks[1].channel.inserts[0];
	insert.sidechain.as_mut().unwrap().pre_fader = false;
	let post = render_offline(&p, &opts(2.)).unwrap();
	assert_eq!(max_diff(&dry, &post), 0.);
}

fn chord() -> Project {
	let mut t = synth_track("Chord", &[(60, 0., 2.), (64, 0., 2.), (67, 0., 2.)], 2.);
	t.arpeggiator = Some(Box::new(Arpeggiator {
		mode: ArpMode::UpDown,
		steps: vec![ArpStep {
			gate: 50,
			..Default::default()
		}],
		..Default::default()
	}));
	project(vec![t])
}

#[test]
fn arpeggio_matches_written_notes_and_bypass_restores_the_original_chord() {
	let mut source = chord();
	let written: Vec<_> = [60, 64, 67, 64, 60, 64, 67, 64]
		.into_iter()
		.enumerate()
		.map(|(i, k)| (k, i as f64 / 4., 0.125))
		.collect();
	let score = project(vec![synth_track("Written", &written, 2.)]);
	let path = tmp_path("arp.cdz");
	source.save_json(&path).unwrap();
	let reopened = Project::load_json(&path).unwrap();
	assert_eq!(reopened.tracks[0].clips[0].notes().len(), 3);
	let options = opts(2.);
	let reference = render_offline(&score, &options).unwrap();
	let arpeggio = render_offline(
		&reopened,
		&RenderOptions {
			block_size: 73,
			..opts(2.)
		},
	)
	.unwrap();
	assert!(rms(&arpeggio.left) > 0.01);
	assert_eq!(max_diff(&arpeggio, &reference), 0.);
	source.tracks[0].arpeggiator.as_mut().unwrap().enabled = false;
	let bypass = render_offline(&source, &options).unwrap();
	source.tracks[0].arpeggiator = None;
	let original = render_offline(&source, &options).unwrap();
	assert_eq!(max_diff(&original, &bypass), 0.);
	assert!(max_diff(&arpeggio, &original) > 0.01);
}

#[test]
fn moving_the_monitor_releases_live_keys_without_losing_the_song() {
	let mut song = chord();
	song.tracks.push(synth_track("Other", &[], 2.));
	let reference = render_offline(&song, &opts(2.)).unwrap();
	let mut graph = compile(&song, 48_000, 256).unwrap();
	let track = song.tracks[0].id;
	graph.set_monitor_track(Some(track));
	graph.play();
	let mut left = vec![0.; reference.len()];
	let mut right = left.clone();
	for (i, (l, r)) in left.chunks_mut(256).zip(right.chunks_mut(256)).enumerate() {
		match i {
			// A live key doubles a clip note and another is held just briefly,
			// both between steps. Neither should change the next attack.
			2 => {
				for pitch in [64, 71] {
					assert!(graph.push_live_event(MidiEvent::NoteOn {
						offset: 0,
						pitch,
						velocity: 0.9,
					}));
				}
			}
			5 => assert!(graph.set_monitor_track(Some(song.tracks[1].id))),
			8 => assert!(graph.set_monitor_track(Some(track))),
			10 => assert!(graph.push_live_event(MidiEvent::AllNotesOff { offset: 0 })),
			9 => assert!(graph.push_live_event(MidiEvent::NoteOff {
				offset: 0,
				pitch: 64
			})),
			_ => {}
		}
		graph.process(l, r);
	}
	assert!(left == reference.left && right == reference.right);
}

#[test]
fn editing_an_arp_preserves_held_preview_keys_in_playing_order() {
	let mut song = chord();
	let track = song.tracks[0].id;
	let (mut player, mut dev) = cadenza_engine::Player::virtual_device(48_000, 0);
	player.load(&song).unwrap();
	for (pitch, velocity) in [(67, 0.7), (60, 0.4)] {
		player.preview_note_on(track, pitch, velocity).unwrap();
	}
	let mut block = [0.; 512];
	dev.process(&mut block, &[]);
	let arp = song.tracks[0].arpeggiator.as_mut().unwrap();
	arp.mode = ArpMode::AsPlayed;
	arp.swing = 15;
	player.load(&song).unwrap();
	let mut expected = compile(&song, 48_000, 256).unwrap();
	expected.set_monitor_track(Some(track));
	for (pitch, velocity) in [(67, 0.7), (60, 0.4)] {
		expected.push_live_event(MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity,
		});
	}
	let mut left = [0.; 256];
	let mut right = left;
	for _ in 0..64 {
		dev.process(&mut block, &[]);
		expected.process(&mut left, &mut right);
		assert!(
			block
				.as_chunks::<2>()
				.0
				.iter()
				.zip(left.into_iter().zip(right))
				.all(|(frame, (l, r))| *frame == [l, r])
		);
	}
	player.preview_all_notes_off(track).unwrap();
	dev.process(&mut block, &[]);
	player.load(&song).unwrap();
	dev.process(&mut block, &[]);
	assert_eq!(peak(&block), 0.);
}

#[test]
fn drawn_lfo_and_automated_curve_replay_after_a_loop_and_seek() {
	use cadenza_core::{ModulatorId, ParamAddress};
	use cadenza_model::{
		AutomationLane, AutomationPoint, Device, LfoShape, ModTarget, Modulator, ModulatorKind,
		Retrigger,
	};

	let mut song = chord();
	let track = &mut song.tracks[0];
	let mut shaper = Device::builtin("volume_shaper", "Pump").with_param("depth", 50.);
	shaper.modulators.push(Modulator {
		id: ModulatorId::new(),
		kind: ModulatorKind::Lfo {
			shape: LfoShape::Drawn(std::array::from_fn(|i| (i as i16 * 12 - 96) as i8)),
			rate_hz: 1.,
			sync_beats: Some(0.5),
			phase: 0.,
			retrigger: Retrigger::Transport,
		},
		targets: vec![ModTarget {
			param: "depth".into(),
			depth: 0.45,
		}],
	});
	for i in 0..=16 {
		let level = i as f32 * 6.;
		song.automation.push(AutomationLane::new(
			ParamAddress::device(Some(track.id), shaper.id, format!("p{i}")),
			vec![
				AutomationPoint::new(beats(0.), level),
				AutomationPoint::new(beats(0.673), 100. - level),
				AutomationPoint::new(beats(1.612), level),
			],
		));
	}
	track.channel.inserts.push(shaper);
	let reference = render_offline(&song, &opts(2.)).unwrap();
	assert_finite(&reference);
	let mut graph = compile(&song, 48_000, 317).unwrap();
	assert!(graph.warnings().is_empty());
	graph.set_loop(Some((beats(0.25), beats(0.9375))));
	graph.play();
	for _ in 0..100 {
		graph.process(&mut [0.; 317], &mut [0.; 317]);
	}
	graph.set_loop(None);
	graph.seek_sample(0);
	let mut left = vec![0.; reference.len()];
	let mut right = left.clone();
	for (l, r) in left.chunks_mut(317).zip(right.chunks_mut(317)) {
		graph.process(l, r);
	}
	assert!(left == reference.left && right == reference.right);
	song.tracks[0].channel.inserts[0].modulators.clear();
	let flat = render_offline(&song, &opts(2.)).unwrap();
	assert!(max_diff(&reference, &flat) > 0.01);
	song.automation.clear();
	assert!(max_diff(&flat, &render_offline(&song, &opts(2.)).unwrap()) > 0.01);
}

#[test]
fn stopped_live_chord_matches_playback_and_does_not_leak_into_transport() {
	let p = chord();
	let reference = render_offline(&p, &opts(2.)).unwrap();
	let mut graph = compile(&p, 48_000, 512).unwrap();
	assert!(graph.set_monitor_track(Some(p.tracks[0].id)));
	for pitch in [67, 60, 64] {
		assert!(graph.push_live_event(MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity: 0.9
		}));
	}
	assert!(graph.is_previewing());
	for preview in [true, false] {
		if !preview {
			graph.play();
		}
		let mut left = vec![0.; reference.len()];
		let mut right = left.clone();
		for (l, r) in left.chunks_mut(317).zip(right.chunks_mut(317)) {
			graph.process(l, r);
		}
		for (output, expected) in [(left, &reference.left), (right, &reference.right)] {
			let mismatch = output.iter().zip(expected).position(|(a, b)| a != b);
			assert_eq!(mismatch, None, "preview={preview}");
		}
	}
}
