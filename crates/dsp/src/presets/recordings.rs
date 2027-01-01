//! Recorded multisamples for the built-in sampler (see assets/samples/CREDITS.md).
//! The keyboard maps are computed at compile time. The host resolves only the selected preset.

#![expect(
	clippy::approx_constant,
	reason = "Several measured level trims are exactly -3.14 dB"
)]

use super::{FactoryPreset, FactoryZone, sampled};

/// Spread recordings in ascending pitch order to the nearest key. All velocity
/// layers and takes at a given root cover the same keys, including the keyboard
/// extremes. Pass None to keep the loop measured for each individual recording.
const fn keymap<const N: usize>(
	mut zones: [FactoryZone; N],
	forward_loop: Option<(f64, f64, f64)>,
) -> [FactoryZone; N] {
	let mut i = 0;
	let mut low = 0;
	while i < N {
		let root = zones[i].root_key;
		let mut next = i + 1;
		while next < N && zones[next].root_key == root {
			next += 1;
		}
		let high = if next == N {
			127
		} else {
			assert!(root < zones[next].root_key);
			(root + zones[next].root_key) / 2
		};
		while i < next {
			zones[i].key_low = low;
			zones[i].key_high = high;
			if forward_loop.is_some() {
				zones[i].forward_loop = forward_loop;
			}
			i += 1;
		}
		low = high + 1;
	}
	zones
}

/// Recorded MIDI key, level trim in dB and fine tuning in semitones.
const fn recording(file: &'static str, root: u8, gain: f32, tune: f32) -> FactoryZone {
	FactoryZone::pad(file, root).gain(gain).tune(tune)
}

const fn sustained(mut zone: FactoryZone, points: (f64, f64, f64)) -> FactoryZone {
	zone.forward_loop = Some(points);
	zone
}

/// For each recorded key, group the takes by dynamic from soft to loud.
/// A separate counter per root cycles through its performances even in chords
/// and alternating bass lines. Velocity endpoints are inclusive.
const fn articulated<const N: usize>(
	mut zones: [FactoryZone; N],
	splits: &[u8],
	takes: usize,
) -> [FactoryZone; N] {
	assert!(takes > 0);
	let width = (splits.len() + 1) * takes;
	assert!(N.is_multiple_of(width));
	let mut i = 0;
	while i < N {
		let layer = (i % width) / takes;
		let low = if layer == 0 {
			0.0
		} else {
			splits[layer - 1] as f32 / 127.0
		};
		let high = if layer == splits.len() {
			1.0
		} else {
			(splits[layer] as f32 / 127.0).next_down()
		};
		assert!(low <= high && high <= 1.0);
		if i > 0 {
			let new_root = zones[i - 1].root_key != zones[i].root_key;
			assert!(new_root == i.is_multiple_of(width));
		}
		zones[i] = zones[i].vel(low, high);
		if takes > 1 {
			let group = i / width + 1;
			assert!(group <= crate::instruments::sample_voice::MAX_ROUND_ROBIN as usize);
			zones[i] = zones[i].rr(group as u8);
		}
		i += 1;
	}
	keymap(zones, None)
}

pub(super) const UPRIGHT_PIANO: FactoryPreset = sampled(
	"Upright Piano",
	"Acoustic upright with a soft touch below velocity 80 and a brighter hammer attack \
	 above. Use the sustain pedal for overlapping chords.",
	&[
		("gain", -10.0),
		("amp_attack", 0.6),
		("amp_release", 380.0),
		("velocity_sensitivity", 92.0),
		("polyphony", 32.0),
		("variation", 13.0),
	],
	&articulated(
		[
			recording("Upright Piano 24 Soft.flac", 24, -1.33, 0.0),
			recording("Upright Piano 24 Forte.flac", 24, -0.33, 0.0),
			recording("Upright Piano 31 Soft.flac", 31, -2.24, 0.0),
			recording("Upright Piano 31 Forte.flac", 31, -0.31, 0.0),
			recording("Upright Piano 36 Soft.flac", 36, -1.24, 0.0),
			recording("Upright Piano 36 Forte.flac", 36, -0.37, 0.0),
			recording("Upright Piano 43 Soft.flac", 43, -1.6, 0.0),
			recording("Upright Piano 43 Forte.flac", 43, -0.64, 0.0),
			recording("Upright Piano 48 Soft.flac", 48, -2.75, 0.0),
			recording("Upright Piano 48 Forte.flac", 48, -2.15, 0.0),
			recording("Upright Piano 55 Soft.flac", 55, -2.25, 0.0),
			recording("Upright Piano 55 Forte.flac", 55, -0.9, 0.0),
			recording("Upright Piano 60 Soft.flac", 60, -2.65, 0.0),
			recording("Upright Piano 60 Forte.flac", 60, -1.7, 0.0),
			recording("Upright Piano 67 Soft.flac", 67, -2.79, 0.0),
			recording("Upright Piano 67 Forte.flac", 67, -0.81, 0.0),
			recording("Upright Piano 72 Soft.flac", 72, -4.33, 0.0),
			recording("Upright Piano 72 Forte.flac", 72, -2.4, 0.0),
			recording("Upright Piano 79 Soft.flac", 79, -0.68, 0.0),
			recording("Upright Piano 79 Forte.flac", 79, 0.0, 0.0),
			recording("Upright Piano 84 Soft.flac", 84, -1.05, 0.0),
			recording("Upright Piano 84 Forte.flac", 84, -0.28, 0.0),
			recording("Upright Piano 91 Soft.flac", 91, -2.1, 0.0),
			recording("Upright Piano 91 Forte.flac", 91, -1.77, 0.0),
			recording("Upright Piano 96 Soft.flac", 96, 0.0, 0.0),
			recording("Upright Piano 96 Forte.flac", 96, 0.0, 0.0),
			recording("Upright Piano 103 Soft.flac", 103, 0.0, 0.0),
			recording("Upright Piano 103 Forte.flac", 103, 0.0, 0.0),
		],
		&[80],
		1,
	),
)
.category("Acoustic");

pub(super) const CONCERT_HARP: FactoryPreset = sampled(
	"Concert Harp",
	"Orchestral harp with a clear pluck and long, ringing strings. Roll the notes of a \
	 chord or let arpeggios overlap.",
	&[
		("gain", -10.0),
		("amp_attack", 0.5),
		("amp_release", 1350.0),
		("velocity_sensitivity", 87.0),
		("polyphony", 24.0),
		("filter_type", 1.0),
		("filter_cutoff", 5100.0),
		("filter_velocity", 38.0),
		("variation", 21.0),
	],
	&keymap(
		[
			recording("Concert Harp 28.flac", 28, -2.9, 0.24),
			recording("Concert Harp 35.flac", 35, -2.4, 0.17),
			recording("Concert Harp 41.flac", 41, -1.9, 0.09),
			recording("Concert Harp 45.flac", 45, -3.0, 0.06),
			recording("Concert Harp 52.flac", 52, -1.7, 0.06),
			recording("Concert Harp 55.flac", 55, -1.5, 0.1),
			recording("Concert Harp 59.flac", 59, -3.9, 0.14),
			recording("Concert Harp 62.flac", 62, -2.6, 0.13),
			recording("Concert Harp 65.flac", 65, -3.7, 0.01),
			recording("Concert Harp 72.flac", 72, -2.2, 0.11),
			recording("Concert Harp 76.flac", 76, -3.5, 0.11),
			recording("Concert Harp 79.flac", 79, 0.0, 0.06),
			recording("Concert Harp 83.flac", 83, -2.8, 0.08),
			recording("Concert Harp 89.flac", 89, -0.7, 0.06),
			recording("Concert Harp 95.flac", 95, 0.0, 0.11),
			recording("Concert Harp 101.flac", 101, 0.0, 0.3),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const CHAMBER_VIOLINS: FactoryPreset = sampled(
	"Chamber Violins",
	"Bowed violin section with vibrato, sustained while held. Play connected upper lines \
	 and close harmonies.",
	&[
		("gain", -12.0),
		("amp_attack", 12.0),
		("amp_release", 450.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 3600.0),
		("filter_velocity", 53.0),
		("variation", 27.0),
	],
	&keymap(
		[
			recording("Chamber Violins 55.flac", 55, -0.93, -0.021),
			recording("Chamber Violins 59.flac", 59, -0.66, 0.005),
			recording("Chamber Violins 62.flac", 62, -0.7, -0.037),
			recording("Chamber Violins 66.flac", 66, -0.11, 0.021),
			recording("Chamber Violins 69.flac", 69, -1.3, 0.056),
			recording("Chamber Violins 72.flac", 72, -1.04, -0.045),
			recording("Chamber Violins 76.flac", 76, -1.6, -0.019),
			recording("Chamber Violins 79.flac", 79, -1.53, -0.003),
			recording("Chamber Violins 83.flac", 83, -1.09, 0.045),
			recording("Chamber Violins 86.flac", 86, -1.88, -0.015),
		],
		Some((1.35, 3.07, 0.06)),
	),
)
.category("Acoustic");

pub(super) const CHAMBER_CELLOS: FactoryPreset = sampled(
	"Chamber Cellos",
	"Bowed cello section with vibrato and a warm low register. Hold bass notes or play a \
	 lyrical countermelody.",
	&[
		("gain", -12.0),
		("amp_attack", 10.0),
		("amp_release", 520.0),
		("velocity_sensitivity", 80.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 3100.0),
		("filter_velocity", 55.0),
		("variation", 27.0),
	],
	&keymap(
		[
			recording("Chamber Cellos 36.flac", 36, -2.33, 0.007),
			recording("Chamber Cellos 40.flac", 40, -1.78, -0.039),
			recording("Chamber Cellos 43.flac", 43, -2.97, -0.006),
			recording("Chamber Cellos 47.flac", 47, -2.47, 0.023),
			recording("Chamber Cellos 50.flac", 50, -1.95, 0.01),
			recording("Chamber Cellos 53.flac", 53, -0.12, -0.007),
			recording("Chamber Cellos 57.flac", 57, -2.3, 0.001),
			recording("Chamber Cellos 60.flac", 60, -1.54, -0.001),
			recording("Chamber Cellos 64.flac", 64, -2.14, -0.01),
			recording("Chamber Cellos 67.flac", 67, -2.22, 0.01),
			recording("Chamber Cellos 71.flac", 71, -2.54, 0.008),
			recording("Chamber Cellos 77.flac", 77, -2.82, -0.023),
		],
		Some((0.73, 2.7, 0.06)),
	),
)
.category("Acoustic");

pub(super) const PIZZICATO_VIOLINS: FactoryPreset = sampled(
	"Pizzicato Violins",
	"Short plucked violin section. Space the notes for a light, rhythmic ostinato.",
	&[
		("gain", -8.0),
		("amp_attack", 0.4),
		("amp_release", 290.0),
		("velocity_sensitivity", 90.0),
		("filter_type", 1.0),
		("filter_cutoff", 4600.0),
		("filter_velocity", 46.0),
		("variation", 34.0),
	],
	&articulated(
		[
			recording("Pizzicato Violins 55.flac", 55, -4.57, 0.0),
			recording("Pizzicato Violins 55 B.flac", 55, -3.49, 0.0),
			recording("Pizzicato Violins 59.flac", 59, -2.67, 0.0),
			recording("Pizzicato Violins 59 B.flac", 59, -2.96, 0.0),
			recording("Pizzicato Violins 62.flac", 62, -3.31, 0.0),
			recording("Pizzicato Violins 62 B.flac", 62, -3.55, 0.0),
			recording("Pizzicato Violins 66.flac", 66, -2.69, 0.0),
			recording("Pizzicato Violins 66 B.flac", 66, -3.88, 0.0),
			recording("Pizzicato Violins 69.flac", 69, -0.17, 0.0),
			recording("Pizzicato Violins 69 B.flac", 69, -3.46, 0.0),
			recording("Pizzicato Violins 72.flac", 72, -3.37, 0.0),
			recording("Pizzicato Violins 72 B.flac", 72, -2.52, 0.0),
			recording("Pizzicato Violins 76.flac", 76, -2.02, 0.0),
			recording("Pizzicato Violins 76 B.flac", 76, -1.91, 0.0),
			recording("Pizzicato Violins 79.flac", 79, -1.95, 0.0),
			recording("Pizzicato Violins 79 B.flac", 79, -0.16, 0.0),
			recording("Pizzicato Violins 83.flac", 83, -2.08, 0.0),
			recording("Pizzicato Violins 83 B.flac", 83, -0.01, 0.0),
			recording("Pizzicato Violins 86.flac", 86, -0.58, 0.0),
			recording("Pizzicato Violins 86 B.flac", 86, -1.44, 0.0),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const PIZZICATO_BASS: FactoryPreset = sampled(
	"Pizzicato Bass",
	"Plucked double bass with finger noise and a woody decay. Play walking bass lines in \
	 the low register.",
	&[
		("gain", -8.0),
		("amp_attack", 0.8),
		("amp_release", 310.0),
		("velocity_sensitivity", 87.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 2800.0),
		("filter_velocity", 52.0),
		("variation", 34.0),
	],
	&articulated(
		[
			recording("Pizzicato Bass 28.flac", 28, -0.88, 0.0),
			recording("Pizzicato Bass 28 B.flac", 28, -0.53, 0.0),
			recording("Pizzicato Bass 31.flac", 31, -0.91, 0.0),
			recording("Pizzicato Bass 31 B.flac", 31, -0.42, 0.0),
			recording("Pizzicato Bass 34.flac", 34, -2.37, 0.0),
			recording("Pizzicato Bass 34 B.flac", 34, -1.43, 0.0),
			recording("Pizzicato Bass 36.flac", 36, -1.37, 0.0),
			recording("Pizzicato Bass 36 B.flac", 36, -0.82, 0.0),
			recording("Pizzicato Bass 40.flac", 40, -0.17, 0.0),
			recording("Pizzicato Bass 40 B.flac", 40, 0.0, 0.0),
			recording("Pizzicato Bass 44.flac", 44, -3.01, 0.0),
			recording("Pizzicato Bass 44 B.flac", 44, -3.61, 0.0),
			recording("Pizzicato Bass 49.flac", 49, -0.52, 0.0),
			recording("Pizzicato Bass 49 B.flac", 49, -0.28, 0.0),
			recording("Pizzicato Bass 52.flac", 52, -0.89, 0.0),
			recording("Pizzicato Bass 52 B.flac", 52, -0.58, 0.0),
			recording("Pizzicato Bass 56.flac", 56, -2.48, 0.0),
			recording("Pizzicato Bass 56 B.flac", 56, -2.88, 0.0),
			recording("Pizzicato Bass 59.flac", 59, -2.32, 0.0),
			recording("Pizzicato Bass 59 B.flac", 59, -2.96, 0.0),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const CONCERT_FLUTE: FactoryPreset = sampled(
	"Concert Flute",
	"Breathy concert flute with a clear upper register. Leave gaps for breaths between \
	 phrases.",
	&[
		("gain", -12.0),
		("amp_attack", 5.0),
		("amp_release", 210.0),
		("velocity_sensitivity", 85.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 4600.0),
		("filter_velocity", 43.0),
		("variation", 31.0),
		("vibrato", 8.0),
	],
	&keymap(
		[
			recording("Concert Flute 60.flac", 60, -1.35, 0.003),
			recording("Concert Flute 64.flac", 64, -1.67, -0.005),
			recording("Concert Flute 69.flac", 69, -3.6, 0.0),
			recording("Concert Flute 72.flac", 72, -3.98, 0.0),
			recording("Concert Flute 76.flac", 76, -4.01, -0.006),
			recording("Concert Flute 81.flac", 81, -4.88, 0.0),
			recording("Concert Flute 84.flac", 84, -6.13, 0.0),
			recording("Concert Flute 88.flac", 88, -7.26, 0.001),
			recording("Concert Flute 93.flac", 93, -7.67, 0.0),
		],
		Some((1.15, 3.0, 0.042)),
	),
)
.category("Acoustic");

pub(super) const OBOE: FactoryPreset = sampled(
	"Oboe",
	"Solo oboe with a focused double-reed tone. Let longer notes sing above quiet \
	 strings.",
	&[
		("gain", -12.0),
		("amp_attack", 4.0),
		("amp_release", 175.0),
		("velocity_sensitivity", 83.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 3700.0),
		("filter_velocity", 52.0),
		("variation", 27.0),
		("vibrato", 5.0),
	],
	&keymap(
		[
			recording("Oboe 58.flac", 58, -3.93, -0.005),
			recording("Oboe 62.flac", 62, -2.08, 0.009),
			recording("Oboe 65.flac", 65, -5.4, 0.005),
			recording("Oboe 70.flac", 70, -5.45, -0.003),
			recording("Oboe 74.flac", 74, -2.77, -0.008),
			recording("Oboe 77.flac", 77, -4.39, 0.007),
			recording("Oboe 82.flac", 82, -4.2, -0.004),
			recording("Oboe 86.flac", 86, -4.67, 0.002),
			recording("Oboe 89.flac", 89, -7.32, -0.002),
		],
		Some((0.86, 2.55, 0.042)),
	),
)
.category("Acoustic");

pub(super) const CLARINET: FactoryPreset = sampled(
	"Clarinet",
	"Rounded clarinet with a resonant low register. Use gentle attacks for a soft solo \
	 line.",
	&[
		("gain", -12.0),
		("amp_attack", 6.0),
		("amp_release", 230.0),
		("velocity_sensitivity", 86.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 3300.0),
		("filter_velocity", 54.0),
		("variation", 30.0),
		("vibrato", 3.0),
	],
	&keymap(
		[
			recording("Clarinet 50.flac", 50, -1.88, -0.003),
			recording("Clarinet 53.flac", 53, -1.17, -0.008),
			recording("Clarinet 58.flac", 58, -2.72, 0.012),
			recording("Clarinet 62.flac", 62, -2.91, -0.001),
			recording("Clarinet 65.flac", 65, -3.64, -0.008),
			recording("Clarinet 70.flac", 70, -3.93, -0.012),
			recording("Clarinet 74.flac", 74, -3.23, -0.001),
			recording("Clarinet 77.flac", 77, -3.08, -0.008),
			recording("Clarinet 82.flac", 82, -2.86, -0.001),
		],
		Some((1.19, 2.77, 0.042)),
	),
)
.category("Acoustic");

pub(super) const FRENCH_HORN: FactoryPreset = sampled(
	"French Horn",
	"Warm orchestral horn with a rounded attack. Play broad sustained harmonies and open \
	 fifths.",
	&[
		("gain", -12.0),
		("amp_attack", 8.0),
		("amp_release", 340.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 2400.0),
		("filter_velocity", 66.0),
		("variation", 30.0),
		("vibrato", 3.0),
	],
	&keymap(
		[
			recording("French Horn 36.flac", 36, -0.74, -0.014),
			recording("French Horn 39.flac", 39, -1.2, 0.012),
			recording("French Horn 46.flac", 46, -1.55, 0.035),
			recording("French Horn 50.flac", 50, -4.07, 0.003),
			recording("French Horn 53.flac", 53, -2.7, 0.007),
			recording("French Horn 57.flac", 57, -4.53, 0.0),
			recording("French Horn 60.flac", 60, -2.68, -0.013),
			recording("French Horn 74.flac", 74, -3.38, 0.001),
			recording("French Horn 77.flac", 77, -4.83, -0.005),
		],
		Some((0.87, 3.07, 0.042)),
	),
)
.category("Acoustic");

pub(super) const SOLO_TRUMPET: FactoryPreset = sampled(
	"Solo Trumpet",
	"Open trumpet with a bright attack. Accent the first note of a phrase and ease off \
	 for the answer.",
	&[
		("gain", -12.0),
		("amp_attack", 3.0),
		("amp_release", 190.0),
		("velocity_sensitivity", 88.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 2900.0),
		("filter_velocity", 62.0),
		("variation", 33.0),
		("vibrato", 7.0),
	],
	&keymap(
		[
			recording("Solo Trumpet 57.flac", 57, 0.0, -0.008),
			recording("Solo Trumpet 60.flac", 60, -0.09, 0.014),
			recording("Solo Trumpet 63.flac", 63, -0.51, -0.017),
			recording("Solo Trumpet 67.flac", 67, -2.64, 0.007),
			recording("Solo Trumpet 70.flac", 70, -3.97, -0.004),
			recording("Solo Trumpet 74.flac", 74, -5.31, 0.009),
			recording("Solo Trumpet 77.flac", 77, -5.08, 0.004),
			recording("Solo Trumpet 81.flac", 81, -5.03, 0.001),
			recording("Solo Trumpet 84.flac", 84, -4.65, 0.012),
		],
		Some((0.69, 2.53, 0.042)),
	),
)
.category("Acoustic");

pub(super) const MARIMBA: FactoryPreset = sampled(
	"Marimba",
	"Wooden bars with a rounded mallet attack and a resonant low end. Try alternating \
	 broken chords.",
	&[
		("gain", -9.0),
		("amp_attack", 0.4),
		("amp_release", 700.0),
		("velocity_sensitivity", 92.0),
		("filter_type", 1.0),
		("filter_cutoff", 4400.0),
		("filter_velocity", 44.0),
		("variation", 34.0),
	],
	&keymap(
		[
			recording("Marimba 41.flac", 41, 0.0, 0.01),
			recording("Marimba 48.flac", 48, -0.2, -0.01),
			recording("Marimba 55.flac", 55, -2.1, 0.01),
			recording("Marimba 59.flac", 59, -2.9, -0.02),
			recording("Marimba 65.flac", 65, -3.6, 0.0),
			recording("Marimba 72.flac", 72, -2.2, -0.04),
			recording("Marimba 79.flac", 79, -0.9, 0.02),
			recording("Marimba 83.flac", 83, -4.0, 0.0),
			recording("Marimba 89.flac", 89, -2.5, 0.02),
			recording("Marimba 96.flac", 96, -0.6, -0.01),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const XYLOPHONE: FactoryPreset = sampled(
	"Xylophone",
	"Bright, short wooden mallet hits. Double a running melody or play quick repeated \
	 figures.",
	&[
		("gain", -8.0),
		("amp_attack", 0.3),
		("amp_release", 240.0),
		("velocity_sensitivity", 90.0),
		("filter_type", 1.0),
		("filter_cutoff", 6200.0),
		("filter_velocity", 37.0),
		("variation", 35.0),
	],
	&keymap(
		[
			recording("Xylophone 67.flac", 67, -0.6, -0.13),
			recording("Xylophone 72.flac", 72, -0.5, -0.12),
			recording("Xylophone 79.flac", 79, -0.6, -0.14),
			recording("Xylophone 84.flac", 84, -3.1, -0.15),
			recording("Xylophone 91.flac", 91, -1.5, -0.16),
			recording("Xylophone 96.flac", 96, -4.0, -0.17),
			recording("Xylophone 103.flac", 103, -4.1, -0.19),
			recording("Xylophone 108.flac", 108, -2.1, -0.16),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const GLOCKENSPIEL: FactoryPreset = sampled(
	"Glockenspiel",
	"High metal bells with a long, clear ring. Add sparse accents above a melody.",
	&[
		("gain", -12.0),
		("amp_attack", 0.5),
		("amp_release", 1650.0),
		("velocity_sensitivity", 88.0),
		("polyphony", 24.0),
		("filter_type", 1.0),
		("filter_cutoff", 7200.0),
		("filter_velocity", 33.0),
		("variation", 20.0),
	],
	&keymap(
		[
			recording("Glockenspiel 79.flac", 79, -4.2, -0.08),
			recording("Glockenspiel 84.flac", 84, -1.8, -0.12),
			recording("Glockenspiel 91.flac", 91, -2.9, -0.12),
			recording("Glockenspiel 96.flac", 96, -2.1, -0.15),
			recording("Glockenspiel 103.flac", 103, -2.1, -0.16),
			recording("Glockenspiel 108.flac", 108, 0.0, -0.24),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const ALTO_SAX: FactoryPreset = sampled(
	"Alto Sax",
	"Bright solo alto saxophone with an articulated reed attack. Leave short rests \
	 between phrases and vary velocity to shape the line.",
	&[
		("gain", -12.0),
		("amp_attack", 3.0),
		("amp_release", 155.0),
		("velocity_sensitivity", 83.0),
		("polyphony", 6.0),
		("filter_type", 1.0),
		("filter_cutoff", 3200.0),
		("filter_velocity", 52.0),
		("variation", 39.0),
		("vibrato", 12.0),
	],
	&keymap(
		[
			recording("Alto Sax 49.flac", 49, -0.11, 0.016),
			recording("Alto Sax 51.flac", 51, -1.18, -0.013),
			recording("Alto Sax 53.flac", 53, -2.53, -0.009),
			recording("Alto Sax 56.flac", 56, -1.61, 0.039),
			recording("Alto Sax 59.flac", 59, -3.1, -0.008),
			recording("Alto Sax 61.flac", 61, -4.52, 0.021),
			recording("Alto Sax 64.flac", 64, -3.12, 0.013),
			recording("Alto Sax 67.flac", 67, -5.0, 0.004),
			recording("Alto Sax 70.flac", 70, -4.36, 0.006),
			recording("Alto Sax 72.flac", 72, -3.85, 0.004),
			recording("Alto Sax 74.flac", 74, -5.02, 0.002),
			recording("Alto Sax 78.flac", 78, -4.14, -0.008),
			recording("Alto Sax 80.flac", 80, -4.87, -0.004),
		],
		Some((0.53, 1.635, 0.04)),
	),
)
.category("Acoustic");

pub(super) const TENOR_SAX: FactoryPreset = sampled(
	"Tenor Sax",
	"Full-bodied solo tenor saxophone with a warm low register. Hold long notes or answer \
	 a higher solo line.",
	&[
		("gain", -12.0),
		("amp_attack", 5.0),
		("amp_release", 205.0),
		("velocity_sensitivity", 85.0),
		("polyphony", 6.0),
		("filter_type", 1.0),
		("filter_cutoff", 2700.0),
		("filter_velocity", 58.0),
		("variation", 41.0),
		("vibrato", 11.0),
	],
	&keymap(
		[
			recording("Tenor Sax 44.flac", 44, -0.65, -0.005),
			recording("Tenor Sax 46.flac", 46, -3.33, 0.009),
			recording("Tenor Sax 48.flac", 48, -0.66, 0.006),
			recording("Tenor Sax 50.flac", 50, -2.04, 0.015),
			recording("Tenor Sax 52.flac", 52, -3.1, -0.002),
			recording("Tenor Sax 54.flac", 54, -2.15, -0.017),
			recording("Tenor Sax 56.flac", 56, -4.07, -0.006),
			recording("Tenor Sax 58.flac", 58, -1.7, 0.009),
			recording("Tenor Sax 62.flac", 62, -3.78, 0.016),
			recording("Tenor Sax 66.flac", 66, -3.14, 0.011),
			recording("Tenor Sax 70.flac", 70, -2.78, -0.012),
			recording("Tenor Sax 74.flac", 74, -4.87, 0.0),
			recording("Tenor Sax 78.flac", 78, -3.81, -0.003),
			recording("Tenor Sax 82.flac", 82, -6.0, -0.002),
		],
		Some((1.02, 2.84, 0.042)),
	),
)
.category("Acoustic");

pub(super) const NYLON_GUITAR: FactoryPreset = sampled(
	"Nylon Guitar",
	"Classical nylon strings with a rounded pluck. Stagger the chord tones for a \
	 fingerpicked accompaniment.",
	&[
		("gain", -10.0),
		("amp_attack", 0.6),
		("amp_release", 415.0),
		("velocity_sensitivity", 88.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 5500.0),
		("filter_velocity", 39.0),
		("variation", 33.0),
	],
	&keymap(
		[
			recording("Nylon Guitar 38.flac", 38, -1.81, 0.028),
			recording("Nylon Guitar 40.flac", 40, -2.53, 0.004),
			recording("Nylon Guitar 43.flac", 43, -2.21, -0.07),
			recording("Nylon Guitar 45.flac", 45, -2.0, -0.072),
			recording("Nylon Guitar 47.flac", 47, -1.16, -0.05),
			recording("Nylon Guitar 50.flac", 50, -0.73, -0.04),
			recording("Nylon Guitar 53.flac", 53, -1.78, -0.03),
			recording("Nylon Guitar 55.flac", 55, -0.68, 0.049),
			recording("Nylon Guitar 58.flac", 58, -3.92, -0.126),
			recording("Nylon Guitar 60.flac", 60, 0.0, -0.098),
			recording("Nylon Guitar 62.flac", 62, -0.6, -0.081),
			recording("Nylon Guitar 64.flac", 64, -1.31, -0.006),
			recording("Nylon Guitar 66.flac", 66, -2.66, -0.03),
			recording("Nylon Guitar 69.flac", 69, -5.11, -0.039),
			recording("Nylon Guitar 71.flac", 71, -3.26, -0.138),
			recording("Nylon Guitar 74.flac", 74, -1.94, -0.104),
			recording("Nylon Guitar 77.flac", 77, -2.07, 0.018),
			recording("Nylon Guitar 81.flac", 81, -3.56, -0.085),
		],
		None,
	),
)
.category("Guitar");

pub(super) const ARCHTOP_GUITAR: FactoryPreset = sampled(
	"Archtop Guitar",
	"Microphone recording of an archtop acoustic guitar. Strum chords low to high or \
	 alternate a bass note and upper voicings.",
	&[
		("gain", -10.0),
		("amp_attack", 0.4),
		("amp_release", 485.0),
		("velocity_sensitivity", 86.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 6800.0),
		("filter_velocity", 36.0),
		("variation", 33.0),
	],
	&articulated(
		[
			recording("Archtop Guitar 37.flac", 37, 0.0, -0.05),
			recording("Archtop Guitar 37 B.flac", 37, -0.03, -0.053),
			recording("Archtop Guitar 40.flac", 40, -3.0, 0.013),
			recording("Archtop Guitar 40 B.flac", 40, -3.03, 0.012),
			recording("Archtop Guitar 42.flac", 42, -0.01, 0.041),
			recording("Archtop Guitar 42 B.flac", 42, -0.06, 0.019),
			recording("Archtop Guitar 45.flac", 45, 0.0, 0.013),
			recording("Archtop Guitar 45 B.flac", 45, -0.05, 0.019),
			recording("Archtop Guitar 48.flac", 48, -0.38, 0.059),
			recording("Archtop Guitar 48 B.flac", 48, -0.17, 0.056),
			recording("Archtop Guitar 51.flac", 51, -1.91, 0.027),
			recording("Archtop Guitar 51 B.flac", 51, -1.23, 0.026),
			recording("Archtop Guitar 54.flac", 54, -1.27, -0.013),
			recording("Archtop Guitar 54 B.flac", 54, -2.2, -0.018),
			recording("Archtop Guitar 57.flac", 57, -1.08, 0.029),
			recording("Archtop Guitar 57 B.flac", 57, -1.3, 0.023),
			recording("Archtop Guitar 60.flac", 60, -3.58, 0.025),
			recording("Archtop Guitar 60 B.flac", 60, -4.66, 0.028),
			recording("Archtop Guitar 63.flac", 63, -2.89, 0.014),
			recording("Archtop Guitar 63 B.flac", 63, -2.16, 0.02),
			recording("Archtop Guitar 66.flac", 66, -2.21, -0.028),
			recording("Archtop Guitar 66 B.flac", 66, -2.25, -0.026),
			recording("Archtop Guitar 69.flac", 69, -1.65, 0.024),
			recording("Archtop Guitar 69 B.flac", 69, -1.6, 0.027),
			recording("Archtop Guitar 72.flac", 72, -1.83, 0.035),
			recording("Archtop Guitar 72 B.flac", 72, -1.04, 0.038),
			recording("Archtop Guitar 75.flac", 75, -4.1, 0.012),
			recording("Archtop Guitar 75 B.flac", 75, -4.04, -0.001),
			recording("Archtop Guitar 78.flac", 78, -0.14, -0.01),
			recording("Archtop Guitar 78 B.flac", 78, -0.13, -0.008),
			recording("Archtop Guitar 81.flac", 81, -2.28, 0.001),
			recording("Archtop Guitar 81 B.flac", 81, -2.46, -0.003),
			recording("Archtop Guitar 84.flac", 84, -2.55, 0.02),
			recording("Archtop Guitar 84 B.flac", 84, -1.66, 0.016),
		],
		&[],
		2,
	),
)
.category("Guitar");

pub(super) const ELECTRIC_GUITAR: FactoryPreset = sampled(
	"Electric Guitar",
	"Clean electric guitar recorded directly from the bridge pickup. Play arpeggios or \
	 add Guitar Amp for overdrive and lead tones.",
	&[
		("gain", -11.0),
		("amp_attack", 0.4),
		("amp_release", 235.0),
		("velocity_sensitivity", 84.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 7500.0),
		("filter_velocity", 29.0),
		("variation", 35.0),
	],
	&articulated(
		[
			recording("Electric Guitar 36.flac", 36, -0.05, 0.034),
			recording("Electric Guitar 36 B.flac", 36, -1.34, -0.009),
			recording("Electric Guitar 36 C.flac", 36, -2.15, 0.066),
			recording("Electric Guitar 36 D.flac", 36, -0.73, 0.045),
			recording("Electric Guitar 40.flac", 40, -1.35, -0.016),
			recording("Electric Guitar 40 B.flac", 40, -1.08, -0.008),
			recording("Electric Guitar 40 C.flac", 40, -1.48, -0.02),
			recording("Electric Guitar 40 D.flac", 40, -0.17, 0.004),
			recording("Electric Guitar 41.flac", 41, -0.33, 0.02),
			recording("Electric Guitar 41 B.flac", 41, -1.53, -0.008),
			recording("Electric Guitar 41 C.flac", 41, -1.11, 0.006),
			recording("Electric Guitar 41 D.flac", 41, -1.4, 0.031),
			recording("Electric Guitar 45.flac", 45, -2.17, -0.034),
			recording("Electric Guitar 45 B.flac", 45, -0.58, -0.01),
			recording("Electric Guitar 45 C.flac", 45, -0.61, -0.011),
			recording("Electric Guitar 45 D.flac", 45, -0.82, -0.014),
			recording("Electric Guitar 48.flac", 48, -0.63, 0.005),
			recording("Electric Guitar 48 B.flac", 48, -0.45, -0.012),
			recording("Electric Guitar 48 C.flac", 48, -0.52, 0.031),
			recording("Electric Guitar 48 D.flac", 48, -0.79, 0.002),
			recording("Electric Guitar 50.flac", 50, -1.12, 0.02),
			recording("Electric Guitar 50 B.flac", 50, -1.2, -0.008),
			recording("Electric Guitar 50 C.flac", 50, -2.28, -0.021),
			recording("Electric Guitar 50 D.flac", 50, -0.75, -0.019),
			recording("Electric Guitar 52.flac", 52, -0.68, -0.046),
			recording("Electric Guitar 52 B.flac", 52, -0.54, -0.024),
			recording("Electric Guitar 52 C.flac", 52, -0.7, -0.023),
			recording("Electric Guitar 52 D.flac", 52, -1.89, -0.054),
			recording("Electric Guitar 55.flac", 55, -0.44, -0.002),
			recording("Electric Guitar 55 B.flac", 55, -0.33, 0.002),
			recording("Electric Guitar 55 C.flac", 55, -0.61, 0.063),
			recording("Electric Guitar 55 D.flac", 55, -0.81, -0.006),
			recording("Electric Guitar 59.flac", 59, -1.42, -0.047),
			recording("Electric Guitar 59 B.flac", 59, -2.31, -0.041),
			recording("Electric Guitar 59 C.flac", 59, -2.39, -0.04),
			recording("Electric Guitar 59 D.flac", 59, -2.1, -0.039),
			recording("Electric Guitar 61.flac", 61, -2.85, -0.015),
			recording("Electric Guitar 61 B.flac", 61, -0.03, 0.021),
			recording("Electric Guitar 61 C.flac", 61, -0.32, 0.008),
			recording("Electric Guitar 61 D.flac", 61, -0.88, 0.004),
			recording("Electric Guitar 64.flac", 64, -1.47, 0.01),
			recording("Electric Guitar 64 B.flac", 64, -2.75, 0.016),
			recording("Electric Guitar 64 C.flac", 64, -2.16, 0.018),
			recording("Electric Guitar 64 D.flac", 64, -1.54, 0.019),
			recording("Electric Guitar 67.flac", 67, -1.49, -0.005),
			recording("Electric Guitar 67 B.flac", 67, -1.22, -0.009),
			recording("Electric Guitar 67 C.flac", 67, -1.51, -0.001),
			recording("Electric Guitar 67 D.flac", 67, -2.44, 0.002),
			recording("Electric Guitar 71.flac", 71, -3.65, -0.002),
			recording("Electric Guitar 71 B.flac", 71, -4.37, -0.006),
			recording("Electric Guitar 71 C.flac", 71, -4.08, -0.001),
			recording("Electric Guitar 71 D.flac", 71, -4.53, -0.007),
			recording("Electric Guitar 72.flac", 72, -3.26, 0.01),
			recording("Electric Guitar 72 B.flac", 72, -3.32, 0.01),
			recording("Electric Guitar 72 C.flac", 72, -2.25, 0.006),
			recording("Electric Guitar 72 D.flac", 72, -1.2, 0.004),
			recording("Electric Guitar 74.flac", 74, -3.66, -0.034),
			recording("Electric Guitar 74 B.flac", 74, -4.19, -0.035),
			recording("Electric Guitar 74 C.flac", 74, -4.71, -0.034),
			recording("Electric Guitar 74 D.flac", 74, -3.29, -0.043),
			recording("Electric Guitar 77.flac", 77, -5.01, -0.018),
			recording("Electric Guitar 77 B.flac", 77, -5.29, -0.024),
			recording("Electric Guitar 77 C.flac", 77, -4.38, -0.019),
			recording("Electric Guitar 77 D.flac", 77, -3.03, -0.018),
			recording("Electric Guitar 80.flac", 80, -4.34, 0.006),
			recording("Electric Guitar 80 B.flac", 80, -3.08, 0.0),
			recording("Electric Guitar 80 C.flac", 80, -4.94, 0.001),
			recording("Electric Guitar 80 D.flac", 80, -3.98, -0.01),
			recording("Electric Guitar 82.flac", 82, -4.53, -0.005),
			recording("Electric Guitar 82 B.flac", 82, -1.66, -0.003),
			recording("Electric Guitar 82 C.flac", 82, -5.56, -0.028),
			recording("Electric Guitar 82 D.flac", 82, -3.71, -0.016),
			recording("Electric Guitar 85.flac", 85, -1.88, 0.018),
			recording("Electric Guitar 85 B.flac", 85, -0.37, 0.032),
			recording("Electric Guitar 85 C.flac", 85, -3.27, -0.008),
			recording("Electric Guitar 85 D.flac", 85, -3.97, 0.033),
		],
		&[],
		4,
	),
)
.category("Guitar");

pub(super) const MUTED_GUITAR: FactoryPreset = sampled(
	"Muted Guitar",
	"Palm-muted electric guitar recorded direct. Play short syncopated notes or add Wah \
	 before a clean amp for funk rhythm.",
	&[
		("gain", -7.0),
		("amp_attack", 0.3),
		("amp_release", 115.0),
		("velocity_sensitivity", 81.0),
		("polyphony", 10.0),
		("filter_type", 1.0),
		("filter_cutoff", 6900.0),
		("filter_velocity", 38.0),
		("variation", 45.0),
	],
	&articulated(
		[
			recording("Muted Guitar 40.flac", 40, -3.58, -0.066),
			recording("Muted Guitar 40 B.flac", 40, -3.39, -0.182),
			recording("Muted Guitar 41.flac", 41, -3.61, -0.067),
			recording("Muted Guitar 41 B.flac", 41, -3.0, -0.182),
			recording("Muted Guitar 44.flac", 44, -3.59, -0.015),
			recording("Muted Guitar 44 B.flac", 44, -2.79, -0.104),
			recording("Muted Guitar 45.flac", 45, -0.29, -0.025),
			recording("Muted Guitar 45 B.flac", 45, -1.0, -0.072),
			recording("Muted Guitar 49.flac", 49, -1.04, -0.019),
			recording("Muted Guitar 49 B.flac", 49, -1.81, -0.058),
			recording("Muted Guitar 50.flac", 50, -0.64, 0.003),
			recording("Muted Guitar 50 B.flac", 50, -1.62, -0.02),
			recording("Muted Guitar 51.flac", 51, 0.0, -0.018),
			recording("Muted Guitar 51 B.flac", 51, -1.46, -0.117),
			recording("Muted Guitar 54.flac", 54, 0.0, 0.024),
			recording("Muted Guitar 54 B.flac", 54, -0.28, -0.034),
			recording("Muted Guitar 56.flac", 56, -0.17, -0.056),
			recording("Muted Guitar 56 B.flac", 56, -0.58, -0.225),
			recording("Muted Guitar 59.flac", 59, -0.11, -0.012),
			recording("Muted Guitar 59 B.flac", 59, -0.94, -0.073),
			recording("Muted Guitar 60.flac", 60, -1.27, -0.125),
			recording("Muted Guitar 60 B.flac", 60, -1.65, -0.058),
			recording("Muted Guitar 63.flac", 63, -0.56, -0.048),
			recording("Muted Guitar 63 B.flac", 63, -0.93, -0.021),
			recording("Muted Guitar 66.flac", 66, -1.37, -0.041),
			recording("Muted Guitar 66 B.flac", 66, -1.06, 0.004),
			recording("Muted Guitar 68.flac", 68, 0.0, -0.092),
			recording("Muted Guitar 68 B.flac", 68, -0.42, -0.008),
			recording("Muted Guitar 71.flac", 71, -1.5, -0.042),
			recording("Muted Guitar 71 B.flac", 71, -1.8, -0.011),
			recording("Muted Guitar 74.flac", 74, -0.89, -0.023),
			recording("Muted Guitar 74 B.flac", 74, -1.72, 0.007),
			recording("Muted Guitar 77.flac", 77, -0.71, -0.014),
			recording("Muted Guitar 77 B.flac", 77, -0.87, 0.107),
			recording("Muted Guitar 80.flac", 80, -2.78, -0.017),
			recording("Muted Guitar 80 B.flac", 80, -3.51, -0.015),
			recording("Muted Guitar 83.flac", 83, -2.36, -0.071),
			recording("Muted Guitar 83 B.flac", 83, -3.01, -0.067),
			recording("Muted Guitar 86.flac", 86, -3.14, -0.026),
			recording("Muted Guitar 86 B.flac", 86, -3.0, 0.002),
		],
		&[],
		2,
	),
)
.category("Guitar");

pub(super) const ELECTRIC_BASS: FactoryPreset = sampled(
	"Electric Bass",
	"Fingered electric bass on flatwound strings through the neck pickup. Let the low \
	 notes ring in a sparse groove.",
	&[
		("gain", -8.0),
		("amp_attack", 0.8),
		("amp_release", 170.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 6.0),
		("filter_type", 1.0),
		("filter_cutoff", 2900.0),
		("filter_velocity", 54.0),
		("variation", 32.0),
	],
	&articulated(
		[
			recording("Electric Bass 28.flac", 28, 0.0, 0.033),
			recording("Electric Bass 28 B.flac", 28, -0.18, 0.028),
			recording("Electric Bass 28 C.flac", 28, 0.03, 0.039),
			recording("Electric Bass 28 D.flac", 28, -0.07, 0.031),
			recording("Electric Bass 31.flac", 31, -1.34, 0.119),
			recording("Electric Bass 31 B.flac", 31, -1.8, 0.111),
			recording("Electric Bass 31 C.flac", 31, -1.49, 0.12),
			recording("Electric Bass 31 D.flac", 31, -1.43, 0.152),
			recording("Electric Bass 34.flac", 34, -0.84, 0.013),
			recording("Electric Bass 34 B.flac", 34, -0.87, 0.018),
			recording("Electric Bass 34 C.flac", 34, -0.72, 0.081),
			recording("Electric Bass 34 D.flac", 34, -0.94, 0.061),
			recording("Electric Bass 37.flac", 37, -2.46, 0.033),
			recording("Electric Bass 37 B.flac", 37, -3.05, 0.035),
			recording("Electric Bass 37 C.flac", 37, -3.12, 0.035),
			recording("Electric Bass 37 D.flac", 37, -2.95, 0.037),
			recording("Electric Bass 40.flac", 40, -2.26, 0.034),
			recording("Electric Bass 40 B.flac", 40, -2.17, 0.039),
			recording("Electric Bass 40 C.flac", 40, -1.89, 0.034),
			recording("Electric Bass 40 D.flac", 40, -2.24, 0.042),
			recording("Electric Bass 43.flac", 43, -2.19, -0.019),
			recording("Electric Bass 43 B.flac", 43, -2.65, -0.023),
			recording("Electric Bass 43 C.flac", 43, -2.48, -0.022),
			recording("Electric Bass 43 D.flac", 43, -2.08, -0.022),
			recording("Electric Bass 46.flac", 46, -3.06, -0.002),
			recording("Electric Bass 46 B.flac", 46, -2.99, 0.0),
			recording("Electric Bass 46 C.flac", 46, -3.01, -0.006),
			recording("Electric Bass 46 D.flac", 46, -3.17, -0.002),
			recording("Electric Bass 49.flac", 49, -2.79, 0.049),
			recording("Electric Bass 49 B.flac", 49, -2.86, 0.052),
			recording("Electric Bass 49 C.flac", 49, -2.42, 0.047),
			recording("Electric Bass 49 D.flac", 49, -2.07, 0.049),
			recording("Electric Bass 52.flac", 52, -3.72, -0.016),
			recording("Electric Bass 52 B.flac", 52, -3.98, -0.018),
			recording("Electric Bass 52 C.flac", 52, -4.15, -0.013),
			recording("Electric Bass 52 D.flac", 52, -4.14, -0.016),
			recording("Electric Bass 55.flac", 55, -3.72, 0.022),
			recording("Electric Bass 55 B.flac", 55, -2.84, 0.026),
			recording("Electric Bass 55 C.flac", 55, -2.83, 0.027),
			recording("Electric Bass 55 D.flac", 55, -2.97, 0.027),
			recording("Electric Bass 58.flac", 58, -4.45, 0.036),
			recording("Electric Bass 58 B.flac", 58, -4.95, 0.033),
			recording("Electric Bass 58 C.flac", 58, -4.82, 0.035),
			recording("Electric Bass 58 D.flac", 58, -5.05, 0.033),
			recording("Electric Bass 61.flac", 61, -5.98, -0.005),
			recording("Electric Bass 61 B.flac", 61, -6.08, -0.006),
			recording("Electric Bass 61 C.flac", 61, -6.23, -0.002),
			recording("Electric Bass 61 D.flac", 61, -6.3, -0.006),
			recording("Electric Bass 64.flac", 64, -5.47, -0.005),
			recording("Electric Bass 64 B.flac", 64, -5.81, -0.007),
			recording("Electric Bass 64 C.flac", 64, -5.64, -0.006),
			recording("Electric Bass 64 D.flac", 64, -5.6, -0.006),
			recording("Electric Bass 67.flac", 67, -6.27, -0.015),
			recording("Electric Bass 67 B.flac", 67, -6.36, -0.018),
			recording("Electric Bass 67 C.flac", 67, -6.85, -0.019),
			recording("Electric Bass 67 D.flac", 67, -6.64, -0.015),
			recording("Electric Bass 70.flac", 70, -5.24, 0.002),
			recording("Electric Bass 70 B.flac", 70, -5.54, 0.002),
			recording("Electric Bass 70 C.flac", 70, -5.27, 0.002),
			recording("Electric Bass 70 D.flac", 70, -5.51, 0.005),
			recording("Electric Bass 73.flac", 73, -3.15, 0.002),
			recording("Electric Bass 73 B.flac", 73, -2.97, 0.011),
			recording("Electric Bass 73 C.flac", 73, -2.22, 0.001),
			recording("Electric Bass 73 D.flac", 73, -2.23, 0.006),
		],
		&[],
		4,
	),
)
.category("Guitar");

pub(super) const PICKED_BASS: FactoryPreset = sampled(
	"Picked Bass",
	"Electric bass played with a pick through the bridge pickup. Use eighth notes to \
	 drive a rock rhythm.",
	&[
		("gain", -6.5),
		("amp_attack", 0.4),
		("amp_release", 145.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 6.0),
		("filter_type", 1.0),
		("filter_cutoff", 4100.0),
		("filter_velocity", 50.0),
		("variation", 35.0),
	],
	&articulated(
		[
			recording("Picked Bass 25.flac", 25, 0.0, 0.058),
			recording("Picked Bass 25 B.flac", 25, 0.12, 0.105),
			recording("Picked Bass 25 C.flac", 25, 0.07, 0.092),
			recording("Picked Bass 25 D.flac", 25, -0.22, 0.055),
			recording("Picked Bass 28.flac", 28, -0.74, -0.03),
			recording("Picked Bass 28 B.flac", 28, -0.97, -0.057),
			recording("Picked Bass 28 C.flac", 28, -1.12, -0.045),
			recording("Picked Bass 28 D.flac", 28, -1.02, -0.052),
			recording("Picked Bass 31.flac", 31, 0.0, -0.019),
			recording("Picked Bass 31 B.flac", 31, -0.31, -0.031),
			recording("Picked Bass 31 C.flac", 31, -0.13, -0.033),
			recording("Picked Bass 31 D.flac", 31, -0.41, -0.047),
			recording("Picked Bass 34.flac", 34, -0.57, 0.033),
			recording("Picked Bass 34 B.flac", 34, -0.24, 0.026),
			recording("Picked Bass 34 C.flac", 34, -0.37, -0.001),
			recording("Picked Bass 34 D.flac", 34, -0.35, 0.026),
			recording("Picked Bass 37.flac", 37, 0.0, -0.021),
			recording("Picked Bass 37 B.flac", 37, -0.02, -0.019),
			recording("Picked Bass 37 C.flac", 37, 0.05, -0.018),
			recording("Picked Bass 37 D.flac", 37, -0.17, -0.017),
			recording("Picked Bass 40.flac", 40, -0.15, -0.016),
			recording("Picked Bass 40 B.flac", 40, 0.12, -0.023),
			recording("Picked Bass 40 C.flac", 40, 0.08, -0.019),
			recording("Picked Bass 40 D.flac", 40, 0.21, -0.02),
			recording("Picked Bass 43.flac", 43, 0.0, -0.019),
			recording("Picked Bass 43 B.flac", 43, 0.15, -0.023),
			recording("Picked Bass 43 C.flac", 43, 0.1, -0.02),
			recording("Picked Bass 43 D.flac", 43, 0.12, -0.018),
			recording("Picked Bass 46.flac", 46, -0.16, -0.03),
			recording("Picked Bass 46 B.flac", 46, -0.07, -0.046),
			recording("Picked Bass 46 C.flac", 46, -0.3, -0.033),
			recording("Picked Bass 46 D.flac", 46, -0.3, -0.036),
			recording("Picked Bass 49.flac", 49, -0.21, -0.008),
			recording("Picked Bass 49 B.flac", 49, -0.54, 0.006),
			recording("Picked Bass 49 C.flac", 49, -0.98, -0.003),
			recording("Picked Bass 49 D.flac", 49, -0.59, 0.005),
			recording("Picked Bass 52.flac", 52, -0.19, 0.009),
			recording("Picked Bass 52 B.flac", 52, 0.13, 0.009),
			recording("Picked Bass 52 C.flac", 52, -0.91, 0.005),
			recording("Picked Bass 52 D.flac", 52, -0.13, 0.009),
			recording("Picked Bass 55.flac", 55, -1.17, 0.008),
			recording("Picked Bass 55 B.flac", 55, -0.59, 0.006),
			recording("Picked Bass 55 C.flac", 55, -0.6, 0.009),
			recording("Picked Bass 55 D.flac", 55, -0.12, 0.007),
			recording("Picked Bass 58.flac", 58, -0.82, -0.043),
			recording("Picked Bass 58 B.flac", 58, -1.47, -0.046),
			recording("Picked Bass 58 C.flac", 58, -1.31, -0.05),
			recording("Picked Bass 58 D.flac", 58, -0.7, -0.046),
			recording("Picked Bass 61.flac", 61, -1.34, -0.058),
			recording("Picked Bass 61 B.flac", 61, -0.45, -0.042),
			recording("Picked Bass 61 C.flac", 61, -0.45, -0.037),
			recording("Picked Bass 61 D.flac", 61, -0.9, -0.042),
			recording("Picked Bass 64.flac", 64, -5.76, 0.071),
			recording("Picked Bass 64 B.flac", 64, -6.12, 0.074),
			recording("Picked Bass 64 C.flac", 64, -6.64, 0.074),
			recording("Picked Bass 64 D.flac", 64, -6.5, 0.075),
			recording("Picked Bass 67.flac", 67, -3.14, 0.012),
			recording("Picked Bass 67 B.flac", 67, -3.24, 0.013),
			recording("Picked Bass 67 C.flac", 67, -3.05, 0.005),
			recording("Picked Bass 67 D.flac", 67, -2.92, 0.014),
			recording("Picked Bass 70.flac", 70, -3.37, 0.061),
			recording("Picked Bass 70 B.flac", 70, -3.57, 0.062),
			recording("Picked Bass 70 C.flac", 70, -3.37, 0.053),
			recording("Picked Bass 70 D.flac", 70, -3.54, 0.059),
			recording("Picked Bass 73.flac", 73, -4.35, 0.008),
			recording("Picked Bass 73 B.flac", 73, -4.83, 0.014),
			recording("Picked Bass 73 C.flac", 73, -4.53, 0.014),
			recording("Picked Bass 73 D.flac", 73, -4.88, 0.011),
		],
		&[],
		4,
	),
)
.category("Guitar");

pub(super) const GRAND_PIANO: FactoryPreset = sampled(
	"Grand Piano",
	"Concert grand with soft, medium and forceful hammer strikes. Vary velocity for \
	 different attacks and use the sustain pedal for overlapping chords.",
	&[
		("gain", -11.0),
		("amp_attack", 0.4),
		("amp_release", 420.0),
		("velocity_sensitivity", 91.0),
		("polyphony", 40.0),
		("variation", 11.0),
	],
	&articulated(
		[
			recording("Grand Piano 21 Soft.flac", 21, -3.89, 0.0),
			recording("Grand Piano 21 Medium.flac", 21, -1.93, 0.0),
			recording("Grand Piano 21 Forte.flac", 21, -0.86, 0.0),
			recording("Grand Piano 27 Soft.flac", 27, -4.15, 0.0),
			recording("Grand Piano 27 Medium.flac", 27, -2.62, 0.0),
			recording("Grand Piano 27 Forte.flac", 27, -1.71, 0.0),
			recording("Grand Piano 33 Soft.flac", 33, -4.74, 0.0),
			recording("Grand Piano 33 Medium.flac", 33, -3.44, 0.0),
			recording("Grand Piano 33 Forte.flac", 33, -2.06, 0.0),
			recording("Grand Piano 39 Soft.flac", 39, -3.42, 0.0),
			recording("Grand Piano 39 Medium.flac", 39, -2.58, 0.0),
			recording("Grand Piano 39 Forte.flac", 39, -1.31, 0.0),
			recording("Grand Piano 42 Soft.flac", 42, -3.47, 0.0),
			recording("Grand Piano 42 Medium.flac", 42, -2.41, 0.0),
			recording("Grand Piano 42 Forte.flac", 42, -1.11, 0.0),
			recording("Grand Piano 45 Soft.flac", 45, -2.49, 0.0),
			recording("Grand Piano 45 Medium.flac", 45, -0.93, 0.0),
			recording("Grand Piano 45 Forte.flac", 45, -0.27, 0.0),
			recording("Grand Piano 48 Soft.flac", 48, -2.53, 0.0),
			recording("Grand Piano 48 Medium.flac", 48, -1.61, 0.0),
			recording("Grand Piano 48 Forte.flac", 48, -0.3, 0.0),
			recording("Grand Piano 51 Soft.flac", 51, -4.69, 0.0),
			recording("Grand Piano 51 Medium.flac", 51, -3.48, 0.0),
			recording("Grand Piano 51 Forte.flac", 51, -2.2, 0.0),
			recording("Grand Piano 54 Soft.flac", 54, -2.39, 0.0),
			recording("Grand Piano 54 Medium.flac", 54, -1.31, 0.0),
			recording("Grand Piano 54 Forte.flac", 54, -0.03, 0.0),
			recording("Grand Piano 57 Soft.flac", 57, -4.34, 0.0),
			recording("Grand Piano 57 Medium.flac", 57, -1.99, 0.0),
			recording("Grand Piano 57 Forte.flac", 57, -0.21, 0.0),
			recording("Grand Piano 60 Soft.flac", 60, -4.67, 0.0),
			recording("Grand Piano 60 Medium.flac", 60, -3.7, 0.0),
			recording("Grand Piano 60 Forte.flac", 60, -2.96, 0.0),
			recording("Grand Piano 63 Soft.flac", 63, -2.11, 0.0),
			recording("Grand Piano 63 Medium.flac", 63, -1.63, 0.0),
			recording("Grand Piano 63 Forte.flac", 63, -0.85, 0.0),
			recording("Grand Piano 66 Soft.flac", 66, -4.97, 0.0),
			recording("Grand Piano 66 Medium.flac", 66, -3.96, 0.0),
			recording("Grand Piano 66 Forte.flac", 66, -2.8, 0.0),
			recording("Grand Piano 69 Soft.flac", 69, -4.89, 0.0),
			recording("Grand Piano 69 Medium.flac", 69, -3.77, 0.0),
			recording("Grand Piano 69 Forte.flac", 69, -2.88, 0.0),
			recording("Grand Piano 72 Soft.flac", 72, -5.71, 0.0),
			recording("Grand Piano 72 Medium.flac", 72, -4.0, 0.0),
			recording("Grand Piano 72 Forte.flac", 72, -2.76, 0.0),
			recording("Grand Piano 75 Soft.flac", 75, -6.32, 0.0),
			recording("Grand Piano 75 Medium.flac", 75, -4.74, 0.0),
			recording("Grand Piano 75 Forte.flac", 75, -2.83, 0.0),
			recording("Grand Piano 78 Soft.flac", 78, -4.91, 0.0),
			recording("Grand Piano 78 Medium.flac", 78, -4.0, 0.0),
			recording("Grand Piano 78 Forte.flac", 78, -3.09, 0.0),
			recording("Grand Piano 81 Soft.flac", 81, -3.48, 0.0),
			recording("Grand Piano 81 Medium.flac", 81, -1.42, 0.0),
			recording("Grand Piano 81 Forte.flac", 81, -0.14, 0.0),
			recording("Grand Piano 87 Soft.flac", 87, -3.24, 0.0),
			recording("Grand Piano 87 Medium.flac", 87, -2.64, 0.0),
			recording("Grand Piano 87 Forte.flac", 87, -2.34, 0.0),
			recording("Grand Piano 93 Soft.flac", 93, -2.53, 0.0),
			recording("Grand Piano 93 Medium.flac", 93, -2.11, 0.0),
			recording("Grand Piano 93 Forte.flac", 93, -1.79, 0.0),
			recording("Grand Piano 99 Soft.flac", 99, -1.59, 0.0),
			recording("Grand Piano 99 Medium.flac", 99, -1.17, 0.0),
			recording("Grand Piano 99 Forte.flac", 99, -0.7, 0.0),
			recording("Grand Piano 105 Soft.flac", 105, -1.65, 0.0),
			recording("Grand Piano 105 Medium.flac", 105, -1.63, 0.0),
			recording("Grand Piano 105 Forte.flac", 105, -0.14, 0.0),
		],
		&[55, 95],
		1,
	),
)
.category("Acoustic");

pub(super) const PIPE_ORGAN: FactoryPreset = sampled(
	"Pipe Organ",
	"Sustained pipe organ. Hold a low pedal note under changing chords and release the \
	 keys between phrases.",
	&[
		("gain", -14.0),
		("amp_attack", 6.0),
		("amp_release", 365.0),
		("velocity_sensitivity", 25.0),
		("polyphony", 24.0),
	],
	&keymap(
		[
			sustained(
				recording("Pipe Organ 36.flac", 36, -0.75, -0.023),
				(0.712, 2.60053125, 0.06),
			),
			sustained(
				recording("Pipe Organ 39.flac", 39, -0.46, -0.053),
				(0.715, 3.2071875, 0.08),
			),
			sustained(
				recording("Pipe Organ 42.flac", 42, -1.18, -0.019),
				(1.912, 5.1825625, 0.09),
			),
			sustained(
				recording("Pipe Organ 45.flac", 45, -2.23, 0.014),
				(0.785, 3.1188125, 0.12),
			),
			sustained(
				recording("Pipe Organ 48.flac", 48, -0.02, -0.02),
				(1.275, 4.09809375, 0.12),
			),
			sustained(
				recording("Pipe Organ 51.flac", 51, -1.39, -0.016),
				(2.072, 4.81553125, 0.06),
			),
			sustained(
				recording("Pipe Organ 54.flac", 54, -2.08, -0.03),
				(1.1, 4.3503125, 0.08),
			),
			sustained(
				recording("Pipe Organ 57.flac", 57, -0.62, 0.009),
				(1.368, 4.257125, 0.06),
			),
			sustained(
				recording("Pipe Organ 60.flac", 60, -3.37, 0.018),
				(0.925, 3.278625, 0.08),
			),
			sustained(
				recording("Pipe Organ 63.flac", 63, -3.36, 0.018),
				(0.785, 3.3850625, 0.08),
			),
			sustained(
				recording("Pipe Organ 66.flac", 66, -3.1, 0.001),
				(0.855, 3.45109375, 0.08),
			),
			sustained(
				recording("Pipe Organ 69.flac", 69, -2.5, 0.007),
				(1.38, 3.50371875, 0.08),
			),
			sustained(
				recording("Pipe Organ 72.flac", 72, -2.91, 0.015),
				(1.03, 4.35096875, 0.08),
			),
			sustained(
				recording("Pipe Organ 75.flac", 75, -2.42, 0.029),
				(0.92, 4.843625, 0.06),
			),
			sustained(
				recording("Pipe Organ 78.flac", 78, -3.57, 0.004),
				(1.275, 3.6075, 0.12),
			),
			sustained(
				recording("Pipe Organ 81.flac", 81, -3.75, -0.006),
				(1.24, 4.1166875, 0.08),
			),
			sustained(
				recording("Pipe Organ 84.flac", 84, -3.08, -0.002),
				(1.31, 3.887375, 0.12),
			),
			sustained(
				recording("Pipe Organ 87.flac", 87, -4.71, 0.014),
				(1.485, 4.07028125, 0.08),
			),
			sustained(
				recording("Pipe Organ 90.flac", 90, -5.31, 0.006),
				(0.89, 3.9565625, 0.08),
			),
			sustained(
				recording("Pipe Organ 93.flac", 93, -4.95, 0.019),
				(1.275, 4.0351875, 0.08),
			),
			sustained(
				recording("Pipe Organ 96.flac", 96, -7.02, 0.043),
				(1.065, 3.48078125, 0.08),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const SOLO_VIOLIN: FactoryPreset = sampled(
	"Solo Violin",
	"Solo bowed violin with a singing upper register. Leave space between bow changes \
	 in the melody.",
	&[
		("gain", -12.0),
		("amp_attack", 7.0),
		("amp_release", 315.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 4500.0),
		("filter_velocity", 46.0),
		("variation", 33.0),
		("vibrato", 4.0),
	],
	&keymap(
		[
			sustained(
				recording("Solo Violin 55.flac", 55, -3.77, 0.009),
				(1.064, 2.83046875, 0.036),
			),
			sustained(
				recording("Solo Violin 57.flac", 57, -3.12, 0.027),
				(1.052, 2.994625, 0.036),
			),
			sustained(
				recording("Solo Violin 60.flac", 60, -1.63, -0.023),
				(1.064, 2.8145625, 0.036),
			),
			sustained(
				recording("Solo Violin 64.flac", 64, -1.14, -0.01),
				(0.848, 2.72803125, 0.072),
			),
			sustained(
				recording("Solo Violin 67.flac", 67, -2.55, -0.011),
				(1.064, 2.9120625, 0.036),
			),
			sustained(
				recording("Solo Violin 69.flac", 69, -0.04, -0.121),
				(0.572, 2.8510625, 0.036),
			),
			sustained(
				recording("Solo Violin 72.flac", 72, -3.41, -0.036),
				(0.944, 2.82975, 0.036),
			),
			sustained(
				recording("Solo Violin 76.flac", 76, -3.19, -0.104),
				(0.698, 2.5655, 0.036),
			),
			sustained(
				recording("Solo Violin 79.flac", 79, -1.28, -0.042),
				(1.016, 2.9595, 0.036),
			),
			sustained(
				recording("Solo Violin 81.flac", 81, -2.28, -0.001),
				(1.052, 2.91946875, 0.036),
			),
			sustained(
				recording("Solo Violin 84.flac", 84, -2.46, 0.092),
				(0.824, 2.90309375, 0.036),
			),
			sustained(
				recording("Solo Violin 88.flac", 88, -2.21, -0.107),
				(1.088, 2.957125, 0.036),
			),
			sustained(
				recording("Solo Violin 93.flac", 93, -1.72, -0.071),
				(0.932, 2.9615625, 0.036),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const CHAMBER_VIOLAS: FactoryPreset = sampled(
	"Chamber Violas",
	"Viola section with a warm middle register. Hold inner parts between the violins \
	 and cellos.",
	&[
		("gain", -12.0),
		("amp_attack", 11.0),
		("amp_release", 460.0),
		("velocity_sensitivity", 80.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 3300.0),
		("filter_velocity", 46.0),
		("variation", 30.0),
	],
	&keymap(
		[
			sustained(
				recording("Chamber Violas 48.flac", 48, -2.57, -0.002),
				(0.74, 2.48146875, 0.036),
			),
			sustained(
				recording("Chamber Violas 50.flac", 50, -1.87, 0.033),
				(0.536, 3.05178125, 0.048),
			),
			sustained(
				recording("Chamber Violas 52.flac", 52, -0.22, -0.018),
				(0.788, 2.4260625, 0.036),
			),
			sustained(
				recording("Chamber Violas 55.flac", 55, -0.04, 0.037),
				(0.536, 2.680125, 0.036),
			),
			sustained(
				recording("Chamber Violas 59.flac", 59, -1.11, 0.002),
				(0.932, 2.68996875, 0.036),
			),
			sustained(
				recording("Chamber Violas 62.flac", 62, -2.48, 0.013),
				(0.644, 2.64228125, 0.036),
			),
			sustained(
				recording("Chamber Violas 65.flac", 65, -2.31, 0.006),
				(0.668, 2.99428125, 0.036),
			),
			sustained(
				recording("Chamber Violas 69.flac", 69, -2.6, -0.007),
				(0.584, 2.92790625, 0.036),
			),
			sustained(
				recording("Chamber Violas 72.flac", 72, -1.48, 0.007),
				(0.944, 3.03609375, 0.036),
			),
			sustained(
				recording("Chamber Violas 76.flac", 76, -1.9, 0.004),
				(0.872, 2.94075, 0.036),
			),
			sustained(
				recording("Chamber Violas 79.flac", 79, -2.6, -0.043),
				(0.578, 2.98940625, 0.036),
			),
			sustained(
				recording("Chamber Violas 83.flac", 83, -2.73, 0.005),
				(0.512, 2.827, 0.048),
			),
			sustained(
				recording("Chamber Violas 86.flac", 86, -3.7, 0.026),
				(0.86, 2.77209375, 0.036),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const BOWED_BASS: FactoryPreset = sampled(
	"Bowed Bass",
	"Double bass played with a bow. Sustain low fundamentals under strings or brass.",
	&[
		("gain", -10.0),
		("amp_attack", 13.0),
		("amp_release", 390.0),
		("velocity_sensitivity", 80.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 2200.0),
		("filter_velocity", 46.0),
		("variation", 35.0),
		("vibrato", 3.0),
	],
	&keymap(
		[
			sustained(
				recording("Bowed Bass 28.flac", 28, -0.04, 0.002),
				(0.728, 2.839375, 0.06),
			),
			sustained(
				recording("Bowed Bass 31.flac", 31, -0.21, 0.012),
				(0.848, 2.6036875, 0.09),
			),
			sustained(
				recording("Bowed Bass 34.flac", 34, -2.95, 0.0),
				(0.812, 2.802625, 0.06),
			),
			sustained(
				recording("Bowed Bass 36.flac", 36, -1.58, 0.023),
				(0.584, 2.4380625, 0.06),
			),
			sustained(
				recording("Bowed Bass 38.flac", 38, -1.03, 0.003),
				(0.536, 2.40203125, 0.12),
			),
			sustained(
				recording("Bowed Bass 40.flac", 40, -1.33, 0.003),
				(0.728, 2.52384375, 0.12),
			),
			sustained(
				recording("Bowed Bass 42.flac", 42, -1.8, 0.0),
				(0.728, 2.663125, 0.12),
			),
			sustained(
				recording("Bowed Bass 45.flac", 45, -2.51, 0.006),
				(0.908, 2.49921875, 0.06),
			),
			sustained(
				recording("Bowed Bass 49.flac", 49, -1.18, 0.012),
				(0.632, 2.4869375, 0.06),
			),
			sustained(
				recording("Bowed Bass 52.flac", 52, -3.48, 0.004),
				(0.512, 2.4055625, 0.12),
			),
			sustained(
				recording("Bowed Bass 56.flac", 56, -1.73, 0.017),
				(0.86, 3.06834375, 0.06),
			),
			sustained(
				recording("Bowed Bass 59.flac", 59, -4.15, 0.006),
				(0.872, 2.7314375, 0.06),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const STACCATO_VIOLINS: FactoryPreset = sampled(
	"Staccato Violins",
	"Short violin section strokes. Repeated notes alternate two bow attacks for \
	 pulsing string patterns.",
	&[
		("gain", -8.0),
		("amp_attack", 0.5),
		("amp_release", 190.0),
		("velocity_sensitivity", 88.0),
		("filter_type", 1.0),
		("filter_cutoff", 5900.0),
		("filter_velocity", 46.0),
		("variation", 43.0),
	],
	&articulated(
		[
			recording("Staccato Violins 55 A.flac", 55, -1.13, 0.01),
			recording("Staccato Violins 55 B.flac", 55, -1.85, -0.011),
			recording("Staccato Violins 57 A.flac", 57, -0.04, 0.045),
			recording("Staccato Violins 57 B.flac", 57, -0.75, 0.062),
			recording("Staccato Violins 59 A.flac", 59, -0.98, 0.097),
			recording("Staccato Violins 59 B.flac", 59, -0.16, 0.099),
			recording("Staccato Violins 62 A.flac", 62, -1.85, 0.042),
			recording("Staccato Violins 62 B.flac", 62, -0.55, -0.004),
			recording("Staccato Violins 66 A.flac", 66, -1.29, 0.028),
			recording("Staccato Violins 66 B.flac", 66, -2.65, 0.04),
			recording("Staccato Violins 69 A.flac", 69, -1.87, 0.026),
			recording("Staccato Violins 69 B.flac", 69, -2.67, -0.045),
			recording("Staccato Violins 72 A.flac", 72, -2.43, -0.002),
			recording("Staccato Violins 72 B.flac", 72, -2.92, -0.043),
			recording("Staccato Violins 76 A.flac", 76, -1.4, 0.053),
			recording("Staccato Violins 76 B.flac", 76, -2.03, 0.071),
			recording("Staccato Violins 79 A.flac", 79, -3.91, 0.009),
			recording("Staccato Violins 79 B.flac", 79, -2.96, 0.033),
			recording("Staccato Violins 83 A.flac", 83, -2.25, 0.008),
			recording("Staccato Violins 83 B.flac", 83, -2.27, 0.036),
			recording("Staccato Violins 86 A.flac", 86, -3.36, -0.004),
			recording("Staccato Violins 86 B.flac", 86, -4.0, -0.001),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const STACCATO_CELLOS: FactoryPreset = sampled(
	"Staccato Cellos",
	"Short cello section strokes with alternating bow attacks. Play low ostinatos and \
	 syncopated accents.",
	&[
		("gain", -8.0),
		("amp_attack", 0.7),
		("amp_release", 230.0),
		("velocity_sensitivity", 87.0),
		("filter_type", 1.0),
		("filter_cutoff", 4600.0),
		("filter_velocity", 46.0),
		("variation", 41.0),
	],
	&articulated(
		[
			recording("Staccato Cellos 36 A.flac", 36, -2.83, -0.022),
			recording("Staccato Cellos 36 B.flac", 36, -2.33, -0.056),
			recording("Staccato Cellos 40 A.flac", 40, -0.6, -0.017),
			recording("Staccato Cellos 40 B.flac", 40, -0.95, -0.071),
			recording("Staccato Cellos 43 A.flac", 43, -2.68, -0.004),
			recording("Staccato Cellos 43 B.flac", 43, -1.38, -0.001),
			recording("Staccato Cellos 47 A.flac", 47, -0.8, -0.008),
			recording("Staccato Cellos 47 B.flac", 47, -1.35, -0.02),
			recording("Staccato Cellos 50 A.flac", 50, -1.74, 0.048),
			recording("Staccato Cellos 50 B.flac", 50, -1.42, 0.015),
			recording("Staccato Cellos 53 A.flac", 53, -0.43, 0.014),
			recording("Staccato Cellos 53 B.flac", 53, -1.38, 0.016),
			recording("Staccato Cellos 57 A.flac", 57, -1.91, -0.047),
			recording("Staccato Cellos 57 B.flac", 57, -2.66, -0.059),
			recording("Staccato Cellos 60 A.flac", 60, -0.78, -0.118),
			recording("Staccato Cellos 60 B.flac", 60, -1.38, -0.078),
			recording("Staccato Cellos 64 A.flac", 64, -1.86, 0.033),
			recording("Staccato Cellos 64 B.flac", 64, -3.26, -0.071),
			recording("Staccato Cellos 67 A.flac", 67, -2.38, 0.08),
			recording("Staccato Cellos 67 B.flac", 67, -0.87, 0.052),
			recording("Staccato Cellos 71 A.flac", 71, -2.94, 0.013),
			recording("Staccato Cellos 71 B.flac", 71, -2.85, -0.058),
			recording("Staccato Cellos 74 A.flac", 74, -1.84, -0.064),
			recording("Staccato Cellos 74 B.flac", 74, -2.12, 0.051),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const PIZZICATO_CELLOS: FactoryPreset = sampled(
	"Pizzicato Cellos",
	"Plucked cello section. Alternate short bass notes with offbeat answers above \
	 them.",
	&[
		("gain", -8.0),
		("amp_attack", 0.5),
		("amp_release", 320.0),
		("velocity_sensitivity", 91.0),
		("filter_type", 1.0),
		("filter_cutoff", 5200.0),
		("filter_velocity", 46.0),
		("variation", 35.0),
	],
	&articulated(
		[
			recording("Pizzicato Cellos 36 A.flac", 36, -3.5, 0.05),
			recording("Pizzicato Cellos 36 B.flac", 36, -0.71, -0.03),
			recording("Pizzicato Cellos 40 A.flac", 40, -0.29, 0.05),
			recording("Pizzicato Cellos 40 B.flac", 40, -1.04, 0.04),
			recording("Pizzicato Cellos 43 A.flac", 43, -2.75, -0.007),
			recording("Pizzicato Cellos 43 B.flac", 43, -1.03, 0.003),
			recording("Pizzicato Cellos 47 A.flac", 47, -2.66, 0.12),
			recording("Pizzicato Cellos 47 B.flac", 47, -3.17, 0.13),
			recording("Pizzicato Cellos 50 A.flac", 50, -1.45, -0.01),
			recording("Pizzicato Cellos 50 B.flac", 50, -0.05, 0.0),
			recording("Pizzicato Cellos 53 A.flac", 53, -2.89, -0.032),
			recording("Pizzicato Cellos 53 B.flac", 53, -2.2, -0.149),
			recording("Pizzicato Cellos 57 A.flac", 57, -2.05, -0.048),
			recording("Pizzicato Cellos 57 B.flac", 57, -3.47, -0.019),
			recording("Pizzicato Cellos 60 A.flac", 60, -1.71, 0.051),
			recording("Pizzicato Cellos 60 B.flac", 60, -0.35, 0.02),
			recording("Pizzicato Cellos 64 A.flac", 64, -2.03, -0.019),
			recording("Pizzicato Cellos 64 B.flac", 64, -2.05, -0.055),
			recording("Pizzicato Cellos 67 A.flac", 67, -2.56, 0.013),
			recording("Pizzicato Cellos 67 B.flac", 67, -2.83, -0.017),
			recording("Pizzicato Cellos 71 A.flac", 71, -0.25, -0.008),
			recording("Pizzicato Cellos 71 B.flac", 71, -1.94, -0.062),
			recording("Pizzicato Cellos 74 A.flac", 74, -0.41, -0.012),
			recording("Pizzicato Cellos 74 B.flac", 74, -1.67, -0.06),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const PICCOLO: FactoryPreset = sampled(
	"Piccolo",
	"Bright piccolo in sounding pitch. Double the top of a woodwind line or add a \
	 brief high flourish.",
	&[
		("gain", -15.0),
		("amp_attack", 5.0),
		("amp_release", 160.0),
		("velocity_sensitivity", 84.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 6500.0),
		("filter_velocity", 46.0),
		("variation", 26.0),
		("vibrato", 5.0),
	],
	&keymap(
		[
			sustained(
				recording("Piccolo 79.flac", 79, -3.5, 0.016),
				(1.06, 3.02046875, 0.041),
			),
			sustained(
				recording("Piccolo 84.flac", 84, -5.38, 0.01),
				(0.7, 2.4, 0.034),
			),
			sustained(
				recording("Piccolo 91.flac", 91, -8.82, 0.01),
				(0.94, 2.88009375, 0.034),
			),
			sustained(
				recording("Piccolo 96.flac", 96, -10.35, 0.003),
				(0.7, 2.62025, 0.034),
			),
			sustained(
				recording("Piccolo 103.flac", 103, -10.08, 0.0),
				(0.68, 2.35971875, 0.034),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const BASSOON: FactoryPreset = sampled(
	"Bassoon",
	"Low double reed with a woody attack. Try a bass melody or double the cellos in \
	 the middle register.",
	&[
		("gain", -11.0),
		("amp_attack", 6.0),
		("amp_release", 250.0),
		("velocity_sensitivity", 83.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 3650.0),
		("filter_velocity", 46.0),
		("variation", 34.0),
		("vibrato", 5.0),
	],
	&keymap(
		[
			sustained(
				recording("Bassoon 34.flac", 34, 0.0, 0.001),
				(0.9, 2.71925, 0.064),
			),
			sustained(
				recording("Bassoon 37.flac", 37, -1.6, 0.001),
				(0.76, 2.52065625, 0.064),
			),
			sustained(
				recording("Bassoon 41.flac", 41, -2.29, -0.001),
				(0.52, 2.34109375, 0.064),
			),
			sustained(
				recording("Bassoon 45.flac", 45, -1.92, 0.0),
				(0.86, 2.66, 0.064),
			),
			sustained(
				recording("Bassoon 46.flac", 46, -2.26, -0.005),
				(0.6, 2.341375, 0.064),
			),
			sustained(
				recording("Bassoon 48.flac", 48, -2.9, 0.0),
				(1.06, 2.879375, 0.064),
			),
			sustained(
				recording("Bassoon 55.flac", 55, -2.72, -0.006),
				(0.8, 2.44234375, 0.048),
			),
			sustained(
				recording("Bassoon 60.flac", 60, -4.27, -0.001),
				(1.14, 2.85990625, 0.048),
			),
			sustained(
				recording("Bassoon 63.flac", 63, -4.44, -0.009),
				(1.02, 2.34034375, 0.048),
			),
			sustained(
				recording("Bassoon 68.flac", 68, -5.27, 0.0),
				(0.82, 2.71975, 0.048),
			),
			sustained(
				recording("Bassoon 69.flac", 69, -3.86, 0.004),
				(1.14, 2.840375, 0.048),
			),
			sustained(
				recording("Bassoon 72.flac", 72, -4.49, -0.003),
				(1.08, 2.40040625, 0.048),
			),
			sustained(
				recording("Bassoon 75.flac", 75, -4.69, -0.002),
				(0.84, 2.89996875, 0.048),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const TENOR_TROMBONE: FactoryPreset = sampled(
	"Tenor Trombone",
	"Open tenor trombone. Shape broad brass chords with held notes and give each \
	 phrase a clear breath.",
	&[
		("gain", -12.0),
		("amp_attack", 6.0),
		("amp_release", 255.0),
		("velocity_sensitivity", 86.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 2900.0),
		("filter_velocity", 46.0),
		("variation", 31.0),
		("vibrato", 4.0),
	],
	&keymap(
		[
			sustained(
				recording("Tenor Trombone 34.flac", 34, -0.09, 0.004),
				(1.16, 2.46453125, 0.064),
			),
			sustained(
				recording("Tenor Trombone 37.flac", 37, -0.12, 0.0),
				(0.9, 2.35753125, 0.064),
			),
			sustained(
				recording("Tenor Trombone 39.flac", 39, 0.0, 0.003),
				(1.02, 2.88446875, 0.064),
			),
			sustained(
				recording("Tenor Trombone 41.flac", 41, -0.03, 0.003),
				(1.12, 2.89565625, 0.064),
			),
			sustained(
				recording("Tenor Trombone 46.flac", 46, -2.02, 0.0),
				(0.88, 2.579, 0.064),
			),
			sustained(
				recording("Tenor Trombone 50.flac", 50, -1.89, 0.0),
				(1.02, 2.87925, 0.048),
			),
			sustained(
				recording("Tenor Trombone 53.flac", 53, -2.01, 0.001),
				(0.88, 2.8615625, 0.048),
			),
			sustained(
				recording("Tenor Trombone 60.flac", 60, -3.99, 0.0),
				(0.62, 2.72228125, 0.048),
			),
			sustained(
				recording("Tenor Trombone 61.flac", 61, -2.23, 0.0),
				(1.12, 2.739875, 0.048),
			),
			sustained(
				recording("Tenor Trombone 63.flac", 63, -5.03, 0.0),
				(0.98, 2.61915625, 0.048),
			),
			sustained(
				recording("Tenor Trombone 65.flac", 65, -3.4, 0.0),
				(1.14, 2.84090625, 0.048),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const TUBA: FactoryPreset = sampled(
	"Tuba",
	"Deep brass bass with a rounded attack. Play sparse low notes under the trombones.",
	&[
		("gain", -10.0),
		("amp_attack", 9.0),
		("amp_release", 290.0),
		("velocity_sensitivity", 82.0),
		("polyphony", 8.0),
		("filter_type", 1.0),
		("filter_cutoff", 2350.0),
		("filter_velocity", 46.0),
		("variation", 33.0),
		("vibrato", 2.0),
	],
	&keymap(
		[
			sustained(
				recording("Tuba 29.flac", 29, 0.0, -0.014),
				(1.28, 2.9275, 0.046),
			),
			sustained(
				recording("Tuba 34.flac", 34, -2.01, 0.0),
				(0.74, 2.33628125, 0.064),
			),
			sustained(
				recording("Tuba 39.flac", 39, -3.03, -0.002),
				(0.7, 2.64128125, 0.064),
			),
			sustained(
				recording("Tuba 41.flac", 41, -2.61, -0.004),
				(1.14, 2.68590625, 0.064),
			),
			sustained(
				recording("Tuba 46.flac", 46, -4.52, -0.001),
				(0.88, 2.8623125, 0.064),
			),
			sustained(
				recording("Tuba 50.flac", 50, -1.56, 0.0),
				(0.6, 2.7384375, 0.048),
			),
			sustained(
				recording("Tuba 53.flac", 53, -3.8, -0.006),
				(1.0, 2.9006875, 0.048),
			),
			sustained(
				recording("Tuba 58.flac", 58, -4.57, 0.0),
				(0.52, 2.5795625, 0.048),
			),
			sustained(
				recording("Tuba 62.flac", 62, -5.07, 0.0),
				(0.6, 2.340125, 0.048),
			),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const STACCATO_TRUMPET: FactoryPreset = sampled(
	"Staccato Trumpet",
	"Short trumpet attacks with alternating takes. Play syncopated brass stabs or a \
	 repeated fanfare.",
	&[
		("gain", -10.0),
		("amp_attack", 0.6),
		("amp_release", 195.0),
		("velocity_sensitivity", 90.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 4900.0),
		("filter_velocity", 46.0),
		("variation", 42.0),
	],
	&articulated(
		[
			recording("Staccato Trumpet 53 A.flac", 53, -1.17, 0.0),
			recording("Staccato Trumpet 53 B.flac", 53, -0.49, -0.015),
			recording("Staccato Trumpet 57 A.flac", 57, -2.61, -0.013),
			recording("Staccato Trumpet 57 B.flac", 57, -1.61, 0.053),
			recording("Staccato Trumpet 60 A.flac", 60, -0.44, -0.069),
			recording("Staccato Trumpet 60 B.flac", 60, -0.88, -0.057),
			recording("Staccato Trumpet 63 A.flac", 63, -2.48, 0.015),
			recording("Staccato Trumpet 63 B.flac", 63, -2.71, 0.057),
			recording("Staccato Trumpet 65 A.flac", 65, -4.56, 0.018),
			recording("Staccato Trumpet 65 B.flac", 65, -4.33, -0.005),
			recording("Staccato Trumpet 67 A.flac", 67, -2.79, -0.002),
			recording("Staccato Trumpet 67 B.flac", 67, -2.0, 0.046),
			recording("Staccato Trumpet 70 A.flac", 70, -2.53, 0.019),
			recording("Staccato Trumpet 70 B.flac", 70, -1.7, -0.02),
			recording("Staccato Trumpet 74 A.flac", 74, -3.78, 0.017),
			recording("Staccato Trumpet 74 B.flac", 74, -1.99, -0.004),
			recording("Staccato Trumpet 77 A.flac", 77, -3.43, -0.047),
			recording("Staccato Trumpet 77 B.flac", 77, -4.93, 0.0),
			recording("Staccato Trumpet 81 A.flac", 81, -6.78, -0.017),
			recording("Staccato Trumpet 81 B.flac", 81, -5.53, -0.065),
			recording("Staccato Trumpet 84 A.flac", 84, -2.76, 0.084),
			recording("Staccato Trumpet 84 B.flac", 84, -2.9, 0.018),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const STACCATO_HORN: FactoryPreset = sampled(
	"Staccato Horn",
	"Short French horn notes with alternating attacks. Play pairs of accents in the \
	 middle register.",
	&[
		("gain", -9.0),
		("amp_attack", 1.0),
		("amp_release", 245.0),
		("velocity_sensitivity", 88.0),
		("polyphony", 12.0),
		("filter_type", 1.0),
		("filter_cutoff", 3400.0),
		("filter_velocity", 46.0),
		("variation", 42.0),
	],
	&articulated(
		[
			recording("Staccato Horn 33 A.flac", 33, -1.02, 0.015),
			recording("Staccato Horn 33 B.flac", 33, -0.76, 0.058),
			recording("Staccato Horn 36 A.flac", 36, -0.21, 0.236),
			recording("Staccato Horn 36 B.flac", 36, -0.27, 0.099),
			recording("Staccato Horn 39 A.flac", 39, -0.7, -0.028),
			recording("Staccato Horn 39 B.flac", 39, -2.11, -0.01),
			recording("Staccato Horn 43 A.flac", 43, -0.27, 0.038),
			recording("Staccato Horn 43 B.flac", 43, -0.32, 0.019),
			recording("Staccato Horn 46 A.flac", 46, -1.73, -0.026),
			recording("Staccato Horn 46 B.flac", 46, -1.59, -0.022),
			recording("Staccato Horn 50 A.flac", 50, -2.13, 0.022),
			recording("Staccato Horn 50 B.flac", 50, -2.3, 0.028),
			recording("Staccato Horn 53 A.flac", 53, -2.47, 0.005),
			recording("Staccato Horn 53 B.flac", 53, -2.06, -0.002),
			recording("Staccato Horn 57 A.flac", 57, -2.19, 0.016),
			recording("Staccato Horn 57 B.flac", 57, -2.12, 0.017),
			recording("Staccato Horn 60 A.flac", 60, -3.48, -0.014),
			recording("Staccato Horn 60 B.flac", 60, -2.83, -0.003),
			recording("Staccato Horn 74 A.flac", 74, -3.42, -0.003),
			recording("Staccato Horn 74 B.flac", 74, -3.66, 0.002),
			recording("Staccato Horn 77 A.flac", 77, -3.72, 0.0),
			recording("Staccato Horn 77 B.flac", 77, -3.67, -0.022),
		],
		&[],
		2,
	),
)
.category("Acoustic");

pub(super) const TIMPANI: FactoryPreset = sampled(
	"Timpani",
	"Pitched orchestral kettledrums. Use light strokes for a roll and stronger mallet \
	 hits for accents.",
	&[
		("gain", -8.0),
		("amp_attack", 0.3),
		("amp_release", 1350.0),
		("velocity_sensitivity", 90.0),
		("polyphony", 12.0),
		("variation", 36.0),
	],
	&articulated(
		[
			recording("Timpani 42 Soft A.flac", 42, -6.88, 0.252),
			recording("Timpani 42 Soft B.flac", 42, -6.96, 0.262),
			recording("Timpani 42 Forte A.flac", 42, -4.53, 0.191),
			recording("Timpani 42 Forte B.flac", 42, -4.27, 0.044),
			recording("Timpani 46 Soft A.flac", 46, -5.52, -0.436),
			recording("Timpani 46 Soft B.flac", 46, -4.1, -0.602),
			recording("Timpani 46 Forte A.flac", 46, -0.43, -0.565),
			recording("Timpani 46 Forte B.flac", 46, -0.36, -0.623),
			recording("Timpani 49 Soft A.flac", 49, -5.42, -0.331),
			recording("Timpani 49 Soft B.flac", 49, -5.65, -0.336),
			recording("Timpani 49 Forte A.flac", 49, -2.66, -0.387),
			recording("Timpani 49 Forte B.flac", 49, -2.75, -0.36),
			recording("Timpani 52 Soft A.flac", 52, -4.7, -0.253),
			recording("Timpani 52 Soft B.flac", 52, -4.55, -0.178),
			recording("Timpani 52 Forte A.flac", 52, -2.63, -0.396),
			recording("Timpani 52 Forte B.flac", 52, -1.57, -0.474),
			recording("Timpani 54 Soft A.flac", 54, -4.26, -0.426),
			recording("Timpani 54 Soft B.flac", 54, -3.6, -0.435),
			recording("Timpani 54 Forte A.flac", 54, -0.71, -0.495),
			recording("Timpani 54 Forte B.flac", 54, 0.0, -0.606),
		],
		&[80],
		2,
	),
)
.category("Acoustic");

pub(super) const DAN_TRANH: FactoryPreset = sampled(
	"Dan Tranh",
	"Vietnamese plucked zither with a bright attack and ringing strings. Try rapid \
	 turns around a sustained note.",
	&[
		("gain", -9.0),
		("amp_attack", 0.4),
		("amp_release", 620.0),
		("velocity_sensitivity", 87.0),
		("polyphony", 18.0),
		("variation", 28.0),
	],
	&keymap(
		[
			recording("Dan Tranh 47.flac", 47, -1.57, -0.018),
			recording("Dan Tranh 51.flac", 51, -0.46, -0.04),
			recording("Dan Tranh 54.flac", 54, -0.6, 0.023),
			recording("Dan Tranh 56.flac", 56, -0.35, -0.072),
			recording("Dan Tranh 59.flac", 59, -3.68, 0.035),
			recording("Dan Tranh 61.flac", 61, -0.57, -0.385),
			recording("Dan Tranh 63.flac", 63, -0.81, -0.052),
			recording("Dan Tranh 66.flac", 66, -3.17, 0.114),
			recording("Dan Tranh 68.flac", 68, -0.43, 0.027),
			recording("Dan Tranh 71.flac", 71, -0.43, -0.002),
			recording("Dan Tranh 73.flac", 73, -2.75, 0.074),
			recording("Dan Tranh 75.flac", 75, -0.75, -0.054),
			recording("Dan Tranh 78.flac", 78, -0.27, -0.033),
			recording("Dan Tranh 80.flac", 80, -1.32, -0.045),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const STRUMSTICK: FactoryPreset = sampled(
	"Strumstick",
	"Finger-plucked fretted strings. Play broken chords against an open drone.",
	&[
		("gain", -9.0),
		("amp_attack", 0.4),
		("amp_release", 445.0),
		("velocity_sensitivity", 87.0),
		("variation", 41.0),
	],
	&keymap(
		[
			recording("Strumstick 50.flac", 50, -3.64, -0.029),
			recording("Strumstick 52.flac", 52, -1.23, -0.025),
			recording("Strumstick 55.flac", 55, -4.14, 0.01),
			recording("Strumstick 57.flac", 57, -1.59, -0.011),
			recording("Strumstick 59.flac", 59, -0.93, -0.007),
			recording("Strumstick 62.flac", 62, -2.23, -0.017),
			recording("Strumstick 64.flac", 64, -1.03, 0.022),
			recording("Strumstick 67.flac", 67, -2.98, -0.014),
			recording("Strumstick 69.flac", 69, -2.28, 0.0),
			recording("Strumstick 71.flac", 71, -2.1, 0.0),
			recording("Strumstick 74.flac", 74, -1.99, -0.001),
			recording("Strumstick 76.flac", 76, -4.51, -0.002),
			recording("Strumstick 78.flac", 78, -3.88, -0.01),
			recording("Strumstick 81.flac", 81, 0.45, 0.037),
		],
		None,
	),
)
.category("Acoustic");

pub(super) const PLUCKED_PSALTERY: FactoryPreset = sampled(
	"Plucked Psaltery",
	"Plucked psaltery with a clear metallic ring. Let individual notes overlap in slow \
	 arpeggios.",
	&[
		("gain", -10.0),
		("amp_attack", 0.5),
		("amp_release", 720.0),
		("velocity_sensitivity", 89.0),
		("polyphony", 20.0),
		("filter_type", 1.0),
		("filter_cutoff", 5300.0),
		("filter_velocity", 46.0),
		("variation", 27.0),
	],
	&keymap(
		[
			recording("Plucked Psaltery 70.flac", 70, -1.47, -0.006),
			recording("Plucked Psaltery 72.flac", 72, -3.26, 0.011),
			recording("Plucked Psaltery 74.flac", 74, -4.0, -0.007),
			recording("Plucked Psaltery 76.flac", 76, -0.39, 0.023),
			recording("Plucked Psaltery 78.flac", 78, -2.53, 0.001),
			recording("Plucked Psaltery 80.flac", 80, -3.48, 0.004),
			recording("Plucked Psaltery 82.flac", 82, -1.18, 0.001),
			recording("Plucked Psaltery 84.flac", 84, -2.85, -0.003),
			recording("Plucked Psaltery 86.flac", 86, -2.4, 0.0),
			recording("Plucked Psaltery 88.flac", 88, -2.46, 0.0),
			recording("Plucked Psaltery 90.flac", 90, -2.78, 0.011),
		],
		None,
	),
)
.category("Acoustic");
