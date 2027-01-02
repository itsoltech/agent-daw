//! Track velocity variation changes the performance at playback. Humanize
//! writes editable note curves only when the user requests them.
mod common;

use cadenza_dsp::MidiEvent;
use cadenza_engine::{Graph, Player, RenderOptions, StereoBuffer, compile, render_offline};
use cadenza_model::humanize::{Profile, Settings, plan};
use cadenza_model::{ArpStep, Arpeggiator, Device, Document, Project, SampleZone};
use common::*;

const SR: u32 = 48_000;
const SIXTEENTH: usize = 6_000; // 120 BPM

// Keep the synth's own randomization off. With no filter envelope and a
// short release we can measure the exact boundaries of each isolated hit.
fn voice() -> Device {
	synth()
		.with_param("amp_release", 1.0)
		.with_param("velocity_sensitivity", 100.0)
		.with_param("filter_env_amount", 0.0)
}

fn pulses(arp: bool) -> Project {
	// A pitched C at GM kick number 36 must still vary. Offset the written
	// notes from the grid so even the first attack can shift in either direction.
	let notes = if arp {
		vec![(36, 0.0, 2.0)]
	} else {
		(0..8)
			.map(|i| (36, 0.0625 + f64::from(i) * 0.25, 0.125))
			.collect()
	};
	let mut track = instrument_track("Pulse", voice(), &notes, 2.0);
	if arp {
		track.arpeggiator = Some(Box::new(Arpeggiator {
			steps: vec![ArpStep {
				gate: 50,
				..Default::default()
			}],
			..Default::default()
		}));
	}
	project(vec![track])
}

fn play(graph: &mut Graph, frames: usize) -> StereoBuffer {
	let mut out = StereoBuffer {
		sample_rate: SR,
		left: vec![0.0; frames],
		right: vec![0.0; frames],
	};
	for (l, r) in out.left.chunks_mut(173).zip(out.right.chunks_mut(173)) {
		graph.process(l, r);
	}
	out
}

#[test]
fn repeated_notes_and_arp_steps_vary_without_moving_or_rewriting_the_score() {
	let span = |hit: &[f32]| {
		(
			hit.iter().position(|&x| x != 0.0).unwrap(),
			hit.iter().rposition(|&x| x != 0.0).unwrap(),
		)
	};
	for arp in [false, true] {
		let mut song = pulses(arp);
		let clips = song.tracks[0].clips.clone();
		let midi = cadenza_midi_io::export_project(&song).unwrap();
		assert_eq!(song.tracks[0].velocity_variation, 0);
		let dry = render_offline(&song, &opts(2.0)).unwrap();
		song.tracks[0].velocity_variation = 100;
		let wet = render_offline(&song, &opts(2.0)).unwrap();
		assert_finite(&wet);
		assert!(max_diff(&dry, &wet) > 0.001, "arp={arp}");
		let mut levels = Vec::new();
		for (a, b) in dry
			.left
			.as_chunks::<SIXTEENTH>()
			.0
			.iter()
			.zip(wet.left.as_chunks::<SIXTEENTH>().0)
		{
			assert_eq!(span(a), span(b), "arp={arp}");
			levels.push(rms(b));
		}
		assert_eq!(levels.len(), 8);
		// In the arp case all eight attacks came from one held note. A single
		// velocity change before the arp would leave every step equally loud.
		assert!(
			levels.iter().any(|v| (v - levels[0]).abs() > 0.0001),
			"{levels:?}"
		);
		assert_eq!(song.tracks[0].clips, clips);
		assert_eq!(cadenza_midi_io::export_project(&song).unwrap(), midi);
		song.tracks[0].velocity_variation = 0;
		assert_eq!(
			max_diff(&dry, &render_offline(&song, &opts(2.0)).unwrap()),
			0.0
		);
	}
}

#[test]
fn seeking_and_resetting_reproduce_the_same_absolute_attacks() {
	for arp in [false, true] {
		let mut song = pulses(arp);
		song.tracks[0].velocity_variation = 87;
		let expected = render_offline(&song, &opts(2.0)).unwrap();
		let other = render_offline(
			&song,
			&RenderOptions {
				block_size: 73,
				..opts(2.0)
			},
		)
		.unwrap();
		assert_eq!(max_diff(&expected, &other), 0.0);
		let mut graph = compile(&song, SR, 173).unwrap();
		graph.play();
		play(&mut graph, 7_123);
		// No tails cross this boundary. The arp must chase the held C and
		// continue at step four, including that step's velocity.
		graph.seek(beats(1.0));
		let half = expected.len() / 2;
		let tail = play(&mut graph, half);
		assert!(
			tail.left == expected.left[half..] && tail.right == expected.right[half..],
			"arp={arp}"
		);
		graph.stop();
		graph.seek(beats(0.0));
		graph.play();
		assert_eq!(max_diff(&expected, &play(&mut graph, expected.len())), 0.0);
	}
}

#[test]
fn a_chased_note_keeps_the_velocity_of_its_original_song_tick() {
	let mut song = pulses(true);
	let track = &mut song.tracks[0];
	track.velocity_variation = 100;
	track.arpeggiator.as_mut().unwrap().enabled = false;
	track.clips[0].start = beats(0.5);
	let full = render_offline(&song, &opts(2.0)).unwrap();

	// Rewrite the same attack in a clip that begins earlier. The absolute
	// score tick is unchanged, and the bypassed arp can be removed entirely.
	let mut written = instrument_track("Written", voice(), &[(36, 0.5, 2.0)], 2.5);
	written.velocity_variation = 100;
	let same = render_offline(&project(vec![written]), &opts(2.0)).unwrap();
	assert_eq!(max_diff(&full, &same), 0.0);

	// The synth starts a fresh voice on a seek. Compare its attack with
	// the original one, even though playback begins half a beat later.
	let mut range = opts(2.0);
	range.start = beats(1.0);
	let chased = render_offline(&song, &range).unwrap();
	let onset = 2 * SIXTEENTH;
	assert!(rms(&chased.left) > 0.001);
	assert!(chased.left == full.left[onset..onset + chased.len()]);
	assert!(chased.right == full.right[onset..onset + chased.len()]);
}

#[test]
fn both_live_schedule_swap_paths_keep_the_track_variation() {
	let mut song = pulses(false);
	song.tracks[0].velocity_variation = 100;
	let reference = render_offline(&song, &opts(2.0)).unwrap();
	let track = song.tracks[0].id;
	let clips = std::mem::take(&mut song.tracks[0].clips);
	// Start playback, then install the edited schedule before the first note.
	let mut graph = compile(&song, SR, 173).unwrap();
	graph.play();
	let mut swap = graph.prepare_schedule(track, &clips, &song.tempo).unwrap();
	let intro = 256;
	assert_eq!(peak(&play(&mut graph, intro).left), 0.0);
	assert!(graph.swap_schedule(&mut swap));
	let tail = play(&mut graph, reference.len() - intro);
	assert!(tail.left == reference.left[intro..] && tail.right == reference.right[intro..]);

	let (mut player, mut device) = Player::virtual_device(SR, 0);
	player.load(&song).unwrap();
	player.play().unwrap();
	let mut audio = vec![0.0; 2 * reference.len()];
	device.process(&mut audio[..2 * intro], &[]);
	assert!(player.set_track_clips(track, &clips, &song.tempo).unwrap());
	device.process(&mut audio[2 * intro..], &[]);
	assert!(
		audio
			.as_chunks::<2>()
			.0
			.iter()
			.enumerate()
			.all(|(i, frame)| *frame == [reference.left[i], reference.right[i]])
	);
}

#[test]
fn live_keys_keep_their_velocity_until_an_arp_generates_new_attacks() {
	for arp in [false, true] {
		let mut song = pulses(true);
		song.tracks[0].arpeggiator.as_mut().unwrap().enabled = arp;
		let preview = |song: &Project| {
			let mut graph = compile(song, SR, 173).unwrap();
			assert!(graph.set_monitor_track(Some(song.tracks[0].id)));
			assert!(graph.push_live_event(MidiEvent::NoteOn {
				offset: 0,
				pitch: 36,
				velocity: 0.9
			}));
			play(&mut graph, 8 * SIXTEENTH)
		};
		let original = preview(&song);
		let written = render_offline(&song, &opts(2.0)).unwrap();
		assert_eq!(max_diff(&original, &written), 0.0);
		assert!(rms(&original.left) > 0.001);
		song.tracks[0].velocity_variation = 100;
		let varied = preview(&song);
		if arp {
			assert!(max_diff(&original, &varied) > 0.001);
			// Scheduled input to the arp must not receive the variation twice.
			let scheduled = render_offline(&song, &opts(2.0)).unwrap();
			assert_eq!(max_diff(&varied, &scheduled), 0.0);
		} else {
			assert_eq!(max_diff(&original, &varied), 0.0);
		}
	}
}

#[test]
fn drum_kicks_are_protected_while_snares_and_hats_vary() {
	let wav = write_sine_wav(
		"velocity-pad.wav",
		SR,
		1,
		(hound::SampleFormat::Float, 32),
		220.0,
		0.5,
		0.06,
	);
	let hits = [
		(35, 0.0, 0.125),
		(36, 0.25, 0.125),
		(38, 0.5, 0.125),
		(42, 0.75, 0.125),
	];
	for id in ["drum_machine", "drum_designer", "drum_sampler"] {
		let mut kit = Device::builtin(id, "Kit");
		if id == "drum_sampler" {
			kit.zones = hits
				.iter()
				.map(|&(pitch, _, _)| SampleZone::pad(&wav, pitch))
				.collect();
		}
		let mut song = project(vec![instrument_track("Drums", kit, &hits, 1.0)]);
		let dry = render_offline(&song, &opts(1.0)).unwrap();
		song.tracks[0].velocity_variation = 100;
		let wet = render_offline(&song, &opts(1.0)).unwrap();
		let end = 2 * SIXTEENTH;
		assert!(peak(&dry.left[..end]) > 0.01, "{id}");
		assert!(
			dry.left[..end] == wet.left[..end] && dry.right[..end] == wet.right[..end],
			"{id}"
		);
		assert!(max_diff(&dry, &wet) > 0.0001, "{id}");
	}
}

#[test]
fn lead_expression_alone_changes_the_sustain_and_undo_restores_the_render() {
	let song = project(vec![instrument_track(
		"Lead",
		voice(),
		&[(69, 0.0, 2.0)],
		2.0,
	)]);
	let before = render_offline(&song, &opts(2.0)).unwrap();
	let clip = song.tracks[0].clips[0].id;
	let settings = Settings {
		timing_ms: 0.0,
		velocity: 0,
		length_pct: 0.0,
		accents: 0.0,
		anchor: 0.0,
		preserve: 0.0,
		phrase: 0.0,
		expression: 1.0,
		..Settings::preset(Profile::Lead)
	};
	let performance = plan(&song, clip, &Default::default(), &settings).unwrap();
	assert_eq!(performance.stats.expression_changed, 1);
	let patch = &performance.patches[0];
	assert!(patch.pitch.is_none() && patch.velocity.is_none());
	assert!(patch.start.is_none() && patch.length.is_none());
	assert!(patch.bend.is_some() && patch.pressure.is_some() && patch.timbre.is_some());
	let mut doc = Document::new(song);
	doc.execute(performance.command(clip).unwrap()).unwrap();
	let after = render_offline(doc.project(), &opts(2.0)).unwrap();
	assert_finite(&after);
	assert!(before.left[..512] == after.left[..512]);
	assert!(max_diff(&before, &after) > 0.01);
	doc.undo().unwrap();
	assert_eq!(
		max_diff(&before, &render_offline(doc.project(), &opts(2.0)).unwrap()),
		0.0
	);
}
