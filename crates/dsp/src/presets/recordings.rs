//! Recorded multisamples for the built-in sampler (see assets/samples/CREDITS.md).
//! The keyboard maps are computed at compile time. The host resolves only the selected preset.

#![expect(
	clippy::approx_constant,
	reason = "Several measured level trims are exactly -3.14 dB"
)]

use super::{FactoryPreset, FactoryZone, sampled};

/// Spread recordings in ascending pitch order to the nearest key. All velocity
/// layers at a given root cover the same keys, including the keyboard extremes.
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
			zones[i].forward_loop = forward_loop;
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

// Both bounds are inclusive. Cover fractional velocities from automation/humanization
// as well as MIDI velocities without ever triggering both recordings.
const FORTE: f32 = 80.0 / 127.0;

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
	],
	&keymap(
		[
			recording("Upright Piano 24 Soft.flac", 24, -1.33, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 24 Forte.flac", 24, -0.33, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 31 Soft.flac", 31, -2.24, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 31 Forte.flac", 31, -0.31, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 36 Soft.flac", 36, -1.24, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 36 Forte.flac", 36, -0.37, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 43 Soft.flac", 43, -1.6, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 43 Forte.flac", 43, -0.64, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 48 Soft.flac", 48, -2.75, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 48 Forte.flac", 48, -2.15, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 55 Soft.flac", 55, -2.25, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 55 Forte.flac", 55, -0.9, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 60 Soft.flac", 60, -2.65, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 60 Forte.flac", 60, -1.7, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 67 Soft.flac", 67, -2.79, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 67 Forte.flac", 67, -0.81, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 72 Soft.flac", 72, -4.33, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 72 Forte.flac", 72, -2.4, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 79 Soft.flac", 79, -0.68, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 79 Forte.flac", 79, 0.0, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 84 Soft.flac", 84, -1.05, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 84 Forte.flac", 84, -0.28, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 91 Soft.flac", 91, -2.1, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 91 Forte.flac", 91, -1.77, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 96 Soft.flac", 96, 0.0, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 96 Forte.flac", 96, 0.0, 0.0).vel(FORTE, 1.0),
			recording("Upright Piano 103 Soft.flac", 103, 0.0, 0.0).vel(0.0, FORTE.next_down()),
			recording("Upright Piano 103 Forte.flac", 103, 0.0, 0.0).vel(FORTE, 1.0),
		],
		None,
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
	],
	&keymap(
		[
			recording("Pizzicato Violins 55.flac", 55, -4.57, 0.0),
			recording("Pizzicato Violins 59.flac", 59, -2.67, 0.0),
			recording("Pizzicato Violins 62.flac", 62, -3.31, 0.0),
			recording("Pizzicato Violins 66.flac", 66, -2.69, 0.0),
			recording("Pizzicato Violins 69.flac", 69, -0.17, 0.0),
			recording("Pizzicato Violins 72.flac", 72, -3.37, 0.0),
			recording("Pizzicato Violins 76.flac", 76, -2.02, 0.0),
			recording("Pizzicato Violins 79.flac", 79, -1.95, 0.0),
			recording("Pizzicato Violins 83.flac", 83, -2.08, 0.0),
			recording("Pizzicato Violins 86.flac", 86, -0.58, 0.0),
		],
		None,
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
	],
	&keymap(
		[
			recording("Pizzicato Bass 28.flac", 28, -0.88, 0.0),
			recording("Pizzicato Bass 31.flac", 31, -0.91, 0.0),
			recording("Pizzicato Bass 34.flac", 34, -2.37, 0.0),
			recording("Pizzicato Bass 36.flac", 36, -1.37, 0.0),
			recording("Pizzicato Bass 40.flac", 40, -0.17, 0.0),
			recording("Pizzicato Bass 44.flac", 44, -3.01, 0.0),
			recording("Pizzicato Bass 49.flac", 49, -0.52, 0.0),
			recording("Pizzicato Bass 52.flac", 52, -0.89, 0.0),
			recording("Pizzicato Bass 56.flac", 56, -2.48, 0.0),
			recording("Pizzicato Bass 59.flac", 59, -2.32, 0.0),
		],
		None,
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
	],
	&keymap(
		[
			recording("Archtop Guitar 37.flac", 37, 0.0, -0.05),
			recording("Archtop Guitar 40.flac", 40, -3.0, 0.013),
			recording("Archtop Guitar 42.flac", 42, -0.01, 0.041),
			recording("Archtop Guitar 45.flac", 45, 0.0, 0.013),
			recording("Archtop Guitar 48.flac", 48, -0.38, 0.059),
			recording("Archtop Guitar 51.flac", 51, -1.91, 0.027),
			recording("Archtop Guitar 54.flac", 54, -1.27, -0.013),
			recording("Archtop Guitar 57.flac", 57, -1.08, 0.029),
			recording("Archtop Guitar 60.flac", 60, -3.58, 0.025),
			recording("Archtop Guitar 63.flac", 63, -2.89, 0.014),
			recording("Archtop Guitar 66.flac", 66, -2.21, -0.028),
			recording("Archtop Guitar 69.flac", 69, -1.65, 0.024),
			recording("Archtop Guitar 72.flac", 72, -1.83, 0.035),
			recording("Archtop Guitar 75.flac", 75, -4.1, 0.012),
			recording("Archtop Guitar 78.flac", 78, -0.14, -0.01),
			recording("Archtop Guitar 81.flac", 81, -2.28, 0.001),
			recording("Archtop Guitar 84.flac", 84, -2.55, 0.02),
		],
		None,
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
	],
	&keymap(
		[
			recording("Electric Guitar 36.flac", 36, -0.05, 0.034),
			recording("Electric Guitar 40.flac", 40, -1.35, -0.016),
			recording("Electric Guitar 41.flac", 41, -0.33, 0.02),
			recording("Electric Guitar 45.flac", 45, -2.17, -0.034),
			recording("Electric Guitar 48.flac", 48, -0.63, 0.005),
			recording("Electric Guitar 50.flac", 50, -1.12, 0.02),
			recording("Electric Guitar 52.flac", 52, -0.68, -0.046),
			recording("Electric Guitar 55.flac", 55, -0.44, -0.002),
			recording("Electric Guitar 59.flac", 59, -1.42, -0.047),
			recording("Electric Guitar 61.flac", 61, -2.85, -0.015),
			recording("Electric Guitar 64.flac", 64, -1.47, 0.01),
			recording("Electric Guitar 67.flac", 67, -1.49, -0.005),
			recording("Electric Guitar 71.flac", 71, -3.65, -0.002),
			recording("Electric Guitar 72.flac", 72, -3.26, 0.01),
			recording("Electric Guitar 74.flac", 74, -3.66, -0.034),
			recording("Electric Guitar 77.flac", 77, -5.01, -0.018),
			recording("Electric Guitar 80.flac", 80, -4.34, 0.006),
			recording("Electric Guitar 82.flac", 82, -4.53, -0.005),
			recording("Electric Guitar 85.flac", 85, -1.88, 0.018),
		],
		None,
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
	],
	&keymap(
		[
			recording("Muted Guitar 40.flac", 40, -3.58, -0.066),
			recording("Muted Guitar 41.flac", 41, -3.61, -0.067),
			recording("Muted Guitar 44.flac", 44, -3.59, -0.015),
			recording("Muted Guitar 45.flac", 45, -0.29, -0.025),
			recording("Muted Guitar 49.flac", 49, -1.04, -0.019),
			recording("Muted Guitar 50.flac", 50, -0.64, 0.003),
			recording("Muted Guitar 51.flac", 51, 0.0, -0.018),
			recording("Muted Guitar 54.flac", 54, 0.0, 0.024),
			recording("Muted Guitar 56.flac", 56, -0.17, -0.056),
			recording("Muted Guitar 59.flac", 59, -0.11, -0.012),
			recording("Muted Guitar 60.flac", 60, -1.27, -0.125),
			recording("Muted Guitar 63.flac", 63, -0.56, -0.048),
			recording("Muted Guitar 66.flac", 66, -1.37, -0.041),
			recording("Muted Guitar 68.flac", 68, 0.0, -0.092),
			recording("Muted Guitar 71.flac", 71, -1.5, -0.042),
			recording("Muted Guitar 74.flac", 74, -0.89, -0.023),
			recording("Muted Guitar 77.flac", 77, -0.71, -0.014),
			recording("Muted Guitar 80.flac", 80, -2.78, -0.017),
			recording("Muted Guitar 83.flac", 83, -2.36, -0.071),
			recording("Muted Guitar 86.flac", 86, -3.14, -0.026),
		],
		None,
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
	],
	&keymap(
		[
			recording("Electric Bass 28.flac", 28, 0.0, 0.033),
			recording("Electric Bass 31.flac", 31, -1.34, 0.119),
			recording("Electric Bass 34.flac", 34, -0.84, 0.013),
			recording("Electric Bass 37.flac", 37, -2.46, 0.033),
			recording("Electric Bass 40.flac", 40, -2.26, 0.034),
			recording("Electric Bass 43.flac", 43, -2.19, -0.019),
			recording("Electric Bass 46.flac", 46, -3.06, -0.002),
			recording("Electric Bass 49.flac", 49, -2.79, 0.049),
			recording("Electric Bass 52.flac", 52, -3.72, -0.016),
			recording("Electric Bass 55.flac", 55, -3.72, 0.022),
			recording("Electric Bass 58.flac", 58, -4.45, 0.036),
			recording("Electric Bass 61.flac", 61, -5.98, -0.005),
			recording("Electric Bass 64.flac", 64, -5.47, -0.005),
			recording("Electric Bass 67.flac", 67, -6.27, -0.015),
			recording("Electric Bass 70.flac", 70, -5.24, 0.002),
			recording("Electric Bass 73.flac", 73, -3.15, 0.002),
		],
		None,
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
	],
	&keymap(
		[
			recording("Picked Bass 25.flac", 25, 0.0, 0.058),
			recording("Picked Bass 28.flac", 28, -0.74, -0.03),
			recording("Picked Bass 31.flac", 31, 0.0, -0.019),
			recording("Picked Bass 34.flac", 34, -0.57, 0.033),
			recording("Picked Bass 37.flac", 37, 0.0, -0.021),
			recording("Picked Bass 40.flac", 40, -0.15, -0.016),
			recording("Picked Bass 43.flac", 43, 0.0, -0.019),
			recording("Picked Bass 46.flac", 46, -0.16, -0.03),
			recording("Picked Bass 49.flac", 49, -0.21, -0.008),
			recording("Picked Bass 52.flac", 52, -0.19, 0.009),
			recording("Picked Bass 55.flac", 55, -1.17, 0.008),
			recording("Picked Bass 58.flac", 58, -0.82, -0.043),
			recording("Picked Bass 61.flac", 61, -1.34, -0.058),
			recording("Picked Bass 64.flac", 64, -5.76, 0.071),
			recording("Picked Bass 67.flac", 67, -3.14, 0.012),
			recording("Picked Bass 70.flac", 70, -3.37, 0.061),
			recording("Picked Bass 73.flac", 73, -4.35, 0.008),
		],
		None,
	),
)
.category("Guitar");
