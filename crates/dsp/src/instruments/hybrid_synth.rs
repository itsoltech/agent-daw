//! A polyphonic hybrid instrument. Each note owns its sources, four envelopes,
//! fractional string delay and bank of struck modes. Mono reuses the same voice.

mod touch;

use super::voice_readings::{self, HeldNotes, NewestVoices};
use super::{VoiceSlot, pick_voice};
use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport, cc};
use crate::util::delay_line::DelayLine;
use crate::util::envelope::{Adsr, decay_coeff};
use crate::util::expression::{Expression, ExpressionAction};
use crate::util::oscillator::{Oscillator, Waveform};
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{
	ParamValues, Rng, TAU, db_to_gain, event_spans, flush, midi_to_hz, one_pole_coeff,
};
use touch::{Articulation, Keyboard, Strings};

const VOICES: usize = 16;
const PARTIALS: usize = 8;
const CONTROL: usize = 8;

const WAVE: &str = "0 sine, 1 saw, 2 square, 3 triangle. Changes crossfade between waves.";
const TUNE: &str =
	"Coarse tuning relative to the key. Use 7 for a fifth, 19 or 31 for higher fifths.";
const FINE: &str = "Fine tuning. Opposite offsets of 4 to 12 cents give slow beating.";
const PARTIAL: &str =
	"Level of this harmonic in the additive bank before stretch and envelope tilt.";

const fn percent(
	id: &'static str,
	name: &'static str,
	default: f32,
	help: &'static str,
) -> ParamInfo {
	ParamInfo::new(id, name, 0.0, 100.0, default, "%", help)
}

// Keep the control indices and the registry in one list. Each ADSR uses four consecutive slots.
macro_rules! parameters {
	($($key:ident => $spec:expr),+ $(,)?) => {
		#[derive(Clone, Copy)]
		#[repr(usize)]
		enum Param { $($key,)+ }
		const N: usize = [$(Param::$key,)+].len();
		static PARAMS: [ParamInfo; N] = [$($spec,)+];
	};
}

parameters! {
	Osc1Wave => ParamInfo::new("osc1_wave", "Osc 1 Wave", 0.0, 3.0, 0.0, "", WAVE),
	Osc1Level => percent("osc1_level", "Osc 1 Level", 80.0,
		"Centre oscillator at the played pitch. Turn down to isolate the other sources."),
	Osc2Wave => ParamInfo::new("osc2_wave", "Osc 2 Wave", 0.0, 3.0, 1.0, "", WAVE),
	Osc2Level => percent("osc2_level", "Osc 2 Level", 0.0,
		"Second oscillator, pitched by the modulation envelope and spread left by Width."),
	Osc2Tune => ParamInfo::new("osc2_semitones", "Osc 2 Tune", -36.0, 36.0, 0.0, "semitones", TUNE),
	Osc2Fine => ParamInfo::new("osc2_cents", "Osc 2 Detune", -100.0, 100.0, 0.0, "cents", FINE),
	Osc3Wave => ParamInfo::new("osc3_wave", "Osc 3 Wave", 0.0, 3.0, 3.0, "", WAVE),
	Osc3Level => percent("osc3_level", "Osc 3 Level", 0.0,
		"Third oscillator, spread right by Width. Try a high fifth above a bass."),
	Osc3Tune => ParamInfo::new("osc3_semitones", "Osc 3 Tune", -36.0, 36.0, 0.0, "semitones", TUNE),
	Osc3Fine => ParamInfo::new("osc3_cents", "Osc 3 Detune", -100.0, 100.0, 0.0, "cents", FINE),
	Sub => percent("sub", "Sub", 0.0,
		"Centred sine one octave below the key. Set Width to zero for a mono bass."),
	SubPhase => ParamInfo::new("sub_phase", "Sub Phase", 0.0, 360.0, 0.0, "deg",
		"Sub phase offset. With phase reset, 0 starts at a rising zero crossing and 90 starts at the crest."),
	PhaseReset => ParamInfo::new("phase_reset", "Phase Reset", 0.0, 1.0, 1.0, "",
		"1 restarts at a fixed phase on every attack. 0 varies oscillator phases independently for chords."),
	Drift => ParamInfo::new("drift", "Drift", 0.0, 30.0, 0.0, "cents",
		"Slow independent pitch wander per voice. Set to zero for a locked bass."),

	FmLevel => percent("fm_level", "FM Level", 0.0,
		"Level of a dedicated sine carrier with a sine modulator. Turn up for keys, bells and mallets."),
	FmRatio => ParamInfo::new("fm_ratio", "FM Ratio", 0.25, 16.0, 2.0, "x",
		"Modulator frequency divided by carrier frequency. Integers sound harmonic, fractional ratios ring."),
	FmIndex => ParamInfo::new("fm_index", "FM Index", 0.0, 12.0, 0.5, "",
		"Steady modulation index. Higher values spread energy into more sidebands."),
	FmEnv => ParamInfo::new("fm_env", "Index Envelope", -12.0, 12.0, 0.0, "",
		"Velocity-sensitive change to the index from the FM envelope. Negative values soften the attack."),
	FmAttack => ParamInfo::new("fm_attack", "Index Attack", 0.0, 10_000.0, 0.0, "ms",
		"Time for the FM envelope to reach its peak."),
	FmDecay => ParamInfo::new("fm_decay", "Index Decay", 1.0, 10_000.0, 480.0, "ms",
		"Fall from peak to the sustained index offset."),
	FmSustain => percent("fm_sustain", "Index Sustain", 0.0, "FM envelope level held after decay."),
	FmRelease => ParamInfo::new("fm_release", "Index Release", 1.0, 20_000.0, 250.0, "ms",
		"Return to the base FM index after key release."),

	Additive => percent("additive", "Additive", 0.0,
		"Master level of eight separately weighted sine partials."),
	Partial1 => percent("partial1", "Fundamental", 100.0, PARTIAL),
	Partial2 => percent("partial2", "Partial 2", 36.0, PARTIAL),
	Partial3 => percent("partial3", "Partial 3", 20.0, PARTIAL),
	Partial4 => percent("partial4", "Partial 4", 10.0, PARTIAL),
	Partial5 => percent("partial5", "Partial 5", 7.0, PARTIAL),
	Partial6 => percent("partial6", "Partial 6", 4.0, PARTIAL),
	Partial7 => percent("partial7", "Partial 7", 2.0, PARTIAL),
	Partial8 => percent("partial8", "Partial 8", 0.0, PARTIAL),
	Stretch => percent("stretch", "Stretch", 0.0,
		"Raise upper partials progressively like a stiff string. Zero gives exact harmonics."),

	StringLevel => percent("string", "String", 0.0,
		"Level of a plucked, tuned feedback string. Use long amp decay or sustain to hear its own decay."),
	StringDecay => ParamInfo::new("string_decay", "String Decay", 50.0, 15_000.0, 3_400.0, "ms",
		"Low-frequency ring time of the string. Damping shortens the upper harmonics."),
	Damping => percent("damping", "Damping", 38.0,
		"Energy lost at high frequencies on each round trip along the string."),
	Position => ParamInfo::new("pluck_position", "Pluck Position", 3.0, 50.0, 18.0, "%",
		"Where the string is displaced at attack. Near the end is bright, halfway suppresses even harmonics."),
	Resonator => percent("resonator", "Resonator", 0.0,
		"Level of a struck body with six independently decaying resonances."),
	ResDecay => ParamInfo::new("resonator_decay", "Body Decay", 30.0, 15_000.0, 1_500.0, "ms",
		"Resonator ring time before the amp envelope. Higher modes decay faster."),
	Material => percent("material", "Material", 30.0,
		"Move from harmonic wooden modes to inharmonic metallic modes with a longer bright tail."),
	Hammer => percent("hammer", "Hammer", 50.0,
		"Harder strikes excite upper body modes and add a sharper pick transient to the string."),

	PitchEnv => ParamInfo::new("pitch_env", "Pitch Envelope", -48.0, 48.0, 0.0, "semitones",
		"Initial pitch excursion of all layers. Positive gives a downward punch, negative a scoop."),
	PitchAttack => ParamInfo::new("pitch_attack", "Pitch Attack", 0.0, 10_000.0, 0.0, "ms",
		"Rise to the pitch excursion. Zero starts immediately at the offset."),
	PitchDecay => ParamInfo::new("pitch_decay", "Pitch Decay", 1.0, 10_000.0, 120.0, "ms",
		"Return to the played pitch. Try 40 to 120 ms for a kick-like bass onset."),

	ModAttack => ParamInfo::new("mod_attack", "Mod Attack", 0.0, 10_000.0, 2.0, "ms",
		"Rise of the per-note modulation envelope."),
	ModDecay => ParamInfo::new("mod_decay", "Mod Decay", 1.0, 10_000.0, 600.0, "ms",
		"Fall from peak to the modulation sustain level."),
	ModSustain => percent("mod_sustain", "Mod Sustain", 15.0,
		"Modulation level while a key or the pedal is held."),
	ModRelease => ParamInfo::new("mod_release", "Mod Release", 1.0, 20_000.0, 250.0, "ms",
		"Time to return the modulation targets to their base values."),
	ModCutoff => ParamInfo::new("mod_cutoff", "Mod to Cutoff", -60.0, 60.0, 0.0, "semitones",
		"Filter sweep at full modulation. Velocity scales the envelope depth."),
	ModOsc2 => ParamInfo::new("mod_osc2", "Mod to Osc 2", -48.0, 48.0, 0.0, "semitones",
		"Pitch sweep on oscillator 2 alone. Turn up Osc 2 Level to hear it."),
	ModPartials => ParamInfo::new("mod_partials", "Mod to Partials", -100.0, 100.0, 0.0, "%",
		"Tilt the additive spectrum with the modulation envelope. Positive brightens, negative softens."),

	Cutoff => ParamInfo::new("cutoff", "Cutoff", 20.0, 20_000.0, 3_600.0, "Hz",
		"Resonant low-pass at middle C. Pressure and per-note timbre also move it."),
	Resonance => percent("resonance", "Resonance", 18.0,
		"Emphasis at the low-pass cutoff. Higher values give a pronounced sweep."),
	KeyTrack => percent("key_track", "Key Tracking", 45.0,
		"How far the filter follows the key. At 100% the cutoff doubles per octave."),

	Attack => ParamInfo::new("attack", "Attack", 0.0, 10_000.0, 5.0, "ms",
		"Amplitude fade-in. Use a short attack for keys and a long one for pads."),
	Decay => ParamInfo::new("decay", "Decay", 1.0, 10_000.0, 550.0, "ms",
		"Amplitude fall from the peak to sustain."),
	Sustain => percent("sustain", "Sustain", 75.0,
		"Held amplitude. At zero the sound fades out even if the key stays down."),
	Release => ParamInfo::new("release", "Release", 1.0, 20_000.0, 280.0, "ms",
		"Fade after key release or pedal lift, including the acoustic layers."),
	Velocity => percent("velocity_sensitivity", "Velocity", 72.0,
		"How much key velocity shapes loudness, hammer strength and envelope depth."),
	Width => percent("width", "Width", 0.0,
		"Spread oscillator 2 and 3, upper harmonics and body modes across the stereo field. Zero sums to mono."),
	Gain => ParamInfo::new("gain", "Gain", -60.0, 12.0, 0.0, "dB",
		"Output trim after the voices sum, before soft peak protection."),

	Mono => ParamInfo::new("mono", "Mono", 0.0, 1.0, 0.0, "",
		"0 plays up to 16 notes. 1 uses the last held key and returns to the previous one on release."),
	Legato => ParamInfo::new("legato", "Legato", 0.0, 1.0, 1.0, "",
		"In mono mode, 1 connects overlapping keys without another attack and 0 retriggers them."),
	Glide => ParamInfo::new("glide", "Glide", 0.0, 2_000.0, 0.0, "ms",
		"Time to slide between overlapping mono keys. A fresh phrase always starts on pitch."),

	Sympathy => percent("sympathy", "Sympathy", 0.0,
		"Let held strings resonate with other notes. CC64 lifts the dampers progressively and opens octave strings."),
	Action => percent("action", "Action", 0.0,
		"Felt hammer impact and contact time. Soft notes and quick repetitions strike differently. Supports half-pedal."),
	KeyOff => percent("key_off", "Key Off", 0.0,
		"Key return and damper noise. With sustain down the dampers land when you lift the pedal."),
	Pluck => percent("pluck", "Pluck", 0.0,
		"Finger attack, changing contact point and alternating strokes. Velocity controls the bite."),
	PalmMute => percent("palm_mute", "Palm Mute", 0.0,
		"Shorten the vibrating string and soften upper harmonics after the attack. Keeps the sub in phase."),
	Slide => percent("slide", "Slide", 0.0,
		"Shape the mono glide and add finger travel between connected notes. Short gaps keep the movement but start on pitch."),
}
use Param::*;

pub static INFO: DeviceInfo = DeviceInfo {
	id: "hybrid_synth",
	name: "Hybrid Synth",
	role: DeviceRole::Instrument,
	description: "16-voice synth with three oscillators, phase-controlled sub, two-operator FM, \
		eight additive partials, a plucked string and a struck resonator bank. Mix the layers \
		by level. Shape the onset with pitch_env, fm_env and the modulation ADSR. For solo \
		lines use mono, legato and glide. Felt Upright responds to half-pedal and shared \
		string resonance. Finger Bass adds pluck, palm mute and slide. Supports sustain, \
		bend, vibrato, pressure and per-key expression.",
	params: &PARAMS,
};

// Percentages, gain and log cutoff enter the audio loop in working units.
// Only moving controls need per-sample updates.
struct Controls {
	raw: ParamValues<N>,
	smooth: [Smoother; N],
	value: [f32; N],
	moving: u128,
	ratios: [f32; PARTIALS],
}

impl std::ops::Index<Param> for Controls {
	type Output = f32;
	fn index(&self, key: Param) -> &f32 {
		&self.value[key as usize]
	}
}

impl Controls {
	fn piano(&self) -> bool {
		self[Sympathy] > 0.0 || self[Action] > 0.0 || self[KeyOff] > 0.0
	}

	fn articulated(&self) -> bool {
		self[Action] > 0.0 || self[Pluck] > 0.0 || self[PalmMute] > 0.0 || self[Slide] > 0.0
	}

	fn new() -> Self {
		const {
			assert!(N <= 128);
		}
		let raw = ParamValues::new(&INFO);
		let value = std::array::from_fn(|i| Self::convert(i, raw.get(i)));
		let mut p = Self {
			raw,
			smooth: value.map(Smoother::new),
			value,
			moving: 0,
			ratios: [0.0; PARTIALS],
		};
		p.tune_partials();
		p
	}

	fn convert(i: usize, v: f32) -> f32 {
		match PARAMS[i].unit {
			"%" => 0.01 * v,
			"dB" => db_to_gain(v),
			"Hz" => v.log2(),
			"deg" => v / 360.0,
			_ => v,
		}
	}

	fn set(&mut self, i: usize, value: f32) -> bool {
		let Some(v) = self.raw.set(&INFO, i, value) else {
			return false;
		};
		let target = Self::convert(i, v);
		if self.smooth[i].target() == target {
			return false;
		}
		// Gates, ADSR rates and the glide time are read at event boundaries.
		if (Mono as usize..=Glide as usize).contains(&i)
			|| i == PhaseReset as usize
			|| is_envelope(i)
		{
			self.value[i] = target;
			self.smooth[i].set_immediate(target);
		} else {
			self.smooth[i].set_target(target);
			self.moving |= 1 << i;
		}
		true
	}

	fn snap(&mut self) {
		for (value, s) in self.value.iter_mut().zip(&mut self.smooth) {
			s.snap();
			*value = s.value();
		}
		self.moving = 0;
		self.tune_partials();
	}

	fn tick(&mut self) {
		let mut mask = self.moving;
		if mask == 0 {
			return;
		}
		while mask != 0 {
			let i = mask.trailing_zeros() as usize;
			mask &= mask - 1;
			let s = &mut self.smooth[i];
			self.value[i] = s.tick();
			if s.is_settled() {
				self.moving &= !(1 << i);
			}
			if i == Stretch as usize {
				self.tune_partials();
			}
		}
	}

	fn tune_partials(&mut self) {
		let b = self[Stretch] * 0.003;
		for (i, ratio) in self.ratios.iter_mut().enumerate() {
			let n = (i + 1) as f32;
			*ratio = n * (1.0 + b * (n * n - 1.0)).sqrt();
		}
	}

	fn adsr(&self, env: &mut Adsr, start: Param, sr: f32) {
		let i = start as usize;
		env.set_sample_rate(sr);
		env.set_params(
			self.value[i],
			self.value[i + 1],
			self.value[i + 2],
			self.value[i + 3],
		);
	}
}

fn is_envelope(i: usize) -> bool {
	(FmAttack as usize..=FmRelease as usize).contains(&i)
		|| (PitchAttack as usize..=ModRelease as usize).contains(&i)
		|| (Attack as usize..=Release as usize).contains(&i)
}

/// Fade partials out before Nyquist instead of folding or parking them there.
#[inline]
fn rolloff(inc: f32) -> f32 {
	((0.48 - inc) * 12.5).clamp(0.0, 1.0)
}

fn oscillator(osc: &mut Oscillator, inc: f32, wave: f32) -> f32 {
	let mut copy = *osc;
	let a = osc.next(Waveform::from_index(wave as usize), inc);
	let frac = wave.fract();
	let y = if frac == 0.0 {
		a
	} else {
		let b = copy.next(Waveform::from_index(wave as usize + 1), inc);
		a + frac * (b - a)
	};
	y * rolloff(inc)
}

#[derive(Default)]
struct PluckedString {
	line: DelayLine,
	age: usize,
	excitation: f32,
	last: f32,
	older: f32,
	feedback: f32,
	loss: f32,
}

impl PluckedString {
	fn strike(&mut self) {
		// Supply both pre-strike neighbours needed by a fractional delay tap.
		self.line.push(0.0);
		self.line.push(0.0);
		self.age = 0;
		self.excitation = 0.0;
		self.last = 0.0;
		self.older = 0.0;
	}

	fn tune(&mut self, inc: f32, p: &Controls, sr: f32) {
		let period = inc.recip();
		// Palm contact dissipates energy on every round trip as well as darkening it.
		let mute = p[PalmMute];
		let decay = p[StringDecay] / (1.0 + mute * mute * p[StringDecay] / 180.0);
		self.feedback = decay_coeff(decay, sr / period);
		self.loss = (p[Damping] + mute * (1.0 - p[Damping]))
			* (0.48 * (48_000.0 / sr).powi(2))
				.min(0.48)
				.min(0.00025 * period * period);
	}

	// One period of a displaced triangular string launches the wave. The derivative
	// contributes a brighter velocity transient. The symmetric three-tap loss filter
	// costs one sample of delay, compensated in the fractional delay read.
	fn tick(&mut self, inc: f32, position: f32, hardness: f32) -> f32 {
		let period = inc.recip();
		let delay = (period - 1.0).max(2.0);
		// Ignore pre-strike history without clearing an entire bass-length ring.
		let raw = if self.age >= delay as usize {
			self.line.read(delay)
		} else {
			0.0
		};
		let mut x =
			self.feedback * (self.last + self.loss * (0.5 * (raw + self.older) - self.last));
		self.older = self.last;
		self.last = raw;
		if self.excitation < 1.0 {
			let t = (self.excitation + 0.5 * position).fract();
			let (shape, slope) = if t < position {
				(2.0 * t / position - 1.0, 1.0 - position)
			} else {
				(1.0 - 2.0 * (t - position) / (1.0 - position), -position)
			};
			x += 0.85 * shape + 0.5 * hardness * slope;
			self.excitation += inc;
		}
		self.age = self.age.saturating_add(1);
		let x = flush(x.clamp(-1.5, 1.5));
		self.line.push(x);
		x * rolloff(inc)
	}
}

// A velocity impulse excites six damped modes. Complex rotations keep the
// stored energy bounded even when the key, material or decay moves during a note.
#[derive(Clone, Copy, Default)]
struct Mode {
	x: f32,
	y: f32,
	c: f32,
	s: f32,
	weight: f32,
}

impl Mode {
	fn tune(&mut self, i: usize, inc: f32, sr: f32, p: &Controls, hardness: f32) {
		const METAL: [f32; 6] = [1.0, 2.71, 5.19, 8.37, 12.27, 16.9];
		let n = i as f32;
		let material = p[Material];
		let freq = inc * ((n + 1.0) + material * (METAL[i] - (n + 1.0)));
		let t60 = p[ResDecay] / (1.0 + n * (1.5 - 1.25 * material));
		let radius = decay_coeff(t60, sr);
		let (s, c) = (TAU * freq.min(0.49)).sin_cos();
		self.c = radius * c;
		self.s = radius * s;
		self.weight = rolloff(freq) / (1.0 + n * (5.0 - 4.3 * hardness));
	}

	fn tick(&mut self) -> f32 {
		(self.x, self.y) = (
			flush(self.x * self.c - self.y * self.s),
			flush(self.x * self.s + self.y * self.c),
		);
		self.y * self.weight
	}
}

#[derive(Default)]
struct Voice {
	slot: VoiceSlot,
	amp: Adsr,
	modulation: Adsr,
	index: Adsr,
	bend: Adsr,
	note: f32,
	slide: f32,
	slide_left: u32,
	slide_length: u32,
	touch: Articulation,
	strings: Strings,
	damper: f32,
	velocity: f32,
	target_velocity: f32,
	drift_phase: f32,
	drift_step: f32,
	analog: [Oscillator; 3],
	sub: f32,
	carrier: f32,
	modulator: f32,
	partials: [Oscillator; PARTIALS],
	string: PluckedString,
	modes: [Mode; 6],
	string_ringing: bool,
	body_ringing: bool,
	dc: f32,
	dc_coeff: f32,
	filters: [Svf; 2],
	coeffs: SvfCoeffs,
	ratio2: f32,
	ratio3: f32,
	clock: usize,
}

impl Voice {
	fn envelopes(&mut self, p: &Controls, sr: f32) {
		p.adsr(&mut self.amp, Attack, sr);
		p.adsr(&mut self.modulation, ModAttack, sr);
		p.adsr(&mut self.index, FmAttack, sr);
		self.bend.set_sample_rate(sr);
		self.bend
			.set_params(p[PitchAttack], p[PitchDecay], 0.0, 1.0);
	}

	fn target(&mut self, note: u8, velocity: f32, started: u64, p: &Controls, sr: f32) {
		self.slot = VoiceSlot {
			active: true,
			note,
			started,
			..VoiceSlot::default()
		};
		self.target_velocity = velocity;
		self.slide_left = if self.note == note as f32 {
			0
		} else {
			let time = if p[Glide] == 0.0 {
				p[Slide] * 80.0
			} else {
				p[Glide]
			};
			(time * 0.001 * sr).round() as u32
		};
		self.slide_length = self.slide_left;
		self.slide = (note as f32 - self.note) / self.slide_left.max(1) as f32;
		if self.slide_left == 0 {
			self.note = note as f32;
		}
		self.clock = 0;
	}

	fn strike(&mut self, rng: &mut Rng, p: &Controls, sr: f32, gap: f32) {
		self.velocity = self.target_velocity;
		self.damper = 1.0;
		self.strings = Strings::default();
		if p.articulated() {
			self.touch.strike(&self.slot, self.velocity, gap, sr);
		} else {
			self.touch = Articulation::default();
		}
		self.envelopes(p, sr);
		for env in [
			&mut self.amp,
			&mut self.bend,
			&mut self.index,
			&mut self.modulation,
		] {
			env.reset();
			env.gate_on();
		}
		self.filters = [Svf::default(); 2];
		self.dc = 0.0;
		self.dc_coeff = one_pole_coeff(20.0, sr);
		let mut phase = || {
			if p[PhaseReset] >= 0.5 {
				0.0
			} else {
				rng.unipolar()
			}
		};
		for osc in self.analog.iter_mut().chain(&mut self.partials) {
			osc.set_phase(phase());
		}
		self.sub = phase();
		self.carrier = phase();
		self.modulator = phase();
		self.drift_phase = rng.unipolar();
		self.drift_step = (0.18 + 0.45 * rng.unipolar()) / sr;
		self.string.strike();
		self.string_ringing = false;
		self.body_ringing = false;
		for mode in &mut self.modes {
			mode.x = 1.0;
			mode.y = 0.0;
		}
	}

	fn release(&mut self) {
		self.slot.release();
		self.slot.pedal = false;
		self.amp.gate_off();
		self.modulation.gate_off();
		self.index.gate_off();
	}

	fn fm(&mut self, inc: f32, p: &Controls, env: f32) -> f32 {
		let ratio = p[FmRatio];
		// Phase modulation with a bandwidth budget for the outer sidebands.
		let limit = ((0.47 / inc - 1.0) / ratio - 1.0).max(0.0);
		let index = (p[FmIndex] + env * p[FmEnv]).clamp(0.0, limit);
		let y = (TAU * self.carrier + index * (TAU * self.modulator).sin()).sin();
		self.carrier = (self.carrier + inc).fract();
		self.modulator = (self.modulator + inc * ratio).fract();
		y * rolloff(inc) * p[FmLevel]
	}

	fn tick(
		&mut self,
		p: &Controls,
		sr: f32,
		expr: &Expression,
		pitch_offset: f32,
		keyboard: &Keyboard,
	) -> [f32; 2] {
		let key = self.slot.note;
		if self.slide_left != 0 {
			self.slide_left -= 1;
			let mut distance = self.slide_left as f32;
			if p[Slide] > 0.0 {
				let t = distance / self.slide_length as f32;
				distance *= 1.0 + p[Slide] * (t * (3.0 - 2.0 * t) - 1.0);
			}
			self.note = key as f32 - self.slide * distance;
		}
		self.velocity += (self.target_velocity - self.velocity) * (400.0 / sr);
		let strength = 1.0 - p[Velocity] * (1.0 - self.velocity);
		if self.slot.pedal && (p.piano() || keyboard.pedal < 0.5) {
			self.damper *= keyboard.pedal_loss;
			if self.damper < 0.0001 {
				self.release();
			}
		}
		let amp = self.amp.tick() * strength * strength * self.damper;
		let env = self.modulation.tick() * strength;
		let index = self.index.tick() * strength;
		let pitch = self.note + expr.note_bend(key) + pitch_offset + self.bend.tick() * p[PitchEnv];
		let drift = if p[Drift] > 0.0 {
			(TAU * self.drift_phase).sin() * p[Drift] * 0.01
		} else {
			0.0
		};
		self.drift_phase = (self.drift_phase + self.drift_step).fract();
		let inc = midi_to_hz(pitch + drift) / sr;
		let touch = if p.articulated() || self.touch.in_motion() {
			self.touch.tick(p, self.sub, inc)
		} else {
			touch::Touch::default()
		};
		let hardness = (p[Hammer] * strength + touch.hardness).clamp(0.0, 1.0);
		let string_inc = inc.clamp(8.0 / sr, 0.48);

		// Once excited, let physical sources decay even while their faders are down.
		// An unused model costs nothing until the first time its fader opens.
		self.string_ringing |= p[StringLevel] > 0.0;
		self.body_ringing |= p[Resonator] > 0.0;
		if self.clock == 0 {
			let mut semis =
				p[KeyTrack] * (self.note - 60.0) + env * p[ModCutoff] + expr.filter_semitones(key);
			semis += 16.0 * touch.brightness - 19.0 * touch.mute - 12.0 * (1.0 - self.damper);
			let cutoff = (p[Cutoff] + semis / 12.0).exp2();
			self.coeffs = SvfCoeffs::new(cutoff, p[Resonance], sr);
			self.ratio2 = ((p[Osc2Tune] + p[Osc2Fine] * 0.01 + env * p[ModOsc2]) / 12.0).exp2();
			self.ratio3 = ((p[Osc3Tune] + p[Osc3Fine] * 0.01) / 12.0).exp2();
			if self.string_ringing {
				self.string.tune(string_inc, p, sr);
			}
			if p[Sympathy] > 0.0 {
				self.strings.tune(inc);
			}
			if self.body_ringing {
				for (i, mode) in self.modes.iter_mut().enumerate() {
					mode.tune(i, inc, sr, p, hardness);
				}
			}
		}
		self.clock = (self.clock + 1) % CONTROL;

		let mut mid = 0.0;
		let mut side = 0.0;
		if p[Osc1Level] > 0.0 {
			mid += p[Osc1Level] * oscillator(&mut self.analog[0], inc, p[Osc1Wave]);
		}
		if p[Osc2Level] > 0.0 {
			let s = p[Osc2Level] * oscillator(&mut self.analog[1], inc * self.ratio2, p[Osc2Wave]);
			mid += s;
			side += s * 0.7;
		}
		if p[Osc3Level] > 0.0 {
			let s = p[Osc3Level] * oscillator(&mut self.analog[2], inc * self.ratio3, p[Osc3Wave]);
			mid += s;
			side -= s * 0.7;
		}
		let sub = if p[Sub] > 0.0 {
			(TAU * (self.sub + p[SubPhase])).sin() * p[Sub] * rolloff(inc * 0.5)
		} else {
			0.0
		};
		mid += sub;
		self.sub = (self.sub + inc * 0.5).fract();
		// Asymmetric plucks and FM at a 1:1 ratio can carry a DC component.
		if p[FmLevel] > 0.0 || self.string_ringing || self.dc != 0.0 {
			let mut x = 0.0;
			if p[FmLevel] > 0.0 {
				x += self.fm(inc, p, index);
			}
			if self.string_ringing {
				let position = (p[Position] + touch.point).clamp(0.03, 0.5);
				x += p[StringLevel] * self.string.tick(string_inc, position, hardness);
			}
			self.dc = flush(self.dc + self.dc_coeff * (x - self.dc));
			mid += x - self.dc;
		}
		if p[Additive] > 0.0 {
			let tilt = env * p[ModPartials];
			for (i, osc) in self.partials.iter_mut().enumerate() {
				let freq = inc * p.ratios[i];
				let level =
					p.value[Partial1 as usize + i] * (1.0 + tilt * (i as f32 * 0.5).min(1.0));
				let sample = osc.next(Waveform::Sine, freq) * rolloff(freq) * level * p[Additive];
				mid += sample;
				if i != 0 {
					side += if i % 2 == 0 { -0.5 } else { 0.5 } * sample;
				}
			}
		}
		if self.body_ringing {
			for (i, mode) in self.modes.iter_mut().enumerate() {
				let sample = mode.tick() * p[Resonator];
				mid += sample;
				if i != 0 {
					side += if i % 2 == 0 { 0.4 } else { -0.4 } * sample;
				}
			}
		}
		mid += touch.impact;
		if touch.mute > 0.0 {
			mid -= (mid - sub) * 0.89 * touch.mute;
			side *= 1.0 - 0.89 * touch.mute;
		}
		self.slot.advance(1);
		// A silently held key still lifts a damper. Let it receive other strikes
		// after its own amplitude envelope has finished.
		self.slot.active = self.amp.is_active()
			|| (p[Sympathy] > 0.0
				&& (!self.slot.released || self.slot.elapsed < (sr * 0.13) as u32));
		let gain = 0.30 * amp * (1.0 - 0.42 * p[Resonance]);
		let side = side * p[Width];
		[
			self.filters[0].lowpass(&self.coeffs, mid + side) * gain,
			self.filters[1].lowpass(&self.coeffs, mid - side) * gain,
		]
	}
}

const SPARES: usize = 4;
const SEED: u32 = 0x362a_8105;

pub struct HybridSynth {
	p: Controls,
	sr: f32,
	voices: [Voice; VOICES + SPARES],
	fades: [u32; SPARES],
	fade_len: u32,
	held: HeldNotes,
	keys: [(u64, f32); 128],
	serial: u64,
	expr: Expression,
	keyboard: Keyboard,
	rng: Rng,
	dirty: bool,
}

impl Default for HybridSynth {
	fn default() -> Self {
		Self::new()
	}
}

impl HybridSynth {
	pub fn new() -> Self {
		Self {
			p: Controls::new(),
			sr: 48_000.0,
			voices: std::array::from_fn(|_| Voice::default()),
			fades: [0; SPARES],
			fade_len: 144,
			held: HeldNotes::default(),
			keys: [(0, 0.0); 128],
			serial: 0,
			expr: Expression::default(),
			keyboard: Keyboard::new(48_000.0),
			rng: Rng::new(SEED),
			dirty: false,
		}
	}

	// A repeated key or a voice steal can interrupt a loud sub in mid-cycle.
	// Keep the old source running in a spare slot through a short fade.
	fn retire(&mut self, i: usize) {
		if !self.voices[i].slot.active {
			return;
		}
		let mut spare = 0;
		for j in 1..SPARES {
			if self.fades[j] < self.fades[spare] {
				spare = j;
			}
		}
		self.voices.swap(i, VOICES + spare);
		self.fades[spare] = self.fade_len;
		self.voices[i].slot.active = false;
	}

	fn play(&mut self, note: u8) {
		if self.p.moving != 0 && !self.voices.iter().any(|v| v.slot.active) {
			self.p.snap();
		}
		let mono = self.p[Mono] >= 0.5;
		let i = if mono {
			0
		} else {
			pick_voice(self.voices[..VOICES].iter().map(|v| &v.slot), note)
		};
		let (stamp, velocity) = self.keys[note as usize];
		let old = &self.voices[i];
		let connected = mono
			&& old.slot.active
			&& !old.slot.released
			&& !old.slot.pedal
			&& old.slot.note != note;
		let travel = if connected {
			Some(note as f32 - old.note)
		} else if mono {
			self.keyboard
				.lifted
				.filter(|&(previous, frame)| {
					previous != note
						&& self.keyboard.frame.saturating_sub(frame) < (0.095 * self.sr) as u64
				})
				.map(|(previous, _)| note as f32 - previous as f32)
		} else {
			None
		};
		self.keyboard.lifted = None;
		if connected && self.p[Legato] >= 0.5 {
			self.voices[i].target(note, velocity, stamp, &self.p, self.sr);
		} else {
			let from = if connected { old.note } else { note as f32 };
			self.retire(i);
			let v = &mut self.voices[i];
			v.note = from;
			v.target(note, velocity, stamp, &self.p, self.sr);
			let gap = self.keyboard.since_strike(note, self.sr);
			v.strike(&mut self.rng, &self.p, self.sr, gap);
		}
		if let Some(interval) = travel
			&& self.p[Slide] > 0.0
		{
			let v = &mut self.voices[i];
			v.touch.move_finger(interval, v.slide_length, self.sr);
		}
	}

	fn key_up(&mut self, note: u8) {
		let sustain = if self.p.piano() {
			self.keyboard.pedal > 0.0
		} else {
			self.expr.sustain
		};
		if self.p[KeyOff] > 0.0 {
			let velocity = self.keys[note as usize].1;
			self.keyboard.contact(note, velocity, false, self.sr);
			if sustain {
				self.keyboard.dampers.press(note);
			} else {
				self.keyboard.contact(note, velocity, true, self.sr);
			}
		}
		let slot = &self.voices[0].slot;
		if self.p[Mono] >= 0.5
			&& slot.active
			&& !slot.released
			&& slot.note == note
			&& let Some(previous) = self.held.iter().max_by_key(|&n| self.keys[n as usize].0)
		{
			self.play(previous);
			return;
		}
		if self.p[Mono] >= 0.5 && slot.note == note {
			self.keyboard.lifted = Some((note, self.keyboard.frame));
		}
		for v in &mut self.voices[..VOICES] {
			if v.slot.active && !v.slot.released && v.slot.note == note && v.slot.key_up(sustain) {
				v.release();
			}
		}
	}

	fn handle(&mut self, event: MidiEvent) {
		let event = match event {
			MidiEvent::NoteOn {
				pitch, velocity, ..
			} if velocity <= 0.0 || !velocity.is_finite() => MidiEvent::NoteOff { pitch, offset: 0 },
			MidiEvent::NoteExpression { value, .. }
			| MidiEvent::ChannelPressure { value, .. }
			| MidiEvent::PitchBend { value, .. }
			| MidiEvent::ControlChange { value, .. }
			| MidiEvent::NoteBend {
				semitones: value, ..
			} if !value.is_finite() => return,
			other => other,
		};
		let action = self.expr.apply(&event);
		let key_was_down =
			matches!(event, MidiEvent::NoteOff {pitch, ..} if self.held.is_held(pitch));
		let mut pedal_up = action == ExpressionAction::PedalUp;
		let pedal_value = match event {
			MidiEvent::ControlChange {
				controller: cc::SUSTAIN,
				value,
				..
			} => Some(value),
			MidiEvent::ControlChange {
				controller: cc::RESET_ALL_CONTROLLERS,
				..
			} => Some(0.0),
			_ => None,
		};
		if let Some(depth) = pedal_value {
			let old = self.keyboard.pedal;
			self.keyboard.set_pedal(depth, self.p[Release], self.sr);
			if self.p.piano() || old > 0.0 && depth <= 0.0 {
				pedal_up = old > 0.0 && depth <= 0.0;
			}
		}
		if matches!(event, MidiEvent::AllNotesOff { .. }) || action == ExpressionAction::AllNotesOff
		{
			// End the freshness of per-note curves just as individual key-ups would.
			for pitch in self.held.iter() {
				self.expr.apply(&MidiEvent::NoteOff { pitch, offset: 0 });
			}
			self.held.clear();
			self.expr.sustain = false;
			self.keyboard.pedal = 0.0;
			self.keyboard.lifted = None;
			self.keyboard.dampers.clear();
		} else {
			self.held.apply(&event);
		}
		// Recompute rate-divided filter and modal tuning at the exact event offset.
		match event {
			MidiEvent::NoteExpression { pitch, .. } | MidiEvent::NoteBend { pitch, .. } => {
				for v in &mut self.voices {
					if v.slot.note == pitch {
						v.clock = 0;
					}
				}
			}
			MidiEvent::ChannelPressure { .. }
			| MidiEvent::PitchBend { .. }
			| MidiEvent::ControlChange {
				controller: cc::RESET_ALL_CONTROLLERS | cc::MOD_WHEEL,
				..
			} => {
				for v in &mut self.voices {
					v.clock = 0;
				}
			}
			_ => {}
		}
		match event {
			MidiEvent::NoteOn {
				pitch, velocity, ..
			} => {
				let note = pitch.min(127);
				self.serial = self.serial.wrapping_add(1);
				self.keys[note as usize] = (self.serial, velocity.min(1.0));
				self.keyboard.dampers.release(note);
				self.play(note);
				self.keyboard.pressed[note as usize] = Some(self.keyboard.frame);
			}
			MidiEvent::NoteOff { pitch, .. } if key_was_down => self.key_up(pitch.min(127)),
			MidiEvent::ControlChange {
				controller: cc::ALL_SOUND_OFF,
				..
			} => {
				for v in &mut self.voices {
					v.slot.active = false;
				}
				self.fades.fill(0);
				self.keyboard = Keyboard::new(self.sr);
			}
			MidiEvent::AllNotesOff { .. }
			| MidiEvent::ControlChange {
				controller: cc::ALL_NOTES_OFF,
				..
			} => {
				for v in &mut self.voices[..VOICES] {
					if v.slot.active {
						v.release();
					}
				}
			}
			_ if pedal_up => {
				let pending = std::mem::take(&mut self.keyboard.dampers);
				if self.p[KeyOff] > 0.0 && pending.any() {
					for note in pending.iter() {
						self.keyboard
							.contact(note, self.keys[note as usize].1, true, self.sr);
					}
				}
				for v in &mut self.voices[..VOICES] {
					if v.slot.pedal_up() {
						v.release();
					}
				}
			}
			_ => {}
		}
	}

	fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
		for (l, r) in left.iter_mut().zip(right) {
			self.p.tick();
			let pitch = self.expr.pitch_offset(1, self.sr);
			let mut a = 0.0;
			let mut b = 0.0;
			let mut bridge = 0.0;
			let mut sympathy = 0.0;
			for (i, v) in self.voices.iter_mut().enumerate() {
				if !v.slot.active {
					continue;
				}
				let [x, y] = v.tick(&self.p, self.sr, &self.expr, pitch, &self.keyboard);
				let fade = if i < VOICES {
					1.0
				} else {
					let n = &mut self.fades[i - VOICES];
					let g = *n as f32 / self.fade_len as f32;
					*n -= 1;
					if *n == 0 || !v.slot.active {
						*n = 0;
						v.slot.active = false;
					}
					g
				};
				if self.p[Sympathy] > 0.0 {
					let dry = (x + y) * 0.5 * fade;
					bridge += dry;
					sympathy += v.strings.tick(&self.keyboard, &v.slot, dry) * fade;
				}
				a += x * fade;
				b += y * fade;
			}
			self.keyboard.bridge = bridge;
			self.keyboard.frame = self.keyboard.frame.saturating_add(1);
			let mechanical =
				sympathy * self.p[Sympathy] + self.keyboard.key_noise() * self.p[KeyOff];
			a += mechanical;
			b += mechanical;
			*l = protect(a * self.p[Gain]);
			*r = protect(b * self.p[Gain]);
		}
	}
}

// Linear through normal playing levels. Bound large stacks without a hard clip.
fn protect(x: f32) -> f32 {
	let excess = x.abs() - 0.55;
	if excess <= 0.0 {
		x
	} else {
		x.signum() * (0.55 + excess / (1.0 + 4.0 * excess))
	}
}

impl Processor for HybridSynth {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sr = sample_rate.clamp(8_000.0, 384_000.0);
		self.fade_len = (0.003 * self.sr).round() as u32;
		for v in &mut self.voices {
			v.string.line.allocate((self.sr / 8.0).ceil() as usize);
		}
		for s in &mut self.p.smooth {
			s.prepare(self.sr, 3.0);
		}
		self.reset();
	}

	fn set_param(&mut self, i: usize, value: f32) {
		let mono = self.p[Mono] >= 0.5;
		if !self.p.set(i, value) {
			return;
		}
		self.dirty |= is_envelope(i);
		if (i == Resonator as usize || i == StringLevel as usize || i == Sympathy as usize)
			&& self.p.value[i] == 0.0
		{
			for v in &mut self.voices {
				v.clock = 0;
				if i == Sympathy as usize {
					v.strings = Strings::default();
				}
			}
		}
		if !mono
			&& self.p[Mono] >= 0.5
			&& let Some((newest, _)) = self.voices[..VOICES]
				.iter()
				.enumerate()
				.filter(|(_, v)| v.slot.active)
				.max_by_key(|(_, v)| (!v.slot.released && !v.slot.pedal, v.slot.started))
		{
			self.voices.swap(0, newest);
			for j in 1..VOICES {
				self.retire(j);
			}
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		_transport: &Transport,
	) {
		if self.dirty {
			self.keyboard
				.set_pedal(self.keyboard.pedal, self.p[Release], self.sr);
			for v in &mut self.voices {
				if v.slot.active {
					v.envelopes(&self.p, self.sr);
				}
			}
			self.dirty = false;
		}
		for (start, end, event) in event_spans(left.len().min(right.len()), events) {
			self.render(&mut left[start..end], &mut right[start..end]);
			if let Some(e) = event {
				self.handle(*e);
			}
		}
	}

	fn reset(&mut self) {
		for v in &mut self.voices {
			v.slot = VoiceSlot::default();
			v.string.strike();
		}
		self.fades.fill(0);
		self.held.clear();
		self.keys.fill((0, 0.0));
		self.serial = 0;
		self.expr = Expression::default();
		self.keyboard = Keyboard::new(self.sr);
		self.rng = Rng::new(SEED);
		self.p.snap();
		self.dirty = false;
	}

	fn tail_seconds(&self) -> f32 {
		let mechanical =
			self.p.raw.get(KeyOff as usize) > 0.0 || self.p.raw.get(Sympathy as usize) > 0.0;
		(self.p[Release] * 0.0014).max(if mechanical { 0.14 } else { 0.003 })
	}

	fn readings(&self, out: &mut [f32]) -> usize {
		let mut voices = NewestVoices::default();
		for v in self.voices[..VOICES].iter().filter(|v| v.slot.active) {
			voices.offer(v.slot.started, v.slot.reading(v.amp.level(), self.sr));
		}
		voice_readings::write(out, &self.held, &voices)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{NoteExpressionKind, factory_presets, readings};

	const SR: f32 = 48_000.0;

	fn set(s: &mut HybridSynth, id: &str, value: f32) {
		s.set_param(INFO.param_index(id).unwrap(), value);
	}

	fn synth(settings: &[(&str, f32)]) -> HybridSynth {
		let mut s = HybridSynth::new();
		for &(id, v) in settings {
			set(&mut s, id, v);
		}
		s.prepare(SR, 24_000);
		s
	}

	fn on(pitch: u8) -> MidiEvent {
		MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity: 1.0,
		}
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

	fn play(s: &mut HybridSynth, n: usize, events: &[MidiEvent]) -> Vec<f32> {
		let mut x = vec![f32::NAN; n];
		let mut y = x.clone();
		s.process(&mut x, &mut y, events, &Transport::default());
		assert!(
			x.iter()
				.chain(&y)
				.all(|s| s.is_finite() && s.abs() <= 0.801)
		);
		x
	}

	fn rms(x: &[f32]) -> f32 {
		(x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
	}

	// Projection on a single frequency tests the audible result after filtering.
	fn tone(x: &[f32], hz: f32) -> f32 {
		let mut a = 0.0;
		let mut b = 0.0;
		for (i, &sample) in x.iter().enumerate() {
			let (s, c) = (TAU * hz * i as f32 / SR).sin_cos();
			a += s * sample;
			b += c * sample;
		}
		a.hypot(b) * 2.0 / x.len() as f32
	}

	#[test]
	#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
	fn legacy_hybrid_sound() {
		// Captured before adding the performance controls. Include fractional pedal,
		// a repeated note, a bend, connected notes and a damper release.
		let events = [
			on(53),
			on(60).with_offset(924),
			cc(cc::SUSTAIN, 0.41).with_offset(2112),
			off(53).with_offset(3498),
			on(53).with_offset(3999),
			cc(cc::SUSTAIN, 0.64).with_offset(4578),
			off(60).with_offset(5014),
			MidiEvent::NoteBend {
				offset: 7038,
				pitch: 53,
				semitones: -0.3,
			},
			off(53).with_offset(9321),
			cc(cc::SUSTAIN, 0.0).with_offset(15721),
		];
		let mut hash = 0xcbf29ce484222325u64;
		for patch in &factory_presets(INFO.id)[..14] {
			let mut s = synth(patch.params);
			let mut l = vec![0.0; 24_000];
			let mut r = l.clone();
			s.process(&mut l, &mut r, &events, &Transport::default());
			for sample in l.iter().chain(&r) {
				hash ^= u64::from(sample.to_bits());
				hash = hash.wrapping_mul(0x100000001b3);
			}
		}
		assert_eq!(hash, 0x20d0_357d_d690_be92);
	}

	#[test]
	fn fixed_sub_repeats_and_phase_and_drift_are_audible() {
		let mut s = synth(&[("osc1_level", 0.0), ("sub", 100.0), ("release", 10.0)]);
		let x = play(&mut s, 4800, &[on(57)]);
		assert!(tone(&x, 110.0) > 0.21 && tone(&x, 220.0) < 0.02);
		play(&mut s, 1200, &[off(57)]);
		assert_eq!(play(&mut s, 4800, &[on(57)]), x);
		set(&mut s, "sub_phase", 180.0);
		s.reset();
		let inverted = play(&mut s, 4800, &[on(57)]);
		assert!(inverted.iter().zip(&x).all(|(a, b)| (a + b).abs() < 1e-5));
		for (name, value) in [("phase_reset", 0.0), ("drift", 30.0)] {
			set(&mut s, name, value);
			s.reset();
			let a = play(&mut s, 24000, &[on(57)]);
			play(&mut s, 1200, &[off(57)]);
			let b = play(&mut s, 24000, &[on(57)]);
			assert!(
				a.iter().zip(&b).any(|(a, b)| (a - b).abs() > 0.01),
				"{name}"
			);
			s.reset();
			assert_eq!(a, play(&mut s, 24000, &[on(57)]));
			set(&mut s, name, INFO.param(name).unwrap().default);
		}
	}

	#[test]
	fn mono_glides_only_overlaps_and_returns_to_the_last_held_key() {
		let mut s = synth(&[
			("mono", 1.0),
			("glide", 100.0),
			("attack", 50.0),
			("sustain", 100.0),
		]);
		play(&mut s, 4800, &[on(60)]);
		play(&mut s, 2400, &[on(72)]);
		assert!((s.voices[0].note - 66.0).abs() < 0.01);
		assert_eq!(s.voices[0].amp.level(), 1.0);
		play(&mut s, 300, &[on(55), off(55)]);
		assert_eq!(s.voices[0].slot.note, 72);
		play(&mut s, 4800, &[off(72)]);
		assert_eq!(s.voices[0].note, 60.0);
		assert_eq!(s.voices.iter().filter(|v| v.slot.active).count(), 1);
		play(
			&mut s,
			10,
			&[cc(cc::SUSTAIN, 1.0), off(60), on(48).with_offset(9)],
		);
		assert_eq!(s.voices[0].note, 48.0);
		assert!(s.voices[0].amp.level() < 0.01);
		set(&mut s, "legato", 0.0);
		play(&mut s, 4800, &[]);
		play(&mut s, 1, &[on(53)]);
		assert!(s.voices[0].amp.level() < 0.01);
	}

	#[test]
	fn key_bend_is_independent_and_wheel_bend_moves_the_chord() {
		let mut s = synth(&[("sustain", 100.0), ("attack", 0.0)]);
		let bend = MidiEvent::NoteBend {
			offset: 113,
			pitch: 57,
			semitones: 12.0,
		};
		let chord = play(
			&mut s,
			9713,
			&[bend, on(57).with_offset(113), on(45).with_offset(113)],
		);
		assert!(chord[..113].iter().all(|&x| x == 0.0));
		assert!(tone(&chord[113..], 440.0) > 0.17 && tone(&chord[113..], 110.0) > 0.17);
		assert!(tone(&chord[113..], 220.0) < 0.01);
		let up = play(
			&mut s,
			9600,
			&[MidiEvent::PitchBend {
				offset: 0,
				value: 1.0,
			}],
		);
		assert!(tone(&up, midi_to_hz(71.0)) > 0.17 && tone(&up, midi_to_hz(47.0)) > 0.17);
		let mut out = [0.0; readings::MAX];
		play(&mut s, 64, &[cc(cc::SUSTAIN, 1.0), off(57), off(45)]);
		s.readings(&mut out);
		assert!(!HeldNotes::decode(&out).any());
		assert_eq!(
			voice_readings::decode_voices(&out)
				.filter(|v| !v.released)
				.count(),
			2
		);
		let n = (s.tail_seconds() * SR) as usize;
		let tail = play(&mut s, n, &[cc(cc::SUSTAIN, 0.0)]);
		assert!(tail[n - 64..].iter().all(|&v| v == 0.0));
	}

	#[test]
	fn modulation_targets_and_pressure_move_the_spectrum() {
		let mut s = synth(&[
			("osc1_level", 0.0),
			("osc2_wave", 0.0),
			("osc2_level", 60.0),
			("osc3_wave", 0.0),
			("osc3_level", 45.0),
			("osc3_semitones", -12.0),
			("mod_osc2", 12.0),
			("mod_attack", 0.0),
			("mod_sustain", 100.0),
			("sustain", 100.0),
		]);
		let x = play(&mut s, 9600, &[on(57)]);
		assert!(tone(&x, 440.0) > 0.12 && tone(&x, 110.0) > 0.09 && tone(&x, 220.0) < 0.01);
		let mut s = synth(&[("cutoff", 120.0), ("key_track", 0.0), ("sustain", 100.0)]);
		let low = play(&mut s, 4800, &[on(69)]);
		let high = play(
			&mut s,
			4800,
			&[MidiEvent::NoteExpression {
				offset: 0,
				pitch: 69,
				kind: NoteExpressionKind::Pressure,
				value: 1.0,
			}],
		);
		assert!(rms(&high) > rms(&low) * 4.0);
	}

	#[test]
	fn pitch_drops_then_fm_sidebands_decay_independently_of_the_carrier() {
		let mut s = synth(&[("attack", 0.0), ("pitch_env", 24.0), ("pitch_decay", 120.0)]);
		let x = play(&mut s, 9600, &[on(57)]);
		let crossings = |x: &[f32]| x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
		assert!(crossings(&x[..960]) > 2 * crossings(&x[8640..]));
		assert!(tone(&x[4800..], 220.0) > 0.15);
		let mut s = synth(&[
			("osc1_level", 0.0),
			("fm_level", 100.0),
			("fm_ratio", 3.0),
			("fm_index", 0.0),
			("fm_env", 2.0),
			("fm_decay", 320.0),
			("sustain", 100.0),
		]);
		let x = play(&mut s, 24000, &[on(57)]);
		assert!(tone(&x[..2400], 880.0) > 0.07);
		assert!(tone(&x[19200..], 880.0) < 0.003 && tone(&x[19200..], 220.0) > 0.2);
	}

	#[test]
	fn partial_levels_stretch_and_nyquist_guard() {
		let mut s = synth(&[
			("osc1_level", 0.0),
			("additive", 100.0),
			("cutoff", 18_000.0),
		]);
		for i in 1..8 {
			set(&mut s, &format!("partial{i}"), 0.0);
		}
		set(&mut s, "partial8", 100.0);
		let x = play(&mut s, 4800, &[on(57)]);
		assert!(tone(&x, 1_760.0) > 0.19 && tone(&x, 220.0) < 0.01);
		set(&mut s, "stretch", 100.0);
		s.reset();
		let x = play(&mut s, 4800, &[on(57)]);
		assert!(tone(&x, 1_760.0) < 0.02 && rms(&x) > 0.12);
		s.reset();
		assert_eq!(rms(&play(&mut s, 4800, &[on(108)])), 0.0);
	}

	#[test]
	fn physical_sources_ring_at_the_key_and_respond_to_material_and_pick_position() {
		let ringing = |source, control, value| {
			let mut s = synth(&[
				("osc1_level", 0.0),
				(source, 100.0),
				(control, value),
				("hammer", 95.0),
				("string_decay", 1_000.0),
				("resonator_decay", 1_000.0),
				("sustain", 100.0),
			]);
			let x = play(&mut s, 24000, &[on(57)]);
			assert!(tone(&x[..4800], 220.0) > 0.08, "{source}");
			assert!(rms(&x[..4800]) > rms(&x[19200..]) * 8.0, "{source}");
			x
		};
		let end = ringing("string", "pluck_position", 10.0);
		let middle = ringing("string", "pluck_position", 50.0);
		assert!(tone(&end[..4800], 440.0) > tone(&middle[..4800], 440.0) * 3.0);
		let wood = ringing("resonator", "material", 0.0);
		let metal = ringing("resonator", "material", 100.0);
		assert!(tone(&wood[..4800], 440.0) > tone(&metal[..4800], 440.0) * 4.0);
		assert!(tone(&metal[..4800], 596.2) > tone(&wood[..4800], 596.2) * 4.0);
	}

	#[test]
	fn muting_a_string_or_resonator_does_not_freeze_its_decay() {
		for layer in ["string", "resonator"] {
			let mut s = synth(&[
				("osc1_level", 0.0),
				("sustain", 100.0),
				("string_decay", 320.0),
				("resonator_decay", 320.0),
			]);
			// Start at silence and enable the model partway through a control interval.
			assert_eq!(rms(&play(&mut s, 57, &[on(57)])), 0.0);
			set(&mut s, layer, 100.0);
			assert!(rms(&play(&mut s, 1440, &[])) > 0.05, "{layer}");
			set(&mut s, layer, 0.0);
			play(&mut s, 24000, &[]);
			set(&mut s, layer, 100.0);
			assert!(rms(&play(&mut s, 1440, &[])) < 0.0001, "{layer}");
		}
	}

	#[test]
	fn stolen_voices_fade_and_all_sound_off_ends_bends_at_the_event_offset() {
		let mut s = synth(&[("sustain", 100.0)]);
		let notes: Vec<_> = (48..64).map(on).collect();
		play(&mut s, 1000, &notes);
		play(&mut s, 1, &[on(69)]);
		assert_eq!(s.voices[0].slot.note, 69);
		assert!(s.voices[VOICES].slot.active);
		play(&mut s, 144, &[]);
		assert!(!s.voices[VOICES].slot.active);
		let out = play(
			&mut s,
			512,
			&[
				MidiEvent::NoteBend {
					pitch: 69,
					offset: 0,
					semitones: -12.0,
				},
				cc(cc::ALL_SOUND_OFF, 0.0).with_offset(107),
			],
		);
		assert!(rms(&out[..107]) > 0.02);
		assert_eq!(rms(&out[107..]), 0.0);
		assert!(!s.held.any());
		let neutral = play(&mut s, 4800, &[on(69)]);
		assert!(tone(&neutral, 440.0) > 0.17 && tone(&neutral, 220.0) < 0.01);
	}

	fn strike(pitch: u8, velocity: f32) -> MidiEvent {
		MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity,
		}
	}

	#[test]
	fn quiet_held_string_picks_up_the_matching_partial_of_another_key() {
		// Hold an almost silent A2. A3 excites its second mode across the bridge.
		// Stop the driver and measure only what the receiver kept.
		let ringing = |receiver: u8, sympathy: f32, lift: bool| {
			let mut s = synth(&[
				("sympathy", sympathy),
				("velocity_sensitivity", 100.0),
				("sustain", 100.0),
				("release", 10.0),
			]);
			let held = play(&mut s, 3000, &[strike(receiver, 0.0001)]);
			assert!(rms(&held) < 1e-6);
			play(&mut s, 9600, &[on(57)]);
			let mut events = vec![off(57)];
			if lift {
				events.push(off(receiver));
			}
			let tail = play(&mut s, 7200, &events);
			tone(&tail[2400..], 220.0)
		};
		let a = ringing(45, 100.0, false);
		assert!(a > 0.01, "receiver level {a}");
		assert!(ringing(45, 0.0, false) < 1e-5);
		assert!(ringing(46, 100.0, false) < a * 0.2);
		assert!(ringing(45, 100.0, true) < a * 0.02);
	}

	#[test]
	fn pedal_depth_changes_damping_on_both_sides_of_the_midi_switch() {
		let mut previous = 0.0;
		for depth in [0.0, 0.25, 0.43, 0.51, 0.7, 1.0] {
			let mut s = synth(&[("action", 65.0), ("sustain", 100.0), ("release", 120.0)]);
			play(&mut s, 4800, &[on(57)]);
			let tail = play(&mut s, 6000, &[cc(cc::SUSTAIN, depth), off(57)]);
			let level = rms(&tail[4800..]);
			assert!(level > previous, "CC64 {depth}, {level} after {previous}");
			previous = level;
			let end = play(&mut s, 9600, &[cc(cc::RESET_ALL_CONTROLLERS, 0.0)]);
			assert_eq!(rms(&end[9200..]), 0.0);
		}
		assert!(previous > 0.12);
	}

	#[test]
	fn key_return_and_damper_land_separately_with_pedal() {
		// The key and damper still move after the short voice has fallen silent.
		let mut s = synth(&[
			("key_off", 100.0),
			("osc1_level", 0.0),
			("sustain", 0.0),
			("decay", 8.0),
		]);
		let x = play(
			&mut s,
			7200,
			&[
				on(60),
				cc(cc::SUSTAIN, 1.0),
				strike(60, 0.0).with_offset(1885),
			],
		);
		assert_eq!(rms(&x[..1885]), 0.0);
		let key = &x[1885..2365];
		assert!(rms(key) > 0.001);
		assert_eq!(rms(&x[6500..]), 0.0);
		let y = play(&mut s, 8400, &[cc(cc::SUSTAIN, 0.0).with_offset(611)]);
		assert_eq!(rms(&y[..611]), 0.0);
		let felt = &y[611..1091];
		assert!(rms(felt) > 0.001);
		let edge = |x: &[f32]| x.windows(2).map(|p| (p[1] - p[0]).abs()).sum::<f32>() / rms(x);
		assert!(
			edge(key) > 1.5 * edge(felt),
			"key {}, damper {}",
			edge(key),
			edge(felt)
		);
		assert_eq!(rms(&y[8000..]), 0.0);
		play(&mut s, 2400, &[on(60)]);
		let stop = play(
			&mut s,
			800,
			&[off(60), cc(cc::ALL_SOUND_OFF, 0.0).with_offset(105)],
		);
		assert!(rms(&stop[..105]) > 0.001);
		assert_eq!(rms(&stop[105..]), 0.0);
	}

	#[test]
	fn hammer_contact_shortens_with_velocity_and_needs_time_to_recover() {
		let second = |action, velocity, gap| {
			let mut s = synth(&[
				("action", action),
				("osc1_level", 0.0),
				("velocity_sensitivity", 0.0),
				("attack", 0.0),
				("release", 2.0),
			]);
			play(&mut s, gap, &[on(60), off(60).with_offset(720)]);
			play(&mut s, 720, &[strike(60, velocity)])
		};
		let hard = second(100.0, 1.0, 24000);
		let soft = second(100.0, 0.25, 24000);
		let fast = second(100.0, 1.0, 1840);
		assert!(
			rms(&hard[..96]) > rms(&soft[..96]) * 2.0,
			"hard {}, soft {}",
			rms(&hard[..96]),
			rms(&soft[..96])
		);
		assert!(rms(&hard[190..270]) < rms(&soft[190..270]) * 0.1);
		assert!(rms(&fast[145..205]) > rms(&hard[145..205]) + 0.001);
		assert_eq!(rms(&second(0.0, 1.0, 1840)), 0.0);
	}

	#[test]
	fn bass_strokes_alternate_without_moving_the_sub() {
		let mut s = synth(&[
			("osc1_level", 0.0),
			("sub", 76.0),
			("string", 35.0),
			("pluck", 85.0),
			("palm_mute", 30.0),
			("mono", 1.0),
			("release", 10.0),
		]);
		let mut sub = synth(&[
			("osc1_level", 0.0),
			("sub", 76.0),
			("mono", 1.0),
			("release", 10.0),
		]);
		let line = |s: &mut HybridSynth| {
			let a = play(s, 4800, &[on(41)]);
			play(s, 4800, &[off(41)]);
			let b = play(s, 4800, &[on(41)]);
			(a, b)
		};
		let (a, b) = line(&mut s);
		let (dry, repeated) = line(&mut sub);
		assert_eq!(dry, repeated);
		assert_eq!(s.voices[0].sub, sub.voices[0].sub);
		let delta = a.iter().zip(&b).map(|(x, y)| x - y).collect::<Vec<_>>();
		assert!(rms(&delta[..1400]) > 0.006);
		s.reset();
		assert_eq!(line(&mut s), (a, b));
	}

	#[test]
	fn palm_mute_dissipates_energy_in_the_string_loop() {
		let ring = |mute| {
			let mut s = synth(&[
				("osc1_level", 0.0),
				("string", 100.0),
				("string_decay", 3000.0),
				("palm_mute", mute),
				("sustain", 100.0),
			]);
			let y = play(&mut s, 14400, &[on(41)]);
			(rms(&y[..1440]), rms(&y[12000..]))
		};
		let open = ring(0.0);
		let medium = ring(48.0);
		let closed = ring(100.0);
		assert!(closed.0 > 0.03);
		assert!(open.1 > medium.1 * 2.0 && medium.1 > closed.1 * 5.0);
	}

	#[test]
	fn slide_curves_legato_and_leaves_short_detached_notes_in_tune() {
		let mut s = synth(&[
			("mono", 1.0),
			("glide", 100.0),
			("slide", 100.0),
			("osc1_level", 0.0),
			("sustain", 100.0),
		]);
		play(&mut s, 4800, &[on(41)]);
		let sub = s.voices[0].sub;
		play(&mut s, 0, &[on(53)]);
		assert_eq!(s.voices[0].sub, sub);
		let scrape = play(&mut s, 1200, &[]);
		assert!((s.voices[0].note - 42.875).abs() < 0.01);
		assert!(rms(&scrape) > 0.001);
		play(&mut s, 3600, &[off(41)]);
		assert_eq!(s.voices[0].note, 53.0);
		play(&mut s, 900, &[off(53)]);
		let detached = play(&mut s, 900, &[on(48)]);
		assert_eq!(s.voices[0].note, 48.0);
		assert!(rms(&detached) > 0.001);
		play(&mut s, 9600, &[off(48)]);
		assert_eq!(rms(&play(&mut s, 900, &[on(41)])), 0.0);
	}

	#[test]
	fn all_presets_have_playable_levels_and_no_duplicate_controls() {
		let patches = factory_presets(INFO.id);
		assert_eq!(patches[0].name, "Felt Keys");
		assert_eq!(patches[1].name, "Phase Bass");
		for patch in patches {
			for (i, &(id, v)) in patch.params.iter().enumerate() {
				let param = INFO.param(id).unwrap();
				assert!((param.min..=param.max).contains(&v));
				assert!(!patch.params[..i].iter().any(|&(earlier, _)| earlier == id));
			}
			let mut s = synth(patch.params);
			let keys: &[u8] = match patch.category {
				"Bass" | "808" => &[41],
				"Lead" | "FX" => &[69],
				_ => &[48, 55, 64, 67],
			};
			let notes: Vec<_> = keys
				.iter()
				.map(|&pitch| MidiEvent::NoteOn {
					offset: 0,
					pitch,
					velocity: 0.83,
				})
				.collect();
			let x = play(&mut s, 24000, &notes);
			let level = rms(&x);
			let peak = x.iter().fold(0.0_f32, |peak, x| peak.max(x.abs()));
			if std::env::var_os("CADENZA_PRESET_LEVELS").is_some() {
				eprintln!("{} peak {peak:.3}, RMS {level:.3}", patch.name);
			}
			assert!((0.025..0.42).contains(&level), "{} RMS {level}", patch.name);
		}
	}
}
