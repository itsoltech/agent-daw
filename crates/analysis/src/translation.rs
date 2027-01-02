//! Streaming mono compatibility and small-speaker checks for an offline stereo render.
//! Loss compares the energy of the playback signal with the mean energy of L and R.
//! Identical channels lose 0 dB, a hard pan loses 3.01 dB and cancellation is capped
//! at 144 dB. The phone check is a band-limited mono proxy for listening on small speakers.

use std::f64::consts::{PI, SQRT_2};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{amplitude_db, power_db, spectrum::LOW_END_HZ};

const MIN_RMS_DB: f32 = -70.0;
const BASS_SECTIONS: usize = 4;
// Require 1% of the mix energy to keep crossover leakage out of the bass phase check.
const MAX_BASS_GAP_DB: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TranslationStats {
	/// Loss on folding to (L+R)/2. None below -70 dBFS stereo RMS.
	pub broadband_mono_loss_db: Option<f32>,
	/// Mono loss in the bass alone. Requires bass within 20 dB of the mix and at least -70 dBFS.
	pub bass_mono_loss_db: Option<f32>,
	/// Bass L/R correlation (-1 to +1). Both sides must pass the bass level gate.
	pub bass_correlation: Option<f32>,
	/// Stereo RMS in dBFS below 120 Hz, excluding DC. Includes out-of-phase bass.
	pub bass_rms_db: f32,
	/// Small-speaker proxy. Loss from the full stereo mix to 250 Hz–6 kHz mono playback.
	/// None below -70 dBFS stereo RMS.
	pub phone_loss_db: Option<f32>,
	/// Larger absolute channel mean in dBFS, so opposite offsets cannot hide each other.
	pub dc_db: f32,
}

#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
	b0: f64,
	b1: f64,
	b2: f64,
	a1: f64,
	a2: f64,
	z1: f64,
	z2: f64,
}

impl Biquad {
	// Bilinear transform of one Butterworth pole pair.
	fn new(rate: u32, hz: f64, highpass: bool, inv_q: f64) -> Self {
		if hz >= f64::from(rate) * 0.5 {
			// A low-pass above Nyquist passes the whole band.
			return Self {
				b0: if highpass { 0.0 } else { 1.0 },
				..Self::default()
			};
		}
		let k = (PI * hz / f64::from(rate)).tan();
		let norm = 1.0 / (1.0 + k * inv_q + k * k);
		let b0 = if highpass { norm } else { k * k * norm };
		Self {
			b0,
			b1: if highpass { -2.0 * b0 } else { 2.0 * b0 },
			b2: b0,
			a1: 2.0 * (k * k - 1.0) * norm,
			a2: (1.0 - k * inv_q + k * k) * norm,
			..Self::default()
		}
	}

	#[inline]
	fn tick(&mut self, x: f64) -> f64 {
		let y = self.b0 * x + self.z1;
		self.z1 = self.b1 * x - self.a1 * y + self.z2;
		self.z2 = self.b2 * x - self.a2 * y;
		y
	}
}

// For a constant channel offset d, the low-pass output contains d * step(t),
// including the attack of the filter. Accumulate the terms of (y - d * step)²
// so the final channel mean can be removed without a second pass over the audio.
#[derive(Debug, Clone, Copy, Default)]
struct BassEnergy {
	square: f64,
	cross: f64,
}

impl BassEnergy {
	fn push(&mut self, y: f64, step: f64) {
		self.square += y * y;
		self.cross += y * step;
	}

	fn without_dc(&self, dc: f64, step_square: f64) -> f64 {
		(self.square - 2.0 * dc * self.cross + dc * dc * step_square).max(0.0)
	}
}

/// Constant-memory meter. All filter histories and accumulators persist across blocks.
#[derive(Debug, Clone)]
pub struct TranslationMeter {
	bass_filters: [[Biquad; BASS_SECTIONS]; 3],
	phone_filters: [Biquad; 2],
	frames: u64,
	left_sum: f64,
	right_sum: f64,
	stereo: f64,
	mono: f64,
	phone: f64,
	bass_left: BassEnergy,
	bass_right: BassEnergy,
	bass_mono: BassEnergy,
	step_square: f64,
}

impl TranslationMeter {
	pub fn new(sample_rate: u32) -> Self {
		// Eighth-order Butterworth, least resonant section first, -3 dB at 120 Hz.
		let lowpass = std::array::from_fn(|i| {
			let angle = (2 * i + 1) as f64 * PI / (4 * BASS_SECTIONS) as f64;
			let inv_q = 2.0 * angle.cos();
			Biquad::new(sample_rate, f64::from(LOW_END_HZ), false, inv_q)
		});
		Self {
			bass_filters: [lowpass; 3],
			phone_filters: [
				Biquad::new(sample_rate, 250.0, true, SQRT_2),
				Biquad::new(sample_rate, 6_000.0, false, SQRT_2),
			],
			frames: 0,
			left_sum: 0.0,
			right_sum: 0.0,
			stereo: 0.0,
			mono: 0.0,
			phone: 0.0,
			bass_left: BassEnergy::default(),
			bass_right: BassEnergy::default(),
			bass_mono: BassEnergy::default(),
			step_square: 0.0,
		}
	}

	/// Consumes paired frames. A non-finite frame is treated as silence on both sides.
	pub fn push(&mut self, left: &[f32], right: &[f32]) {
		for (&l, &r) in left.iter().zip(right) {
			let (l, r) = if l.is_finite() && r.is_finite() {
				(f64::from(l), f64::from(r))
			} else {
				(0.0, 0.0)
			};
			let mid = (l + r) * 0.5;
			self.left_sum += l;
			self.right_sum += r;
			self.stereo += (l * l + r * r) * 0.5;
			self.mono += mid * mid;
			let phone = self.phone_filters.iter_mut().fold(mid, |x, f| f.tick(x));
			self.phone += phone * phone;

			let [left, right, unit] = &mut self.bass_filters;
			let low_l = left.iter_mut().fold(l, |x, f| f.tick(x));
			let low_r = right.iter_mut().fold(r, |x, f| f.tick(x));
			let step = unit.iter_mut().fold(1.0, |x, f| f.tick(x));
			self.bass_left.push(low_l, step);
			self.bass_right.push(low_r, step);
			self.bass_mono.push((low_l + low_r) * 0.5, step);
			self.step_square += step * step;

			self.frames += 1;
			if self.frames.is_multiple_of(128) {
				for f in self
					.bass_filters
					.iter_mut()
					.flatten()
					.chain(&mut self.phone_filters)
				{
					crate::clear_residue(&mut f.z1);
					crate::clear_residue(&mut f.z2);
				}
			}
		}
	}

	/// Snapshot of the complete render so far. Calling this leaves filter histories intact.
	pub fn finish(&self) -> TranslationStats {
		let n = self.frames.max(1) as f64;
		let (dl, dr) = (self.left_sum / n, self.right_sum / n);
		let ll = self.bass_left.without_dc(dl, self.step_square);
		let rr = self.bass_right.without_dc(dr, self.step_square);
		let bass = (ll + rr) * 0.5;
		let mid = self.bass_mono.without_dc((dl + dr) * 0.5, self.step_square);
		let mix_db = power_db(self.stereo / n);
		let audible = mix_db >= MIN_RMS_DB;
		let bass_rms_db = power_db(bass / n);
		let gate = MIN_RMS_DB.max(mix_db - MAX_BASS_GAP_DB);
		let has_bass = audible && bass_rms_db >= gate;
		let both_sides = has_bass && power_db(ll.min(rr) / n) >= gate;
		let loss = |played: f64, source: f64| power_db((played / source).min(1.0)).abs();
		TranslationStats {
			broadband_mono_loss_db: audible.then(|| loss(self.mono, self.stereo)),
			bass_mono_loss_db: has_bass.then(|| loss(mid, bass)),
			// 2 * mid energy = stereo energy + L/R cross product.
			bass_correlation: both_sides
				.then(|| ((2.0 * mid - bass) / (ll * rr).sqrt()).clamp(-1.0, 1.0) as f32),
			bass_rms_db,
			phone_loss_db: audible.then(|| loss(self.phone, self.stereo)),
			dc_db: amplitude_db(dl.abs().max(dr.abs())),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::FLOOR_DB;

	const RATE: u32 = 48_000;

	fn tone(rate: u32, hz: f64) -> Vec<f32> {
		(0..rate)
			.map(|i| (0.5 * (2.0 * PI * hz * f64::from(i) / f64::from(rate)).sin()) as f32)
			.collect()
	}

	fn measure(rate: u32, l: &[f32], r: &[f32]) -> TranslationStats {
		let mut meter = TranslationMeter::new(rate);
		meter.push(l, r);
		meter.finish()
	}

	#[test]
	fn silent_and_inaudible_inputs_do_not_report_loss() {
		let empty = TranslationMeter::new(RATE).finish();
		assert_eq!(
			empty,
			TranslationStats {
				broadband_mono_loss_db: None,
				bass_mono_loss_db: None,
				bass_correlation: None,
				bass_rms_db: FLOOR_DB,
				phone_loss_db: None,
				dc_db: FLOOR_DB,
			}
		);
		assert_eq!(measure(RATE, &[0.0; 512], &[0.0; 512]), empty);
		let quiet: Vec<_> = tone(RATE, 60.0).into_iter().map(|x| x * 0.0001).collect();
		let s = measure(RATE, &quiet, &quiet);
		assert!(s.bass_rms_db < MIN_RMS_DB);
		assert_eq!(s.bass_correlation, None);
		assert_eq!(s.bass_mono_loss_db, None);
		assert_eq!(s.broadband_mono_loss_db, None);
		assert_eq!(s.phone_loss_db, None);
	}

	#[test]
	fn mono_hard_pan_and_polarity_use_stereo_mean_square_as_reference() {
		let bass = tone(RATE, 60.0);
		let mono = measure(RATE, &bass, &bass);
		assert_eq!(mono.broadband_mono_loss_db, Some(0.0));
		assert_eq!(mono.bass_mono_loss_db, Some(0.0));
		assert_eq!(mono.bass_correlation, Some(1.0));
		assert!((mono.bass_rms_db + 9.03).abs() < 0.1);
		assert!(mono.phone_loss_db.unwrap() > 20.0);

		let hard = measure(RATE, &bass, &vec![0.0; bass.len()]);
		for loss in [hard.broadband_mono_loss_db, hard.bass_mono_loss_db] {
			assert!((loss.unwrap() - 3.0103).abs() < 0.001);
		}
		assert_eq!(hard.bass_correlation, None);

		// A polarity reversal with a 2:1 imbalance retains exactly 10% of the energy.
		let quieter: Vec<_> = bass.iter().map(|x| -0.5 * x).collect();
		let partial = measure(RATE, &bass, &quieter);
		assert_eq!(partial.bass_correlation, Some(-1.0));
		assert_eq!(partial.bass_mono_loss_db, Some(10.0));
		assert_eq!(partial.broadband_mono_loss_db, Some(10.0));

		let reversed: Vec<_> = bass.iter().map(|x| -x).collect();
		let anti = measure(RATE, &bass, &reversed);
		assert_eq!(anti.bass_rms_db, mono.bass_rms_db);
		assert_eq!(anti.bass_correlation, Some(-1.0));
		assert_eq!(anti.bass_mono_loss_db, Some(-FLOOR_DB));
		assert_eq!(anti.broadband_mono_loss_db, Some(-FLOOR_DB));
		assert_eq!(anti.phone_loss_db, Some(-FLOOR_DB));
	}

	#[test]
	fn opposite_bass_under_a_centered_lead_is_detected_independently() {
		let lead = tone(RATE, 1_000.0);
		let bass = tone(RATE, 60.0);
		let l: Vec<_> = lead.iter().zip(&bass).map(|(x, b)| x + b).collect();
		let r: Vec<_> = lead.iter().zip(&bass).map(|(x, b)| x - b).collect();
		let s = measure(RATE, &l, &r);
		assert!(s.bass_correlation.unwrap() < -0.999);
		assert!(s.bass_mono_loss_db.unwrap() > 40.0);
		assert!((s.broadband_mono_loss_db.unwrap() - 3.0103).abs() < 0.001);
		assert!((s.phone_loss_db.unwrap() - 3.0103).abs() < 0.1);
	}

	#[test]
	fn crossover_leakage_and_opposite_dc_offsets_do_not_count_as_bass() {
		for hz in [180.0, 250.0, 440.0, 1_000.0] {
			let l: Vec<_> = tone(RATE, hz).into_iter().map(|x| x + 0.125).collect();
			let r: Vec<_> = l.iter().map(|x| -x).collect();
			let s = measure(RATE, &l, &r);
			assert!((s.dc_db + 18.0618).abs() < 0.001);
			assert_eq!(s.bass_correlation, None, "{hz} Hz: {s:?}");
			assert_eq!(s.bass_mono_loss_db, None);
		}
		let dc = measure(RATE, &[0.125; 2048], &[-0.25; 2048]);
		assert!((dc.dc_db + 12.0412).abs() < 0.001);
		assert_eq!(dc.bass_rms_db, FLOOR_DB);
	}

	#[test]
	fn filter_edges_and_phone_proxy_follow_the_sample_rate() {
		for rate in [44_100, 96_000] {
			let centered = |hz| {
				let x = tone(rate, hz);
				measure(rate, &x, &x)
			};
			assert!((centered(120.0).bass_rms_db + 12.04).abs() < 0.1);
			assert!(centered(1_000.0).phone_loss_db.unwrap() < 0.05);
			for hz in [250.0, 6_000.0] {
				assert!((centered(hz).phone_loss_db.unwrap() - 3.01).abs() < 0.05);
			}
			assert!(centered(12_000.0).phone_loss_db.unwrap() > 12.0);
		}
	}

	#[test]
	fn block_boundaries_and_intermediate_reads_do_not_change_measurements() {
		let mut l = tone(RATE, 70.0);
		let mut r = tone(RATE, 90.0);
		l[500..45_000].fill(0.0);
		r[500..45_000].fill(0.0);
		l[47_000] = f32::NAN;
		r[47_001] = f32::INFINITY;
		let expected = measure(RATE, &l, &r);
		assert!(expected.bass_mono_loss_db.unwrap().is_finite());
		assert!(expected.bass_correlation.unwrap().is_finite());
		assert!(expected.phone_loss_db.unwrap().is_finite());
		for block in [1, 317, 4096] {
			let mut meter = TranslationMeter::new(RATE);
			for (a, b) in l.chunks(block).zip(r.chunks(block)) {
				meter.push(a, b);
				let _ = meter.finish();
			}
			assert_eq!(meter.finish(), expected);
		}
	}
}
