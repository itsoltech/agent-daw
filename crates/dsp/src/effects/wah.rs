//! Stereo guitar wah. One pedal sweeps two independent state-variable filters.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{ParamValues, TAU, db_to_gain, flush, one_pole_coeff};

const P_MODE: usize = 0;
const P_POSITION: usize = 1;
const P_DEPTH: usize = 2;
const P_SENSITIVITY: usize = 3;
const P_RESONANCE: usize = 4;
const P_RATE: usize = 5;
const P_OUTPUT: usize = 6;
const P_MIX: usize = 7;
const N_PARAMS: usize = 8;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"mode",
		"Mode",
		0.0,
		2.0,
		1.0,
		"",
		"0 = manual pedal, 1 = auto-wah following pick dynamics, 2 = repeating LFO sweep.",
	),
	ParamInfo::new(
		"position",
		"Position",
		0.0,
		100.0,
		15.0,
		"%",
		"Pedal travel from heel (350 Hz) to toe (2800 Hz). Sets the lowest point of automatic sweeps.",
	),
	ParamInfo::new(
		"depth",
		"Depth",
		0.0,
		100.0,
		85.0,
		"%",
		"How much of the remaining travel toward the toe the envelope or LFO can use.",
	),
	ParamInfo::new(
		"sensitivity",
		"Sensitivity",
		-24.0,
		24.0,
		0.0,
		"dB",
		"Envelope detector gain. Raise for quiet picking, lower if the pedal stays open.",
	),
	ParamInfo::new(
		"resonance",
		"Resonance",
		0.0,
		100.0,
		60.0,
		"%",
		"Higher values give a narrower, stronger midrange peak.",
	),
	ParamInfo::new(
		"rate",
		"Rate",
		0.05,
		5.0,
		0.6,
		"Hz",
		"LFO sweeps per second. Try 0.3-0.8 for a slow rocking motion.",
	),
	ParamInfo::new(
		"output",
		"Output",
		-24.0,
		12.0,
		0.0,
		"dB",
		"Level trim after the dry/wet blend.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Dry/wet balance. Blend in dry signal to keep more of the guitar's low end.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "wah",
	name: "Wah",
	role: DeviceRole::Effect,
	description: "Stereo wah-wah pedal for guitar, bass and clavinet. Place before distortion \
		for a singing lead. Automate position in mode 0, or park it near 55 for a fixed nasal \
		tone. For funk rhythm, use mode 1 and adjust sensitivity until accented notes open the \
		filter. For a slow sweep, try mode 2, position 10, depth 90 and rate 0.4.",
	params: &PARAMS,
};

pub struct Wah {
	params: ParamValues<N_PARAMS>,
	sample_rate: f32,
	filters: [Svf; 2],
	envelope: f32,
	attack: f32,
	release: f32,
	phase: f64,
	pedal: Smoother,
	resonance: Smoother,
	rate: Smoother,
	output: Smoother,
	mix: Smoother,
}

impl Default for Wah {
	fn default() -> Self {
		Self::new()
	}
}

impl Wah {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		let mut wah = Self {
			sample_rate: 48_000.0,
			filters: [Svf::default(); 2],
			envelope: 0.0,
			attack: 0.0,
			release: 0.0,
			phase: 0.0,
			pedal: Smoother::new(params.get(P_POSITION) * 0.01),
			resonance: Smoother::new(params.get(P_RESONANCE) * 0.01),
			rate: Smoother::new(params.get(P_RATE)),
			output: Smoother::new(db_to_gain(params.get(P_OUTPUT))),
			mix: Smoother::new(params.get(P_MIX) * 0.01),
			params,
		};
		wah.prepare(wah.sample_rate, 0);
		wah
	}

	fn smoothers(&mut self) -> [&mut Smoother; 4] {
		[
			&mut self.resonance,
			&mut self.rate,
			&mut self.output,
			&mut self.mix,
		]
	}
}

impl Processor for Wah {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		// SvfCoeffs clamps its cutoff between 10 Hz and 0.45 * sample_rate.
		let sr = sample_rate.max(24.0);
		self.sample_rate = sr;
		self.attack = one_pole_coeff(3.0, sr);
		self.release = one_pole_coeff(80.0, sr);
		self.pedal.prepare(sr, 7.0);
		for s in self.smoothers() {
			s.prepare(sr, 15.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		match index {
			P_RESONANCE => self.resonance.set_target(v * 0.01),
			P_RATE => self.rate.set_target(v),
			P_OUTPUT => self.output.set_target(db_to_gain(v)),
			P_MIX => self.mix.set_target(v * 0.01),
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
		let mode = self.params.choice(P_MODE);
		let position = self.params.get(P_POSITION) * 0.01;
		let travel = (1.0 - position) * self.params.get(P_DEPTH) * 0.01;
		let sensitivity = db_to_gain(self.params.get(P_SENSITIVITY));
		let inv_sr = 1.0 / self.sample_rate as f64;
		for (l, r) in left.iter_mut().zip(right.iter_mut()) {
			// Link the detector even for hard-panned or opposite-polarity pickups.
			let peak = l.abs().max(r.abs());
			let coeff = if peak > self.envelope {
				self.attack
			} else {
				self.release
			};
			self.envelope = flush(self.envelope + coeff * (peak - self.envelope));
			let rate = self.rate.tick();
			let sweep = match mode {
				1 => {
					// Compress the detector range so light pick attacks still move the pedal.
					let level = self.envelope * sensitivity;
					(1.3 * level / (level + 0.12)).min(1.0)
				}
				2 => {
					let wave = 0.5 - 0.5 * (TAU * self.phase as f32).cos();
					self.phase = (self.phase + rate as f64 * inv_sr).fract();
					wave
				}
				_ => 0.0,
			};
			// Smooth the combined command so mode, depth and sensitivity changes
			// glide just like manual automation. Equal pedal steps span equal intervals.
			self.pedal.set_target(position + travel * sweep);
			let hz = 350.0 * (3.0 * self.pedal.tick()).exp2();
			let q = 1.5 + 4.5 * self.resonance.tick();
			// SVF damping is 2 - 1.9 * resonance = 1/Q. The band output peaks
			// at Q, so compensate most of that gain while retaining some bite.
			let damping = 1.0 / q;
			let c = SvfCoeffs::new(hz, (2.0 - damping) / 1.9, self.sample_rate);
			let band_gain = 0.8 * damping + 0.25;
			let mix = self.mix.tick();
			let out = self.output.tick();
			for (filter, x) in self.filters.iter_mut().zip([l, r]) {
				let band = filter.process(&c, *x).band;
				let wet = 0.5 * *x + band_gain * band;
				*x = (*x * (1.0 - mix) + wet * mix) * out;
			}
		}
	}

	fn reset(&mut self) {
		self.filters = [Svf::default(); 2];
		self.envelope = 0.0;
		self.phase = 0.0;
		self.pedal.set_immediate(self.params.get(P_POSITION) * 0.01);
		for s in self.smoothers() {
			s.snap();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const SR: f32 = 48_000.0;

	fn pedal(settings: &[(usize, f32)]) -> Wah {
		let mut wah = Wah::new();
		for &(id, v) in settings {
			wah.set_param(id, v);
		}
		wah.prepare(SR, 512);
		wah
	}

	fn tone(hz: f32, amp: f32, len: usize) -> Vec<f32> {
		(0..len)
			.map(|n| amp * (n as f32 * TAU * hz / SR).sin())
			.collect()
	}

	fn render(wah: &mut Wah, left: &mut [f32], right: &mut [f32], block: usize) {
		for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
			wah.process(l, r, &[], &Transport::default());
		}
	}

	fn rms(samples: &[f32]) -> f32 {
		(samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
	}

	#[test]
	fn manual_pedal_moves_the_peak_and_limits_resonant_gain() {
		let gain = |position, resonance, hz| {
			let mut wah = pedal(&[
				(P_MODE, 0.0),
				(P_POSITION, position),
				(P_RESONANCE, resonance),
			]);
			let mut l = tone(hz, 0.1, 4_800);
			let mut r = l.clone();
			let dry = rms(&l[2_400..]);
			render(&mut wah, &mut l, &mut r, 256);
			assert_eq!(l, r);
			rms(&l[2_400..]) / dry
		};
		for (position, center, far) in [(0.0, 350.0, 2_800.0), (100.0, 2_800.0, 350.0)] {
			let peak = gain(position, 100.0, center);
			assert!((2.0..3.0).contains(&peak), "peak gain {peak}");
			assert!(peak > 1.4 * gain(position, 0.0, center));
			assert!(peak > 4.0 * gain(position, 100.0, far));
		}
	}

	#[test]
	fn manual_automation_glides_before_reaching_the_toe() {
		let mut wah = pedal(&[(P_MODE, 0.0), (P_POSITION, 0.0)]);
		let mut l = tone(350.0, 0.1, 9_600);
		let mut r = l.clone();
		render(&mut wah, &mut l[..4_800], &mut r[..4_800], 128);
		wah.set_param(P_POSITION, 100.0);
		render(&mut wah, &mut l[4_800..], &mut r[4_800..], 128);
		let before = rms(&l[3_840..4_800]);
		assert!(rms(&l[4_800..4_944]) > 0.7 * before);
		assert!(rms(&l[8_640..]) < 0.3 * before);
	}

	#[test]
	fn envelope_follows_the_right_channel_then_releases() {
		let mut wah = pedal(&[
			(P_MODE, 1.0),
			(P_POSITION, 0.0),
			(P_DEPTH, 100.0),
			(P_SENSITIVITY, 12.0),
		]);
		// A quiet probe on the left hears a soft, hard-panned pick move the pedal.
		let mut l = tone(350.0, 0.0001, 48_000);
		let mut r = vec![0.0; l.len()];
		r[4_800..9_600].copy_from_slice(&tone(220.0, 0.02, 4_800));
		render(&mut wah, &mut l, &mut r, 193);
		assert!(r[..4_800].iter().all(|&x| x == 0.0));
		let resting = rms(&l[2_400..4_800]);
		assert!(rms(&l[7_200..9_600]) < 0.3 * resting);
		assert!(rms(&l[45_600..]) > 0.95 * resting);
	}

	#[test]
	fn zero_depth_parks_both_automatic_modes_at_the_manual_position() {
		let parked = |mode| {
			let mut wah = pedal(&[(P_MODE, mode), (P_POSITION, 40.0), (P_DEPTH, 0.0)]);
			let mut l = tone(800.0, 0.3, 12_000);
			let mut r = l.clone();
			render(&mut wah, &mut l, &mut r, 256);
			l
		};
		let manual = parked(0.0);
		assert_eq!(parked(1.0), manual);
		assert_eq!(parked(2.0), manual);
	}

	#[test]
	fn lfo_sweeps_at_rate_and_restarts_independently_of_block_size() {
		let mut wah = pedal(&[
			(P_MODE, 2.0),
			(P_RATE, 2.0),
			(P_POSITION, 0.0),
			(P_DEPTH, 100.0),
		]);
		let input = tone(350.0, 0.1, 25_920);
		let mut l = input.clone();
		let mut r = vec![0.0; l.len()];
		render(&mut wah, &mut l, &mut r, 512);
		let toe = rms(&l[12_000..12_960]);
		assert!(rms(&l[480..1_440]) > 3.0 * toe);
		assert!(rms(&l[24_000..24_960]) > 3.0 * toe);
		assert!(r.iter().all(|&x| x == 0.0));
		wah.reset();
		let mut replay = input;
		render(&mut wah, &mut replay, &mut r, 71);
		assert_eq!(l, replay);
	}

	#[test]
	fn dry_mix_is_transparent_and_output_trims_both_channels() {
		let mut wah = pedal(&[(P_MIX, 0.0)]);
		let mut l = tone(440.0, 0.1, 2_400);
		let mut r = tone(220.0, 0.3, 2_400);
		let dry = (l.clone(), r.clone());
		render(&mut wah, &mut l, &mut r, 256);
		assert_eq!(l, dry.0);
		assert_eq!(r, dry.1);
		wah.set_param(P_OUTPUT, -6.0);
		wah.reset();
		render(&mut wah, &mut l, &mut r, 256);
		assert!((rms(&l) / rms(&dry.0) - 0.5).abs() < 0.01);
		assert!((rms(&r) / rms(&dry.1) - 0.5).abs() < 0.01);
	}
}
