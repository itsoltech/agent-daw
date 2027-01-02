//! `poly_synth`: 16-voice subtractive synthesizer.

mod filters;

use filters::{Filter, Mode};
pub use filters::{poly_synth_filter_mode_response_db, poly_synth_filter_response_db};

use super::voice_readings::{self, HeldNotes, NewestVoices};
use super::{VoiceSlot, pick_voice};
use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::envelope::{Adsr, DecayEnv};
use crate::util::expression::{Expression, ExpressionAction};
use crate::util::oscillator::{Oscillator, Waveform};
use crate::util::smoother::Smoother;
use crate::util::wavetable::{self, N_TABLES, Table, WavetableOsc, Wavetables};
use crate::util::{ParamValues, Rng, db_to_gain, event_spans, midi_to_hz, one_pole_coeff};

const VOICES: usize = 16;
/// Short crossfades when a new attack needs to reset a sounding oscillator.
const SPARES: usize = 4;
/// Gain transition when the same key reuses a sounding oscillator.
const RETRIGGER_MS: f32 = 1.0;
const MAX_UNISON: usize = 16;
const CHUNK: usize = 64;
/// Filter coefficients are recomputed every this many samples per voice.
const CONTROL_RATE: usize = 8;
/// Per-voice headroom so a few simultaneous notes stay below 0 dBFS.
const VOICE_GAIN: f32 = 0.4;
const NOISE_SEED: u32 = 0x5EED_1234;

const P_OSC1_WAVE: usize = 0;
const P_OSC2_WAVE: usize = 1;
const P_OSC2_SEMI: usize = 2;
const P_OSC2_CENTS: usize = 3;
const P_OSC_MIX: usize = 4;
const P_UNISON: usize = 5;
const P_UNISON_DETUNE: usize = 6;
const P_NOISE: usize = 7;
const P_CUTOFF: usize = 8;
const P_RESONANCE: usize = 9;
const P_SLOPE: usize = 10;
const P_ENV_AMOUNT: usize = 11;
const P_KEY_TRACK: usize = 12;
const P_AMP_A: usize = 13;
const P_AMP_D: usize = 14;
const P_AMP_S: usize = 15;
const P_AMP_R: usize = 16;
const P_FLT_A: usize = 17;
const P_FLT_D: usize = 18;
const P_FLT_S: usize = 19;
const P_FLT_R: usize = 20;
const P_VEL_SENS: usize = 21;
const P_GLIDE: usize = 22;
const P_GAIN: usize = 23;
const P_OSC1_TABLE: usize = 24;
const P_OSC1_POS: usize = 25;
const P_OSC2_TABLE: usize = 26;
const P_OSC2_POS: usize = 27;
const P_UNISON_WIDTH: usize = 28;
const P_PHASE_SPREAD: usize = 29;
const P_FILTER_MODE: usize = 30;
const P_PITCH_ENV: usize = 31;
const P_PITCH_DECAY: usize = 32;
const P_MONO: usize = 33;
const P_LEGATO: usize = 34;
const P_DRIFT: usize = 35;
const P_VARIATION: usize = 36;
const N_PARAMS: usize = 37;

/// `oscN_wave` value of the wavetable oscillator.
pub const WAVE_WAVETABLE: usize = 4;

const WAVE_DESC: &str = "0 = sine, 1 = saw, 2 = square, 3 = triangle, 4 = wavetable (morphs through \
	the table picked by oscN_table at oscN_position).";
const TABLE_DESC: &str = "Table for wave 4. 0 = Basic (sine to square), 1 = PWM \
	(narrowing pulse), 2 = Formant (vowels), 3 = Harmonics (partial sweep), 4 = Digital \
	(sync and bit reduction), 5 = Sub Drive (sub to saturated bass), 6 = Reese (shifting twin \
	saws), 7 = Growl (moving throat peaks), 8 = Acid (opening resonant saw), 9 = Wavefold \
	(folded sine), 10 = FM Bell (increasing sidebands), 11 = Pluck (muted to bright string), \
	12 = Glass (octave shimmer), 13 = Brass (mellow to brassy buzz), 14 = Air (soft to airy \
	harmonics), 15 = Comb Saw (moving notches), 16 = imported user table (Basic if absent).";
const POS_DESC: &str = "Morph position through the wavetable (0 = first frame, 1 = last). \
	Automate it or modulate it with an LFO/envelope for evolving pads and talking basses.";

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new("osc1_wave", "Osc 1 Wave", 0.0, 4.0, 1.0, "", WAVE_DESC),
	ParamInfo::new("osc2_wave", "Osc 2 Wave", 0.0, 4.0, 1.0, "", WAVE_DESC),
	ParamInfo::new(
		"osc2_semitones",
		"Osc 2 Semitones",
		-24.0,
		24.0,
		0.0,
		"semitones",
		"Coarse tuning of oscillator 2. 12 or -12 thickens basses/leads; 7 gives a fifth.",
	),
	ParamInfo::new(
		"osc2_cents",
		"Osc 2 Detune",
		-100.0,
		100.0,
		7.0,
		"cents",
		"Fine detune of oscillator 2. 5-12 cents gives a classic fat analog beating.",
	),
	ParamInfo::new(
		"osc_mix",
		"Osc Mix",
		0.0,
		100.0,
		50.0,
		"%",
		"Balance between oscillator 1 (0%) and oscillator 2 (100%).",
	),
	ParamInfo::new(
		"unison",
		"Unison Voices",
		1.0,
		MAX_UNISON as f32,
		1.0,
		"voices",
		"Stack 1-16 detuned copies per note. Try 3-4 for pads or 7-12 for wide supersaws. \
		 Higher settings use more CPU.",
	),
	ParamInfo::new(
		"unison_detune",
		"Unison Detune",
		0.0,
		100.0,
		20.0,
		"cents",
		"Detune spread between unison copies. 10-30 subtle, 40+ trance supersaw.",
	),
	ParamInfo::new(
		"noise",
		"Noise",
		0.0,
		100.0,
		0.0,
		"%",
		"White noise level before the filter. Small amounts add breath to pads and attack to plucks.",
	),
	ParamInfo::new(
		"filter_cutoff",
		"Filter Cutoff",
		20.0,
		20_000.0,
		2_500.0,
		"Hz",
		"Cutoff (band-pass center) before envelope and key tracking. Bass 200-800, pads \
		 800-3000, leads 2000-8000.",
	),
	ParamInfo::new(
		"filter_resonance",
		"Filter Resonance",
		0.0,
		100.0,
		15.0,
		"%",
		"Emphasis at the cutoff. 0-30 smooth, 50-80 squelchy/acid, near 100 whistles.",
	),
	ParamInfo::new(
		"filter_slope",
		"Filter Slope",
		0.0,
		1.0,
		1.0,
		"",
		"0 = one filter stage, 1 = two. Low/high-pass roll off at 12 or 24 dB/oct, \
		 band-pass at 6 or 12 dB/oct per side.",
	),
	ParamInfo::new(
		"filter_env_amount",
		"Filter Env Amount",
		-60.0,
		60.0,
		24.0,
		"semitones",
		"How far the filter envelope opens the cutoff. Plucks 36-60, pads 0-12, basses 12-36.",
	),
	ParamInfo::new(
		"filter_key_track",
		"Filter Key Tracking",
		0.0,
		100.0,
		50.0,
		"%",
		"How much the cutoff follows the played note (100% = follows pitch exactly).",
	),
	ParamInfo::new(
		"amp_attack",
		"Amp Attack",
		0.0,
		10_000.0,
		5.0,
		"ms",
		"Fade-in time. 0-5 for plucks/bass, 200-2000 for pads.",
	),
	ParamInfo::new(
		"amp_decay",
		"Amp Decay",
		1.0,
		10_000.0,
		400.0,
		"ms",
		"Time to fall from peak to sustain level.",
	),
	ParamInfo::new(
		"amp_sustain",
		"Amp Sustain",
		0.0,
		100.0,
		70.0,
		"%",
		"Level held while the key is down. 0 for plucks, 70-100 for pads/leads/bass.",
	),
	ParamInfo::new(
		"amp_release",
		"Amp Release",
		1.0,
		20_000.0,
		250.0,
		"ms",
		"Fade-out after key release. 50-150 bass, 200-500 leads, 1000-4000 pads.",
	),
	ParamInfo::new(
		"filter_attack",
		"Filter Attack",
		0.0,
		10_000.0,
		2.0,
		"ms",
		"Filter envelope attack.",
	),
	ParamInfo::new(
		"filter_decay",
		"Filter Decay",
		1.0,
		10_000.0,
		500.0,
		"ms",
		"Filter envelope decay. 100-300 for plucks, 1000+ for slow sweeps.",
	),
	ParamInfo::new(
		"filter_sustain",
		"Filter Sustain",
		0.0,
		100.0,
		30.0,
		"%",
		"Filter envelope sustain level.",
	),
	ParamInfo::new(
		"filter_release",
		"Filter Release",
		1.0,
		20_000.0,
		300.0,
		"ms",
		"Filter envelope release.",
	),
	ParamInfo::new(
		"velocity_sensitivity",
		"Velocity Sensitivity",
		0.0,
		100.0,
		60.0,
		"%",
		"How much velocity affects loudness and filter envelope depth.",
	),
	ParamInfo::new(
		"glide",
		"Glide",
		0.0,
		2_000.0,
		0.0,
		"ms",
		"Portamento from the previous note's pitch. In mono, only overlapping keys glide. \
		 Try 30-150 ms for leads and acid basses.",
	),
	ParamInfo::new(
		"gain",
		"Gain",
		-60.0,
		12.0,
		0.0,
		"dB",
		"Output level of the instrument.",
	),
	ParamInfo::new(
		"osc1_table",
		"Osc 1 Table",
		0.0,
		N_TABLES as f32,
		0.0,
		"",
		TABLE_DESC,
	),
	ParamInfo::new(
		"osc1_position",
		"Osc 1 Position",
		0.0,
		1.0,
		0.0,
		"",
		POS_DESC,
	),
	ParamInfo::new(
		"osc2_table",
		"Osc 2 Table",
		0.0,
		N_TABLES as f32,
		0.0,
		"",
		TABLE_DESC,
	),
	ParamInfo::new(
		"osc2_position",
		"Osc 2 Position",
		0.0,
		1.0,
		0.0,
		"",
		POS_DESC,
	),
	ParamInfo::new(
		"unison_width",
		"Unison Width",
		0.0,
		100.0,
		100.0,
		"%",
		"Stereo spread of the stack. 0 sums the copies to mono, 100 keeps the full spread.",
	),
	ParamInfo::new(
		"phase_spread",
		"Phase Spread",
		0.0,
		100.0,
		0.0,
		"%",
		"Randomize each oscillator's start phase per attack. 0 keeps the classic offsets, \
		 100 covers a full cycle. The sequence repeats on reset.",
	),
	ParamInfo::new(
		"filter_mode",
		"Filter Mode",
		0.0,
		4.0,
		0.0,
		"",
		"0 = low-pass, 1 = high-pass, 2 = band-pass, 3 = Formant (three vocal resonances), \
		 4 = Comb (tuned feedback). Cutoff sets the middle formant or comb fundamental.",
	),
	ParamInfo::new(
		"pitch_env",
		"Pitch Envelope",
		-48.0,
		48.0,
		0.0,
		"semitones",
		"Initial pitch offset of both oscillators. Positive drops to the key for punch, \
		 negative scoops up into it.",
	),
	ParamInfo::new(
		"pitch_decay",
		"Pitch Decay",
		1.0,
		5_000.0,
		120.0,
		"ms",
		"Time for the pitch offset to fall to 0.1% of its starting value.",
	),
	ParamInfo::new(
		"mono",
		"Mono",
		0.0,
		1.0,
		0.0,
		"",
		"0 = 16-voice polyphony, 1 = a single voice following the most recently held key.",
	),
	ParamInfo::new(
		"legato",
		"Legato",
		0.0,
		1.0,
		0.0,
		"",
		"In mono, 1 connects overlapping keys without retriggering the envelopes. \
		 0 gives every key a new attack.",
	),
	ParamInfo::new(
		"drift",
		"Drift",
		0.0,
		100.0,
		0.0,
		"%",
		"Slow independent pitch variation per voice. 100% allows up to 10 cents either way.",
	),
	ParamInfo::new(
		"variation",
		"Variation",
		0.0,
		100.0,
		0.0,
		"%",
		"Vary strength, oscillator balance, filter, attack and release on each new strike. \
		 Try 15–35% for repeated notes. Legato keeps the same touch. Pitch and MIDI timing stay intact.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "poly_synth",
	name: "Poly Synth",
	role: DeviceRole::Instrument,
	description: "16-voice subtractive (virtual analog) synthesizer: 2 band-limited oscillators \
		(sine/saw/square/triangle) or morphing wavetables (wave 4, 16 built-in plus one user \
		table, automate oscN_position), up to 16 unison copies per key, drift, noise, \
		per-attack variation, resonant low/high/band-pass, formant and comb filters, filter and \
		amp ADSRs, pitch envelope, glide and mono legato. A melodic instrument for pads, plucks, \
		basses, leads and chords in pop, EDM, synthwave, hip-hop and ambient. Recipes — \
		WARM PAD: saw+saw, osc2_cents 8, unison 3, cutoff 1200, env 6, amp attack 600 / release 2500, \
		sustain 90. PLUCK: saw, cutoff 400, env amount 48, filter decay 180, filter sustain 0, \
		amp decay 350, amp sustain 0, release 200. SUB/DEEP BASS: osc1 sine, osc2 square -12 semitones, \
		mix 30, cutoff 300, env 12, attack 2, release 80. ACID/EDM BASS: saw, slope 1, cutoff 300, \
		resonance 70, env 40, filter decay 200, glide 60. LEAD: square+saw, osc2 12 semitones, cutoff \
		4000, resonance 20, mono 1, legato 1, glide 40, release 300. SUPERSAW: saw+saw, \
		unison 8, unison_detune 35, phase_spread 75, \
		cutoff 6000. WAVETABLE PAD: osc1_wave 4, osc1_table 2 (Formant), LFO on osc1_position.",
	params: &PARAMS,
};

/// A separate attack sequence for each key keeps the touch of a repeated
/// note independent of other pitches, voice allocation and chord order.
#[derive(Debug, Clone, Copy, Default)]
struct Key {
	started: u64,
	velocity: f32,
	attacks: u32,
}

/// One touch for both oscillators and the whole unison stack. Stronger
/// strikes open the filter a little further and reach their peak sooner.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Variation {
	strength: f32,
	color: f32,
	release: f32,
}

impl Variation {
	fn attack_scale(self) -> f32 {
		1.0 - 0.18 * self.strength
	}

	fn strike(pitch: u8, attack: u32, amount: f32) -> Self {
		if amount == 0.0 {
			return Self::default();
		}
		let seed = (u32::from(pitch) + 1).wrapping_mul(0x9e37_79b9)
			^ attack.wrapping_mul(0x85eb_ca6b)
			^ 0x246e_81d5;
		let mut rng = Rng::new(super::scramble(seed));
		Self {
			strength: rng.bipolar() * amount,
			color: rng.bipolar() * amount,
			release: rng.bipolar() * amount,
		}
	}
}

/// Independent slow oscillators per key, with no shared noise stream.
#[derive(Debug, Clone, Copy, Default)]
struct Drift {
	phase: [f32; 2],
	step: [f32; 2],
	value: f32,
}

impl Drift {
	fn new(seed: u32, sr: f32) -> Self {
		let mut rng = Rng::new(super::scramble(seed ^ 0x7d9a_120b));
		let dt = CONTROL_RATE as f32 / sr;
		Self {
			phase: [rng.unipolar(), rng.unipolar()],
			step: [
				(0.10 + 0.16 * rng.unipolar()) * dt,
				(0.32 + 0.37 * rng.unipolar()) * dt,
			],
			value: 0.0,
		}
	}

	fn tick(&mut self, depth: f32) {
		let [a, b] = self.phase.map(|p| (p * std::f32::consts::TAU).sin());
		self.value = (0.75 * a + 0.25 * b) * depth;
		for (p, step) in self.phase.iter_mut().zip(self.step) {
			*p += step;
			if *p >= 1.0 {
				*p -= 1.0;
			}
		}
	}
}

/// Tuning and equal-power pan only change with the stack settings.
struct Unison {
	count: usize,
	detune: [f32; MAX_UNISON],
	pan_l: [f32; MAX_UNISON],
	pan_r: [f32; MAX_UNISON],
}

impl Unison {
	fn new(p: &ParamValues<N_PARAMS>) -> Self {
		let count = p.choice(P_UNISON).clamp(1, MAX_UNISON);
		let spread = p.get(P_UNISON_DETUNE);
		let mut stack = Self {
			count,
			detune: [1.0; MAX_UNISON],
			pan_l: [1.0; MAX_UNISON],
			pan_r: [1.0; MAX_UNISON],
		};
		if count > 1 {
			let norm = 1.0 / (count as f32).sqrt();
			for j in 0..count {
				let pos = j as f32 / (count - 1) as f32 * 2.0 - 1.0;
				stack.detune[j] = 2.0_f32.powf(pos * spread * 0.5 / 1200.0);
				let pan = pos * 0.8;
				stack.pan_l[j] = ((1.0 - pan) * 0.5).sqrt() * std::f32::consts::SQRT_2 * norm;
				stack.pan_r[j] = ((1.0 + pan) * 0.5).sqrt() * std::f32::consts::SQRT_2 * norm;
			}
		}
		stack
	}
}

#[derive(Debug, Clone, Default)]
struct Voice {
	slot: VoiceSlot,
	osc1: [Oscillator; MAX_UNISON],
	osc2: [Oscillator; MAX_UNISON],
	wt1: [WavetableOsc; MAX_UNISON],
	wt2: [WavetableOsc; MAX_UNISON],
	/// Mipmap levels of the wavetable oscillators, updated at control rate.
	lvl1: [usize; MAX_UNISON],
	lvl2: [usize; MAX_UNISON],
	filter: Filter,
	drift: Drift,
	variation: Variation,
	/// Slewed only on a polyphonic retrigger of a sounding oscillator.
	strength: f32,
	amp_env: Adsr,
	/// Actual pre-master gain, including any unfinished same-key retrigger.
	last_gain: f32,
	retrigger_from: f32,
	retrigger_left: u32,
	filter_env: Adsr,
	pitch_env: DecayEnv,
	pitch: f32,
	target_pitch: f32,
	slide_left: u32,
	slide_step: f32,
	velocity: f32,
	target_velocity: f32,
	fade_left: u32,
	control_counter: usize,
}

impl Voice {
	/// Reuse the note's original touch when an ADSR control is automated.
	fn set_envelopes(&mut self, p: &ParamValues<N_PARAMS>) {
		let attack = self.variation.attack_scale();
		let release = 1.0 + 0.10 * self.variation.release;
		self.amp_env.set_params(
			p.get(P_AMP_A) * attack,
			p.get(P_AMP_D),
			p.get(P_AMP_S) * 0.01,
			p.get(P_AMP_R) * release,
		);
		self.filter_env.set_params(
			p.get(P_FLT_A) * attack,
			p.get(P_FLT_D),
			p.get(P_FLT_S) * 0.01,
			p.get(P_FLT_R) * release,
		);
	}

	fn reset_phases(&mut self, amount: f32, seed: u32) {
		let mut rng = Rng::new(super::scramble(seed));
		let mut offset = || rng.bipolar() * (0.5 * amount);
		for j in 0..MAX_UNISON {
			// Keep the first four offsets exact. A quadratic offset on the
			// extra copies avoids near cancellation at 8 and 16 voices.
			let extra = j.saturating_sub(3) as f32;
			let rotation = 0.2 * extra * extra;
			let p1 = j as f32 * 0.37 - rotation + offset();
			let p2 = j as f32 * 0.61 + 0.25 - rotation + offset();
			self.osc1[j].set_phase(p1);
			self.osc2[j].set_phase(p2);
			self.wt1[j].set_phase(p1);
			self.wt2[j].set_phase(p2);
		}
	}

	fn release(&mut self) {
		self.slot.release();
		self.slot.pedal = false;
		self.amp_env.gate_off();
		self.filter_env.gate_off();
	}
}

pub struct PolySynth {
	params: ParamValues<N_PARAMS>,
	sample_rate: f32,
	voices: Box<[Voice]>,
	fade_len: u32,
	retrigger_len: u32,
	unison: Unison,
	keys: [Key; 128],
	note_counter: u64,
	last_pitch: Option<f32>,
	expr: Expression,
	rng: Rng,
	envelopes_dirty: bool,
	held: HeldNotes,
	cutoff_oct: Smoother,
	resonance: Smoother,
	mix: Smoother,
	width: Smoother,
	noise: Smoother,
	gain: Smoother,
	pos1: Smoother,
	pos2: Smoother,
	tables: &'static Wavetables,
	user_table: Option<Table>,
	// Per-chunk scratch for smoothed parameters shared by all voices.
	s_cutoff: [f32; CHUNK],
	s_res: [f32; CHUNK],
	s_mix: [f32; CHUNK],
	s_noise: [f32; CHUNK],
	s_pos1: [f32; CHUNK],
	s_pos2: [f32; CHUNK],
}

impl Default for PolySynth {
	fn default() -> Self {
		Self::new()
	}
}

impl PolySynth {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		let mut s = Self {
			sample_rate: 48_000.0,
			voices: vec![Voice::default(); VOICES + SPARES].into_boxed_slice(),
			fade_len: 144,
			retrigger_len: 48,
			unison: Unison::new(&params),
			keys: [Key::default(); 128],
			note_counter: 0,
			last_pitch: None,
			expr: Expression::default(),
			rng: Rng::new(NOISE_SEED),
			envelopes_dirty: true,
			held: HeldNotes::default(),
			cutoff_oct: Smoother::new(params.get(P_CUTOFF).log2()),
			resonance: Smoother::new(params.get(P_RESONANCE) * 0.01),
			mix: Smoother::new(params.get(P_OSC_MIX) * 0.01),
			width: Smoother::new(params.get(P_UNISON_WIDTH) * 0.01),
			noise: Smoother::new(params.get(P_NOISE) * 0.01),
			gain: Smoother::new(db_to_gain(params.get(P_GAIN))),
			pos1: Smoother::new(params.get(P_OSC1_POS)),
			pos2: Smoother::new(params.get(P_OSC2_POS)),
			// Generates the tables here, never on the audio thread.
			tables: wavetable::tables(),
			user_table: None,
			s_cutoff: [0.0; CHUNK],
			s_res: [0.0; CHUNK],
			s_mix: [0.0; CHUNK],
			s_noise: [0.0; CHUNK],
			s_pos1: [0.0; CHUNK],
			s_pos2: [0.0; CHUNK],
			params,
		};
		s.apply_envelopes();
		s
	}

	/// Install an already compiled wavetable for both oscillators, off the audio thread.
	pub fn set_user_table(&mut self, table: Table) {
		self.user_table = Some(table);
	}

	fn reset_filters(&mut self) {
		for v in &mut self.voices {
			v.filter.reset();
			v.control_counter = 0;
		}
	}

	fn apply_envelopes(&mut self) {
		let p = &self.params;
		for v in &mut self.voices {
			v.amp_env.set_sample_rate(self.sample_rate);
			v.filter_env.set_sample_rate(self.sample_rate);
			v.pitch_env
				.set_decay(p.get(P_PITCH_DECAY), self.sample_rate);
			v.set_envelopes(p);
		}
		self.envelopes_dirty = false;
	}

	// Run an interrupted waveform through a short fade when a fresh attack
	// needs its own phase and envelopes. Reuse the quietest spare first.
	fn retire(&mut self, idx: usize) {
		if !self.voices[idx].slot.active {
			return;
		}
		let mut spare = VOICES;
		for i in VOICES + 1..self.voices.len() {
			if self.voices[i].fade_left < self.voices[spare].fade_left {
				spare = i;
			}
		}
		self.voices.swap(spare, idx);
		self.voices[spare].fade_left = self.fade_len;
		let v = &mut self.voices[idx];
		v.slot.active = false;
		v.fade_left = 0;
		v.amp_env.reset();
		v.filter_env.reset();
	}

	fn enter_mono(&mut self) {
		if let Some((newest, _)) = self.voices[..VOICES]
			.iter()
			.enumerate()
			.filter(|(_, v)| v.slot.active)
			.max_by_key(|(_, v)| {
				(
					!v.slot.released && !v.slot.pedal,
					!v.slot.released,
					v.slot.started,
				)
			}) {
			self.voices.swap(0, newest);
			for i in 1..VOICES {
				self.retire(i);
			}
		}
	}

	fn play(&mut self, pitch: u8) {
		let mono = self.params.flag(P_MONO);
		let idx = if mono {
			0
		} else {
			pick_voice(self.voices[..VOICES].iter().map(|v| &v.slot), pitch)
		};
		let Key {
			started, velocity, ..
		} = self.keys[pitch as usize];
		let old = &self.voices[idx];
		let connected = mono
			&& old.slot.active
			&& !old.slot.released
			&& !old.slot.pedal
			&& old.slot.note != pitch;
		let legato = connected && self.params.flag(P_LEGATO);
		// In mono, start a slide exactly where the previous one was interrupted.
		// Polyphonic portamento retains its original last-struck-note behavior.
		let from = if mono {
			connected.then_some(old.pitch)
		} else {
			self.last_pitch
		};
		let phase_spread = self.params.get(P_PHASE_SPREAD) * 0.01;
		if !legato && (mono || phase_spread > 0.0) {
			self.retire(idx);
		}
		let v = &mut self.voices[idx];
		if !v.slot.active {
			// Phase randomness never consumes samples from the noise generator.
			let seed = (started as u32).wrapping_mul(0x9e37_79b9) ^ u32::from(pitch);
			v.reset_phases(phase_spread, seed);
			v.drift = Drift::new(seed, self.sample_rate);
			v.filter.reset();
		}
		if !v.slot.active || mono || self.params.get(P_PITCH_ENV) != 0.0 {
			v.control_counter = 0;
		}
		v.target_pitch = pitch as f32;
		let glide = self.params.get(P_GLIDE);
		v.pitch = if glide > 0.0 {
			from.unwrap_or(v.target_pitch)
		} else {
			v.target_pitch
		};
		// Give mono glide a precise duration even at high sample rates,
		// without accumulating rounding errors on a long portamento.
		v.slide_left = if connected && glide > 0.0 {
			(glide * 0.001 * self.sample_rate).round().max(1.0) as u32
		} else {
			0
		};
		v.slide_step = (v.target_pitch - v.pitch) / v.slide_left.max(1) as f32;
		v.target_velocity = velocity;
		if !legato {
			// Only real attacks advance the sequence, including a mono return to
			// an earlier key when legato is off.
			let attacks = &mut self.keys[pitch as usize].attacks;
			let touch = Variation::strike(pitch, *attacks, self.params.get(P_VARIATION) * 0.01);
			*attacks = attacks.wrapping_add(1);
			if !v.slot.active {
				v.strength = touch.strength;
			}
			if v.variation != touch {
				v.variation = touch;
				v.set_envelopes(&self.params);
			}

			let level = v.amp_env.level();
			let fast_rise =
				level < 1.0 && self.params.get(P_AMP_A) * touch.attack_scale() < RETRIGGER_MS;
			let velocity_step = velocity != v.velocity && self.params.get(P_VEL_SENS) > 0.0;
			if !v.slot.active || level == 0.0 {
				v.retrigger_left = 0;
			} else if v.slot.note == pitch && (fast_rise || velocity_step) {
				// Start from the gain actually heard. Slewing velocity instead
				// would carry a loud strike into the next quiet pluck.
				v.retrigger_from = v.last_gain;
				v.retrigger_left = self.retrigger_len;
			}
			v.velocity = velocity;
			v.amp_env.gate_on();
			v.filter_env.gate_on();
			v.pitch_env
				.trigger(1.0, self.params.get(P_PITCH_DECAY), self.sample_rate);
		}
		v.slot = VoiceSlot {
			note: pitch,
			active: true,
			started,
			..VoiceSlot::default()
		};
		self.last_pitch = Some(pitch as f32);
	}

	fn note_off(&mut self, pitch: u8) {
		let slot = &self.voices[0].slot;
		if self.params.flag(P_MONO)
			&& slot.active
			&& !slot.released
			&& slot.note == pitch
			&& let Some(previous) = self
				.held
				.iter()
				.max_by_key(|&key| self.keys[key as usize].started)
		{
			self.play(previous);
			return;
		}
		let sustain = self.expr.sustain;
		for v in &mut self.voices[..VOICES] {
			if v.slot.active && !v.slot.released && v.slot.note == pitch && v.slot.key_up(sustain) {
				v.release();
			}
		}
	}

	fn pedal_up(&mut self) {
		for v in &mut self.voices[..VOICES] {
			if v.slot.pedal_up() {
				v.release();
			}
		}
	}

	fn all_notes_off(&mut self) {
		self.held.clear();
		for v in &mut self.voices[..VOICES] {
			if v.slot.active {
				v.release();
			}
		}
	}

	fn handle(&mut self, ev: &MidiEvent) {
		self.held.apply(ev);
		let action = self.expr.apply(ev);
		match *ev {
			MidiEvent::NoteOn {
				pitch, velocity, ..
			} if velocity > 0.0 => {
				let pitch = pitch.min(127);
				self.note_counter = self.note_counter.wrapping_add(1);
				let key = &mut self.keys[pitch as usize];
				key.started = self.note_counter;
				key.velocity = velocity.min(1.0);
				self.play(pitch);
			}
			MidiEvent::NoteOn { pitch, .. } | MidiEvent::NoteOff { pitch, .. } => {
				self.note_off(pitch.min(127))
			}
			MidiEvent::AllNotesOff { .. } => self.all_notes_off(),
			_ => match action {
				ExpressionAction::PedalUp => self.pedal_up(),
				ExpressionAction::AllNotesOff => self.all_notes_off(),
				ExpressionAction::None => {}
			},
		}
	}

	fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
		let n = left.len();
		for i in 0..n {
			self.s_cutoff[i] = self.cutoff_oct.tick();
			self.s_res[i] = self.resonance.tick();
			self.s_mix[i] = self.mix.tick();
			self.s_noise[i] = self.noise.tick();
			self.s_pos1[i] = self.pos1.tick();
			self.s_pos2[i] = self.pos2.tick();
		}
		left.fill(0.0);
		right.fill(0.0);

		let p = &self.params;
		let sr = self.sample_rate;
		let w1 = Waveform::from_index(p.choice(P_OSC1_WAVE));
		let w2 = Waveform::from_index(p.choice(P_OSC2_WAVE));
		let table = |param| {
			let index = p.choice(param);
			if index == N_TABLES {
				self.user_table
					.as_ref()
					.unwrap_or_else(|| self.tables.table(0))
			} else {
				self.tables.table(index)
			}
		};
		let table1 = (p.choice(P_OSC1_WAVE) == WAVE_WAVETABLE).then(|| table(P_OSC1_TABLE));
		let table2 = (p.choice(P_OSC2_WAVE) == WAVE_WAVETABLE).then(|| table(P_OSC2_TABLE));
		let osc2_ratio = 2.0_f32.powf((p.get(P_OSC2_SEMI) + p.get(P_OSC2_CENTS) * 0.01) / 12.0);
		let stack = &self.unison;
		let pitch_depth = p.get(P_PITCH_ENV);
		let max_ratio = stack.detune[stack.count - 1] * osc2_ratio.max(1.0);
		let mode = Mode::from_index(p.choice(P_FILTER_MODE));
		let drift = p.get(P_DRIFT) * 0.001;
		let slope_24 = p.flag(P_SLOPE);
		let env_amount = p.get(P_ENV_AMOUNT);
		let key_track = p.get(P_KEY_TRACK) * 0.01;
		let vel_sens = p.get(P_VEL_SENS) * 0.01;
		let retrigger_step = 1.0 / self.retrigger_len as f32;
		let rate = (400.0 / sr).min(1.0);
		// Smooth velocity during legato and strike variation on retriggers.
		let slew = |value: &mut f32, target: f32| {
			if *value != target {
				*value += (target - *value) * rate;
				if (target - *value).abs() < 1e-4 {
					*value = target;
				}
			}
		};
		// Moving a tuned comb by a semitone would detune the resonances.
		let color_range = if matches!(mode, Mode::Comb) {
			0.06
		} else {
			1.5
		};
		let glide_coeff = one_pole_coeff(p.get(P_GLIDE) * 0.4, sr);
		// Bend + mod wheel vibrato for this chunk; pressure and timbre move the filter.
		let pitch_offset = self.expr.pitch_offset(n, sr);

		for v in self.voices.iter_mut().filter(|v| v.slot.active) {
			let key_bend = self.expr.note_bend(v.slot.note);
			let pressure_semis = self.expr.filter_semitones(v.slot.note);
			let mut inc = midi_to_hz(v.pitch + pitch_offset + key_bend + v.drift.value) / sr;
			let fading = v.fade_left > 0;
			let frames = if fading {
				n.min(v.fade_left as usize)
			} else {
				n
			};
			for i in 0..frames {
				let sliding = v.slide_left > 0;
				if sliding {
					v.slide_left -= 1;
					v.pitch = v.target_pitch - v.slide_step * v.slide_left as f32;
				} else if v.pitch != v.target_pitch {
					v.pitch += (v.target_pitch - v.pitch) * glide_coeff;
					if (v.target_pitch - v.pitch).abs() < 1e-3 {
						v.pitch = v.target_pitch;
					}
				}
				slew(&mut v.velocity, v.target_velocity);
				slew(&mut v.strength, v.variation.strength);
				let vel_scale = 1.0 - vel_sens * (1.0 - v.velocity);
				let touch_gain = 1.0 + 0.08 * v.strength;
				let amp_scale = vel_scale * vel_scale * VOICE_GAIN * touch_gain;
				let fenv = v.filter_env.tick();
				let aenv = v.amp_env.tick();
				// A 1 ms pitch transient needs audio-rate tuning. Keep the
				// original control-rate glide when the envelope is idle.
				let sweep = pitch_depth * v.pitch_env.tick();
				if v.control_counter == 0 && (drift > 0.0 || v.drift.value != 0.0) {
					v.drift.tick(drift);
				}
				if v.control_counter == 0 || sweep != 0.0 || sliding {
					inc =
						midi_to_hz(v.pitch + pitch_offset + key_bend + v.drift.value + sweep) / sr;
				}
				// Upward sweeps can cross mipmap boundaries between control ticks.
				if (table1.is_some() || table2.is_some())
					&& (v.control_counter == 0 || sweep < 0.0 || (sliding && v.slide_step > 0.0))
				{
					let lanes = v.lvl1.iter_mut().zip(&mut v.lvl2).zip(&stack.detune);
					for ((l1, l2), d) in lanes.take(stack.count) {
						if table1.is_some() {
							*l1 = Table::level_for(inc * d);
						}
						if table2.is_some() {
							*l2 = Table::level_for(inc * d * osc2_ratio);
						}
					}
				}
				if v.control_counter == 0 {
					let color = 0.7 * v.strength + 0.3 * v.variation.color;
					let semis = fenv * env_amount * vel_scale
						+ key_track * (v.pitch - 60.0)
						+ pressure_semis + color * color_range;
					let cutoff = (self.s_cutoff[i] + semis / 12.0).exp2();
					v.filter.tune(mode, cutoff, self.s_res[i], slope_24, sr);
				}
				v.control_counter = (v.control_counter + 1) % CONTROL_RATE;

				let mix = self.s_mix[i];
				// Up to two percentage points at center. A solo oscillator stays solo.
				let mix = mix + 0.08 * v.strength * mix * (1.0 - mix);
				let near_nyquist = pitch_depth != 0.0 && inc * max_ratio > 0.4;
				let mut l = 0.0;
				let mut r = 0.0;
				for j in 0..stack.count {
					let i1 = inc * stack.detune[j];
					let i2 = i1 * osc2_ratio;
					let mut a = match table1 {
						Some(t) => v.wt1[j].next(t, v.lvl1[j], self.s_pos1[i], i1),
						None => v.osc1[j].next(w1, i1),
					};
					let mut b = match table2 {
						Some(t) => v.wt2[j].next(t, v.lvl2[j], self.s_pos2[i], i2),
						None => v.osc2[j].next(w2, i2),
					};
					// Four-octave transients can sweep past Nyquist. Fade
					// each oscillator independently before it folds back.
					if near_nyquist {
						a *= ((0.48 - i1) * 12.5).clamp(0.0, 1.0);
						b *= ((0.48 - i2) * 12.5).clamp(0.0, 1.0);
					}
					let s = a + (b - a) * mix;
					l += s * stack.pan_l[j];
					r += s * stack.pan_r[j];
				}
				let noise = self.s_noise[i];
				if noise > 0.0 {
					let nz = self.rng.bipolar() * noise;
					l += nz;
					r += nz;
				}
				let [yl, yr] = v.filter.process(mode, slope_24, [l, r]);
				let mut g = aenv * amp_scale;
				if v.retrigger_left > 0 {
					// Smoothstep to the live gain. The ADSR runs unchanged, even if
					// the key is released after just one sample. Bound the blend
					// by its level so it can't outlast a short release.
					v.retrigger_left -= 1;
					let t = v.retrigger_left as f32 * retrigger_step;
					g += (v.retrigger_from - g) * (t * t * (3.0 - 2.0 * t));
					g = g.min(aenv * VOICE_GAIN * touch_gain);
				}
				v.last_gain = g;
				if fading {
					g *= v.fade_left as f32 / self.fade_len as f32;
					v.fade_left -= 1;
				}
				left[i] += yl * g;
				right[i] += yr * g;
			}
			v.slot.advance(frames);
			if !v.amp_env.is_active() || (fading && v.fade_left == 0) {
				v.slot.active = false;
				v.fade_left = 0;
				v.filter_env.reset();
			}
		}

		for i in 0..n {
			// Scale the stereo difference only. Full width leaves the original
			// samples untouched, and reducing width preserves the mono sum.
			let width = self.width.tick();
			if width < 1.0 {
				let mid = (left[i] + right[i]) * 0.5;
				let side = (left[i] - right[i]) * 0.5 * width;
				left[i] = mid + side;
				right[i] = mid - side;
			}
			let g = self.gain.tick();
			left[i] *= g;
			right[i] *= g;
		}
	}
}

impl Processor for PolySynth {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sample_rate = sample_rate.max(32.0);
		self.fade_len = (self.sample_rate * 0.003).round().max(1.0) as u32;
		self.retrigger_len = (self.sample_rate * 0.001 * RETRIGGER_MS).round().max(1.0) as u32;
		for v in &mut self.voices {
			v.filter.prepare(self.sample_rate);
		}
		for s in [
			&mut self.cutoff_oct,
			&mut self.resonance,
			&mut self.mix,
			&mut self.width,
			&mut self.noise,
			&mut self.gain,
			&mut self.pos1,
			&mut self.pos2,
		] {
			s.prepare(self.sample_rate, 15.0);
		}
		self.apply_envelopes();
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let was_mono = self.params.flag(P_MONO);
		let old_mode = self.params.choice(P_FILTER_MODE);
		let old_slope = self.params.flag(P_SLOPE);
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		match index {
			P_CUTOFF => self.cutoff_oct.set_target(v.log2()),
			P_RESONANCE => self.resonance.set_target(v * 0.01),
			P_OSC_MIX => self.mix.set_target(v * 0.01),
			P_UNISON | P_UNISON_DETUNE => self.unison = Unison::new(&self.params),
			P_UNISON_WIDTH if !self.voices.iter().any(|v| v.slot.active) => {
				self.width.set_immediate(v * 0.01);
			}
			P_UNISON_WIDTH => self.width.set_target(v * 0.01),
			P_MONO if !was_mono && self.params.flag(P_MONO) => self.enter_mono(),
			P_FILTER_MODE
				if old_mode != self.params.choice(P_FILTER_MODE)
					&& (old_mode >= 3 || self.params.choice(P_FILTER_MODE) >= 3) =>
			{
				self.reset_filters()
			}
			P_SLOPE if old_mode >= 3 && old_slope != self.params.flag(P_SLOPE) => {
				self.reset_filters()
			}
			P_NOISE => self.noise.set_target(v * 0.01),
			P_GAIN => self.gain.set_target(db_to_gain(v)),
			P_OSC1_POS => self.pos1.set_target(v),
			P_OSC2_POS => self.pos2.set_target(v),
			P_AMP_A..=P_FLT_R | P_PITCH_DECAY => self.envelopes_dirty = true,
			_ => {}
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		_transport: &Transport,
	) {
		if self.envelopes_dirty {
			self.apply_envelopes();
		}
		let len = left.len().min(right.len());
		for (start, end, ev) in event_spans(len, events) {
			let mut pos = start;
			while pos < end {
				let stop = (pos + CHUNK).min(end);
				self.render(&mut left[pos..stop], &mut right[pos..stop]);
				pos = stop;
			}
			if let Some(ev) = ev {
				self.handle(ev);
			}
		}
	}

	fn reset(&mut self) {
		for v in &mut self.voices {
			v.slot = VoiceSlot::default();
			v.fade_left = 0;
			v.retrigger_left = 0;
			v.amp_env.reset();
			v.filter_env.reset();
			v.pitch_env.reset();
			v.filter.reset();
		}
		self.note_counter = 0;
		self.keys.fill(Key::default());
		// Replay noisy variations too. Legacy patches keep their running noise stream.
		if self.params.get(P_VARIATION) > 0.0 {
			self.rng = Rng::new(NOISE_SEED);
		}
		self.last_pitch = None;
		self.held.clear();
		self.expr.reset_controllers();
		for s in [
			&mut self.cutoff_oct,
			&mut self.resonance,
			&mut self.mix,
			&mut self.width,
			&mut self.noise,
			&mut self.gain,
			&mut self.pos1,
			&mut self.pos2,
		] {
			s.snap();
		}
	}

	fn tail_seconds(&self) -> f32 {
		self.params.get(P_AMP_R) * 0.001 * 1.4 * (1.0 + 0.001 * self.params.get(P_VARIATION))
	}

	fn readings(&self, out: &mut [f32]) -> usize {
		let mut voices = NewestVoices::default();
		for v in self.voices[..VOICES].iter().filter(|v| v.slot.active) {
			voices.offer(
				v.slot.started,
				v.slot.reading(v.amp_env.level(), self.sample_rate),
			);
		}
		voice_readings::write(out, &self.held, &voices)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::processor::cc;

	fn synth_with(params: &[(&str, f32)]) -> PolySynth {
		let mut s = PolySynth::new();
		s.prepare(48_000.0, 512);
		for &(id, v) in params {
			s.set_param(INFO.param_index(id).unwrap(), v);
		}
		s.reset();
		s
	}

	/// Plays a sine-wave note through one voice (no unison/noise/envelope
	/// modulation) and measures the filter's steady-state RMS gain, for
	/// comparison against the closed form used by the editor.
	fn voice_filter_gain_db(
		mode: usize,
		cutoff: f32,
		resonance: f32,
		slope_24: bool,
		pitch: u8,
		sample_rate: f32,
	) -> f32 {
		let mut s = synth_with(&[
			("osc1_wave", 0.0), // sine
			("osc_mix", 0.0),
			("unison", 1.0),
			("noise", 0.0),
			("filter_cutoff", cutoff),
			("filter_mode", mode as f32),
			("filter_resonance", resonance),
			("filter_slope", if slope_24 { 1.0 } else { 0.0 }),
			("filter_env_amount", 0.0),
			("filter_key_track", 0.0),
			("velocity_sensitivity", 0.0),
			("glide", 0.0),
			("amp_attack", 0.0),
			("amp_sustain", 100.0),
		]);
		s.prepare(sample_rate, 512);
		let n_samples = sample_rate as usize;
		let left = render_note(&mut s, pitch, n_samples);
		let settled = &left[n_samples / 2..];
		let sum_sq: f64 = settled.iter().map(|&x| (x as f64) * (x as f64)).sum();
		let rms = (sum_sq / settled.len() as f64).sqrt() as f32;
		// Input sine amplitude 1.0 (RMS 1/sqrt(2)) times the fixed voice gain
		// (velocity_sensitivity 0, amp envelope settled at sustain 100%).
		let input_rms = std::f32::consts::FRAC_1_SQRT_2 * VOICE_GAIN;
		crate::util::gain_to_db(rms / input_rms)
	}

	fn render_note(s: &mut PolySynth, pitch: u8, frames: usize) -> Vec<f32> {
		play(s, frames, &[on(pitch)]).0
	}

	#[test]
	fn wavetable_voice_plays_and_position_morphs() {
		let open = [
			("osc1_wave", 4.0),
			("osc_mix", 0.0),
			("filter_cutoff", 20_000.0),
			("filter_env_amount", 0.0),
			("amp_attack", 0.0),
			("amp_sustain", 100.0),
		];
		let mut a = synth_with(&open);
		let mut b = synth_with(&open);
		b.set_param(INFO.param_index("osc1_position").unwrap(), 1.0);
		b.reset();
		let sine = render_note(&mut a, 57, 9_600);
		let square = render_note(&mut b, 57, 9_600);
		let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
		assert!(rms(&sine[4_800..]) > 0.1, "wavetable voice is silent");
		// Position 0 is a sine, 1 a square: louder RMS at the same peak.
		assert!(
			rms(&square[4_800..]) > rms(&sine[4_800..]) * 1.1,
			"{} {}",
			rms(&square[4_800..]),
			rms(&sine[4_800..])
		);
		// A position change glides (smoothed) instead of clicking.
		let idx = INFO.param_index("osc1_position").unwrap();
		a.set_param(idx, 1.0);
		let mut l = vec![0.0_f32; 256];
		let mut r = vec![0.0_f32; 256];
		a.process(&mut l, &mut r, &[], &Transport::default());
		let jump = l
			.windows(2)
			.fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
		assert!(jump < 0.2, "position step clicked: {jump}");
	}

	#[test]
	fn imported_table_overrides_only_the_user_slot_on_either_oscillator() {
		let frames: Vec<_> = (0..2048)
			.map(|i| {
				let a = std::f32::consts::TAU * i as f32 / 2048.0;
				0.6 * a.sin() + 0.4 * (3.0 * a).sin()
			})
			.collect();
		for (param, mix) in [(P_OSC1_TABLE, 0.0), (P_OSC2_TABLE, 100.0)] {
			let mut s = synth_with(&[("osc1_wave", 4.0), ("osc2_wave", 4.0), ("osc_mix", mix)]);
			let basic = render_note(&mut s, 57, 2400);
			s.set_param(param, N_TABLES as f32);
			s.reset();
			assert_eq!(render_note(&mut s, 57, 2400), basic);
			s.set_user_table(wavetable::user_table(&frames).unwrap());
			s.prepare(48_000.0, 512);
			let imported = render_note(&mut s, 57, 2400);
			assert!(imported.iter().any(|x| x.abs() > 0.05));
			assert!(
				imported
					.iter()
					.zip(&basic)
					.any(|(x, y)| (x - y).abs() > 0.05)
			);
			s.set_param(param, 0.0);
			s.reset();
			assert_eq!(render_note(&mut s, 57, 2400), basic);
		}
	}

	#[test]
	fn filter_response_matches_voice_output() {
		let pitch = 69; // A4, 440 Hz
		let freq = crate::util::midi_to_hz(pitch as f32);
		for mode in 0..=4 {
			for &(cutoff, resonance, slope_24) in &[
				(1_000.0, 20.0, false),
				(300.0, 70.0, true),
				(2_000.0, 0.0, false),
			] {
				let formula = poly_synth_filter_mode_response_db(
					mode, cutoff, resonance, slope_24, 48_000.0, freq,
				);
				if mode == 0 {
					assert_eq!(
						formula,
						poly_synth_filter_response_db(cutoff, resonance, slope_24, 48_000.0, freq)
					);
				}
				let measured =
					voice_filter_gain_db(mode, cutoff, resonance, slope_24, pitch, 48_000.0);
				assert!(
					(formula - measured).abs() < 0.5,
					"mode {mode} cutoff {cutoff} res {resonance} slope_24 {slope_24}: formula {formula}, measured {measured}"
				);
			}
		}
	}

	#[test]
	fn vocal_bands_and_fractional_comb_track_the_display_at_different_rates() {
		for rate in [32_000.0, 44_100.0, 96_000.0] {
			for mode in [3, 4] {
				for (cutoff, cascade) in [(880.0, true), (427.3, false), (294.6, true)] {
					let shown = poly_synth_filter_mode_response_db(
						mode, cutoff, 85.0, cascade, rate, 440.0,
					);
					let measured = voice_filter_gain_db(mode, cutoff, 85.0, cascade, 69, rate);
					assert!(
						(shown - measured).abs() < 0.3,
						"{rate} Hz, mode {mode} at {cutoff} Hz: {shown} vs {measured}"
					);
				}
			}
		}
	}

	#[test]
	fn extreme_filter_sweeps_stay_bounded_and_reset_clears_the_delay() {
		for rate in [22_050.0, 48_000.0, 192_000.0] {
			let mut s = synth_with(&[
				("filter_env_amount", 60.0),
				("filter_attack", 0.0),
				("filter_decay", 10.0),
				("filter_resonance", 100.0),
				("amp_attack", 0.0),
				("amp_sustain", 100.0),
			]);
			s.prepare(rate, 512);
			for mode in [3.0, 4.0] {
				s.set_param(P_FILTER_MODE, mode);
				s.reset();
				let first = render_note(&mut s, 57, 2048);
				for n in 0..36 {
					s.set_param(P_CUTOFF, if n % 2 == 0 { 20.0 } else { 20_000.0 });
					let (l, _) = play(&mut s, 512, &[]);
					assert!(l.iter().all(|x| x.abs() < 2.0), "rate={rate}, mode={mode}");
				}
				s.set_param(P_CUTOFF, INFO.params[P_CUTOFF].default);
				s.reset();
				assert_eq!(first, render_note(&mut s, 57, 2048));
			}
		}
	}

	#[test]
	fn variation_changes_repeats_per_key_and_zero_restores_the_original_audio() {
		let param = INFO.params.last().unwrap();
		assert_eq!((param.id, param.unit), ("variation", "%"));
		assert_eq!((param.min, param.max, param.default), (0.0, 100.0, 0.0));
		let mut s = synth_with(&[("amp_release", 8.0)]);
		let strike = |s: &mut PolySynth, pitch| {
			let mut audio = render_note(s, pitch, 1200);
			audio.extend(play(s, 800, &[off(pitch)]).0);
			audio
		};
		let dry = strike(&mut s, 60);
		assert_eq!(dry, strike(&mut s, 60));
		s.set_param(P_VARIATION, 100.0);
		s.reset();
		let a = strike(&mut s, 60);
		let b = strike(&mut s, 60);
		assert!(a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 0.005));
		assert_ne!(dry, a);
		s.reset();
		assert_eq!(a, strike(&mut s, 60));
		strike(&mut s, 62);
		assert_eq!(b, strike(&mut s, 60));
		s.set_param(P_VARIATION, 0.0);
		assert_eq!(dry, strike(&mut s, 60));
	}

	#[test]
	fn variation_keeps_noise_drift_and_unison_independent_and_starts_on_time() {
		let params = [
			("unison", 16.0),
			("drift", 85.0),
			("phase_spread", 80.0),
			("noise", 15.0),
			("osc1_wave", 4.0),
			("osc1_table", 6.0),
			("variation", 90.0),
		];
		let mut s = synth_with(&params);
		let mut dry = synth_with(&params);
		dry.set_param(P_VARIATION, 0.0);
		let render = |s: &mut PolySynth| play(s, 1024, &[on(67).with_offset(19)]);
		let audio = render(&mut s);
		assert!(audio.0[..19].iter().all(|&x| x == 0.0));
		assert_ne!(audio.0[19], 0.0);
		assert_ne!(audio, render(&mut dry));
		assert_eq!(s.voices[0].drift.value, dry.voices[0].drift.value);
		let phases = |s: &PolySynth| {
			s.voices[0]
				.osc2
				.map(|mut osc| osc.next(Waveform::Sine, 0.01))
		};
		assert_eq!(phases(&s), phases(&dry));
		assert_eq!(s.rng.next_u32(), dry.rng.next_u32());
		s.reset();
		assert_eq!(audio, render(&mut s));
		assert_eq!(audio, render(&mut synth_with(&params)));
		let mut single = synth_with(&[("variation", 90.0)]);
		render(&mut single);
		assert_eq!(s.voices[0].variation, single.voices[0].variation);
	}

	#[test]
	fn variation_stays_with_legato_and_scales_automated_envelopes() {
		let mut s = synth_with(&[
			("mono", 1.0),
			("legato", 1.0),
			("amp_attack", 100.0),
			("filter_attack", 100.0),
			("variation", 100.0),
		]);
		play(&mut s, 1200, &[on(60)]);
		let first = s.voices[0].variation;
		let level = s.voices[0].amp_env.level();
		assert!((0.20..0.31).contains(&level));
		assert!((level - 0.25).abs() > 0.001);
		assert_eq!(level > 0.25, first.strength > 0.0);
		assert_eq!(level, s.voices[0].filter_env.level());
		s.set_param(P_VARIATION, 0.0);
		s.set_param(P_AMP_A, 50.0);
		s.set_param(P_FLT_A, 50.0);
		play(&mut s, 600, &[on(67)]);
		assert_eq!(s.voices[0].variation, first);
		assert!((s.voices[0].amp_env.level() - 2.0 * level).abs() < 1e-4);
		play(&mut s, 1, &[off(67)]);
		assert_eq!(s.voices[0].variation, first);
		assert_eq!(s.keys[60].attacks, 1);
		assert_eq!(s.keys[67].attacks, 0);
		s.set_param(P_AMP_R, 100.0);
		s.set_param(P_FLT_R, 100.0);
		let before = s.voices[0].amp_env.level();
		play(&mut s, 1200, &[off(60)]);
		let after = s.voices[0].amp_env.level();
		let ratio = after / before;
		assert!((0.14..0.22).contains(&ratio));
		assert_eq!(after, s.voices[0].filter_env.level());
		assert_eq!(ratio > 0.001_f32.powf(0.25), first.release > 0.0);
		play(&mut s, 1, &[on(67)]);
		assert_eq!(s.voices[0].variation, Variation::default());
	}

	#[test]
	fn drift_is_slow_bounded_and_repeatable_across_renders() {
		let mut a = synth_with(&[("drift", 100.0)]);
		let mut b = synth_with(&[("drift", 100.0)]);
		let x = render_note(&mut a, 69, 48_000);
		assert_eq!(x, render_note(&mut b, 69, 48_000));
		assert_ne!(x, render_note(&mut synth_with(&[]), 69, 48_000));
		let start = a.voices[0].drift.value;
		let mut last = start;
		for _ in 0..1000 {
			play(&mut a, 48, &[]);
			let value = a.voices[0].drift.value;
			assert!(value.abs() <= 0.1 && (value - last).abs() < 0.0004);
			last = value;
		}
		assert!((last - start).abs() > 0.001);
		a.reset();
		assert_eq!(x, render_note(&mut a, 69, 48_000));
	}

	fn strike(pitch: u8, velocity: f32) -> MidiEvent {
		MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity,
		}
	}

	fn on(pitch: u8) -> MidiEvent {
		strike(pitch, 1.0)
	}

	fn off(pitch: u8) -> MidiEvent {
		MidiEvent::NoteOff { offset: 0, pitch }
	}

	fn cc(controller: u8, value: f32) -> MidiEvent {
		MidiEvent::ControlChange {
			offset: 0,
			controller,
			value,
		}
	}

	fn play(s: &mut PolySynth, frames: usize, events: &[MidiEvent]) -> (Vec<f32>, Vec<f32>) {
		let mut l = vec![0.0; frames];
		let mut r = l.clone();
		for (i, (l, r)) in l.chunks_mut(512).zip(r.chunks_mut(512)).enumerate() {
			s.process(
				l,
				r,
				if i == 0 { events } else { &[] },
				&Transport::default(),
			);
		}
		assert!(l.iter().chain(&r).all(|x| x.is_finite()));
		(l, r)
	}

	fn preset(name: &str) -> PolySynth {
		let patch = crate::factory_presets(INFO.id)
			.iter()
			.find(|p| p.name == name)
			.unwrap();
		synth_with(patch.params)
	}

	#[test]
	fn zero_attack_repeats_are_continuous_on_the_beat_and_during_release() {
		for (interval, gap) in [(12_000, 0), (6000, 480)] {
			let mut s = preset("Rolling Sub");
			render_note(&mut s, 36, interval - gap - 1);
			// The second case straddles the host block boundary during the blend.
			let (x, _) = play(
				&mut s,
				gap + 97,
				&[off(36).with_offset(1), on(36).with_offset((gap + 1) as u32)],
			);
			assert_eq!(s.voices[0].slot.elapsed, 96);
			let jump = (x[gap + 1] - x[gap]).abs();
			assert!(jump < 0.001, "jump {jump} after {interval} samples");
			assert!(x[gap..].windows(2).all(|w| (w[1] - w[0]).abs() < 0.025));
			assert!(x[gap..].iter().any(|x| x.abs() > 0.1));
		}
	}

	#[test]
	fn velocity_retriggers_settle_at_the_new_level_within_one_ms() {
		for (from, to) in [(1.0, 0.75), (0.5, 1.0), (1.0, 0.5)] {
			let mut s = preset("Sub Bass");
			let (before, _) = play(&mut s, 12_000, &[strike(36, from)]);
			let (after, _) = play(&mut s, 96, &[off(36), strike(36, to)]);
			assert!((after[0] - before[11_999]).abs() < 0.003);
			assert!(after.windows(2).all(|w| (w[1] - w[0]).abs() < 0.006));

			// Sub Bass sustains at full level with no envelope modulation.
			s.reset();
			play(&mut s, 12_000, &[strike(36, to)]);
			let reference = play(&mut s, 96, &[]).0;
			assert_eq!(&after[47..], &reference[47..]);
		}

		// A fading loud note must not boost the attack of a very soft repeat.
		let mut s = preset("Rolling Sub");
		s.set_param(P_VEL_SENS, 100.0);
		render_note(&mut s, 36, 12_000);
		let (soft, _) = play(&mut s, 240, &[off(36), strike(36, 0.01)]);
		assert!(soft.iter().all(|x| x.abs() < 0.001));
	}

	#[test]
	fn rapid_retriggers_keep_the_full_release_of_a_one_sample_gate() {
		let mut s = preset("Rolling Sub");
		let mut x = render_note(&mut s, 36, 12_000);
		for velocity in [1.0, 0.75, 1.0] {
			x.extend(play(&mut s, 1, &[off(36), strike(36, velocity)]).0);
			assert_eq!(s.voices[0].amp_env.level(), 1.0);
		}
		// Automation during the fade must reach the live ADSR immediately.
		s.set_param(P_AMP_R, 100.0);
		x.extend(play(&mut s, 64, &[off(36)]).0);
		assert!(x[11_999..].windows(2).all(|w| (w[1] - w[0]).abs() < 0.025));
		let expected = 0.001_f32.powf(64.0 / 4800.0);
		assert!((s.voices[0].last_gain - expected * VOICE_GAIN).abs() < 1e-5);
		assert!(x[12_048..].iter().any(|x| x.abs() > 0.2));

		// The shortest release falls by 60 dB during the blend.
		// Check the entire transient and its end against a normal key release.
		let mut s = preset("Sub Bass");
		s.set_param(P_AMP_R, 1.0);
		s.set_param(P_VEL_SENS, 100.0);
		let mut release = |velocity| {
			s.reset();
			let before = render_note(&mut s, 36, 12_000);
			let mut x = vec![before[11_999]];
			x.extend(
				play(
					&mut s,
					128,
					&[off(36), strike(36, velocity), off(36).with_offset(1)],
				)
				.0,
			);
			assert!(x[70..].iter().all(|&x| x == 0.0));
			x.windows(2)
				.map(|w| (w[1] - w[0]).abs())
				.fold(0.0_f32, f32::max)
		};
		assert!(release(0.01) <= release(1.0) * 1.05);
	}

	#[test]
	fn fresh_attacks_and_slow_repeats_bypass_the_gain_blend() {
		let mut s = preset("Rolling Sub");
		for (sr, ramp) in [(44_100.0, 44), (96_000.0, 96)] {
			s.prepare(sr, 512);
			let first = render_note(&mut s, 36, 1);
			assert_ne!(first[0], 0.0);
			assert_eq!(s.voices[0].last_gain, VOICE_GAIN);
			play(&mut s, 4800, &[]);
			play(&mut s, 1, &[off(36), on(36)]);
			assert_eq!(s.voices[0].retrigger_left, ramp - 1);
			s.reset();
			assert_eq!(render_note(&mut s, 36, 1), first);
			play(&mut s, 4800, &[]);
			s.set_param(P_AMP_A, 2.0);
			play(&mut s, 1, &[off(36), on(36)]);
			let v = &s.voices[0];
			assert_eq!(v.retrigger_left, 0);
			assert_eq!(v.last_gain, v.amp_env.level() * VOICE_GAIN);
			s.set_param(P_AMP_A, 0.0);
		}
	}

	#[test]
	fn wide_stack_plays_both_last_tables_and_preserves_its_mono_sum() {
		assert_eq!(INFO.param("unison").unwrap().max, 16.0);
		for id in ["osc1_table", "osc2_table"] {
			assert_eq!(INFO.param(id).unwrap().max, 16.0);
		}
		let mut s = synth_with(&[
			("unison", 16.0),
			("osc1_wave", 4.0),
			("osc2_wave", 4.0),
			("osc1_table", 15.0),
			("osc2_table", 14.0),
			("osc1_position", 0.8),
			("osc2_position", 0.7),
		]);
		let (l, r) = play(&mut s, 2400, &[on(57)]);
		assert!(l.iter().zip(&r).any(|(l, r)| (l - r).abs() > 0.01));
		s.set_param(P_UNISON_WIDTH, 0.0);
		s.reset();
		let (mono, other) = play(&mut s, 2400, &[on(57)]);
		assert_eq!(mono, other);
		assert!(mono.iter().any(|x| x.abs() > 0.05));
		for (i, &x) in mono.iter().enumerate() {
			assert_eq!(x, (l[i] + r[i]) * 0.5);
		}
		for table in [P_OSC1_TABLE, P_OSC2_TABLE] {
			let original = s.params.get(table);
			s.set_param(table, 4.0);
			s.reset();
			assert_ne!(render_note(&mut s, 57, 2400), mono);
			s.set_param(table, original);
		}
	}

	#[test]
	fn phase_spread_varies_attacks_and_repeats_on_reset() {
		for wave in [1.0, 4.0] {
			let mut s = synth_with(&[
				("osc1_wave", wave),
				("osc_mix", 0.0),
				("unison", 4.0),
				("amp_release", 1.0),
			]);
			let classic = render_note(&mut s, 57, 512);
			play(&mut s, 512, &[off(57)]);
			assert_eq!(render_note(&mut s, 57, 512), classic);
			s.set_param(P_PHASE_SPREAD, 100.0);
			s.reset();
			let a = render_note(&mut s, 57, 512);
			assert_ne!(a, classic);
			play(&mut s, 512, &[off(57)]);
			let b = render_note(&mut s, 57, 512);
			assert_ne!(a, b);
			s.reset();
			assert_eq!(a, render_note(&mut s, 57, 512));
			play(&mut s, 512, &[off(57)]);
			assert_eq!(b, render_note(&mut s, 57, 512));
		}
	}

	#[test]
	fn pitch_envelope_moves_both_oscillators_then_returns_to_the_key() {
		// Rising zero crossings of a sine, A4 at rest.
		let cycles = |x: &[f32]| x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
		for (mix, depth) in [(0.0, 12.0), (100.0, -12.0)] {
			let mut s = synth_with(&[
				("osc1_wave", 0.0),
				("osc2_wave", 0.0),
				("osc2_cents", 0.0),
				("osc_mix", mix),
				("pitch_env", depth),
				("pitch_decay", 500.0),
				("amp_attack", 0.0),
				("amp_sustain", 100.0),
			]);
			let x = render_note(&mut s, 69, 48_000);
			let attack = cycles(&x[..960]);
			if depth > 0.0 {
				assert!((15..=17).contains(&attack), "{attack}");
			} else {
				assert!((4..=6).contains(&attack), "{attack}");
			}
			assert!((43..=45).contains(&cycles(&x[43_200..])));
		}
	}

	#[test]
	fn mono_legato_glides_from_current_pitch_and_returns_in_press_order() {
		let mut s = synth_with(&[
			("mono", 1.0),
			("legato", 1.0),
			("glide", 100.0),
			("amp_attack", 40.0),
			("amp_sustain", 100.0),
			("pitch_env", 7.0),
			("pitch_decay", 50.0),
		]);
		play(&mut s, 4800, &[on(60)]);
		play(&mut s, 2400, &[on(72)]);
		assert!((s.voices[0].pitch - 66.0).abs() < 0.001);
		assert!(!s.voices[0].pitch_env.is_active());
		play(&mut s, 2400, &[on(54)]);
		assert!((s.voices[0].pitch - 60.0).abs() < 0.001);
		play(&mut s, 4800, &[off(54)]);
		assert_eq!(s.voices[0].pitch, 72.0);
		play(
			&mut s,
			1,
			&[MidiEvent::NoteOn {
				offset: 0,
				pitch: 72,
				velocity: 0.0,
			}],
		);
		assert_eq!(s.voices[0].slot.note, 60);
		assert_eq!(s.voices[0].amp_env.level(), 1.0);
		assert_eq!(s.voices.iter().filter(|v| v.slot.active).count(), 1);
		play(&mut s, 2, &[off(60), on(48).with_offset(1)]);
		assert_eq!(s.voices[0].pitch, 48.0);
		assert!(s.voices[0].amp_env.level() < 0.01);
		assert!(s.voices[0].pitch_env.is_active());
		s.set_param(P_LEGATO, 0.0);
		play(&mut s, 4800, &[]);
		play(&mut s, 1, &[on(55)]);
		assert!(s.voices[0].amp_env.level() < 0.01);
		assert!(s.voices[0].pitch_env.is_active());
	}

	#[test]
	fn mono_switch_pedal_and_panic_do_not_leave_or_recall_stale_keys() {
		let mut s = synth_with(&[("legato", 1.0), ("glide", 60.0), ("amp_release", 5.0)]);
		play(&mut s, 4800, &[on(72), on(48), on(60), off(60)]);
		s.set_param(P_MONO, 1.0);
		assert_eq!(s.voices[0].slot.note, 48);
		play(&mut s, 4800, &[cc(cc::SUSTAIN, 1.0), off(48)]);
		assert_eq!(s.voices[0].pitch, 72.0);
		play(&mut s, 512, &[off(72)]);
		assert!(s.voices[0].slot.pedal);
		play(&mut s, 1, &[on(44)]);
		assert_eq!(s.voices[0].pitch, 44.0);
		assert!(!s.voices[0].slot.pedal);
		play(&mut s, 512, &[off(44), cc(cc::SUSTAIN, 0.0)]);
		assert!(s.voices.iter().all(|v| !v.slot.active));
		for panic in [
			cc(cc::ALL_NOTES_OFF, 0.0),
			cc(cc::ALL_SOUND_OFF, 0.0),
			MidiEvent::AllNotesOff { offset: 0 },
		] {
			play(&mut s, 512, &[on(48), on(72), panic, on(60), off(60)]);
			assert!(!s.held.any());
			assert!(s.voices.iter().all(|v| !v.slot.active));
		}
	}
}
