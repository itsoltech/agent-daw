//! Stereo envelopes for the song grid and for externally keyed one-shots.

use super::{FactoryPreset, preset};
use crate::effects::volume_shaper::{INFO, POINT_START, POINTS};
use Clock::{Beat, Sidechain};

enum Clock {
	Beat(u8),
	Sidechain {
		time: f32,
		threshold: f32,
		hold: f32,
	},
}

// Keep the 17 gains in playback order. Resolve point IDs at compile time so
// presets store ordinary parameter maps, just like edits made in the graph.
const fn curve(
	clock: Clock,
	shape: f32,
	depth: f32,
	smooth: f32,
	points: [u8; POINTS],
) -> [(&'static str, f32); POINT_START + POINTS] {
	let (mode, sync, time, threshold, hold) = match clock {
		Beat(step) => (0.0, step as f32, 300.0, -24.0, 80.0),
		Sidechain {
			time,
			threshold,
			hold,
		} => (1.0, 9.0, time, threshold, hold),
	};
	let controls = [mode, sync, time, threshold, hold, shape, depth, smooth];
	let mut params = [("", 0.0); POINT_START + POINTS];
	let mut i = 0;
	while i < params.len() {
		let value = if i < POINT_START {
			controls[i]
		} else {
			points[i - POINT_START] as f32
		};
		params[i] = (INFO.params[i].id, value);
		i += 1;
	}
	params
}

pub(super) const PRESETS: &[FactoryPreset] = &[
	preset(
		"Four to the Floor",
		"A deep quarter-note cut for a house bass. The level starts falling just before each \
		 kick and returns in time for the offbeat.",
		&curve(
			Beat(9),
			85.0,
			90.0,
			1.5,
			[
				0, 0, 4, 17, 43, 69, 87, 97, 100, 100, 100, 100, 100, 100, 100, 78, 0,
			],
		),
	),
	preset(
		"Sub Pocket",
		"Make a short 6 dB space on each downbeat. Use on a sustained sub under a short kick \
		 to keep the bass line close to full level between hits.",
		&curve(
			Beat(9),
			100.0,
			50.0,
			2.0,
			[
				0, 5, 37, 76, 96, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 0,
			],
		),
	),
	preset(
		"Offbeat Bloom",
		"Bring a wide chord up between quarter-note kicks, then pull it back before the next \
		 downbeat. Works well on a steady saw pad.",
		&curve(
			Beat(9),
			100.0,
			97.0,
			3.0,
			[
				0, 0, 0, 2, 8, 24, 53, 85, 100, 100, 97, 86, 66, 42, 19, 5, 0,
			],
		),
	),
	preset(
		"Sixteenth Chops",
		"Short, nearly square sixteenth notes with a quiet gap after each attack. Turn a \
		 sustained lead into a tight gate pattern.",
		&curve(
			Beat(3),
			24.0,
			100.0,
			0.7,
			[
				100, 100, 100, 100, 100, 100, 95, 31, 0, 0, 0, 0, 0, 0, 0, 0, 100,
			],
		),
	),
	preset(
		"Triplet Pluck",
		"Three attacks per beat with a curved decay. Use on a held chord or noise layer to \
		 add a rolling rhythm without moving the notes.",
		&curve(
			Beat(5),
			79.0,
			89.0,
			0.8,
			[
				100, 99, 86, 69, 52, 40, 31, 24, 18, 12, 8, 5, 3, 1, 0, 0, 100,
			],
		),
	),
	preset(
		"Dotted Drift",
		"Round swells every dotted eighth. Add motion to delay tails and held strings across \
		 a straight drum pattern.",
		&curve(
			Beat(7),
			100.0,
			62.0,
			5.0,
			[
				0, 4, 15, 31, 50, 69, 85, 96, 100, 96, 85, 69, 50, 31, 15, 4, 0,
			],
		),
	),
	preset(
		"Three Three Two",
		"One bar of accented eighth-note groups in 4/4. The loudest hit lands on beat one, \
		 with replies three and six eighths later.",
		&curve(
			Beat(12),
			72.0,
			93.0,
			1.2,
			[
				100, 80, 51, 24, 6, 0, 84, 74, 32, 10, 0, 0, 96, 78, 29, 0, 100,
			],
		),
	),
	preset(
		"Half Note Lift",
		"Slow rise over two beats with a late peak and a fast cut. Put this on a noise \
		 riser, cymbal wash or reversed piano chord.",
		&curve(
			Beat(11),
			44.0,
			99.0,
			2.5,
			[
				0, 1, 3, 5, 8, 11, 15, 20, 26, 34, 43, 55, 69, 85, 100, 100, 0,
			],
		),
	),
	preset(
		"Kick Lock",
		"Key from a syncopated kick for an 18 dB cut on the bass. The short recovery leaves \
		 room for closely spaced hits.",
		&curve(
			Sidechain {
				time: 160.0,
				threshold: -21.0,
				hold: 60.0,
			},
			90.0,
			87.5,
			0.8,
			[
				0, 0, 0, 3, 9, 21, 37, 56, 73, 85, 93, 98, 100, 100, 100, 100, 100,
			],
		),
	),
	preset(
		"Long Kick Arc",
		"Route the kick to the sidechain of a pad for a long, deep swell. Hold ignores \
		 small extra hits in the kick tail.",
		&curve(
			Sidechain {
				time: 420.0,
				threshold: -26.0,
				hold: 130.0,
			},
			100.0,
			96.0,
			2.0,
			[
				0, 0, 0, 1, 4, 9, 17, 28, 42, 57, 72, 84, 92, 97, 99, 100, 100,
			],
		),
	),
	preset(
		"Vocal Space",
		"Key a synth bus from the lead vocal. Each phrase opens a gentle 4 dB pocket, \
		 followed by a slow recovery that keeps consonants clear.",
		&curve(
			Sidechain {
				time: 560.0,
				threshold: -31.0,
				hold: 180.0,
			},
			100.0,
			37.0,
			7.0,
			[0, 0, 0, 0, 0, 0, 0, 6, 16, 29, 45, 61, 75, 86, 94, 99, 100],
		),
	),
	preset(
		"Ghost Rebound",
		"Trigger from a rimshot or snare. Each hit cuts the pad twice, with a shallower \
		 second dip 160 ms later.",
		&curve(
			Sidechain {
				time: 320.0,
				threshold: -22.0,
				hold: 110.0,
			},
			68.0,
			84.0,
			1.4,
			[
				0, 0, 17, 67, 95, 100, 97, 56, 24, 26, 42, 65, 81, 92, 98, 100, 100,
			],
		),
	),
];

#[cfg(test)]
mod tests {
	use super::*;
	use crate::effects::volume_shaper::VolumeShaper;
	use crate::{Processor, Transport};

	#[test]
	fn every_patch_has_a_distinct_audible_shape_at_the_expected_depth() {
		assert_eq!(PRESETS.len(), 12);
		let mut curves = Vec::new();
		for p in PRESETS {
			let mut fx = VolumeShaper::new();
			let mut depth = 0.0;
			let mut keyed = false;
			for &(id, v) in p.params {
				fx.set_param(INFO.param_index(id).unwrap(), v);
				match id {
					"depth" => depth = v,
					"mode" => keyed = v == 1.0,
					_ => {}
				}
			}
			let points = &p.params[POINT_START..];
			assert!(!curves.contains(&points), "{}", p.name);
			curves.push(points);
			fx.prepare(48_000.0, 256);
			let mut min = 1.0_f32;
			let mut max = 0.0_f32;
			// A full bar at 120 BPM. Use a single impulse for the keyed patches.
			for i in 0..375 {
				let mut l = [1.0; 256];
				if i == 1 && keyed {
					let mut key = [0.0; 256];
					key[0] = 1.0;
					fx.set_sidechain(&key, &key);
				}
				fx.process(&mut l, &mut [1.0; 256], &[], &Transport::default());
				if i == 0 && keyed {
					assert_eq!(l, [1.0; 256]);
				}
				for gain in l {
					assert!((0.0..=1.0).contains(&gain));
					min = min.min(gain);
					max = max.max(gain);
				}
			}
			assert!(
				(min - (1.0 - depth * 0.01)).abs() < 0.01,
				"{}: minimum {min}",
				p.name
			);
			assert!(max > 0.98, "{}: peak {max}", p.name);
		}
	}
}
