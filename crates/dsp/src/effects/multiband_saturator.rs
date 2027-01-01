//! Three independent soft shapers. Only the nonlinear changes are mixed
//! into the dry path, so at zero drive the crossovers introduce no phase shift.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{ParamValues, db_to_gain};

const LOW: usize = 0;
const MID: usize = 1;
const HIGH: usize = 2;
const LOW_FREQ: usize = 3;
const HIGH_FREQ: usize = 4;
const OUTPUT: usize = 5;
const MIX: usize = 6;
const N_PARAMS: usize = 7;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"low_drive",
		"Low Drive",
		0.0,
		36.0,
		0.0,
		"dB",
		"Drive below the lower split. Leave at zero for clean bass.",
	),
	ParamInfo::new(
		"mid_drive",
		"Mid Drive",
		0.0,
		36.0,
		0.0,
		"dB",
		"Drive between the splits. Raise to bring out the body of a sound.",
	),
	ParamInfo::new(
		"high_drive",
		"High Drive",
		0.0,
		36.0,
		0.0,
		"dB",
		"Drive above the upper split. Raise for more texture on bright attacks.",
	),
	ParamInfo::new(
		"low_freq",
		"Low Crossover",
		40.0,
		800.0,
		200.0,
		"Hz",
		"Corner frequency of the low band.",
	),
	ParamInfo::new(
		"high_freq",
		"High Crossover",
		1000.0,
		12000.0,
		3000.0,
		"Hz",
		"Corner frequency of the high band, limited to 45% of the sample rate.",
	),
	ParamInfo::new(
		"output",
		"Output",
		-24.0,
		12.0,
		0.0,
		"dB",
		"Trim after blending. Match the bypass level when comparing settings.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Amount of saturated signal in the blend. Zero keeps the dry signal.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "multiband_saturator",
	name: "Multiband Saturator",
	role: DeviceRole::Effect,
	description: "Shape bass, mids and treble independently with two adjustable crossovers. \
		Zero drive leaves a band clean. Start with one band and check the blend at matched loudness.",
	params: &PARAMS,
};

#[derive(Default, Clone, Copy)]
struct Channel {
	lower: Svf,
	middle: Svf,
	upper: Svf,
	previous: [f32; 3],
}

impl Channel {
	fn distortion(&mut self, input: f32, split: &[SvfCoeffs; 2], drive: [f32; 3]) -> f32 {
		let lower = self.lower.process(&split[0], input);
		let mid = self.middle.lowpass(&split[1], lower.high);
		let high = self.upper.process(&split[1], input).high;
		let bands = [lower.low, mid, high];
		let mut delta = 0.0;
		for ((x, prev), gain) in bands.into_iter().zip(&mut self.previous).zip(drive) {
			// First-order antiderivative antialiasing of the nonlinear change
			// alone. For x * sqrt(gain) / sqrt(1 + (k*x)^2), rationalizing
			// the divided difference avoids division by x - prev, even at DC.
			// Subtract the matching linear midpoint to leave dry audio intact.
			if gain > 1.0 {
				let k = gain - 1.0;
				let norm = |s: f32| (1.0 + (k * s).powi(2)).sqrt();
				delta += (x + *prev) * (gain.sqrt() / (norm(x) + norm(*prev)) - 0.5);
			}
			*prev = x;
		}
		delta
	}
}

pub struct MultibandSaturator {
	params: ParamValues<N_PARAMS>,
	sample_rate: f32,
	channels: [Channel; 2],
	split: [SvfCoeffs; 2],
	controls: [Smoother; N_PARAMS],
}

impl Default for MultibandSaturator {
	fn default() -> Self {
		Self::new()
	}
}

fn control(index: usize, value: f32) -> f32 {
	match index {
		LOW | MID | HIGH | OUTPUT => db_to_gain(value),
		MIX => value * 0.01,
		_ => value,
	}
}

impl MultibandSaturator {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		let mut effect = Self {
			controls: std::array::from_fn(|i| Smoother::new(control(i, params.get(i)))),
			params,
			sample_rate: 48_000.0,
			channels: [Channel::default(); 2],
			split: [SvfCoeffs::default(); 2],
		};
		effect.update_split();
		effect
	}

	fn update_split(&mut self) {
		// SvfCoeffs maps resonance to 1/Q = 2 - 1.9 * resonance.
		const RESONANCE: f32 = (2.0 - std::f32::consts::SQRT_2) / 1.9;
		let high = self.controls[HIGH_FREQ]
			.value()
			.min(self.sample_rate * 0.45);
		let low = self.controls[LOW_FREQ].value().min(high * 0.8);
		self.split = [low, high].map(|f| SvfCoeffs::new(f, RESONANCE, self.sample_rate));
	}
}

impl Processor for MultibandSaturator {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sample_rate = sample_rate.max(100.0);
		for s in &mut self.controls {
			s.prepare(self.sample_rate, 15.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		if let Some(v) = self.params.set(&INFO, index, value) {
			self.controls[index].set_target(control(index, v));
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
			if !self.controls[LOW_FREQ].is_settled() || !self.controls[HIGH_FREQ].is_settled() {
				self.controls[LOW_FREQ].tick();
				self.controls[HIGH_FREQ].tick();
				self.update_split();
			}
			let drive = [LOW, MID, HIGH].map(|i| self.controls[i].tick());
			let mix = self.controls[MIX].tick();
			let output = self.controls[OUTPUT].tick();
			for (ch, sample) in self.channels.iter_mut().zip([l, r]) {
				let dry = if sample.is_finite() { *sample } else { 0.0 };
				let delta = ch.distortion(dry, &self.split, drive);
				*sample = (dry + mix * delta) * output;
			}
		}
	}

	fn reset(&mut self) {
		self.channels = [Channel::default(); 2];
		for s in &mut self.controls {
			s.snap();
		}
		self.update_split();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f64::consts::TAU;

	const SR: f32 = 48_000.0;
	const WINDOW: usize = 4800;

	fn tone(hz: f64, i: usize) -> f32 {
		(0.24 * (TAU * hz * i as f64 / SR as f64).sin()) as f32
	}

	// Integer periods in the last 100 ms. Use both quadratures to catch
	// phase movement in the undriven band as well as a change of level.
	fn bin(x: &[f32], hz: f64) -> (f64, f64) {
		let (mut a, mut b) = (0.0, 0.0);
		for (i, &v) in x[WINDOW..].iter().enumerate() {
			let (s, c) = (TAU * hz * i as f64 / SR as f64).sin_cos();
			a += v as f64 * s;
			b += v as f64 * c;
		}
		(a * 2.0 / WINDOW as f64, b * 2.0 / WINDOW as f64)
	}

	#[test]
	fn neutral_reconstruction_and_dry_mix_are_sample_exact() {
		let mut fx = MultibandSaturator::new();
		fx.prepare(SR, 512);
		for dry_only in [false, true] {
			if dry_only {
				fx.set_param(MIX, 0.0);
				for i in [LOW, MID, HIGH] {
					fx.set_param(i, 24.0);
				}
				fx.reset();
			}
			fx.set_param(LOW_FREQ, 700.0);
			fx.set_param(HIGH_FREQ, 1100.0);
			let mut left: [f32; 512] = std::array::from_fn(|i| tone(80.0, i) + tone(5500.0, i));
			let mut right = [0.0; 512];
			right[0] = 1.0;
			let original = (left, right);
			fx.process(&mut left, &mut right, &[], &Transport::default());
			assert_eq!((left, right), original);
		}
	}

	#[test]
	fn driving_one_band_generates_harmonics_and_preserves_a_distant_tone() {
		for (band, target, clean) in [
			(HIGH, 5100.0, 70.0),
			(LOW, 70.0, 5100.0),
			(MID, 810.0, 30.0),
		] {
			let mut fx = MultibandSaturator::new();
			fx.set_param(band, 18.0);
			fx.prepare(SR, 127);
			let mut left: Vec<_> = (0..2 * WINDOW)
				.map(|i| tone(target, i) + tone(clean, i))
				.collect();
			let mut right = vec![0.0; left.len()];
			for (l, r) in left.chunks_mut(127).zip(right.chunks_mut(127)) {
				fx.process(l, r, &[], &Transport::default());
			}
			assert!(right.iter().all(|&s| s == 0.0));
			let (a, b) = bin(&left, target * 3.0);
			assert!(a.hypot(b) > 0.005, "missing third harmonic in band {band}");
			let (a, b) = bin(&left, clean);
			assert!(
				(a - 0.24).hypot(b) < 0.003,
				"unexpected change in band {band}: {a}, {b}"
			);
		}
	}

	#[test]
	fn crossover_moves_the_saturation_and_reset_clears_filter_memory() {
		let mut fx = MultibandSaturator::new();
		fx.prepare(SR, 512);
		fx.set_param(HIGH, 18.0);
		let mut levels = Vec::new();
		for cutoff in [1000.0, 12000.0] {
			fx.set_param(HIGH_FREQ, cutoff);
			fx.reset();
			let mut left: Vec<_> = (0..2 * WINDOW).map(|i| tone(3000.0, i)).collect();
			let mut right = vec![0.0; left.len()];
			for (l, r) in left.chunks_mut(512).zip(right.chunks_mut(512)) {
				fx.process(l, r, &[], &Transport::default());
			}
			let (a, b) = bin(&left, 9000.0);
			levels.push(a.hypot(b));
		}
		assert!(levels[0] > 50.0 * levels[1], "{levels:?}");
		fx.reset();
		let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
		fx.process(&mut l, &mut r, &[], &Transport::default());
		assert_eq!(l, [0.0; 256]);
	}
}
