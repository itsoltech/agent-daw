//! Coefficients and matching editor responses for the five Poly Synth filters.

use crate::util::svf::{Svf, SvfCoeffs, SvfOutput, SvfOutputs, svf_magnitude_db};
use crate::util::{flush, gain_to_db};

#[derive(Clone, Copy)]
pub(super) enum Mode {
	Classic(SvfOutput),
	Formant,
	Comb,
}

impl Mode {
	pub(super) fn from_index(index: usize) -> Self {
		match index {
			1 => Self::Classic(SvfOutput::High),
			2 => Self::Classic(SvfOutput::Band),
			3 => Self::Formant,
			4 => Self::Comb,
			_ => Self::Classic(SvfOutput::Low),
		}
	}
}

/// Static magnitude response of the original low-pass filter, in dB.
pub fn poly_synth_filter_response_db(
	cutoff_hz: f32,
	resonance: f32,
	slope_24: bool,
	sample_rate: f32,
	freq_hz: f32,
) -> f32 {
	poly_synth_filter_mode_response_db(0, cutoff_hz, resonance, slope_24, sample_rate, freq_hz)
}

/// Static filter response in dB for the plain `filter_mode` index. Applies
/// the same output, cascade and resonance trim as a voice, without modulation.
pub fn poly_synth_filter_mode_response_db(
	mode: usize,
	cutoff_hz: f32,
	resonance: f32,
	slope_24: bool,
	sample_rate: f32,
	freq_hz: f32,
) -> f32 {
	let sample_rate = sample_rate.max(32.0);
	let res = (resonance * 0.01).clamp(0.0, 1.0);
	let output = match Mode::from_index(mode) {
		Mode::Classic(output) => output,
		Mode::Formant => {
			return Formant::new(cutoff_hz, res, sample_rate).response_db(
				freq_hz,
				sample_rate,
				slope_24,
			);
		}
		Mode::Comb => {
			return CombParams::new(cutoff_hz, res, sample_rate).response_db(
				freq_hz,
				sample_rate,
				slope_24,
			);
		}
	};
	let coeffs = SvfCoeffs::new(cutoff_hz, res, sample_rate);
	let mut db = svf_magnitude_db(&coeffs, output, freq_hz, sample_rate);
	if slope_24 {
		let flat = SvfCoeffs::new(cutoff_hz, 0.3, sample_rate);
		db += svf_magnitude_db(&flat, output, freq_hz, sample_rate);
	}
	db + gain_to_db(1.0 - 0.45 * res)
}

/// Three parallel vocal bands. The middle band follows the cutoff, with
/// lower and upper peaks around it (e.g. 550, 1100 and 2530 Hz).
#[derive(Debug, Clone, Copy, Default)]
struct Formant {
	coeffs: [SvfCoeffs; 3],
	centers: [f32; 3],
	k: f32,
}

impl Formant {
	const WEIGHTS: [f32; 3] = [0.85, 0.65, 0.42];

	fn new(cutoff: f32, res: f32, sr: f32) -> Self {
		// Preserve the ratios at the top of the keyboard.
		let mid = cutoff.max(20.0).min(sr * 0.45 / 2.3);
		let centers = [mid * 0.5, mid, mid * 2.3].map(|f| f.clamp(10.0, sr * 0.45));
		let q = 0.78 + 0.22 * res;
		Self {
			coeffs: centers.map(|f| SvfCoeffs::new(f, q, sr)),
			centers,
			// The SVF's band peak is 1/k. Normalize before summing so
			// resonance controls the width without a large gain boost.
			k: 2.0 - 1.9 * q,
		}
	}

	fn response_db(self, freq: f32, sr: f32, cascade: bool) -> f32 {
		// The parallel bands must sum with phase. Each normalized TPT band
		// has response j*k*x / (1 - x^2 + j*k*x), x = prewarped frequency ratio.
		let prewarp = |f| (std::f64::consts::PI * f64::from(f) / f64::from(sr)).tan();
		let w = prewarp(freq);
		let (mut re, mut im) = (0.0, 0.0);
		for (center, weight) in self.centers.into_iter().zip(Self::WEIGHTS) {
			let x = w / prewarp(center);
			let a = 1.0 - x * x;
			let b = f64::from(self.k) * x;
			let d = a * a + b * b;
			let (r, i) = (b * b / d, a * b / d);
			let (r, i) = if cascade {
				(r * r - i * i, 2.0 * r * i)
			} else {
				(r, i)
			};
			re += f64::from(weight) * r;
			im += f64::from(weight) * i;
		}
		gain_to_db(re.hypot(im) as f32)
	}

	#[inline]
	fn process(&self, bands: &mut [[Svf; 2]; 3], cascade: bool, input: f32) -> f32 {
		let mut sum = 0.0;
		for ((stages, coeffs), weight) in bands.iter_mut().zip(&self.coeffs).zip(Self::WEIGHTS) {
			let mut y = stages[0].process(coeffs, input).band * self.k;
			if cascade {
				y = stages[1].process(coeffs, y).band * self.k;
			}
			sum += weight * y;
		}
		sum
	}
}

#[derive(Debug, Clone, Copy, Default)]
struct CombParams {
	delay: f32,
	feedback: f32,
}

impl CombParams {
	fn new(cutoff: f32, res: f32, sr: f32) -> Self {
		Self {
			delay: sr / cutoff.max(20.0).min(sr * 0.45),
			feedback: 0.28 + 0.60 * res,
		}
	}

	fn response_db(self, freq: f32, sr: f32, cascade: bool) -> f32 {
		// H(z) = (1 - g) / (1 - g D(z)), with exactly the same fractional
		// interpolation between the two adjacent delay taps as in process().
		let w = std::f64::consts::TAU * f64::from(freq) / f64::from(sr);
		let d = f64::from(self.delay.floor());
		let t = f64::from(self.delay.fract());
		let (i0, r0) = (w * d).sin_cos();
		let (i1, r1) = (w * (d + 1.0)).sin_cos();
		let g = f64::from(self.feedback);
		let re = 1.0 - g * (r0 + t * (r1 - r0));
		let im = g * (i0 + t * (i1 - i0));
		let db = gain_to_db(((1.0 - g) / re.hypot(im)) as f32);
		if cascade { 2.0 * db } else { db }
	}
}

type Stereo = [f32; 2];

/// Both stereo stages share a write head and fractional delay. A valid
/// history count makes each note reset constant time even at 192 kHz.
#[derive(Debug, Clone, Default)]
struct Comb {
	line: Vec<[Stereo; 2]>,
	write: usize,
	filled: usize,
	delay: f32,
	step: f32,
	feedback: f32,
}

impl Comb {
	fn prepare(&mut self, sr: f32) {
		let longest = CombParams::new(20.0, 0.0, sr).delay.ceil() as usize;
		self.line.resize(longest + 2, [[0.0; 2]; 2]);
		self.reset();
	}

	fn reset(&mut self) {
		self.write = 0;
		self.filled = 0;
	}

	fn tune(&mut self, p: CombParams) {
		if self.filled == 0 {
			self.delay = p.delay;
		}
		self.step = (p.delay - self.delay) / super::CONTROL_RATE as f32;
		self.feedback = p.feedback;
	}

	#[inline]
	fn tap(&self, samples: usize) -> [Stereo; 2] {
		if samples > self.filled {
			return [[0.0; 2]; 2];
		}
		let idx = if samples > self.write {
			self.line.len() + self.write - samples
		} else {
			self.write - samples
		};
		self.line[idx]
	}

	#[inline]
	fn process(&mut self, cascade: bool, mut x: Stereo) -> Stereo {
		if self.line.is_empty() {
			return x;
		}
		self.delay += self.step;
		let d = self.delay as usize;
		let t = self.delay - d as f32;
		let a = self.tap(d);
		let b = self.tap(d + 1);
		// Linear interpolation and a convex input/feedback mix bound
		// every stage by the input peak, including during delay sweeps.
		for stage in 0..=usize::from(cascade) {
			for (ch, sample) in x.iter_mut().enumerate() {
				let delayed = a[stage][ch] + t * (b[stage][ch] - a[stage][ch]);
				*sample = flush(*sample * (1.0 - self.feedback) + delayed * self.feedback);
			}
			self.line[self.write][stage] = x;
		}
		self.write += 1;
		if self.write == self.line.len() {
			self.write = 0;
		}
		self.filled = (self.filled + 1).min(self.line.len());
		x
	}
}

#[derive(Debug, Clone, Default)]
pub(super) struct Filter {
	// All SVF modes use at most two stages per band per channel.
	bands: [[[Svf; 2]; 3]; 2],
	coeffs: SvfCoeffs,
	flat: SvfCoeffs,
	res_comp: f32,
	formant: Formant,
	comb: Comb,
}

impl Filter {
	pub(super) fn prepare(&mut self, sr: f32) {
		self.comb.prepare(sr);
	}

	pub(super) fn reset(&mut self) {
		self.bands = Default::default();
		self.comb.reset();
	}

	pub(super) fn tune(&mut self, mode: Mode, cutoff: f32, res: f32, cascade: bool, sr: f32) {
		match mode {
			Mode::Classic(_) => {
				self.coeffs = SvfCoeffs::new(cutoff, res, sr);
				if cascade {
					self.flat = SvfCoeffs::new(cutoff, 0.3, sr);
				}
				self.res_comp = 1.0 - 0.45 * res;
			}
			Mode::Formant => self.formant = Formant::new(cutoff, res, sr),
			Mode::Comb => self.comb.tune(CombParams::new(cutoff, res, sr)),
		}
	}

	#[inline]
	pub(super) fn process(&mut self, mode: Mode, cascade: bool, input: Stereo) -> Stereo {
		match mode {
			Mode::Classic(output) => {
				let select = |out: SvfOutputs| match output {
					SvfOutput::Low => out.low,
					SvfOutput::High => out.high,
					SvfOutput::Band => out.band,
				};
				let filter = |stages: &mut [Svf; 2], x: f32| {
					let mut y = x * self.res_comp;
					if cascade {
						y = select(stages[1].process(&self.flat, y));
					}
					select(stages[0].process(&self.coeffs, y))
				};
				[
					filter(&mut self.bands[0][0], input[0]),
					filter(&mut self.bands[1][0], input[1]),
				]
			}
			Mode::Formant => [
				self.formant.process(&mut self.bands[0], cascade, input[0]),
				self.formant.process(&mut self.bands[1], cascade, input[1]),
			],
			Mode::Comb => self.comb.process(cascade, input),
		}
	}
}
