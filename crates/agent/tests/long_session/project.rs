use std::path::Path;

use cadenza_core::Tick;
use cadenza_model::{Clip, Device, Note, Project, Track, TrackKind};

pub const STEMS: usize = 24;
pub const BARS: usize = 128;
pub const RATE: u32 = 24_000;

/// 128 bars at 120 BPM. Each audio channel repeats a different locally generated
/// one-bar loop. The other half of the session is editable four-bar MIDI parts.
pub fn arrangement(dir: &Path) -> Project {
	let mut project = Project::new("Night shift");
	for i in 0..STEMS {
		let file = dir.join(format!("stem-{i}.wav"));
		let spec = hound::WavSpec {
			channels: 1,
			sample_rate: RATE,
			bits_per_sample: 16,
			sample_format: hound::SampleFormat::Int,
		};
		let mut wav = hound::WavWriter::create(&file, spec).unwrap();
		let hz = 55.0 * 2.0_f32.powf(i as f32 / 12.0);
		for frame in 0..2 * RATE {
			let t = frame as f32 / RATE as f32;
			let phase = std::f32::consts::TAU * hz * t;
			let envelope = (-6.0 * (t % 0.5)).exp();
			let sample = (phase.sin() + 0.25 * (3.0 * phase).sin()) * envelope;
			wav.write_sample((sample * 8_000.0) as i16).unwrap();
		}
		wav.finalize().unwrap();

		let mut track = Track::new(format!("Stem {i}"), TrackKind::Audio);
		track.channel.volume_db = -18.0;
		for bar in 0..BARS {
			track.clips.push(Clip::audio(
				"Pulse",
				Tick::from_beats((bar * 4) as f64),
				Tick::from_beats(4.0),
				&file,
			));
		}
		project.tracks.push(track);
	}
	for i in 0..STEMS {
		let mut track = Track::new(format!("Keys {i}"), TrackKind::Instrument)
			.with_instrument(Device::builtin("electric_piano", "Electric piano"));
		track.channel.volume_db = -24.0;
		for section in 0..BARS / 4 {
			let notes = (0..16).map(|beat| {
				let pitch = 48 + (i % 3) * 12 + [0, 3, 7, 10][(beat + section + i) % 4];
				Note::new(
					pitch as u8,
					Tick::from_beats(beat as f64),
					Tick::from_beats(0.75),
					0.6,
				)
			});
			track.clips.push(
				Clip::midi(
					"Arpeggio",
					Tick::from_beats((section * 16) as f64),
					Tick::from_beats(16.0),
				)
				.with_notes(notes),
			);
		}
		project.tracks.push(track);
	}
	project.validate().unwrap();
	project
}
