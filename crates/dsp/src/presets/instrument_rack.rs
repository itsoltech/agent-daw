//! Rack patches use the same editable sample zones as Sampler. A target code
//! is resolved from its public parameter id, independent of the rack layout.

use super::{
	CLAP, CLOSED_HAT, CRASH, FactoryPreset, FactoryZone, HIGH_TOM, KICK, LOW_TOM, MID_TOM,
	OPEN_HAT, RIDE, RIM, SINE_PAD, SNARE, pad_loop, preset, sampled,
};
use crate::instruments::instrument_rack::macro_code as target;

const KEYS: &[FactoryZone] = &[
	pad_loop(SINE_PAD[0], 0, 41, 36),
	pad_loop(SINE_PAD[1], 42, 53, 48),
	pad_loop(SINE_PAD[2], 54, 65, 60),
	pad_loop(SINE_PAD[3], 66, 127, 72),
];

// Only the fronts of the hits. The high-pass on this layer keeps the sample
// out of the membrane's way, particularly when the kick is retuned.
const ATTACKS: &[FactoryZone] = &[
	FactoryZone::pad(KICK, 35).decay(80.0).tune(-1.0),
	FactoryZone::pad(KICK, 36).decay(65.0),
	FactoryZone::pad(RIM, 37).decay(46.0).gain(-4.0),
	FactoryZone::pad(SNARE, 38).decay(83.0),
	FactoryZone::pad(CLAP, 39).decay(120.0).gain(-3.0),
	FactoryZone::pad(SNARE, 40).decay(89.0).tune(2.0),
	FactoryZone::pad(LOW_TOM, 41).decay(81.0).pan(-0.2),
	FactoryZone::pad(CLOSED_HAT, 42)
		.decay(51.0)
		.choke(1)
		.gain(-7.0),
	FactoryZone::pad(LOW_TOM, 43)
		.decay(76.0)
		.pan(-0.2)
		.tune(2.0),
	FactoryZone::pad(CLOSED_HAT, 44)
		.decay(33.0)
		.choke(1)
		.gain(-9.0),
	FactoryZone::pad(MID_TOM, 45).decay(73.0),
	FactoryZone::pad(OPEN_HAT, 46)
		.decay(158.0)
		.choke(1)
		.gain(-7.0),
	FactoryZone::pad(MID_TOM, 47).decay(68.0).tune(2.0),
	FactoryZone::pad(HIGH_TOM, 48).decay(66.0).pan(0.2),
	FactoryZone::pad(CRASH, 49).decay(139.0).gain(-7.0),
	FactoryZone::pad(HIGH_TOM, 50)
		.decay(60.0)
		.pan(0.2)
		.tune(2.0),
	FactoryZone::pad(RIDE, 51).decay(115.0).gain(-6.0),
];

// Zone endpoints are inclusive. Assign each boundary to the harder layer.
const ORGANIC: &[FactoryZone] = &[
	FactoryZone::pad("Studio Kick v1.flac", 36)
		.gain(-3.0)
		.decay(240.0)
		.vel(0.0, 0.33_f32.next_down()),
	FactoryZone::pad("Studio Kick v2.flac", 36)
		.gain(-3.0)
		.decay(240.0)
		.vel(0.33, 0.67_f32.next_down()),
	FactoryZone::pad("Studio Kick v3.flac", 36)
		.gain(-3.0)
		.decay(240.0)
		.vel(0.67, 1.0),
	FactoryZone::pad("Studio Snare v1.flac", 38)
		.gain(0.6)
		.vel(0.0, 0.33_f32.next_down()),
	FactoryZone::pad("Studio Snare v2.flac", 38)
		.gain(0.6)
		.vel(0.33, 0.67_f32.next_down()),
	FactoryZone::pad("Studio Snare v3.flac", 38)
		.gain(0.6)
		.vel(0.67, 1.0),
	FactoryZone::pad("Studio Snare Edge v1.flac", 40).vel(0.0, 0.5_f32.next_down()),
	FactoryZone::pad("Studio Snare Edge v2.flac", 40).vel(0.5, 1.0),
	FactoryZone::pad("Studio Side Stick v1.flac", 37)
		.gain(-1.8)
		.vel(0.0, 0.5_f32.next_down()),
	FactoryZone::pad("Studio Side Stick v2.flac", 37)
		.gain(-1.8)
		.vel(0.5, 1.0),
	FactoryZone::pad("Studio Hat Closed v1.flac", 42)
		.gain(-7.7)
		.pan(-0.16)
		.choke(1)
		.vel(0.0, 0.33_f32.next_down()),
	FactoryZone::pad("Studio Hat Closed v2.flac", 42)
		.gain(-7.7)
		.pan(-0.16)
		.choke(1)
		.vel(0.33, 0.67_f32.next_down()),
	FactoryZone::pad("Studio Hat Closed v3.flac", 42)
		.gain(-7.7)
		.pan(-0.16)
		.choke(1)
		.vel(0.67, 1.0),
	FactoryZone::pad("Studio Hat Pedal v1.flac", 44)
		.gain(-7.8)
		.pan(-0.16)
		.choke(1),
	FactoryZone::pad("Studio Hat Open v1.flac", 46)
		.gain(-9.0)
		.pan(-0.16)
		.choke(1)
		.vel(0.0, 0.5_f32.next_down()),
	FactoryZone::pad("Studio Hat Open v2.flac", 46)
		.gain(-9.0)
		.pan(-0.16)
		.choke(1)
		.vel(0.5, 1.0),
	FactoryZone::pad("Studio Tom v1.flac", 45)
		.gain(-7.2)
		.vel(0.0, 0.5_f32.next_down()),
	FactoryZone::pad("Studio Tom v2.flac", 45)
		.gain(-7.2)
		.vel(0.5, 1.0),
];

pub(super) const PRESETS: &[FactoryPreset] = &[
	preset(
		"Warm Keys",
		"Soft hammer, a damped string and a quiet electric piano underneath. \
		 Play spaced chords under a rap vocal. Raise macro 1 for more attack, 2 for the \
		 electric layer, 3 for movement or 4 to clear more low mids.",
		&[
			("gain", -1.0),
			("synth_level", -1.0),
			("synth_osc1_level", 18.0),
			("synth_fm_level", 42.0),
			("synth_fm_ratio", 1.0),
			("synth_fm_index", 0.26),
			("synth_fm_env", 1.1),
			("synth_fm_decay", 340.0),
			("synth_string", 38.0),
			("synth_string_decay", 2700.0),
			("synth_damping", 67.0),
			("synth_resonator", 26.0),
			("synth_resonator_decay", 850.0),
			("synth_material", 12.0),
			("synth_hammer", 31.0),
			("synth_cutoff", 2050.0),
			("synth_mod_cutoff", 8.0),
			("synth_attack", 3.0),
			("synth_decay", 3500.0),
			("synth_sustain", 14.0),
			("synth_release", 460.0),
			("synth_bus_hp", 83.0),
			("synth_width", 22.0),
			("ep_level", -13.0),
			("ep_brightness", 24.0),
			("ep_bell", 12.0),
			("ep_tremolo_depth", 13.0),
			("ep_tremolo_rate", 2.4),
			("ep_bus_chorus", 14.0),
			("ep_bus_hp", 150.0),
			("ep_fine", -4.0),
			("macro1_target", target("synth_hammer")),
			("macro1_max", 39.0),
			("macro1_target2", target("synth_cutoff")),
			("macro1_max2", 12.0),
			("macro2_target", target("ep_level")),
			("macro2_max", 13.0),
			("macro2_target2", target("ep_bell")),
			("macro2_max2", 24.0),
			("macro3_target", target("ep_tremolo_depth")),
			("macro3_max", 38.0),
			("macro3_target2", target("ep_bus_chorus")),
			("macro3_max2", 26.0),
			("macro4_target", target("synth_bus_hp")),
			("macro4_max", 3.5),
			("macro4_target2", target("ep_bus_hp")),
			("macro4_max2", 3.0),
		],
	)
	.category("Keys"),
	sampled(
		"Layer Bass",
		"Phase-locked mono bass with a sine sub one octave down and a short, filtered sample \
		 above the fundamental. Try keys 36 to 52. Macro 1 rotates the sub phase by 180 degrees, \
		 2 adds bite, 3 brings out the sample and 4 lengthens the glide.",
		&[
			("gain", 1.0),
			("synth_level", 1.0),
			("synth_mono", 1.0),
			("synth_legato", 1.0),
			("synth_glide", 32.0),
			("synth_phase_reset", 1.0),
			("synth_sub", 86.0),
			("synth_sub_phase", 0.0),
			("synth_osc1_wave", 3.0),
			("synth_osc1_level", 52.0),
			("synth_osc2_wave", 1.0),
			("synth_osc2_level", 19.0),
			("synth_cutoff", 540.0),
			("synth_mod_cutoff", 19.0),
			("synth_mod_decay", 230.0),
			("synth_attack", 3.0),
			("synth_decay", 950.0),
			("synth_sustain", 83.0),
			("synth_release", 117.0),
			("synth_bus_width", 0.0),
			("ep_mute", 1.0),
			("sample_level", -15.0),
			("sample_polyphony", 1.0),
			("sample_shift", 12.0),
			("sample_bus_hp", 100.0),
			("sample_bus_width", 0.0),
			("sample_amp_attack", 4.0),
			("sample_amp_decay", 440.0),
			("sample_amp_sustain", 0.0),
			("sample_amp_release", 96.0),
			("macro1_target", target("synth_sub_phase")),
			("macro1_max", 50.0),
			("macro2_target", target("synth_bus_drive")),
			("macro2_max", 52.0),
			("macro2_target2", target("synth_cutoff")),
			("macro2_max2", 6.0),
			("macro3_target", target("sample_level")),
			("macro3_max", 14.0),
			("macro3_target2", target("sample_amp_decay")),
			("macro3_max2", 3.5),
			("macro4_target", target("synth_glide")),
			("macro4_max", 9.0),
		],
		KEYS,
	)
	.category("Bass"),
	sampled(
		"Attack and Body",
		"GM drum kit with short, high-passed factory hits layered over a modeled kit. \
		 Macro 1 sets sample attack level and 2 sets body level. Both start at the middle. \
		 Use 3 for a darker top or 4 for parallel drive.",
		&[
			("gain", -2.0),
			("synth_mute", 1.0),
			("ep_mute", 1.0),
			("drum_mute", 0.0),
			("drum_level", -1.0),
			("drum_kick_tune", -1.0),
			("drum_kick_body", 74.0),
			("drum_kick_beater", 18.0),
			("drum_kick_damping", 47.0),
			("drum_snare_body", 75.0),
			("drum_snare_stick", 22.0),
			("drum_snare_wire_decay", 178.0),
			("drum_hat_metal", 28.0),
			("drum_hat_decay", 74.0),
			("drum_room", 11.0),
			("drum_variation", 25.0),
			("drum_seed", 383.0),
			("sample_level", -9.0),
			("sample_mode", 1.0),
			("sample_amp_attack", 0.1),
			("sample_bus_hp", 310.0),
			("macro1", 50.0),
			("macro1_target", target("sample_level")),
			("macro1_min", -18.0),
			("macro1_max", 18.0),
			("macro2", 50.0),
			("macro2_target", target("drum_level")),
			("macro2_min", -10.0),
			("macro2_max", 10.0),
			("macro3_target", target("sample_bus_lp")),
			("macro3_max", -82.0),
			("macro3_target2", target("drum_bus_lp")),
			("macro3_max2", -65.0),
			("macro4_target", target("drum_bus_drive")),
			("macro4_max", 52.0),
			("macro4_target2", target("sample_bus_drive")),
			("macro4_max2", 25.0),
		],
		ATTACKS,
	)
	.category("Hip-Hop"),
	preset(
		"Left Hand Split",
		"Play a plucked mono bass below C3 and a chorused electric piano from C3 up. \
		 Macro 1 shifts the split up by one octave. Macro 2 lengthens the bass pluck, \
		 3 adds stereo tremolo and 4 opens up the piano.",
		&[
			("gain", -1.0),
			("synth_key_high", 47.0),
			("synth_level", 0.0),
			("synth_mono", 1.0),
			("synth_legato", 0.0),
			("synth_osc1_level", 60.0),
			("synth_string", 66.0),
			("synth_damping", 35.0),
			("synth_string_decay", 1050.0),
			("synth_attack", 2.0),
			("synth_cutoff", 1500.0),
			("synth_decay", 1800.0),
			("synth_sustain", 12.0),
			("synth_release", 110.0),
			("ep_key_low", 48.0),
			("ep_level", -4.5),
			("ep_bell", 29.0),
			("ep_brightness", 34.0),
			("ep_bus_chorus", 24.0),
			("macro1_target", target("synth_key_high")),
			("macro1_max", 1200.0 / 127.0),
			("macro1_target2", target("ep_key_low")),
			("macro1_max2", 1200.0 / 127.0),
			("macro2_target", target("synth_string_decay")),
			("macro2_max", 17.0),
			("macro2_target2", target("synth_sustain")),
			("macro2_max2", 46.0),
			("macro3_target", target("ep_tremolo_depth")),
			("macro3_max", 44.0),
			("macro3_target2", target("ep_bus_width")),
			("macro3_max2", 16.0),
			("macro4_target", target("ep_brightness")),
			("macro4_max", 49.0),
		],
	)
	.category("Keys"),
	sampled(
		"Velocity Glass",
		"A soft sine mallet with tine and struck glass overtones on stronger notes. \
		 Macro 1 lowers the velocity thresholds, 2 stretches the glass, 3 widens it \
		 and 4 shortens the ringing tail.",
		&[
			("gain", -1.0),
			("synth_level", -2.0),
			("synth_vel_low", 0.63),
			("synth_osc1_level", 0.0),
			("synth_resonator", 76.0),
			("synth_material", 81.0),
			("synth_hammer", 55.0),
			("synth_resonator_decay", 3000.0),
			("synth_additive", 25.0),
			("synth_partial1", 0.0),
			("synth_partial3", 72.0),
			("synth_partial5", 38.0),
			("synth_stretch", 17.0),
			("synth_attack", 2.0),
			("synth_decay", 2450.0),
			("synth_sustain", 0.0),
			("synth_release", 1330.0),
			("synth_width", 63.0),
			("ep_vel_low", 0.8),
			("ep_level", -14.0),
			("ep_bell", 80.0),
			("ep_decay", 1200.0),
			("sample_level", -10.0),
			("sample_amp_decay", 1800.0),
			("sample_amp_sustain", 0.0),
			("sample_amp_release", 640.0),
			("macro1_target", target("synth_vel_low")),
			("macro1_max", -46.0),
			("macro1_target2", target("ep_vel_low")),
			("macro1_max2", -32.0),
			("macro2_target", target("synth_stretch")),
			("macro2_max", 76.0),
			("macro3_target", target("synth_width")),
			("macro3_max", 37.0),
			("macro3_target2", target("sample_bus_chorus")),
			("macro3_max2", 28.0),
			("macro4_target", target("synth_release")),
			("macro4_max", -5.0),
			("macro4_target2", target("sample_amp_release")),
			("macro4_max2", -2.5),
		],
		KEYS,
	)
	.category("Bell"),
	sampled(
		"Slow Horizon",
		"A wide pair of drifting triangles around a sustained octave of sampled sines. \
		 Hold open chords. Raise macro 1 for a brighter swell, 2 for beating, 3 for a \
		 slower entrance or 4 for width.",
		&[
			("synth_level", -1.0),
			("synth_osc1_level", 14.0),
			("synth_osc2_wave", 3.0),
			("synth_osc2_level", 47.0),
			("synth_osc2_cents", -6.0),
			("synth_osc3_level", 47.0),
			("synth_osc3_cents", 6.0),
			("synth_phase_reset", 0.0),
			("synth_drift", 3.0),
			("synth_width", 83.0),
			("synth_cutoff", 1250.0),
			("synth_attack", 265.0),
			("synth_decay", 3000.0),
			("synth_release", 2300.0),
			("ep_mute", 1.0),
			("sample_level", -15.0),
			("sample_shift", 12.0),
			("sample_fine", -3.0),
			("sample_amp_attack", 345.0),
			("sample_amp_release", 1500.0),
			("sample_bus_chorus", 32.0),
			("macro1_target", target("synth_cutoff")),
			("macro1_max", 24.0),
			("macro1_target2", target("sample_level")),
			("macro1_max2", 8.0),
			("macro2_target", target("synth_osc2_cents")),
			("macro2_max", -5.0),
			("macro2_target2", target("synth_osc3_cents")),
			("macro2_max2", 5.0),
			("macro3_target", target("synth_attack")),
			("macro3_max", 18.0),
			("macro3_target2", target("sample_amp_attack")),
			("macro3_max2", 16.0),
			("macro4_target", target("synth_bus_width")),
			("macro4_max", 41.0),
			("macro4_target2", target("sample_bus_width")),
			("macro4_max2", 32.0),
		],
		KEYS,
	)
	.category("Pad"),
	sampled(
		"Pocket Ensemble",
		"One clip for drums and chords. GM drums with sampled transients at keys 35 to 51, \
		 electric keys and soft FM above. Macro 1 adds attack, 2 drives the drums, 3 softens \
		 the chords and 4 brings in stereo movement.",
		&[
			("gain", -2.0),
			("drum_mute", 0.0),
			("drum_key_low", 35.0),
			("drum_key_high", 51.0),
			("drum_level", -2.0),
			("drum_kick_decay", 360.0),
			("drum_snare_decay", 233.0),
			("drum_snare_wires", 56.0),
			("drum_tone", 36.0),
			("drum_variation", 32.0),
			("drum_seed", 1307.0),
			("sample_key_low", 35.0),
			("sample_key_high", 51.0),
			("sample_bus_hp", 480.0),
			("sample_level", -15.0),
			("sample_amp_attack", 0.2),
			("sample_mode", 1.0),
			("synth_key_low", 52.0),
			("synth_osc1_level", 15.0),
			("synth_fm_level", 54.0),
			("synth_fm_ratio", 2.0),
			("synth_fm_index", 0.32),
			("synth_fm_env", 1.8),
			("synth_fm_decay", 280.0),
			("synth_decay", 1950.0),
			("synth_sustain", 17.0),
			("ep_key_low", 52.0),
			("ep_level", -7.0),
			("ep_brightness", 31.0),
			("ep_tremolo_rate", 3.7),
			("ep_release", 180.0),
			("macro1_target", target("sample_level")),
			("macro1_max", 18.0),
			("macro2_target", target("drum_bus_drive")),
			("macro2_max", 46.0),
			("macro3_target", target("ep_brightness")),
			("macro3_max", -24.0),
			("macro3_target2", target("synth_fm_env")),
			("macro3_max2", -6.0),
			("macro4_target", target("ep_tremolo_depth")),
			("macro4_max", 50.0),
			("macro4_target2", target("synth_bus_chorus")),
			("macro4_max2", 32.0),
		],
		ATTACKS,
	)
	.category("Hip-Hop"),
	sampled(
		"Organic Drums",
		"Three recorded velocity layers on kick, snare and closed hats above a modeled body. \
		 Vary hands and rebound with macro 1, move the strike and tone with 2, \
		 adjust the sampled layer with 3 and open the drum room with 4.",
		&[
			("drum_hat_decay", 78.0),
			("drum_hat_level", -20.0),
			("drum_hat_metal", 16.0),
			("drum_hat_open_decay", 520.0),
			("drum_hat_tune", -1.0),
			("drum_kick_beater", 22.0),
			("drum_kick_body", 71.0),
			("drum_kick_damping", 47.0),
			("drum_kick_decay", 432.0),
			("drum_kick_shell", 0.8),
			("drum_kick_sweep", 26.0),
			("drum_kick_tune", -0.75),
			("drum_level", -1.0),
			("drum_mute", 0.0),
			("drum_rim_level", -9.0),
			("drum_rim_shell", -1.7),
			("drum_room", 15.0),
			("drum_seed", 71.0),
			("drum_snare_body", 70.0),
			("drum_snare_brightness", 35.0),
			("drum_snare_damping", 51.0),
			("drum_snare_level", -4.5),
			("drum_snare_shell", -1.5),
			("drum_snare_stick", 23.0),
			("drum_snare_tune", -0.9),
			("drum_snare_wire_decay", 244.0),
			("drum_snare_wires", 32.0),
			("drum_tone", 33.0),
			("drum_variation", 61.0),
			("ep_mute", 1.0),
			("gain", -2.0),
			("sample_amp_attack", 0.15),
			("sample_bus_hp", 185.0),
			("sample_bus_lp", 14500.0),
			("sample_gain", 0.0),
			("sample_level", -1.0),
			("sample_mode", 1.0),
			("synth_mute", 1.0),
			("drum_hands", 58.0),
			("drum_position", 36.0),
			("drum_rebound", 48.0),
			("macro1", 50.0),
			("macro1_target", target("drum_hands")),
			("macro1_min", -58.0),
			("macro1_max", 42.0),
			("macro1_target2", target("drum_rebound")),
			("macro1_min2", -48.0),
			("macro1_max2", 42.0),
			("macro2", 50.0),
			("macro2_target", target("drum_position")),
			("macro2_min", -36.0),
			("macro2_max", 48.0),
			("macro2_target2", target("drum_tone")),
			("macro2_min2", -15.0),
			("macro2_max2", 18.0),
			("macro3", 75.0),
			("macro3_target", target("sample_level")),
			("macro3_min", -30.0),
			("macro3_max", 10.0),
			("macro4_target", target("drum_room")),
			("macro4_max", 48.0),
		],
		ORGANIC,
	)
	.category("Acoustic"),
	preset(
		"Room Keys",
		"Soft modeled strings with a quiet electric layer. Hold related notes or use the pedal \
		 to let the strings ring together. Adjust key mechanics with macro 1, sympathetic \
		 resonance with 2, electric level with 3 and hammer brightness with 4.",
		&[
			("ep_bell", 12.0),
			("ep_brightness", 24.0),
			("ep_bus_chorus", 6.0),
			("ep_bus_hp", 150.0),
			("ep_fine", -4.0),
			("ep_level", -15.0),
			("ep_tremolo_depth", 5.0),
			("ep_tremolo_rate", 2.4),
			("gain", 3.0),
			("synth_additive", 16.0),
			("synth_attack", 3.0),
			("synth_bus_hp", 83.0),
			("synth_cutoff", 2050.0),
			("synth_damping", 72.0),
			("synth_decay", 3500.0),
			("synth_drift", 1.4),
			("synth_fm_decay", 192.0),
			("synth_fm_env", 1.1),
			("synth_fm_index", 0.19),
			("synth_fm_level", 21.0),
			("synth_fm_ratio", 1.0),
			("synth_hammer", 39.0),
			("synth_level", -1.0),
			("synth_material", 12.0),
			("synth_mod_cutoff", 8.0),
			("synth_mod_partials", 61.0),
			("synth_osc1_level", 11.0),
			("synth_osc2_cents", 2.4),
			("synth_osc2_level", 12.0),
			("synth_osc2_wave", 0.0),
			("synth_partial2", 47.0),
			("synth_partial3", 25.0),
			("synth_phase_reset", 0.0),
			("synth_release", 334.0),
			("synth_resonator", 27.0),
			("synth_resonator_decay", 920.0),
			("synth_stretch", 4.0),
			("synth_string", 44.0),
			("synth_string_decay", 3960.0),
			("synth_sustain", 6.0),
			("synth_velocity_sensitivity", 87.0),
			("synth_width", 49.0),
			("synth_sympathy", 43.0),
			("synth_action", 34.0),
			("synth_key_off", 24.0),
			("macro1", 50.0),
			("macro1_target", target("synth_action")),
			("macro1_min", -34.0),
			("macro1_max", 48.0),
			("macro1_target2", target("synth_key_off")),
			("macro1_min2", -24.0),
			("macro1_max2", 46.0),
			("macro2", 50.0),
			("macro2_target", target("synth_sympathy")),
			("macro2_min", -43.0),
			("macro2_max", 57.0),
			("macro3_target", target("ep_level")),
			("macro3_max", 18.0),
			("macro3_target2", target("ep_bell")),
			("macro3_max2", 14.0),
			("macro4_target", target("synth_hammer")),
			("macro4_max", 32.0),
			("macro4_target2", target("synth_cutoff")),
			("macro4_max2", 14.0),
		],
	)
	.category("Keys"),
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_organic_strike_selects_exactly_one_recording() {
		for key in [36, 37, 38, 40, 42, 44, 45, 46] {
			let zones: Vec<_> = ORGANIC.iter().filter(|z| z.root_key == key).collect();
			for velocity in [0.0, 0.33, 0.5, 0.67, 1.0]
				.into_iter()
				.chain(zones.iter().flat_map(|z| [z.vel_low, z.vel_high]))
			{
				assert_eq!(
					zones
						.iter()
						.filter(|z| (z.vel_low..=z.vel_high).contains(&velocity))
						.count(),
					1,
					"{key} at {velocity}"
				);
			}
			assert!(
				zones
					.windows(2)
					.all(|p| p[0].vel_high.next_up() == p[1].vel_low)
			);
		}
	}
}
