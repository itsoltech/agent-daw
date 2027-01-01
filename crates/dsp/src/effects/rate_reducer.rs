//! Stereo sample-and-hold at an independent fractional rate. No bit quantization.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::ParamValues;
use crate::util::biquad::BUTTERWORTH_Q;
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};

const RATE: usize = 0;
const FILTER: usize = 1;
const MIX: usize = 2;
const N_PARAMS: usize = 3;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"rate",
		"Sample rate",
		100.0,
		192_000.0,
		12_000.0,
		"Hz",
		"Effective sampling frequency of this insert. At or above the project rate the audio passes unchanged.",
	),
	ParamInfo::new(
		"filter",
		"Pre-filter",
		0.0,
		1.0,
		1.0,
		"",
		"1 applies a low-pass filter before sampling to reduce foldover. Use 0 for raw aliasing.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Blend the held samples with unprocessed audio. Set to 0 for dry.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "rate_reducer",
	name: "Rate Reducer",
	role: DeviceRole::Effect,
	description: "Reduce the sampling rate of a track with a shared stereo clock. Keeps the project rate and floating-point precision unchanged. Compare filtered and unfiltered drum loops at the same rate to hear the effect of aliasing.",
	params: &PARAMS,
};

pub struct RateReducer {
	params: ParamValues<N_PARAMS>,
	sample_rate: f32,
	rate: Smoother,
	filter: Smoother,
	mix: Smoother,
	phase: f64,
	held: [f32; 2],
	filters: [[Svf; 2]; 2],
	coeffs: [SvfCoeffs; 2],
	filter_rate: f32,
}

impl Default for RateReducer {
	fn default() -> Self {
		Self::new()
	}
}

impl RateReducer {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		Self {
			rate: Smoother::new(params.get(RATE)),
			filter: Smoother::new(params.get(FILTER)),
			mix: Smoother::new(params.get(MIX) * 0.01),
			params,
			sample_rate: 48_000.0,
			phase: 48_000.0,
			held: [0.0; 2],
			filters: [[Svf::default(); 2]; 2],
			coeffs: [SvfCoeffs::default(); 2],
			filter_rate: 0.0,
		}
	}

	fn tune_filter(&mut self, rate: f32) {
		if rate != self.filter_rate {
			// Fourth-order low-pass at 80% of the reduced Nyquist frequency.
			// In the state variable filter 1/Q = 2 - 1.9 * resonance.
			for (c, &q) in self.coeffs.iter_mut().zip(BUTTERWORTH_Q[1]) {
				*c = SvfCoeffs::new(0.4 * rate, (2.0 - 1.0 / q) / 1.9, self.sample_rate);
			}
			self.filter_rate = rate;
		}
	}
}

impl Processor for RateReducer {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sample_rate = sample_rate.max(100.0);
		self.rate
			.set_immediate(self.params.get(RATE).min(self.sample_rate));
		for s in [&mut self.rate, &mut self.filter, &mut self.mix] {
			s.prepare(self.sample_rate, 5.0);
		}
		self.filter_rate = 0.0;
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		match index {
			RATE => self.rate.set_target(v.min(self.sample_rate)),
			FILTER => self.filter.set_target(v.round()),
			MIX => self.mix.set_target(v * 0.01),
			_ => {}
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		_events: &[MidiEvent],
		_transport: &Transport,
	) {
		let period = f64::from(self.sample_rate);
		for (l, r) in left.iter_mut().zip(right.iter_mut()) {
			let rate = self.rate.tick();
			self.tune_filter(rate);
			// Fade out filtering close to unity rate so the top of a sweep
			// reaches a transparent pass-through without a hard switch.
			let filter =
				self.filter.tick() * ((self.sample_rate - rate) * 10.0 / self.sample_rate).min(1.0);
			let mix = self.mix.tick();
			// Phase is in Hz relative to the project clock. Adding the target
			// rate avoids fractional-period rounding and keeps both sides locked.
			let sample = self.phase >= period;
			if sample {
				self.phase -= period;
			}
			self.phase += f64::from(rate);
			for (ch, x) in [l, r].into_iter().enumerate() {
				let [a, b] = &mut self.filters[ch];
				let low = b.lowpass(&self.coeffs[1], a.lowpass(&self.coeffs[0], *x));
				if sample {
					self.held[ch] = *x * (1.0 - filter) + low * filter;
				}
				if rate < self.sample_rate && mix > 0.0 {
					*x = *x * (1.0 - mix) + self.held[ch] * mix;
				}
			}
		}
	}

	fn reset(&mut self) {
		self.phase = f64::from(self.sample_rate);
		self.held = [0.0; 2];
		self.filters = [[Svf::default(); 2]; 2];
		self.rate.snap();
		self.filter.snap();
		self.mix.snap();
	}

	fn tail_seconds(&self) -> f32 {
		// Covers the longest hold plus filter decay at the minimum rate.
		0.15
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::util::TAU;

	const SR: usize = 48_000;

	fn render(input: &[f32], rate: f32, filtered: bool, block: usize) -> Vec<f32> {
		let mut processor = RateReducer::new();
		processor.set_param(RATE, rate);
		processor.set_param(FILTER, if filtered { 1.0 } else { 0.0 });
		processor.prepare(SR as f32, block);
		let mut l = input.to_vec();
		let mut r: Vec<_> = input.iter().map(|&x| -x * 0.5).collect();
		for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
			processor.process(a, b, &[], &Transport::default());
		}
		assert!(l.iter().zip(&r).all(|(&x, &y)| (y + x * 0.5).abs() < 1e-6));
		l
	}

	#[test]
	fn held_samples_keep_full_float_precision_and_the_project_frame_count() {
		let input: Vec<_> = (0..SR).map(|i| (i as f32 + 0.125) / SR as f32).collect();
		let wet = render(&input, 12_000.0, false, 73);
		assert_eq!(wet.len(), input.len());
		for (i, &sample) in wet.iter().enumerate() {
			assert_eq!(sample, input[i - i % 4]);
		}
		// A noninteger period must alternate hold lengths without
		// accumulating a timing error or restarting at a block boundary.
		let odd = render(&input, 11_025.0, false, 293);
		assert_eq!(odd, render(&input, 11_025.0, false, 64));
		assert_eq!(
			odd.windows(2).filter(|pair| pair[0] != pair[1]).count() + 1,
			11_025
		);
		assert_eq!(input, render(&input, 96_000.0, true, 211));
	}

	#[test]
	fn reset_discards_old_samples_and_retunes_for_the_new_project_rate() {
		let mut p = RateReducer::new();
		p.set_param(RATE, 48_000.0);
		let dry = [0.71, 0.32, 0.0, -0.5];
		let mut left = dry;
		let mut right = dry;
		p.prepare(44_100.0, dry.len());
		p.process(&mut left, &mut right, &[], &Transport::default());
		assert_eq!(left, dry);
		p.prepare(96_000.0, dry.len());
		p.process(&mut left, &mut right, &[], &Transport::default());
		assert_ne!(left, dry);
		p.set_param(FILTER, 0.0);
		p.reset();
		left = dry;
		right.fill(0.0);
		p.process(&mut left, &mut right, &[], &Transport::default());
		assert_eq!(left, [0.71, 0.71, 0.0, 0.0]);
		assert_eq!(right, [0.0; 4]);
	}

	#[test]
	fn pre_filter_rejects_an_alias_but_keeps_an_in_band_tone() {
		// At a 12 kHz sampling clock, 11 kHz folds onto the same 1 kHz
		// component as the passband tone. Measure the held output there.
		let amplitude = |frequency: f32, filtered: bool| {
			let input: Vec<_> = (0..SR)
				.map(|i| (TAU * frequency * (i % 48) as f32 / SR as f32).sin() * 0.5)
				.collect();
			let wet = render(&input, 12_000.0, filtered, 127);
			let mut c = 0.0;
			let mut s = 0.0;
			for (i, x) in wet[SR / 2..].iter().enumerate() {
				let phase = TAU * (i % 48) as f32 / 48.0;
				c += x * phase.cos();
				s += x * phase.sin();
			}
			c.hypot(s) * 4.0 / SR as f32
		};
		let raw = amplitude(11_000.0, false);
		assert!(raw > 0.45);
		assert!(amplitude(11_000.0, true) < raw * 0.05);
		assert!(amplitude(1_000.0, true) > 0.45);
	}
}
