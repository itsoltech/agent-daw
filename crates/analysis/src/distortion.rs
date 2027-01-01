//! Narrow-band distortion measurements for steady one- or two-tone probes.
//! Peaks are evidence at predicted frequencies, not proof of their origin.

use std::{collections::VecDeque, f64::consts::TAU};

use realfft::RealFftPlanner;
use serde::Serialize;

use crate::amplitude_db;

const WINDOW: usize = 65536;

#[derive(Debug, Serialize)]
pub struct Product {
	/// Fundamental, harmonic or intermodulation.
	pub kind: &'static str,
	pub order: usize,
	/// Coefficients of the input tones before reflecting at Nyquist.
	pub coefficients: [i32; 2],
	pub unfolded_hz: f64,
	pub predicted_hz: f64,
	pub alias: bool,
	pub frequency_hz: f64,
	pub level_dbfs: f32,
	pub baseline_dbfs: Option<f32>,
	pub delta_db: Option<f32>,
	/// More than one prediction occupies this line. Count the measured peak once.
	pub ambiguous: bool,
}

#[derive(Debug, Serialize)]
pub struct Distortion {
	pub resolution_hz: f64,
	pub fundamentals: Vec<Product>,
	pub products: Vec<Product>,
	pub unresolved: usize,
}

#[derive(Default)]
pub struct ToneAnalyzer {
	window: VecDeque<[f32; 2]>,
	fresh: usize,
	power: Vec<f64>,
	blocks: usize,
	fft: RealFftPlanner<f64>,
}

impl ToneAnalyzer {
	/// Validate user settings before starting a potentially expensive render.
	pub fn validate(
		sample_rate: u32,
		tones: &[f64],
		max_order: usize,
		min_dbfs: f32,
	) -> Result<(), &'static str> {
		let nyquist = f64::from(sample_rate) * 0.5;
		if !(1..=2).contains(&tones.len()) || tones.iter().any(|&f| !(f > 0.0 && f < nyquist)) {
			return Err("supply one or two positive tone frequencies below Nyquist");
		}
		if !(2..=10).contains(&max_order) || !(-140.0..=24.0).contains(&min_dbfs) {
			return Err("use max_order 2..10 and min_dbfs -140..24");
		}
		Ok(())
	}

	pub fn push(&mut self, frame: [f32; 2]) {
		if self.window.len() == WINDOW {
			self.window.pop_front();
		}
		self.window.push_back(frame);
		self.fresh += 1;
		if self.window.len() == WINDOW && self.fresh >= WINDOW / 2 {
			self.measure();
			self.fresh = 0;
		}
	}

	fn measure(&mut self) {
		let n = self.window.len();
		let fft = self.fft.plan_fft_forward(n.next_power_of_two());
		let mut input = fft.make_input_vec();
		let mut output = fft.make_output_vec();
		self.power.resize(output.len(), 0.0);
		// Four-term Blackman-Harris suppresses sidelobes from off-bin carriers.
		let w: Vec<_> = (0..n)
			.map(|i| {
				let t = TAU * i as f64 / n as f64;
				0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos()
			})
			.collect();
		let scale = 2.0 / w.iter().sum::<f64>().powi(2);
		for ch in 0..2 {
			input.fill(0.0);
			for (dst, (sample, win)) in input.iter_mut().zip(self.window.iter().zip(&w)) {
				*dst = f64::from(sample[ch]) * win;
			}
			fft.process(&mut input, &mut output)
				.expect("matching FFT buffers");
			for (p, value) in self.power.iter_mut().zip(&output) {
				*p += value.norm_sqr() * scale;
			}
		}
		self.blocks += 1;
	}

	fn spectrum(mut self) -> Result<Vec<f64>, &'static str> {
		if self.window.len() < 256 {
			return Err("select at least 256 frames of steady tones");
		}
		// Include a final window ending at the last frame even if the render
		// did not end exactly on a hop boundary.
		if self.fresh > 0 {
			self.measure();
		}
		Ok(self
			.power
			.into_iter()
			.map(|p| p / self.blocks as f64)
			.collect())
	}

	/// The comparison signal, if given, must be sampled over the same interval.
	pub fn finish(
		self,
		baseline: Option<Self>,
		sample_rate: u32,
		tones: &[f64],
		max_order: usize,
		min_dbfs: f32,
	) -> Result<Distortion, &'static str> {
		let sr = f64::from(sample_rate);
		Self::validate(sample_rate, tones, max_order, min_dbfs)?;
		let width = self.window.len();
		if baseline.as_ref().is_some_and(|c| {
			c.window.len() != width || c.fresh != self.fresh || c.blocks != self.blocks
		}) {
			return Err("use a simultaneous clean baseline");
		}
		let power = self.spectrum()?;
		let clean = baseline.map(Self::spectrum).transpose()?;
		let bin = sr / width.next_power_of_two() as f64;
		let resolution = sr / width as f64;
		let guard = 4.0 * resolution;
		if tones.iter().any(|&f| f <= guard || f >= sr / 2.0 - guard)
			|| (tones.len() == 2 && (tones[0] - tones[1]).abs() < guard)
		{
			return Err(
				"use a longer steady region or tones farther apart and away from DC and Nyquist",
			);
		}
		let mut report = Distortion {
			resolution_hz: resolution,
			fundamentals: Vec::new(),
			products: Vec::new(),
			unresolved: 0,
		};
		// One local maximum per prediction neighborhood. Interpolate the log
		// spectrum for sub-bin estimates and compare the same bins in the baseline.
		for order in 1..=max_order {
			let order = order as i32;
			for a in (0..=order).rev() {
				let b = order - a;
				if tones.len() == 1 && b != 0 {
					continue;
				}
				for sign in [1, -1] {
					if sign < 0 && (a == 0 || b == 0) {
						continue;
					}
					let unfolded = (f64::from(a) * tones[0]
						+ f64::from(b * sign) * tones.get(1).copied().unwrap_or_default())
					.abs();
					let folded = unfolded % sr;
					let predicted = folded.min(sr - folded);
					if predicted < resolution
						|| predicted >= sr / 2.0 - resolution
						|| (order > 1 && tones.iter().any(|&t| (predicted - t).abs() < guard))
					{
						report.unresolved += 1;
						continue;
					}
					let k = (predicted / bin).round() as usize;
					let i = (k.saturating_sub(1).max(1)..=(k + 1).min(power.len() - 2))
						.max_by(|&i, &j| power[i].total_cmp(&power[j]))
						.unwrap();
					if power[i] <= 0.0 || power[i] < power[i - 1] || power[i] < power[i + 1] {
						continue;
					}
					let (shift, level) = interpolate(&power, i);
					let freq = (i as f64 + shift) * bin;
					if (predicted - freq).abs() > 0.8 * resolution || level < min_dbfs {
						continue;
					}
					if let Some(other) = report
						.products
						.iter_mut()
						.find(|p| (p.frequency_hz - freq).abs() < resolution)
					{
						other.ambiguous = true;
						report.unresolved += 1;
						continue;
					}
					let baseline_dbfs = clean.as_ref().map(|c| interpolate(c, i).1);
					let peak = Product {
						kind: if order == 1 {
							"fundamental"
						} else if a == 0 || b == 0 {
							"harmonic"
						} else {
							"intermodulation"
						},
						order: order as usize,
						coefficients: [a, b * sign],
						unfolded_hz: unfolded,
						predicted_hz: predicted,
						alias: unfolded > sr / 2.0,
						frequency_hz: freq,
						level_dbfs: level,
						baseline_dbfs,
						delta_db: baseline_dbfs.map(|v| level - v),
						ambiguous: false,
					};
					if order == 1 {
						report.fundamentals.push(peak);
					} else {
						report.products.push(peak);
					}
				}
			}
		}
		if report.fundamentals.len() != tones.len() {
			return Err("expected tones are absent or too weak in this selection");
		}
		if report
			.fundamentals
			.iter()
			.any(|p| p.baseline_dbfs.is_some_and(|v| v < min_dbfs))
		{
			return Err("clean baseline lacks one or more requested tones");
		}
		report
			.products
			.sort_by(|a, b| b.level_dbfs.total_cmp(&a.level_dbfs));
		Ok(report)
	}
}

fn interpolate(power: &[f64], i: usize) -> (f64, f32) {
	let log = |i: usize| power[i].max(1e-30).ln();
	let (a, b, c) = (log(i - 1), log(i), log(i + 1));
	let curvature = a - 2.0 * b + c;
	let shift = if curvature < -1e-12 && b >= a && b >= c {
		0.5 * (a - c) / curvature
	} else {
		0.0
	};
	(
		shift,
		amplitude_db(((b - 0.25 * (a - c) * shift) * 0.5).exp()),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn probe(tones: &[f64], drive: bool) -> Distortion {
		let mut clean = ToneAnalyzer::default();
		let mut test = ToneAnalyzer::default();
		for n in 0..96000 {
			let x = tones
				.iter()
				.map(|&f| 0.3 * (TAU * f * n as f64 / 48000.0).sin())
				.sum::<f64>() as f32;
			let y = if drive { x - x.powi(3) } else { x };
			clean.push([x, -x]);
			test.push([y, -y]);
		}
		test.finish(Some(clean), 48000, tones, 3, -80.0).unwrap()
	}

	#[test]
	fn resolves_off_bin_harmonics_clean_reference_and_aliases() {
		let clean = probe(&[711.31], false);
		assert!(clean.products.is_empty());
		let report = probe(&[711.31], true);
		let p = &report.products[0];
		assert_eq!(p.kind, "harmonic");
		assert!(!p.alias);
		assert!((p.frequency_hz - 2133.93).abs() < 0.1);
		assert!((p.level_dbfs - amplitude_db(0.3_f64.powi(3) / 4.0)).abs() < 0.1);
		assert!(p.delta_db.unwrap() > 50.0);
		let high = probe(&[10101.0], true);
		assert!(
			high.products
				.iter()
				.any(|p| p.alias && (p.frequency_hz - 17697.0).abs() < 0.1)
		);
	}

	#[test]
	fn resolves_difference_and_sum_products_including_foldover() {
		let report = probe(&[5003.0, 11111.0], true);
		for (f, alias) in [(1105.0, false), (17219.0, false), (20775.0, true)] {
			assert!(
				report.products.iter().any(|p| p.kind == "intermodulation"
					&& p.alias == alias
					&& (p.frequency_hz - f).abs() < 0.1),
				"{report:?}"
			);
		}
	}
}
