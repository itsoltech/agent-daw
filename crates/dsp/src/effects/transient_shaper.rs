//! Stereo-linked attack and sustain gains for recorded drums.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::smoother::Smoother;
use crate::util::{ParamValues, db_to_gain, flush, one_pole_coeff};

const ATTACK: usize = 0;
const SUSTAIN: usize = 1;
const HOLD: usize = 2;
const RELEASE: usize = 3;
const RISE: usize = 4;
const MIX: usize = 5;
const N_PARAMS: usize = 6;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"attack",
		"Attack",
		-18.0,
		18.0,
		0.0,
		"dB",
		"Gain on each detected onset. Leave at 0 dB to preserve the initial hit.",
	),
	ParamInfo::new(
		"sustain",
		"Sustain",
		-30.0,
		18.0,
		0.0,
		"dB",
		"Gain after the attack. Cut to shorten audible tails or boost to bring up room sound.",
	),
	ParamInfo::new(
		"hold",
		"Attack hold",
		1.0,
		80.0,
		12.0,
		"ms",
		"Time to keep the attack gain after a rapid rise in level.",
	),
	ParamInfo::new(
		"release",
		"Transition",
		2.0,
		250.0,
		20.0,
		"ms",
		"Time constant for the move from attack to sustain. Longer transitions retain more body.",
	),
	ParamInfo::new(
		"rise",
		"Trigger rise",
		2.0,
		15.0,
		5.0,
		"dB",
		"Rise above the recent envelope needed to trigger a new hit. Raise this if quieter details keep retriggering.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Blend the shaped audio with the dry signal. Set to 0 for dry.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "transient_shaper",
	name: "Transient Shaper",
	role: DeviceRole::Effect,
	description: "Shape the attack and sustain of recorded hits with a common detector for both channels. Try reducing sustain on a kick that masks the bass. Check the first hit and the tail separately at matched playback levels.",
	params: &PARAMS,
};

pub struct TransientShaper {
	params: ParamValues<N_PARAMS>,
	attack: Smoother,
	sustain: Smoother,
	mix: Smoother,
	rate: f32,
	peak: f32,
	body: f32,
	peak_fall: f32,
	body_rise: f32,
	body_fall: f32,
	trigger_ratio: f32,
	hold: usize,
	remaining: usize,
	rise_coeff: f32,
	fall_coeff: f32,
	attack_weight: f32,
}

impl Default for TransientShaper {
	fn default() -> Self {
		Self::new()
	}
}

impl TransientShaper {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		let mut shaper = Self {
			attack: Smoother::new(db_to_gain(params.get(ATTACK))),
			sustain: Smoother::new(db_to_gain(params.get(SUSTAIN))),
			mix: Smoother::new(params.get(MIX) * 0.01),
			trigger_ratio: db_to_gain(params.get(RISE)),
			params,
			rate: 48_000.0,
			peak: 0.0,
			body: 0.0,
			peak_fall: 0.0,
			body_rise: 0.0,
			body_fall: 0.0,
			hold: 0,
			remaining: 0,
			rise_coeff: 0.0,
			fall_coeff: 0.0,
			attack_weight: 0.0,
		};
		shaper.prepare(48_000.0, 0);
		shaper
	}

	fn set_times(&mut self) {
		self.hold = (self.params.get(HOLD) * 0.001 * self.rate).round() as usize;
		self.fall_coeff = one_pole_coeff(self.params.get(RELEASE), self.rate);
	}

	// A peak follower bridges zero crossings. A slower reference follows the body
	// of the hit so retriggering depends on relative level, even on quiet tracks.
	fn detect(&mut self, level: f32) -> f32 {
		let from_silence = self.peak < 1e-6;
		self.peak = level.max(flush(self.peak * self.peak_fall));
		if self.peak > (self.body * self.trigger_ratio).max(1e-6) {
			self.remaining = self.hold;
			// Keep the first sample after silence. Crossfade for an onset over
			// an existing tail so the gain change cannot introduce a hard step.
			if from_silence {
				self.attack_weight = 1.0;
			}
		}
		let coeff = if self.peak > self.body {
			self.body_rise
		} else {
			self.body_fall
		};
		self.body = flush(self.body + coeff * (self.peak - self.body));
		if self.remaining > 0 {
			self.remaining -= 1;
			self.attack_weight += self.rise_coeff * (1.0 - self.attack_weight);
		} else {
			self.attack_weight = flush(self.attack_weight * (1.0 - self.fall_coeff));
		}
		self.attack_weight
	}
}

impl Processor for TransientShaper {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.rate = sample_rate.max(1.0);
		self.peak_fall = 1.0 - one_pole_coeff(12.0, self.rate);
		self.body_rise = one_pole_coeff(8.0, self.rate);
		self.body_fall = one_pole_coeff(45.0, self.rate);
		self.rise_coeff = one_pole_coeff(0.35, self.rate);
		self.set_times();
		for s in [&mut self.attack, &mut self.sustain, &mut self.mix] {
			s.prepare(self.rate, 5.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		match index {
			ATTACK => self.attack.set_target(db_to_gain(v)),
			SUSTAIN => self.sustain.set_target(db_to_gain(v)),
			HOLD | RELEASE => self.set_times(),
			RISE => self.trigger_ratio = db_to_gain(v),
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
		for (l, r) in left.iter_mut().zip(right.iter_mut()) {
			let w = self.detect(l.abs().max(r.abs()));
			let sustain = self.sustain.tick();
			let shaped = sustain + (self.attack.tick() - sustain) * w;
			let gain = 1.0 + self.mix.tick() * (shaped - 1.0);
			*l *= gain;
			*r *= gain;
		}
	}

	fn reset(&mut self) {
		self.peak = 0.0;
		self.body = 0.0;
		self.remaining = 0;
		self.attack_weight = 0.0;
		self.attack.snap();
		self.sustain.snap();
		self.mix.snap();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::util::{TAU, gain_to_db};

	// A printed hit, with a bright onset and a much longer low resonance.
	fn hit(sr: usize) -> Vec<f32> {
		(0..sr)
			.map(|i| {
				let t = i as f32 / sr as f32;
				0.6 * (TAU * 64.0 * t).cos() * (-6.0 * t).exp()
					+ 0.15 * (TAU * 2800.0 * t).sin() * (-500.0 * t).exp()
			})
			.collect()
	}

	fn level(signal: &[f32]) -> f32 {
		gain_to_db((signal.iter().map(|x| x * x).sum::<f32>() / signal.len() as f32).sqrt())
	}

	fn render(
		input: &[f32],
		sr: usize,
		block: usize,
		attack: f32,
		sustain: f32,
		mix: f32,
	) -> Vec<f32> {
		let mut p = TransientShaper::new();
		p.set_param(ATTACK, attack);
		p.set_param(SUSTAIN, sustain);
		p.set_param(MIX, mix);
		p.prepare(sr as f32, block);
		let mut l = input.to_vec();
		let mut r: Vec<_> = input.iter().map(|&x| -x * 0.25).collect();
		for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
			p.process(a, b, &[], &Transport::default());
		}
		assert!(l.iter().zip(&r).all(|(&x, &y)| y == -0.25 * x));
		l
	}

	#[test]
	fn sustain_cut_shortens_the_audible_tail_and_preserves_the_first_ten_ms() {
		for sr in [44_100, 48_000, 96_000] {
			let dry = hit(sr);
			let wet = render(&dry, sr, 113, 0.0, -12.0, 100.0);
			let onset = sr / 100;
			assert!((level(&wet[..onset]) - level(&dry[..onset])).abs() < 0.01);
			// Measure both hits to the same absolute floor, 30 dB below
			// the dry fundamental's initial peak.
			let floor = 0.6 * db_to_gain(-30.0);
			let end = |xs: &[f32]| xs.iter().rposition(|x| x.abs() > floor).unwrap();
			assert!(end(&wet) + sr / 5 < end(&dry));
			assert_eq!(dry, render(&dry, sr, 73, 6.0, -12.0, 0.0));
			assert_eq!(dry, render(&dry, sr, 64, 0.0, 0.0, 100.0));
		}
	}

	#[test]
	fn attack_gain_retriggers_without_changing_the_body() {
		let mut hits = hit(48_000);
		for (x, y) in hits[12_000..].iter_mut().zip(hit(48_000)) {
			*x += y;
		}
		let wet = render(&hits, 48_000, 32, 6.0, 0.0, 100.0);
		assert_eq!(wet, render(&hits, 48_000, 197, 6.0, 0.0, 100.0));
		for start in [0, 12_000] {
			let attack = start + 96..start + 480;
			let body = start + 9_600..start + 11_500;
			assert!((level(&wet[attack.clone()]) - level(&hits[attack]) - 6.0).abs() < 0.1);
			assert!((level(&wet[body.clone()]) - level(&hits[body])).abs() < 0.01);
		}
	}
}
