//! `guitar_amp` models a guitar preamp, power stage and miked speaker.
//!
//! The two clipping stages run at 4× the host rate. Two cascaded half-band
//! FIRs on each side of the nonlinear section add a fixed 12 samples of
//! delay. The dry path and [`Processor::latency`] both account for it.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::biquad::{Biquad, BiquadCoeffs};
use crate::util::smoother::Smoother;
use crate::util::{TAU, db_to_gain, flush, one_pole_coeff};

const P_DRIVE: usize = 0;
const P_BASS: usize = 1;
const P_MID: usize = 2;
const P_TREBLE: usize = 3;
const P_CABINET: usize = 4;
const P_MASTER: usize = 5;
const P_MIX: usize = 6;
const N_PARAMS: usize = 7;

/// Group delay in host samples. Each 17-tap filter adds eight samples at
/// its own rate, so the two round trips add `2 × (8 / 2 + 8 / 4)`.
pub const LATENCY_SAMPLES: usize = 12;

const CONTROL_PERIOD: usize = 16;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"drive",
		"Drive",
		0.0,
		100.0,
		32.0,
		"%",
		"Gain into both tube stages. For guitar peaking near -18 dBFS try 0-20 clean, 25-40 edge of breakup, 45-65 crunch, 70-100 sustained lead.",
	),
	ParamInfo::new(
		"bass",
		"Bass",
		-12.0,
		12.0,
		0.0,
		"dB",
		"Low shelf at 180 Hz. Cut for tighter palm mutes or boost to fill out single notes.",
	),
	ParamInfo::new(
		"mid",
		"Mid",
		-12.0,
		12.0,
		0.0,
		"dB",
		"Broad bell at 800 Hz. Boost for a singing solo or cut for scooped rhythm guitar.",
	),
	ParamInfo::new(
		"treble",
		"Treble",
		-12.0,
		12.0,
		0.0,
		"dB",
		"High shelf at 2.2 kHz. Boost pick attack or soften a harsh overdrive.",
	),
	ParamInfo::new(
		"cabinet",
		"Cabinet",
		0.0,
		100.0,
		45.0,
		"%",
		"Speaker voicing from a bright open-back combo (0) to a darker closed-back stack with stronger bass resonance (100).",
	),
	ParamInfo::new(
		"master",
		"Master",
		-36.0,
		12.0,
		0.0,
		"dB",
		"Level of the amp after the speaker. Changes volume without changing distortion.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Dry/amp balance. Use 100 for electric guitar or blend in the direct signal for extra attack.",
	),
];

/// Device and automation metadata for the stereo guitar amp.
pub static INFO: DeviceInfo = DeviceInfo {
	id: "guitar_amp",
	name: "Guitar Amp",
	role: DeviceRole::Effect,
	description: "Turn a clean electric guitar or direct recording into a miked amp sound. \
		Picking harder drives the preamp into breakup, and sustained chords compress the power stage. \
		Try drive 12, cabinet 15 for clean rhythm, drive 54, mid 2, cabinet 60 for crunch, or \
		drive 85, mid 4, cabinet 80 for a lead. Place delay and reverb after the amp.",
	params: &PARAMS,
};

// Each 17-tap half-band FIR has one nonzero even tap at its centre. The
// other phase is a symmetric fractional delay. These four weights fit
// 2 sum(w[k] cos((2k+1) omega)) to 1 by least squares over 0..0.2 pi
// (the guitar passband plus margin), constrained to unity gain at DC.
#[inline]
fn midpoint(x: &[f32; 8]) -> f32 {
	0.605_584 * (x[3] + x[4]) - 0.133_787_56 * (x[2] + x[5]) + 0.032_779_228 * (x[1] + x[6])
		- 0.004_575_716 * (x[0] + x[7])
}

#[derive(Default)]
struct HalfBand {
	input: [f32; 8],
	even: [f32; 4],
	odd: [f32; 8],
}

impl HalfBand {
	#[inline]
	fn up(&mut self, x: f32) -> [f32; 2] {
		self.input.copy_within(1.., 0);
		self.input[7] = x;
		[self.input[3], midpoint(&self.input)]
	}

	#[inline]
	fn down(&mut self, [even, odd]: [f32; 2]) -> f32 {
		// The output is on the even grid. Its odd branch ends one
		// high-rate sample earlier, so read before shifting in this pair.
		let y = 0.5 * (self.even[0] + midpoint(&self.odd));
		self.even.copy_within(1.., 0);
		self.even[3] = even;
		self.odd.copy_within(1.., 0);
		self.odd[7] = odd;
		y
	}
}

// Rational tanh approximation with a flat slope and curvature at both rails.
#[inline]
fn clip(x: f32) -> f32 {
	let x = x.clamp(-3.0, 3.0);
	let xx = x * x;
	x * (27.0 + xx) / (27.0 + 9.0 * xx)
}

struct Drive {
	preamp: f32,
	power: f32,
	tighten: f32,
	trim: f32,
}

impl Drive {
	fn new(amount: f32) -> Self {
		let preamp = 1.0 + 16.0 * amount * amount;
		let power = 1.0 + 7.0 * amount * amount;
		Self {
			preamp,
			power,
			tighten: 0.68 * amount,
			// Compensate small-signal gain at the clean end, then approach
			// a fixed level as the signal starts spending time at the rails.
			trim: 0.2 + 0.87 / (preamp * power),
		}
	}
}

const N_FILTERS: usize = 10;

struct Filters {
	input_hp: BiquadCoeffs,
	input_lp: BiquadCoeffs,
	tighten: f32,
	coupling: f32,
	interstage: f32,
	attack: f32,
	release: f32,
	speaker: [BiquadCoeffs; N_FILTERS],
}

impl Filters {
	fn new(sr: f32) -> Self {
		Self {
			input_hp: BiquadCoeffs::highpass(32.0, 0.707, sr),
			input_lp: BiquadCoeffs::lowpass(7_500.0, 0.707, sr),
			tighten: one_pole_coeff(1_000.0 / (TAU * 250.0), sr),
			coupling: one_pole_coeff(1_000.0 / (TAU * 32.0), 4.0 * sr),
			interstage: one_pole_coeff(1_000.0 / (TAU * 6_500.0), 4.0 * sr),
			attack: one_pole_coeff(10.0, sr),
			release: one_pole_coeff(85.0, sr),
			speaker: [BiquadCoeffs::IDENTITY; N_FILTERS],
		}
	}

	fn voice(&mut self, sr: f32, bass: f32, mid: f32, treble: f32, cab: f32) {
		let cutoff = 5_500.0 - 1_600.0 * cab;
		self.speaker = [
			BiquadCoeffs::low_shelf(180.0, bass, sr),
			BiquadCoeffs::peaking(800.0, 0.84, mid, sr),
			BiquadCoeffs::high_shelf(2_200.0, treble, sr),
			// Cabinet resonance and low-mid dip. The high-pass also
			// removes any remaining DC from the asymmetric preamp.
			BiquadCoeffs::highpass(96.0 - 12.0 * cab, 0.82 + 0.6 * cab, sr),
			BiquadCoeffs::peaking(360.0 + 120.0 * cab, 0.9, -3.2 + 1.8 * cab, sr),
			// Cone breakup around the presence peak, then a steep top
			// rolloff so the upper harmonics don't turn into hiss.
			BiquadCoeffs::peaking(1_600.0 - 260.0 * cab, 2.4, -2.8 - 1.6 * cab, sr),
			BiquadCoeffs::peaking(3_200.0 - 1_050.0 * cab, 1.3, 4.2 - 0.6 * cab, sr),
			BiquadCoeffs::peaking(4_270.0 - 620.0 * cab, 4.0, -2.9 - 1.7 * cab, sr),
			BiquadCoeffs::lowpass(cutoff, 0.55, sr),
			BiquadCoeffs::lowpass(cutoff, 1.1, sr),
		];
	}
}

#[derive(Default)]
struct Channel {
	hp: Biquad,
	lp: Biquad,
	bass: f32,
	outer: HalfBand,
	inner: HalfBand,
	dc: f32,
	interstage: f32,
	sag: f32,
	speaker: [Biquad; N_FILTERS],
	dry: [f32; LATENCY_SAMPLES],
}

impl Channel {
	#[inline]
	fn wet(&mut self, input: f32, drive: &Drive, f: &Filters) -> f32 {
		let x = self.hp.process(&f.input_hp, input);
		let x = self.lp.process(&f.input_lp, x);
		// Ease the low strings out of the clipping stages as gain rises.
		// The bass control after clipping can restore the body of the note.
		self.bass = flush(self.bass + f.tighten * (x - self.bass));
		let mut pair = self.outer.up(x - drive.tighten * self.bass);
		for p in &mut pair {
			let mut samples = self.inner.up(*p);
			for s in &mut samples {
				// Bias the first stage for even harmonics. AC coupling
				// keeps its moving offset out of the push-pull stage.
				const BIAS: f32 = 0.14;
				let pre = clip(*s * drive.preamp + BIAS) - clip(BIAS);
				self.dc = flush(self.dc + f.coupling * (pre - self.dc));
				self.interstage =
					flush(self.interstage + f.interstage * (pre - self.dc - self.interstage));
				*s = clip(self.interstage * drive.power);
			}
			*p = self.inner.down(samples);
		}
		let y = self.outer.down(pair);
		// Power supply sag leaves the initial pick transient intact.
		let load = y.abs();
		let rate = if load > self.sag { f.attack } else { f.release };
		self.sag = flush(self.sag + rate * (load - self.sag));
		let mut out = y * (1.0 - 0.22 * self.sag) * drive.trim;
		for (state, coeffs) in self.speaker.iter_mut().zip(&f.speaker) {
			out = state.process(coeffs, out);
		}
		out
	}
}

fn domain(index: usize, value: f32) -> f32 {
	match index {
		P_MASTER => db_to_gain(value),
		P_DRIVE | P_CABINET | P_MIX => value * 0.01,
		_ => value,
	}
}

/// Stereo amp with independent signal paths, smoothed controls and fixed latency.
/// All filter histories and delay lines are stored inline.
pub struct GuitarAmp {
	sample_rate: f32,
	controls: [Smoother; N_PARAMS],
	filters: Filters,
	channel: [Channel; 2],
	dry_pos: usize,
	control_phase: usize,
}

impl Default for GuitarAmp {
	fn default() -> Self {
		Self::new()
	}
}

impl GuitarAmp {
	/// Creates the default amp. Call [`Processor::prepare`] with the host sample rate.
	pub fn new() -> Self {
		Self {
			sample_rate: 48_000.0,
			controls: std::array::from_fn(|i| Smoother::new(domain(i, PARAMS[i].default))),
			filters: Filters::new(48_000.0),
			channel: Default::default(),
			dry_pos: 0,
			control_phase: 0,
		}
	}

	fn update_voice(&mut self) {
		self.filters.voice(
			self.sample_rate,
			self.controls[P_BASS].value(),
			self.controls[P_MID].value(),
			self.controls[P_TREBLE].value(),
			self.controls[P_CABINET].value(),
		);
	}
}

impl Processor for GuitarAmp {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sample_rate = sample_rate.max(1_000.0);
		self.filters = Filters::new(self.sample_rate);
		for s in &mut self.controls {
			s.prepare(self.sample_rate, 20.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		if let Some(v) = PARAMS.get(index).and_then(|p| p.clamp(value)) {
			self.controls[index].set_target(domain(index, v));
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		_events: &[MidiEvent],
		_transport: &Transport,
	) {
		for (l, r) in left.iter_mut().zip(right) {
			// Retune moving controls on a fixed clock independent of
			// host block boundaries. Drive, master and mix glide every sample.
			if self.control_phase == 0 {
				let tone = &mut self.controls[P_BASS..=P_CABINET];
				if tone.iter().any(|s| !s.is_settled()) {
					for s in tone {
						s.advance(CONTROL_PERIOD);
					}
					self.update_voice();
				}
			}
			self.control_phase = (self.control_phase + 1) % CONTROL_PERIOD;
			let drive = Drive::new(self.controls[P_DRIVE].tick());
			let master = self.controls[P_MASTER].tick();
			let mix = self.controls[P_MIX].tick();
			for (ch, sample) in self.channel.iter_mut().zip([l, r]) {
				let dry = std::mem::replace(&mut ch.dry[self.dry_pos], *sample);
				let wet = ch.wet(*sample, &drive, &self.filters);
				*sample = (1.0 - mix) * dry + mix * master * wet;
			}
			self.dry_pos = (self.dry_pos + 1) % LATENCY_SAMPLES;
		}
	}

	fn reset(&mut self) {
		self.channel = Default::default();
		self.dry_pos = 0;
		self.control_phase = 0;
		for s in &mut self.controls {
			s.snap();
		}
		self.update_voice();
	}

	fn latency(&self) -> u32 {
		LATENCY_SAMPLES as u32
	}

	fn tail_seconds(&self) -> f32 {
		// Allow the input and interstage high-passes to decay at full drive.
		0.08 + LATENCY_SAMPLES as f32 / self.sample_rate
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f64::consts::TAU;

	const SR: f32 = 48_000.0;
	const WINDOW: usize = 4_800;

	fn render(freq: f64, peak: f32, settings: &[(usize, f32)]) -> Vec<f32> {
		let mut amp = GuitarAmp::new();
		for &(i, value) in settings {
			amp.set_param(i, value);
		}
		amp.prepare(SR, 256);
		let mut left: Vec<_> = (0..2 * WINDOW)
			.map(|n| peak * (n as f64 * TAU * freq / SR as f64).sin() as f32)
			.collect();
		for block in left.chunks_mut(256) {
			let mut right = [0.0; 256];
			amp.process(block, &mut right[..block.len()], &[], &Transport::default());
			assert!(right.iter().all(|&x| x == 0.0), "leak into silent channel");
		}
		left
	}

	// All probe frequencies have an integer number of cycles in the final 100 ms.
	fn amplitude(signal: &[f32], freq: f64) -> f64 {
		let mut re = 0.0;
		let mut im = 0.0;
		for (n, &y) in signal[WINDOW..].iter().enumerate() {
			let (s, c) = (n as f64 * TAU * freq / SR as f64).sin_cos();
			re += c * y as f64;
			im += s * y as f64;
		}
		2.0 * re.hypot(im) / WINDOW as f64
	}

	#[test]
	fn drive_adds_harmonics_but_cleans_up_with_a_lighter_pick() {
		let third = |drive, peak| {
			let y = render(220.0, peak, &[(P_DRIVE, drive)]);
			let fundamental = amplitude(&y, 220.0);
			assert!((0.035..0.3).contains(&fundamental));
			assert!(y.iter().all(|v| v.abs() < 0.5));
			assert!(amplitude(&y, 0.0) < 1e-4);
			amplitude(&y, 660.0) / fundamental
		};
		let clean = third(12.0, 0.125);
		let edge = third(32.0, 0.125);
		let crunch = third(54.0, 0.125);
		let lead = third(90.0, 0.125);
		assert!(clean < 0.01 && edge > 3.0 * clean);
		assert!(crunch > 4.0 * edge && lead > 1.5 * crunch);
		assert!(third(54.0, 0.025) < 0.25 * crunch);
	}

	#[test]
	fn tone_stack_and_cabinet_shape_their_intended_bands() {
		let level = |freq, param, value| {
			let y = render(freq, 0.05, &[(P_DRIVE, 0.0), (param, value)]);
			amplitude(&y, freq)
		};
		for (param, freq) in [(P_BASS, 90.0), (P_MID, 800.0), (P_TREBLE, 4_000.0)] {
			assert!(level(freq, param, 6.0) > 3.0 * level(freq, param, -6.0));
		}
		let open = |freq| level(freq, P_CABINET, 0.0);
		let closed = |freq| level(freq, P_CABINET, 100.0);
		assert!(closed(90.0) > 1.6 * open(90.0));
		assert!(open(5_000.0) > 2.0 * closed(5_000.0));
		assert!(open(10_000.0) < 0.03 * open(800.0));
	}

	#[test]
	fn oversampling_rejects_foldback_and_matches_reported_latency() {
		// At 1x the ninth harmonic of 5170 Hz would fold down to 1470 Hz.
		let y = render(5_170.0, 0.125, &[(P_DRIVE, 90.0)]);
		assert!(amplitude(&y, 1_470.0) < 0.001 * amplitude(&y, 5_170.0));

		// Bypass just the nonlinear stages to check the FIR group delay.
		let mut outer = HalfBand::default();
		let mut inner = HalfBand::default();
		let delay = GuitarAmp::new().latency() as usize;
		let impulse: Vec<_> = (0..=2 * delay)
			.map(|i| {
				let mut pair = outer.up(if i == 0 { 1.0 } else { 0.0 });
				for v in &mut pair {
					let samples = inner.up(*v);
					*v = inner.down(samples);
				}
				outer.down(pair)
			})
			.collect();
		assert!(impulse[delay] > 0.5);
		assert!((impulse.iter().sum::<f32>() - 1.0).abs() < 1e-5);
		for (&a, &b) in impulse.iter().zip(impulse.iter().rev()) {
			assert!((a - b).abs() < 1e-6);
		}
	}

	#[test]
	fn master_only_scales_the_wet_part_of_the_aligned_mix() {
		let wet = render(440.0, 0.125, &[]);
		let dry = render(440.0, 0.125, &[(P_MIX, 0.0), (P_MASTER, 12.0)]);
		let mixed = render(440.0, 0.125, &[(P_MIX, 25.0), (P_MASTER, -6.0)]);
		for i in 0..wet.len() {
			let n = i.saturating_sub(LATENCY_SAMPLES);
			let input = 0.125 * (n as f64 * TAU * 440.0 / SR as f64).sin() as f32;
			assert_eq!(dry[i], input);
			let expected = 0.75 * input + 0.25 * db_to_gain(-6.0) * wet[i];
			assert!((mixed[i] - expected).abs() < 1e-6);
		}
	}

	#[test]
	fn automation_is_smooth_across_block_sizes_and_reset_clears_history() {
		let sweep = |block| {
			let mut amp = GuitarAmp::new();
			amp.prepare(SR, block);
			let mut x: Vec<_> = (0..WINDOW)
				.map(|i| 0.125 * (0.03 * i as f32).sin())
				.collect();
			let mut right = vec![0.0; block];
			let (start, rest) = x.split_at_mut(513);
			for (samples, change) in [(start, false), (rest, true)] {
				if change {
					let targets = [100.0, -12.0, 12.0, -12.0, 100.0, -36.0, 50.0];
					for (i, value) in targets.into_iter().enumerate() {
						amp.set_param(i, value);
					}
				}
				for chunk in samples.chunks_mut(block) {
					let r = &mut right[..chunk.len()];
					r.copy_from_slice(chunk);
					amp.process(chunk, r, &[], &Transport::default());
					assert_eq!(chunk, r);
				}
			}
			assert!((x[513] - x[512]).abs() < 0.02);
			amp.reset();
			let mut silent = vec![0.0; block];
			right.fill(0.0);
			amp.process(&mut silent, &mut right, &[], &Transport::default());
			assert!(silent.iter().all(|&v| v == 0.0));
			x
		};
		assert_eq!(sweep(1), sweep(127));
	}

	#[test]
	fn high_gain_decays_within_the_reported_tail_at_different_sample_rates() {
		let mut amp = GuitarAmp::new();
		amp.set_param(P_DRIVE, 100.0);
		for sr in [44_100.0, 96_000.0, 192_000.0] {
			amp.prepare(sr, sr as usize);
			let end = (0.1 * sr) as usize;
			let after = end + (sr * amp.tail_seconds()).ceil() as usize;
			let mut left = vec![0.0; after + 512];
			for (i, x) in left[..end].iter_mut().enumerate() {
				*x = (160.0 * TAU * i as f64 / sr as f64).sin() as f32;
			}
			let mut right = left.clone();
			amp.process(&mut left, &mut right, &[], &Transport::default());
			assert!(left.iter().all(|v| v.abs() < 1.0));
			assert!(left[after..].iter().all(|v| v.abs() < 1e-4));
		}
	}
}
