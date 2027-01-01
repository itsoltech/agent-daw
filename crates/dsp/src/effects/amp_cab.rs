//! A driven amplifier with supply sag followed by an independent speaker filter.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::biquad::{BUTTERWORTH_Q, Biquad, BiquadCoeffs};
use crate::util::smoother::Smoother;
use crate::util::{ParamValues, TAU, db_to_gain, flush, one_pole_coeff};

const AMP_ON: usize = 0;
const DRIVE: usize = 1;
const TONE: usize = 2;
const SAG: usize = 3;
const CAB_ON: usize = 4;
const OUTPUT: usize = 5;
const MIX: usize = 6;
const N_PARAMS: usize = 7;

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"amp_on",
		"Amplifier",
		0.0,
		1.0,
		1.0,
		"",
		"1 engages the amplifier. Set to 0 to feed the original signal to the cabinet.",
	),
	ParamInfo::new(
		"drive",
		"Drive",
		0.0,
		42.0,
		12.0,
		"dB",
		"Gain before soft clipping. More drive adds harmonics and compresses peaks.",
	),
	ParamInfo::new(
		"tone",
		"Tone",
		-100.0,
		100.0,
		0.0,
		"%",
		"Treble after clipping. Turn down for a darker attack or up for more pick detail.",
	),
	ParamInfo::new(
		"sag",
		"Sag",
		0.0,
		100.0,
		35.0,
		"%",
		"How far sustained playing pulls down the amplifier gain. Set to 0 for a firmer response.",
	),
	ParamInfo::new(
		"cab_on",
		"Cabinet",
		0.0,
		1.0,
		1.0,
		"",
		"1 applies the speaker response. Use 0 with an external cabinet or to audition the amplifier alone.",
	),
	ParamInfo::new(
		"output",
		"Output",
		-36.0,
		12.0,
		0.0,
		"dB",
		"Wet level trim. Match playback levels before judging drive and cabinet tone.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		100.0,
		"%",
		"Blend with the original signal. Set to 0 for dry.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "amp_cab",
	name: "Amp and Cabinet",
	role: DeviceRole::Effect,
	description: "A soft-clipping amplifier with a bass cut before drive, dynamic sag and treble control. The separate cabinet stage models low resonance, midrange color and treble roll-off. Compare the dry instrument, amplifier alone and full chain at matched levels.",
	params: &PARAMS,
};

#[derive(Clone, Copy, Default)]
struct Channel {
	input: Biquad,
	previous: f32,
	load: f32,
	low: f32,
	cabinet: [Biquad; 5],
}

#[derive(Default)]
struct Response {
	input: BiquadCoeffs,
	load_coeff: f32,
	tone_coeff: f32,
	cabinet: [BiquadCoeffs; 5],
}

impl Channel {
	fn amplify(&mut self, response: &Response, x: f32, drive: f32, tone: f32, sag: f32) -> f32 {
		// First-order antiderivative antialiasing of x / sqrt(1 + x*x).
		// Rationalizing the difference of the two square roots also gives the
		// correct limit at identical samples without a small-divisor branch.
		let v = self.input.process(&response.input, x) * drive;
		let u = self.previous;
		self.previous = v;
		let clipped = (u + v) / ((1.0 + u * u).sqrt() + (1.0 + v * v).sqrt());
		// A brief pick transient sees more headroom than a sustained chord.
		self.load = flush(self.load + response.load_coeff * (clipped * clipped - self.load));
		let y = clipped / (1.0 + sag * self.load);
		self.low = flush(self.low + response.tone_coeff * (y - self.low));
		self.low + (y - self.low) * tone
	}

	fn speaker(&mut self, response: &Response, mut x: f32) -> f32 {
		for (filter, coeffs) in self.cabinet.iter_mut().zip(&response.cabinet) {
			x = filter.process(coeffs, x);
		}
		x
	}
}

pub struct AmpCab {
	params: ParamValues<N_PARAMS>,
	controls: [Smoother; N_PARAMS],
	response: Response,
	channels: [Channel; 2],
}

impl Default for AmpCab {
	fn default() -> Self {
		Self::new()
	}
}

fn control_value(index: usize, value: f32) -> f32 {
	match index {
		AMP_ON | CAB_ON => value.round(),
		DRIVE | OUTPUT => db_to_gain(value),
		TONE => db_to_gain(value * 0.09),
		SAG | MIX => value * 0.01,
		_ => value,
	}
}

impl AmpCab {
	pub fn new() -> Self {
		let params = ParamValues::new(&INFO);
		Self {
			controls: std::array::from_fn(|i| Smoother::new(control_value(i, params.get(i)))),
			params,
			response: Response::default(),
			channels: [Channel::default(); 2],
		}
	}
}

impl Processor for AmpCab {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		let sr = sample_rate.max(100.0);
		self.response = Response {
			input: BiquadCoeffs::highpass(65.0, 0.65, sr),
			load_coeff: one_pole_coeff(45.0, sr),
			tone_coeff: one_pole_coeff(1000.0 / (TAU * 1600.0), sr),
			cabinet: [
				BiquadCoeffs::highpass(90.0, 1.15, sr),
				BiquadCoeffs::peaking(460.0, 0.85, -3.0, sr),
				BiquadCoeffs::peaking(2400.0, 1.35, 3.5, sr),
				BiquadCoeffs::lowpass(5000.0, BUTTERWORTH_Q[1][0], sr),
				BiquadCoeffs::lowpass(5000.0, BUTTERWORTH_Q[1][1], sr),
			],
		};
		for s in &mut self.controls {
			s.prepare(sr, 5.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		if let Some(v) = self.params.set(&INFO, index, value) {
			self.controls[index].set_target(control_value(index, v));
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
			let [amp, drive, tone, sag, cab, output, mix] =
				self.controls.each_mut().map(Smoother::tick);
			// Keep the filters warm across stage changes. The wet trim fades
			// out with the last active stage, so both off restores unity.
			let active = amp.max(cab);
			let trim = 1.0 + active * (output - 1.0);
			for (state, x) in self.channels.iter_mut().zip([l, r]) {
				let driven = state.amplify(&self.response, *x, drive, tone, sag);
				let signal = *x * (1.0 - amp) + driven * amp;
				let filtered = state.speaker(&self.response, signal);
				let wet = signal * (1.0 - cab) + filtered * cab;
				if active > 0.0 && mix > 0.0 {
					*x = *x * (1.0 - mix) + wet * mix * trim;
				}
			}
		}
	}

	fn reset(&mut self) {
		self.channels = [Channel::default(); 2];
		for s in &mut self.controls {
			s.snap();
		}
	}

	fn tail_seconds(&self) -> f32 {
		0.1
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const SR: usize = 48_000;

	fn render(input: &[f32], amp: bool, cab: bool, drive: f32, sag: f32, output: f32) -> Vec<f32> {
		let mut processor = AmpCab::new();
		processor.set_param(AMP_ON, if amp { 1.0 } else { 0.0 });
		processor.set_param(CAB_ON, if cab { 1.0 } else { 0.0 });
		processor.set_param(DRIVE, drive);
		processor.set_param(SAG, sag);
		processor.set_param(OUTPUT, output);
		processor.prepare(SR as f32, 127);
		let mut left = input.to_vec();
		let mut right = vec![0.0; input.len()];
		for (l, r) in left.chunks_mut(127).zip(right.chunks_mut(127)) {
			processor.process(l, r, &[], &Transport::default());
		}
		assert!(right.iter().all(|&x| x == 0.0));
		left
	}

	fn rms(samples: &[f32]) -> f32 {
		(samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
	}

	fn tone(frequency: f32) -> Vec<f32> {
		(0..SR / 2)
			.map(|i| (TAU * frequency * i as f32 / SR as f32).sin() * 0.25)
			.collect()
	}

	#[test]
	fn stage_bypasses_and_level_matched_comparisons() {
		// A plucked part with enough pick attack and upper harmonics to
		// distinguish cabinet filtering from a simple level change.
		let dry: Vec<_> = (0..SR / 2)
			.map(|i| {
				let t = i as f32 / SR as f32;
				0.3 * (-6.0 * t).exp() * ((TAU * 220.0 * t).sin() + 0.4 * (TAU * 660.0 * t).sin())
					+ 0.15 * (-36.0 * t).exp() * (TAU * 7600.0 * t).sin()
			})
			.collect();
		assert_eq!(dry, render(&dry, false, false, 24.0, 80.0, -6.0));
		let amp = render(&dry, true, false, 24.0, 35.0, 0.0);
		let full = render(&dry, true, true, 24.0, 35.0, 0.0);
		// Routing through two separate instances must be equivalent.
		assert_eq!(full, render(&amp, false, true, 0.0, 0.0, 0.0));
		assert_eq!(full, render(&amp, false, true, 42.0, 100.0, 0.0));
		let matched = |a: &[f32], cab: bool| {
			let trim = crate::util::gain_to_db(rms(&dry) / rms(a));
			let out = render(&dry, true, cab, 24.0, 35.0, trim);
			assert!((rms(&out) / rms(&dry) - 1.0).abs() < 0.001);
			out
		};
		let driven = matched(&amp, false);
		let speaker = matched(&full, true);
		let difference =
			|a: &[f32], b: &[f32]| rms(&a.iter().zip(b).map(|(x, y)| x - y).collect::<Vec<_>>());
		assert!(difference(&driven, &dry) > rms(&dry) * 0.1);
		assert!(difference(&speaker, &driven) > rms(&dry) * 0.1);
	}

	#[test]
	fn toggling_both_stages_off_returns_to_exact_dry_with_a_partial_blend() {
		let mut p = AmpCab::new();
		p.set_param(OUTPUT, -7.0);
		p.set_param(MIX, 37.0);
		p.prepare(SR as f32, 512);
		let dry = [0.174_521_f32; 512];
		let mut left = dry;
		let mut right = dry;
		p.process(&mut left, &mut right, &[], &Transport::default());
		assert_ne!(left, dry);
		p.set_param(AMP_ON, 0.0);
		p.set_param(CAB_ON, 0.0);
		for _ in 0..12 {
			left = dry;
			right = dry;
			p.process(&mut left, &mut right, &[], &Transport::default());
		}
		assert_eq!(left, dry);
		assert_eq!(right, dry);
	}

	#[test]
	fn amplifier_compresses_peaks_and_sag_reduces_sustained_level() {
		let input = tone(400.0);
		let clean = render(&input, true, false, 0.0, 0.0, 0.0);
		let driven = render(&input, true, false, 30.0, 0.0, 0.0);
		let sagged = render(&input, true, false, 30.0, 100.0, 0.0);
		let crest = |x: &[f32]| x.iter().map(|v| v.abs()).fold(0.0f32, f32::max) / rms(x);
		assert!(crest(&driven[2400..]) < 0.85 * crest(&clean[2400..]));
		assert!(rms(&sagged[9600..]) < 0.7 * rms(&driven[9600..]));
		assert!(rms(&sagged[..480]) > 0.85 * rms(&driven[..480]));
	}

	#[test]
	fn cabinet_rolls_off_high_frequencies_and_keeps_the_midrange() {
		let response = |hz: f32| {
			let input = tone(hz);
			let output = render(&input, false, true, 0.0, 0.0, 0.0);
			rms(&output[2400..]) / rms(&input[2400..])
		};
		assert!(response(12_000.0) < 0.05);
		assert!(response(1_000.0) > 0.7);
		assert!(response(30.0) < 0.2);
	}
}
