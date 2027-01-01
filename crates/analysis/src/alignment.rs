//! Signed delay of two related mono waveforms. Overlap-save correlation keeps
//! memory bounded even for a whole song. A positive lag means the target is late.

use realfft::RealFftPlanner;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Alignment {
	pub status: &'static str,
	pub reason: Option<&'static str>,
	pub lag_samples: Option<i64>,
	pub inverted: Option<bool>,
	/// Signed normalized correlation at the strongest lag.
	pub correlation: f64,
	/// Magnitude of the strongest competing local maximum.
	pub alternative: f64,
}

impl Alignment {
	/// Useful when one or both stereo layers cancel in a mono fold-down.
	pub fn silent_layer(&self) -> bool {
		self.reason == Some(SILENT_LAYER)
	}
}

const SILENT_LAYER: &str = "silent or constant layer";

pub struct AlignmentAnalyzer {
	radius: usize,
	block: usize,
	pairs: Vec<[f32; 2]>,
	first: Vec<[f32; 2]>,
	fft: RealFftPlanner<f64>,
	cross: Vec<f64>,
	count: usize,
	sum: [f64; 2],
	energy: [f64; 2],
}

impl AlignmentAnalyzer {
	/// Search both directions. The tool limits this to 100 ms at its render rate.
	pub fn new(max_lag_samples: usize) -> Self {
		let block = 16384.max(max_lag_samples * 2);
		Self {
			radius: max_lag_samples,
			block,
			pairs: vec![[0.0; 2]; max_lag_samples],
			first: Vec::new(),
			fft: RealFftPlanner::new(),
			cross: vec![0.0; max_lag_samples * 2 + 1],
			count: 0,
			sum: [0.0; 2],
			energy: [0.0; 2],
		}
	}

	pub fn push(&mut self, reference: f32, target: f32) {
		let pair = [reference, target];
		if self.count < self.radius {
			self.first.push(pair);
		}
		for (i, x) in pair.into_iter().enumerate() {
			self.sum[i] += f64::from(x);
			self.energy[i] += f64::from(x).powi(2);
		}
		self.count += 1;
		self.pairs.push(pair);
		if self.pairs.len() == self.block + 2 * self.radius {
			self.accumulate(self.block);
		}
	}

	// Only the middle of the reference is nonzero. The target retains both
	// margins so each reference sample contributes once, including at a seam.
	fn accumulate(&mut self, count: usize) {
		let n = (count + 2 * self.radius).next_power_of_two();
		let fft = self.fft.plan_fft_forward(n);
		let mut x = fft.make_input_vec();
		let mut a = fft.make_output_vec();
		let mut b = fft.make_output_vec();
		for (dst, p) in x.iter_mut().zip(&self.pairs).skip(self.radius).take(count) {
			*dst = f64::from(p[0]);
		}
		fft.process(&mut x, &mut a).expect("matching FFT buffers");
		x.fill(0.0);
		for (v, p) in x.iter_mut().zip(&self.pairs) {
			*v = f64::from(p[1]);
		}
		fft.process(&mut x, &mut b).expect("matching FFT buffers");
		for (v, w) in a.iter_mut().zip(b) {
			*v = v.conj() * w;
		}
		self.fft
			.plan_fft_inverse(n)
			.process(&mut a, &mut x)
			.expect("matching FFT buffers");
		for (index, sum) in self.cross.iter_mut().enumerate() {
			*sum += x[(n + index - self.radius) % n] / n as f64;
		}
		self.pairs.drain(..count);
	}

	pub fn finish(mut self) -> Alignment {
		let tail = (self.pairs.len() - self.radius).min(self.block);
		if tail > 0 {
			self.accumulate(tail);
		}
		// A final incomplete right margin may still contain reference samples.
		if self.pairs.len() > self.radius {
			self.accumulate(self.pairs.len() - self.radius);
		}
		let abstain = |reason, correlation, alternative| Alignment {
			status: "abstained",
			reason: Some(reason),
			lag_samples: None,
			inverted: None,
			correlation,
			alternative,
		};
		let n = self.count as f64;
		if self.count < 64 {
			return abstain("too few samples", 0.0, 0.0);
		}
		let ac = |i: usize| self.energy[i] - self.sum[i].powi(2) / n;
		if ac(0) <= n * 1e-14 || ac(1) <= n * 1e-14 {
			return abstain(SILENT_LAYER, 0.0, 0.0);
		}
		let norm = (ac(0) * ac(1)).sqrt();
		let mean = self.sum.map(|s| s / n);
		// Normalize to the energy of the whole passage so nearly empty overlap
		// at the edges cannot win merely because two samples happen to agree.
		let radius = self.radius.min(self.count / 2);
		let scores = &mut self.cross[self.radius - radius..=self.radius + radius];
		// Subtract each channel's DC component on the actual overlap, before
		// zero padding. Remove one more pair of endpoints at each larger lag.
		let mut head = [0.0_f64; 2];
		let mut tail = [0.0_f64; 2];
		for lag in 0..=radius {
			if lag > 0 {
				for ch in 0..2 {
					head[ch] += f64::from(self.first[lag - 1][ch]);
					tail[ch] += f64::from(self.pairs[self.radius - lag][ch]);
				}
			}
			let bias = mean[0] * mean[1] * (n + lag as f64);
			let adjusted = |i: usize, j: usize, v: f64| {
				((v - bias + mean[i] * head[j] + mean[j] * tail[i]) / norm).clamp(-1.0, 1.0)
			};
			scores[radius + lag] = adjusted(0, 1, scores[radius + lag]);
			if lag > 0 {
				scores[radius - lag] = adjusted(1, 0, scores[radius - lag]);
			}
		}
		let best = (0..scores.len())
			.max_by(|&i, &j| scores[i].abs().total_cmp(&scores[j].abs()))
			.unwrap();
		let corr = scores[best];
		let alternative = (0..scores.len())
			.filter(|&i| {
				let sign = scores[i].signum();
				i != best
					&& (i == 0 || scores[i].abs() >= sign * scores[i - 1])
					&& (i + 1 == scores.len() || scores[i].abs() >= sign * scores[i + 1])
			})
			.map(|i| scores[i].abs())
			.fold(0.0, f64::max);
		if corr.abs() < 0.6 {
			return abstain("weak correlation", corr, alternative);
		}
		if alternative >= 0.95 * corr.abs() {
			return abstain("ambiguous lag or polarity", corr, alternative);
		}
		Alignment {
			status: "matched",
			reason: None,
			lag_samples: Some(best as i64 - radius as i64),
			inverted: Some(corr < 0.0),
			correlation: corr,
			alternative,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn noise(mut state: u32) -> impl Iterator<Item = f32> {
		std::iter::from_fn(move || {
			state = state.wrapping_mul(1664525).wrapping_add(1013904223);
			Some(state as i32 as f32 / i32::MAX as f32)
		})
	}

	#[test]
	fn signed_lag_and_polarity_across_block_boundaries() {
		for length in [700, 16384 + 97, 50000] {
			let input: Vec<_> = noise(32).take(length).collect();
			for lag in [-37_i64, 0, 37] {
				let mut a = AlignmentAnalyzer::new(64);
				for (i, &x) in input.iter().enumerate() {
					let y = input
						.get((i as i64 - lag) as usize)
						.copied()
						.unwrap_or_default();
					a.push(x, -0.5 * y);
				}
				let result = a.finish();
				assert_eq!(result.lag_samples, Some(lag), "{result:?}");
				assert_eq!(result.inverted, Some(true));
				assert!(result.correlation < -0.9);
			}
		}
	}

	#[test]
	fn handles_dc_offset_and_a_transient_on_the_block_seam() {
		let mut a = AlignmentAnalyzer::new(480);
		for i in 0..33000 {
			let reference = if i == 16383 { 0.72 } else { 0.7 };
			let target = if i == 16420 { -0.21 } else { -0.25 };
			a.push(reference, target);
		}
		let r = a.finish();
		assert_eq!(r.lag_samples, Some(37), "{r:?}");
		assert_eq!(r.inverted, Some(false));
	}

	#[test]
	fn abstains_on_noise_silence_and_repeated_cycles() {
		for (a, b) in [
			(
				noise(12).take(10000).collect::<Vec<_>>(),
				noise(13).take(10000).collect(),
			),
			(vec![0.0; 1000], vec![1.0; 1000]),
			([1.0, -1.0].repeat(500), [1.0, -1.0].repeat(500)),
		] {
			let mut analyzer = AlignmentAnalyzer::new(96);
			for (x, y) in a.into_iter().zip(b) {
				analyzer.push(x, y);
			}
			let r = analyzer.finish();
			assert!(r.lag_samples.is_none() && r.inverted.is_none(), "{r:?}");
		}
	}
}
