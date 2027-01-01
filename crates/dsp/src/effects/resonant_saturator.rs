//! Tuned, damped feedback entirely inside a stereo soft clipper.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::delay_line::DelayLine;
use crate::util::smoother::Smoother;
use crate::util::{ParamValues, db_to_gain, flush};

const DRIVE: usize = 0;
const FREQUENCY: usize = 1;
const FEEDBACK: usize = 2;
const OUTPUT: usize = 3;
const MIX: usize = 4;
const N_PARAMS: usize = 5;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"drive",
		"Drive",
		0.0,
		36.0,
		0.0,
		"dB",
		"Input gain before the feedback sum. Higher levels soften the initial attack.",
	),
	ParamInfo::new(
		"frequency",
		"Frequency",
		30.0,
		8000.0,
		220.0,
		"Hz",
		"Fundamental of the feedback comb. Limited to a quarter of the sample rate.",
	),
	ParamInfo::new(
		"feedback",
		"Feedback",
		0.0,
		96.0,
		0.0,
		"%",
		"Fraction of the damped signal returned each cycle. Raise slowly. Zero clears the loop immediately.",
	),
	ParamInfo::new(
		"output",
		"Output",
		-36.0,
		0.0,
		0.0,
		"dB",
		"Post-blend attenuation. The fully wet signal is bounded to unity before this trim.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Blend the saturated signal and its ringing tail with the original input.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "resonant_saturator",
	name: "Resonant Saturator",
	role: DeviceRole::Effect,
	description: "Tune a short internal feedback loop for pitched ringing on drums and transitions. \
		Start with feedback at zero, then raise it gradually and check the tail in the gaps. \
		The drive control affects only new input, so it cannot increase loop gain.",
	params: &PARAMS,
};

pub struct ResonantSaturator {
	params: ParamValues<N_PARAMS>,
	sample_rate: f32,
	lines: [DelayLine; 2],
	drive: Smoother,
	frequency: Smoother,
	feedback: Smoother,
	output: Smoother,
	mix: Smoother,
}

impl Default for ResonantSaturator {
	fn default() -> Self {
		Self::new()
	}
}

impl ResonantSaturator {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		Self {
			sample_rate: 48_000.0,
			lines: Default::default(),
			drive: Smoother::new(db_to_gain(params.get(DRIVE))),
			frequency: Smoother::new(params.get(FREQUENCY)),
			feedback: Smoother::new(params.get(FEEDBACK) * 0.01),
			output: Smoother::new(db_to_gain(params.get(OUTPUT))),
			mix: Smoother::new(params.get(MIX) * 0.01),
			params,
		}
	}

	fn controls(&mut self) -> [&mut Smoother; N_PARAMS] {
		[
			&mut self.drive,
			&mut self.frequency,
			&mut self.feedback,
			&mut self.output,
			&mut self.mix,
		]
	}
}

// Symmetric damping around the tuned tap preserves its delay. Both this
// filter and linear interpolation are convex sums, so even under retuning
// the return cannot overshoot the largest stored sample.
fn damped_tap(line: &DelayLine, delay: usize, fraction: f32) -> f32 {
	let a = line.read_int(delay - 1);
	let b = line.read_int(delay);
	let c = line.read_int(delay + 1);
	let d = line.read_int(delay + 2);
	let early = a + 2.0 * b + c;
	let late = b + 2.0 * c + d;
	0.25 * (early + fraction * (late - early))
}

impl Processor for ResonantSaturator {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		let sr = sample_rate.max(1.0);
		self.sample_rate = sr;
		for line in &mut self.lines {
			line.allocate((sr / PARAMS[FREQUENCY].min).ceil() as usize + 2);
		}
		for s in self.controls() {
			s.prepare(sr, 15.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		match index {
			DRIVE => self.drive.set_target(db_to_gain(v)),
			FREQUENCY => self.frequency.set_target(v),
			FEEDBACK => {
				// Zero doubles as a panic control. No stale return on re-enable.
				if v == 0.0 && self.feedback.target() > 0.0 {
					for line in &mut self.lines {
						line.clear();
					}
					self.feedback.set_immediate(0.0);
				} else {
					self.feedback.set_target(v * 0.01);
				}
			}
			OUTPUT => self.output.set_target(db_to_gain(v)),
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
		for (l, r) in left.iter_mut().zip(right) {
			let drive = self.drive.tick();
			let feedback = self.feedback.tick();
			let period = (self.sample_rate / self.frequency.tick()).max(4.0);
			let delay = period as usize;
			let fraction = period - delay as f32;
			let mix = self.mix.tick();
			let output = self.output.tick();
			for (line, sample) in self.lines.iter_mut().zip([l, r]) {
				let dry = if sample.is_finite() { *sample } else { 0.0 };
				let input = drive * dry;
				let wet = if feedback > 0.0 {
					let returned = damped_tap(line, delay, fraction);
					let shaped = flush((input + feedback * returned).tanh());
					line.push(shaped);
					shaped
				} else {
					input.tanh()
				};
				*sample = (dry * (1.0 - mix) + wet * mix) * output;
			}
		}
	}

	fn reset(&mut self) {
		for line in &mut self.lines {
			line.clear();
		}
		for s in self.controls() {
			s.snap();
		}
	}

	fn tail_seconds(&self) -> f32 {
		// In silence |tanh(x)| <= |x|. Bound the time to -80 dB using
		// the longest active tap and the larger of current and target gain.
		let gain = self.feedback.value().max(self.feedback.target());
		if gain == 0.0 {
			return 0.0;
		}
		let hz = self.frequency.value().min(self.frequency.target());
		let samples = (self.sample_rate / hz).max(4.0).floor() + 2.0;
		(4.0 / -gain.log10()).ceil() * samples / self.sample_rate
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f64::consts::TAU;

	#[test]
	fn impulse_resonance_tracks_frequency_at_fractional_periods() {
		for sr in [44_100.0, 48_000.0, 96_000.0] {
			for hz in [220.0, 660.0] {
				let mut fx = ResonantSaturator::new();
				fx.set_param(FREQUENCY, hz);
				fx.set_param(FEEDBACK, 92.0);
				fx.prepare(sr, 73);
				let mut left = vec![0.0; (sr * 0.25) as usize];
				let mut right = vec![0.0; left.len()];
				left[0] = 0.25;
				for (l, r) in left.chunks_mut(73).zip(right.chunks_mut(73)) {
					fx.process(l, r, &[], &Transport::default());
				}
				assert!(right.iter().all(|&x| x == 0.0));
				let period = sr / hz;
				let first = left
					.iter()
					.enumerate()
					.skip(1)
					.max_by(|a, b| a.1.total_cmp(b.1))
					.unwrap()
					.0;
				assert!(
					(first as f32 - period).abs() <= 1.0,
					"{sr} Hz, {hz} Hz, first echo {first}"
				);

				// Exclude the dry attack and compare two neighboring frequencies
				// with the tuned fundamental of the ringing tail.
				let magnitude = |ratio: f64| {
					let mut a = 0.0;
					let mut b = 0.0;
					for (i, &v) in left.iter().enumerate().skip(1) {
						let (s, c) = (TAU * i as f64 * ratio / period as f64).sin_cos();
						a += v as f64 * c;
						b += v as f64 * s;
					}
					a.hypot(b)
				};
				assert!(magnitude(1.0) > 4.0 * magnitude(0.9).max(magnitude(1.1)));
			}
		}
	}

	#[test]
	fn feedback_stays_bounded_during_retuning_and_decays_after_input() {
		let mut fx = ResonantSaturator::new();
		fx.set_param(FEEDBACK, 100.0);
		fx.set_param(DRIVE, 36.0);
		fx.prepare(48_000.0, 256);
		let mut l = [0.0; 256];
		let mut r = l;
		for i in 0..80 {
			fx.set_param(FREQUENCY, if i % 2 == 0 { 8000.0 } else { 30.0 });
			l.fill(4.0);
			r.fill(-4.0);
			l[0] = f32::NAN;
			r[0] = f32::INFINITY;
			fx.process(&mut l, &mut r, &[], &Transport::default());
			assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0));
		}
		let tail = fx.tail_seconds();
		assert!(tail > 0.0 && tail < 8.0);
		for _ in 0..(tail * 48_000.0 / 256.0).ceil() as usize + 1 {
			l.fill(0.0);
			r.fill(0.0);
			fx.process(&mut l, &mut r, &[], &Transport::default());
		}
		assert!(l.iter().chain(&r).all(|x| x.abs() < 0.00011));
	}

	#[test]
	fn reset_and_zero_feedback_both_stop_the_tail_immediately() {
		for use_reset in [false, true] {
			let mut fx = ResonantSaturator::new();
			fx.prepare(48_000.0, 256);
			fx.set_param(FREQUENCY, 1000.0);
			fx.set_param(FEEDBACK, 90.0);
			fx.reset();
			let mut l = [0.0; 256];
			l[0] = 0.8;
			let mut r = l;
			fx.process(&mut l, &mut r, &[], &Transport::default());
			assert!(l[48] > 0.1 && r[48] > 0.1);
			if use_reset {
				fx.reset();
			} else {
				fx.set_param(FEEDBACK, 0.0);
				assert_eq!(fx.tail_seconds(), 0.0);
				fx.set_param(FEEDBACK, 90.0);
			}
			l.fill(0.0);
			r.fill(0.0);
			fx.process(&mut l, &mut r, &[], &Transport::default());
			assert!(l.iter().chain(&r).all(|&x| x == 0.0));
		}
	}
}
