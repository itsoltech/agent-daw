//! Stereo tape, vinyl and early digital sampler insert. The two channels
//! share the playback head and converter clock, but have independent noise.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::biquad::BUTTERWORTH_Q;
use crate::util::delay_line::DelayLine;
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{Rng, TAU, db_to_gain, flush, one_pole_coeff};

const MODE: usize = 0;
const WOW: usize = 1;
const WOW_RATE: usize = 2;
const FLUTTER: usize = 3;
const FLUTTER_RATE: usize = 4;
const DRIVE: usize = 5;
const CUTOFF: usize = 6;
const RATE: usize = 7;
const BITS: usize = 8;
const NOISE: usize = 9;
const CRACKLE: usize = 10;
const OUTPUT: usize = 11;
const MIX: usize = 12;
const N_PARAMS: usize = 13;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"mode",
		"Mode",
		0.0,
		2.0,
		0.0,
		"",
		"0 = Tape (bass head bump), 1 = Vinyl (rumble cut and upper midrange lift), 2 = early Sampler (filtered, clocked quantization).",
	),
	ParamInfo::new(
		"wow",
		"Wow",
		0.0,
		100.0,
		8.0,
		"%",
		"Slow pitch drift. Keep below 15 for subtle movement on piano, raise for a warped record.",
	),
	ParamInfo::new(
		"wow_rate",
		"Wow rate",
		0.1,
		2.0,
		0.56,
		"Hz",
		"Main drift speed. Try 0.56 Hz for a 33 rpm record or 0.75 Hz for 45 rpm.",
	),
	ParamInfo::new(
		"flutter",
		"Flutter",
		0.0,
		100.0,
		5.0,
		"%",
		"Faster pitch fluctuations. Set both wow and flutter to zero for a steady pitch.",
	),
	ParamInfo::new(
		"flutter_rate",
		"Flutter rate",
		4.0,
		16.0,
		6.3,
		"Hz",
		"Flutter speed. Faster motion roughens the edges of held notes.",
	),
	ParamInfo::new(
		"drive",
		"Drive",
		0.0,
		24.0,
		4.5,
		"dB",
		"Compensated soft saturation before the selected medium. Try 4–8 dB on keys or 12–18 dB on drums.",
	),
	ParamInfo::new(
		"cutoff",
		"Low-pass",
		800.0,
		20_000.0,
		13_500.0,
		"Hz",
		"Playback low-pass for the entire wet signal. Turn down for worn tape or to soften sampler grit.",
	),
	ParamInfo::new(
		"rate",
		"Sample rate",
		2_000.0,
		48_000.0,
		22_050.0,
		"Hz",
		"Sampler only. Effective recording rate, capped at the project rate. The anti-alias filter follows this clock.",
	),
	ParamInfo::new(
		"bits",
		"Bit depth",
		5.0,
		16.0,
		12.0,
		"bit",
		"Sampler only. Integer bit depth. Reduce to 8 or lower for grainy attacks and broken-up tails.",
	),
	ParamInfo::new(
		"noise",
		"Noise",
		0.0,
		100.0,
		0.0,
		"%",
		"Continuous stereo hiss in the wet signal, audible even in gaps. Zero switches it off.",
	),
	ParamInfo::new(
		"crackle",
		"Crackle",
		0.0,
		100.0,
		0.0,
		"%",
		"Level and density of intermittent surface clicks, independent of hiss and input level. Zero is silent.",
	),
	ParamInfo::new(
		"output",
		"Output",
		-18.0,
		6.0,
		0.0,
		"dB",
		"Wet level trim after drive compensation. Match levels against bypass before adjusting mix.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Zero passes the original audio. Use 100 for pure pitch drift, or blend in dry sound for doubling.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "vintage",
	name: "Vintage",
	role: DeviceRole::Effect,
	description: "Age a recording with tape warmth, vinyl colour or the grain of an early sampler. \
		Start with Gentle Tape for piano. Set mode 1 and add crackle for a dusty record, or mode 2 \
		at 12 kHz and 8 bits for crunchy drums. Wow, flutter and optional surface noise work in all modes.",
	params: &PARAMS,
};

const WOW_SECONDS: f32 = 0.002;
const FLUTTER_SECONDS: f32 = 0.00012;

#[derive(Default)]
struct Motion {
	phases: [f64; 4],
	delay: f32,
}

impl Motion {
	fn tick(&mut self, sr: f32, wow: f32, slow: f32, flutter: f32, fast: f32) -> f32 {
		// Incommensurate secondary rotations break up an otherwise regular
		// vibrato. Starting at the closest point preserves the first attack.
		let wave = |phase: &mut f64, hz: f32| {
			let value = 1.0 - (TAU * *phase as f32).cos();
			*phase += f64::from(hz) / f64::from(sr);
			if *phase >= 1.0 {
				*phase -= 1.0;
			}
			value
		};
		let [a, b, c, d] = &mut self.phases;
		let drift = 0.84 * wave(a, slow) + 0.16 * wave(b, slow * 1.63);
		let ripple = 0.75 * wave(c, fast) + 0.25 * wave(d, fast * 0.71);
		let target = sr * (WOW_SECONDS * wow * drift + FLUTTER_SECONDS * flutter * ripple);
		// Limit the change in playback speed even on large automation jumps.
		self.delay += (target - self.delay).clamp(-0.04, 0.04);
		self.delay
	}
}

fn playback(line: &mut DelayLine, input: f32, delay: f32) -> f32 {
	line.push(input);
	// The Hermite kernel needs a sample ahead of the read head. In the
	// final sample interval interpolate causally, down to zero delay.
	if delay < 1.0 {
		input + (line.read_int(2) - input) * delay
	} else {
		line.read(1.0 + delay)
	}
}

#[derive(Default)]
struct Converter {
	phase: f64,
	rate: f32,
	coeffs: [SvfCoeffs; 2],
}

impl Converter {
	/// Position of a sampling instant between the current frame and the last
	/// one, or None to keep holding. Stereo shares one fractional clock.
	fn tick(&mut self, sr: f32, rate: f32) -> Option<f32> {
		let rate = rate.min(sr);
		if self.rate != rate {
			if self.rate == 0.0 {
				self.phase = f64::from(sr) - f64::from(rate);
			}
			// Fourth-order Butterworth, with a transition band below the
			// reduced Nyquist frequency. The hold images are intentional.
			for (c, q) in self.coeffs.iter_mut().zip(BUTTERWORTH_Q[1]) {
				*c = SvfCoeffs::new(0.35 * rate, (2.0 - 1.0 / q) / 1.9, sr);
			}
			self.rate = rate;
		}
		self.phase += f64::from(rate);
		if self.phase < f64::from(sr) {
			return None;
		}
		self.phase -= f64::from(sr);
		Some((self.phase / f64::from(rate)) as f32)
	}
}

fn quantize(x: f32, bits: f32) -> f32 {
	// Interpolate adjacent quantizers only during a change of bit depth.
	let steps = (1_u32 << (bits as u32 - 1)) as f32;
	let scaled = x.clamp(-1.0, 1.0) * steps;
	let coarse = scaled.round().min(steps - 1.0);
	let fine = (2.0 * scaled).round().min(2.0 * steps - 1.0) * 0.5;
	(coarse + bits.fract() * (fine - coarse)) / steps
}

#[derive(Default)]
struct Response {
	head: SvfCoeffs,
	rumble: SvfCoeffs,
	presence: SvfCoeffs,
	noise_low: f32,
	pop_decay: f32,
	cutoff: f32,
	tone: SvfCoeffs,
}

#[derive(Clone, Copy, Default)]
struct Channel {
	previous: f32,
	head: Svf,
	rumble: Svf,
	presence: Svf,
	anti_alias: [Svf; 2],
	last_low: f32,
	held: f32,
	noise_low: f32,
	pop: f32,
	tone: Svf,
}

impl Channel {
	fn saturate(&mut self, input: f32, drive_sq: f32, compensation: f32) -> f32 {
		// First-order antiderivative antialiasing of x / sqrt(1 + d²x²).
		// Rationalizing the difference also handles d = 0 and equal samples.
		let prev = self.previous;
		self.previous = input;
		let root = |x: f32| (1.0 + drive_sq * x * x).sqrt();
		compensation * (input + prev) / (root(input) + root(prev))
	}

	fn sample(&mut self, x: f32, converter: &Converter, capture: Option<f32>, bits: f32) -> f32 {
		let [a, b] = &mut self.anti_alias;
		let low = b.lowpass(&converter.coeffs[1], a.lowpass(&converter.coeffs[0], x));
		if let Some(t) = capture {
			self.held = quantize(low + (self.last_low - low) * t, bits);
		}
		self.last_low = low;
		self.held
	}

	fn texture(
		&mut self,
		response: &Response,
		rng: &mut Rng,
		vinyl: f32,
		noise: f32,
		crackle: f32,
		chance: f32,
	) -> f32 {
		// Fixed draw count keeps the hiss and surface damage independent
		// when either control is automated or switched off.
		let white = rng.bipolar();
		let event = rng.unipolar();
		let level = rng.bipolar();
		self.noise_low += response.noise_low * (white - self.noise_low);
		let hiss = white + (2.5 * vinyl - 0.8) * self.noise_low;
		self.pop = if event < chance {
			level * level.abs()
		} else {
			flush(self.pop * response.pop_decay)
		};
		0.02 * noise * hiss + 0.12 * crackle * self.pop
	}
}

// Keep ordinary levels linear and round off exceptional transients, including
// the surface layer and positive trim. The dry path never enters this knee.
fn protect(wet: f32) -> f32 {
	let over = wet.abs() - 0.65;
	if over <= 0.0 {
		return wet;
	}
	let x = over / 0.22;
	(0.65 + 0.22 * x / (1.0 + x * x).sqrt()).copysign(wet)
}

const SEEDS: [Rng; 2] = [Rng::new(0x59d0_117b), Rng::new(0x2764_bf01)];

pub struct Vintage {
	sample_rate: f32,
	controls: [Smoother; N_PARAMS - 1],
	modes: [Smoother; 3],
	motion: Motion,
	lines: [DelayLine; 2],
	response: Response,
	converter: Converter,
	channels: [Channel; 2],
	rng: [Rng; 2],
	started: bool,
}

impl Default for Vintage {
	fn default() -> Self {
		Self::new()
	}
}

impl Vintage {
	pub fn new() -> Self {
		let mut fx = Self {
			sample_rate: 48_000.0,
			controls: [Smoother::new(0.0); N_PARAMS - 1],
			modes: [Smoother::new(0.0); 3],
			motion: Motion::default(),
			lines: Default::default(),
			response: Response::default(),
			converter: Converter::default(),
			channels: [Channel::default(); 2],
			rng: SEEDS,
			started: false,
		};
		for (i, p) in PARAMS.iter().enumerate() {
			fx.set_param(i, p.default);
		}
		fx
	}
}

impl Processor for Vintage {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		let sr = if sample_rate.is_finite() {
			sample_rate.clamp(100.0, 768_000.0)
		} else {
			48_000.0
		};
		self.sample_rate = sr;
		let max = (sr * 2.0 * (WOW_SECONDS + FLUTTER_SECONDS)).ceil() as usize + 1;
		for line in &mut self.lines {
			line.allocate(max);
		}
		for (i, s) in self.controls.iter_mut().enumerate() {
			let ms = match i + 1 {
				WOW | FLUTTER => 95.0,
				WOW_RATE | FLUTTER_RATE => 30.0,
				RATE | CUTOFF => 12.0,
				_ => 6.0,
			};
			s.prepare(sr, ms);
		}
		for s in &mut self.modes {
			s.prepare(sr, 6.0);
		}
		self.response = Response {
			head: SvfCoeffs::new(95.0, 0.5, sr),
			rumble: SvfCoeffs::new(42.0, 0.28, sr),
			presence: SvfCoeffs::new(2400.0, 0.45, sr),
			noise_low: one_pole_coeff(1000.0 / (TAU * 1300.0), sr),
			pop_decay: 1.0 - one_pole_coeff(0.32, sr),
			..Response::default()
		};
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(v) = PARAMS.get(index).and_then(|p| p.clamp(value)) else {
			return;
		};
		let set = |s: &mut Smoother, target| {
			if self.started {
				s.set_target(target);
			} else {
				s.set_immediate(target);
			}
		};
		if index == MODE {
			for (i, s) in self.modes.iter_mut().enumerate() {
				set(s, if i == v.round() as usize { 1.0 } else { 0.0 });
			}
			return;
		}
		let target = match index {
			WOW | FLUTTER | NOISE | CRACKLE | MIX => v * 0.01,
			DRIVE => db_to_gain(v) - 1.0,
			OUTPUT => db_to_gain(v),
			BITS => v.round(),
			_ => v,
		};
		set(&mut self.controls[index - 1], target);
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		_events: &[MidiEvent],
		_transport: &Transport,
	) {
		self.started |= !left.is_empty();
		let sr = self.sample_rate;
		for (l, r) in left.iter_mut().zip(right) {
			let [
				wow,
				slow,
				flutter,
				fast,
				drive,
				cutoff,
				rate,
				bits,
				noise,
				crackle,
				output,
				mix,
			] = self.controls.each_mut().map(Smoother::tick);
			let [tape, vinyl, sampler] = self.modes.each_mut().map(Smoother::tick);
			let delay = self.motion.tick(sr, wow, slow, flutter, fast);
			let capture = self.converter.tick(sr, rate);
			let response = &mut self.response;
			if response.cutoff != cutoff {
				response.cutoff = cutoff;
				response.tone = SvfCoeffs::new(cutoff, 0.3, sr);
			}
			let drive_sq = drive * drive;
			// Match the static transfer at a typical musical level (-15 dBFS).
			let compensation = (1.0 + 0.18 * 0.18 * drive_sq).sqrt();
			let chance = 48.0 * crackle / sr;
			for (ch, sample) in [l, r].into_iter().enumerate() {
				let dry = if sample.is_finite() { *sample } else { 0.0 };
				let state = &mut self.channels[ch];
				let motion = playback(&mut self.lines[ch], dry.clamp(-16.0, 16.0), delay);
				let x = state.saturate(motion, drive_sq, compensation);

				// Keep all paths warm. Changing mode, even mid-fade, never
				// restarts the head, sampler clock or any filter history.
				let reel = x + 0.12 * state.head.process(&response.head, x).band;
				let groove = state.rumble.process(&response.rumble, x).high;
				let disc = groove + 0.22 * state.presence.process(&response.presence, groove).band;
				let digital = state.sample(x, &self.converter, capture, bits);
				let layer =
					state.texture(response, &mut self.rng[ch], vinyl, noise, crackle, chance);
				let signal = tape * reel + vinyl * disc + sampler * digital + layer;
				let wet = protect(output * state.tone.lowpass(&response.tone, signal));
				*sample = if mix == 0.0 {
					dry
				} else {
					dry * (1.0 - mix) + wet * mix
				};
			}
		}
	}

	fn reset(&mut self) {
		for line in &mut self.lines {
			line.clear();
		}
		for s in self.controls.iter_mut().chain(&mut self.modes) {
			s.snap();
		}
		self.motion = Motion::default();
		self.converter = Converter::default();
		self.channels = [Channel::default(); 2];
		self.rng = SEEDS;
		self.started = false;
	}

	fn tail_seconds(&self) -> f32 {
		// Playback travel and filter decay. Optional texture runs continuously.
		0.1
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::util::gain_to_db;

	const SR: usize = 48_000;

	fn tone(hz: f64, length: usize) -> Vec<f32> {
		let step = std::f64::consts::TAU * hz / SR as f64;
		(0..length)
			.map(|i| 0.25 * (step * i as f64).sin() as f32)
			.collect()
	}

	fn bin(x: &[f32], hz: f64) -> f32 {
		let step = std::f64::consts::TAU * hz / SR as f64;
		let (mut a, mut b) = (0.0, 0.0);
		for (i, &v) in x.iter().enumerate() {
			let (s, c) = (step * i as f64).sin_cos();
			a += s * f64::from(v);
			b += c * f64::from(v);
		}
		(2.0 * a.hypot(b) / x.len() as f64) as f32
	}

	fn rms(x: &[f32]) -> f32 {
		(x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
	}

	fn render(input: &[f32], settings: &[(usize, f32)]) -> Vec<f32> {
		let mut fx = Vintage::new();
		fx.prepare(SR as f32, 127);
		for &(id, v) in settings {
			fx.set_param(id, v);
		}
		let mut left = input.to_vec();
		let mut right = [0.0; 127];
		for block in left.chunks_mut(127) {
			right[..block.len()].copy_from_slice(block);
			fx.process(block, &mut right[..block.len()], &[], &Transport::default());
			if fx.controls[NOISE - 1].target() == 0.0 && fx.controls[CRACKLE - 1].target() == 0.0 {
				assert_eq!(block, &right[..block.len()]);
			}
		}
		left
	}

	#[test]
	fn piano_patches_preserve_level_and_leave_headroom() {
		let mut keys = crate::create("electric_piano").unwrap();
		keys.set_param(keys.info().param_index("gain").unwrap(), -6.0);
		keys.prepare(SR as f32, SR / 2);
		let chord = [48, 55, 64, 67].map(|pitch| MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity: 0.85,
		});
		let mut dry = vec![0.0; SR / 2];
		let mut right = dry.clone();
		keys.process(&mut dry, &mut right, &chord, &Transport::default());
		let presets = crate::factory_presets("vintage");
		assert_eq!(presets[0].name, "Gentle Tape");
		for (i, p) in presets.iter().enumerate() {
			let settings: Vec<_> = p
				.params
				.iter()
				.map(|&(id, v)| (INFO.param_index(id).unwrap(), v))
				.collect();
			let wet = render(&dry, &settings);
			let delta = gain_to_db(rms(&wet) / rms(&dry));
			if i == 0 {
				assert_eq!(wet, render(&dry, &[]));
				assert!(delta.abs() < 0.6, "Gentle Tape {delta} dB");
			}
			assert!(delta.abs() < 3.0, "{} {delta} dB", p.name);
			assert!(wet.iter().all(|v| v.abs() < 0.8), "{}", p.name);
		}
	}

	#[test]
	fn wow_and_flutter_modulate_pitch_at_independent_speeds() {
		let input = tone(500.0, SR);
		for (wow, flutter, expected, other) in
			[(20.0, 0.0, 501.0, 508.0), (0.0, 100.0, 508.0, 501.0)]
		{
			let wet = render(
				&input,
				&[
					(WOW, wow),
					(WOW_RATE, 1.0),
					(FLUTTER, flutter),
					(FLUTTER_RATE, 8.0),
				],
			);
			let sideband = bin(&wet, expected);
			assert!(
				sideband > 0.02 && sideband > 8.0 * bin(&wet, other),
				"{expected} Hz {sideband}"
			);
		}
		let steady = render(&input, &[(WOW, 0.0), (FLUTTER, 0.0)]);
		assert!(bin(&steady, 501.0) < 1e-4 && bin(&steady, 508.0) < 1e-4);
		assert!(steady[1] > 0.0);

		// At 500 Hz one cycle takes exactly 96 samples. Measure sub-sample
		// crossing times to keep the default wobble below two cents.
		let gentle = render(&input, &[]);
		let mut previous = None;
		let mut max_cents = 0.0_f64;
		for (i, pair) in gentle[SR / 10..].windows(2).enumerate() {
			if pair[0] <= 0.0 && pair[1] > 0.0 {
				let time = i as f64 + f64::from(-pair[0] / (pair[1] - pair[0]));
				if let Some(start) = previous {
					let period: f64 = time - start;
					max_cents = max_cents.max(1200.0 * (period / 96.0).log2().abs());
				}
				previous = Some(time);
			}
		}
		assert!((0.3..2.0).contains(&max_cents), "{max_cents} cents");
	}

	#[test]
	fn analogue_modes_colour_the_spectrum_and_drive_adds_harmonics() {
		let level = |mode: f32, drive, cutoff, source, measure| {
			let input = tone(source, SR / 4);
			let wet = render(
				&input,
				&[
					(MODE, mode),
					(WOW, 0.0),
					(FLUTTER, 0.0),
					(DRIVE, drive),
					(CUTOFF, cutoff),
				],
			);
			bin(&wet[SR / 20..], measure)
		};
		let tape = level(0.0, 0.0, 16_000.0, 95.0, 95.0);
		let vinyl = level(1.0, 0.0, 16_000.0, 95.0, 95.0);
		assert!(tape > 0.27 && tape > 1.1 * vinyl);
		assert!(level(1.0, 0.0, 16_000.0, 25.0, 25.0) < 0.1);
		assert!(level(1.0, 0.0, 16_000.0, 2_400.0, 2_400.0) > 0.28);
		assert!(level(0.0, 0.0, 1_000.0, 8_000.0, 8_000.0) < 0.005);
		assert!(level(0.0, 0.0, 16_000.0, 8_000.0, 8_000.0) > 0.18);
		assert!(level(0.0, 0.0, 16_000.0, 250.0, 750.0) < 1e-5);
		assert!(level(0.0, 18.0, 16_000.0, 250.0, 750.0) > 0.02);
		// A naive shaper folds the third harmonic of 14 kHz onto 6 kHz
		// at about 0.035. Test rejection with the playback filter open.
		assert!(level(0.0, 18.0, 20_000.0, 14_000.0, 14_000.0) > 0.14);
		assert!(level(0.0, 18.0, 20_000.0, 14_000.0, 6_000.0) < 0.008);
	}

	#[test]
	fn sampler_tracks_fractional_rates_filters_foldback_and_reduces_precision() {
		let mut converter = Converter::default();
		let captures = (0..SR)
			.filter(|_| converter.tick(SR as f32, 11_025.0).is_some())
			.count();
		assert_eq!(captures, 11_025);
		let sample = |source, bits, scale| {
			let mut input = tone(source, SR / 4);
			for x in &mut input {
				*x *= scale;
			}
			let wet = render(
				&input,
				&[
					(MODE, 2.0),
					(WOW, 0.0),
					(FLUTTER, 0.0),
					(DRIVE, 0.0),
					(RATE, 12_000.0),
					(BITS, bits),
				],
			);
			bin(&wet[SR / 20..], 1_000.0)
		};
		// 11 kHz at a 12 kHz sampling rate would fold directly onto 1 kHz.
		assert!(sample(1_000.0, 16.0, 1.0) > 0.23);
		assert!(sample(11_000.0, 16.0, 1.0) < 0.003);
		assert!(sample(1_000.0, 16.0, 0.01) > 0.002);
		assert_eq!(sample(1_000.0, 8.0, 0.01), 0.0);
	}

	#[test]
	fn hiss_and_crackle_are_independent_wet_layers_and_zero_mix_is_exactly_dry() {
		let silence = vec![0.0; SR / 2];
		let hiss = render(&silence, &[(NOISE, 70.0)]);
		let pops = render(&silence, &[(CRACKLE, 70.0)]);
		let both = render(&silence, &[(NOISE, 70.0), (CRACKLE, 70.0)]);
		assert!(rms(&hiss) > 0.001 && rms(&pops) > 0.0001);
		assert!(pops.iter().filter(|x| x.abs() > 0.001).count() < SR / 20);
		for i in 0..silence.len() {
			assert!((hiss[i] + pops[i] - both[i]).abs() < 1e-6);
		}
		let mut input = tone(440.0, SR / 4);
		input[..4].copy_from_slice(&[-0.0, -1.5, 1.5, 0.0]);
		for mode in [0.0, 1.0, 2.0] {
			let run = |mix| {
				render(
					&input,
					&[
						(MODE, mode),
						(NOISE, 100.0),
						(CRACKLE, 100.0),
						(OUTPUT, 6.0),
						(MIX, mix),
					],
				)
			};
			let dry = run(0.0);
			let half = run(50.0);
			let full = run(100.0);
			for i in 0..input.len() {
				assert_eq!(dry[i].to_bits(), input[i].to_bits());
				assert_eq!(half[i], 0.5 * (dry[i] + full[i]));
			}
		}
	}

	#[test]
	fn rapid_automation_is_bounded_and_reset_clears_all_signal_history() {
		let mut fx = Vintage::new();
		fx.prepare(SR as f32, 256);
		let playing = tone(125.0, SR / 2);
		let mut previous = 0.0;
		for (i, block) in playing.as_chunks::<256>().0.iter().enumerate() {
			let mut left = *block;
			let mut right = [0.0; 256];
			fx.set_param(MODE, (i % 3) as f32);
			for index in [WOW, FLUTTER, DRIVE, CUTOFF, RATE] {
				fx.set_param(
					index,
					if i % 2 == 0 {
						PARAMS[index].min
					} else {
						PARAMS[index].max
					},
				);
			}
			fx.process(&mut left, &mut right, &[], &Transport::default());
			assert!(right.iter().all(|&x| x == 0.0));
			for x in left {
				assert!((x - previous).abs() < 0.035);
				previous = x;
			}
		}
		for mode in [0.0, 1.0, 2.0] {
			fx.reset();
			fx.set_param(MODE, mode);
			fx.set_param(OUTPUT, 6.0);
			fx.set_param(DRIVE, 0.0);
			let mut left = [f32::MAX; 256];
			left[0] = f32::NAN;
			let mut right = [f32::NEG_INFINITY; 256];
			fx.process(&mut left, &mut right, &[], &Transport::default());
			assert!(left.iter().chain(&right).all(|x| x.abs() <= 0.87));
			fx.reset();
			left.fill(0.0);
			right.fill(0.0);
			fx.process(&mut left, &mut right, &[], &Transport::default());
			assert!(left.iter().chain(&right).all(|&x| x == 0.0));
		}
	}
}
