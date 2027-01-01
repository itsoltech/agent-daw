//! Starting tones for direct guitar recordings and for the sampler's Guitar bank.

use super::{FactoryPreset, preset};

pub(super) static AMP: &[FactoryPreset] = &[
	preset(
		"Clean Combo",
		"Bright, open rhythm sound. Add a slow chorus after the amp for wider arpeggios.",
		&[
			("drive", 12.0),
			("bass", -1.0),
			("treble", 1.5),
			("cabinet", 15.0),
		],
	),
	preset(
		"Jazz Club",
		"Dark clean tone for jazz chords. The direct signal keeps some of the pick attack.",
		&[
			("drive", 9.0),
			("bass", 1.0),
			("mid", 2.0),
			("treble", -4.5),
			("cabinet", 58.0),
			("mix", 85.0),
		],
	),
	preset(
		"Blues Breakup",
		"Light overdrive on accents. Play the verse softly and dig in for the turnaround.",
		&[
			("drive", 34.0),
			("bass", -1.5),
			("mid", 2.0),
			("cabinet", 31.0),
			("master", -1.0),
		],
	),
	preset(
		"British Crunch",
		"Mid-forward crunch for open chords and double stops. Try a short room after it.",
		&[
			("drive", 54.0),
			("bass", -2.0),
			("mid", 2.0),
			("treble", 1.0),
			("cabinet", 60.0),
			("master", -2.0),
		],
	),
	preset(
		"Tight Stack",
		"High gain with a tight bottom and recessed mids for palm-muted riffs and fifths.",
		&[
			("drive", 78.0),
			("bass", -3.0),
			("mid", -3.5),
			("treble", 3.0),
			("cabinet", 92.0),
			("master", -2.0),
		],
	),
	preset(
		"Singing Lead",
		"Sustained overdrive with a strong midrange. Put a wah before it and delay after it.",
		&[
			("drive", 85.0),
			("bass", -3.5),
			("mid", 4.0),
			("treble", -1.0),
			("cabinet", 78.0),
			("master", -3.0),
		],
	),
	preset(
		"Bass Parallel",
		"Blend amp grit into a direct bass part to keep the fundamental and note attack.",
		&[
			("drive", 46.0),
			("mid", 2.5),
			("treble", -2.0),
			("cabinet", 84.0),
			("mix", 32.0),
		],
	),
];

pub(super) static WAH: &[FactoryPreset] = &[
	preset(
		"Funk Envelope",
		"Auto-wah for short rhythm chords. Adjust sensitivity so only accents fully open the filter.",
		&[
			("mode", 1.0),
			("position", 8.0),
			("sensitivity", 4.0),
			("depth", 94.0),
			("resonance", 66.0),
			("mix", 86.0),
		],
	),
	preset(
		"Pedal Sweep",
		"Manual wah. Automate Position from heel to toe over held notes and bends.",
		&[("mode", 0.0), ("position", 36.0), ("resonance", 64.0)],
	),
	preset(
		"Parked Lead",
		"Fixed upper mids to push a narrow band into a distorted amp for a vocal lead.",
		&[
			("mode", 0.0),
			("position", 62.0),
			("resonance", 77.0),
			("mix", 73.0),
		],
	),
	preset(
		"Bass Quack",
		"Low envelope sweep in parallel with the original bass. Play syncopated octaves.",
		&[
			("mode", 1.0),
			("position", 0.0),
			("depth", 63.0),
			("sensitivity", 6.0),
			("resonance", 72.0),
			("mix", 47.0),
		],
	),
	preset(
		"Slow Rocker",
		"A gentle repeating sweep for long chords and sustained electric piano.",
		&[
			("mode", 2.0),
			("position", 13.0),
			("rate", 0.32),
			("depth", 80.0),
			("resonance", 49.0),
			("mix", 68.0),
		],
	),
	preset(
		"Disco Pulse",
		"Even LFO sweep at two cycles per second, one cycle per beat at 120 BPM.",
		&[
			("mode", 2.0),
			("position", 11.0),
			("rate", 2.0),
			("depth", 92.0),
			("resonance", 67.0),
			("mix", 83.0),
		],
	),
];
