//! Conservative inhalation candidates for isolated vocals. A sustained, aperiodic
//! sound with a changing envelope is a better candidate than brightness alone.
//! Keep sibilants and short consonant bursts out of the editable interior.

use realfft::RealFftPlanner;

/// Both speech analysis paths use a band-limited mono input at this rate.
pub const RATE: u32 = 16_000;

#[derive(Debug, Clone, Copy)]
pub struct Breath {
	/// Seconds relative to the supplied signal, with a guard at each edge.
	pub start: f64,
	pub end: f64,
	/// Relative evidence from duration, spectral spread and envelope shape.
	/// This score is not a calibrated probability.
	pub score: f64,
}

const HOP: usize = 160;
const WINDOW: usize = 512;

struct Frame {
	level: f64,
	diffuse: bool,
}

/// Inspect mono samples at [RATE]. Inputs shorter than an analysis frame yield
/// no candidates. Quiet tails and transitions to voiced or sibilant sounds
/// terminate a run rather than being included in its gain edit.
pub fn detect(mono: &[f32]) -> Vec<Breath> {
	let fft = RealFftPlanner::<f64>::new().plan_fft_forward(WINDOW);
	let mut buffer = fft.make_input_vec();
	let mut spectrum = fft.make_output_vec();
	let mut scratch = fft.make_scratch_vec();
	let window: Vec<_> = (0..WINDOW)
		.map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / WINDOW as f64).cos())
		.collect();
	let mut frames = Vec::new();
	for samples in mono.windows(WINDOW).step_by(HOP) {
		for ((x, &s), &w) in buffer.iter_mut().zip(samples).zip(&window) {
			*x = f64::from(s) * w;
		}
		fft.process_with_scratch(&mut buffer, &mut spectrum, &mut scratch)
			.expect("buffers match FFT plan");
		let (mut sum, mut maximum, mut low, mut high) = (0.0, 0.0_f64, 0.0, 0.0);
		for (i, bin) in spectrum.iter().enumerate() {
			let p = bin.norm_sqr();
			sum += p;
			maximum = maximum.max(p);
			if i < 10 {
				low += p;
			} else if i >= 128 {
				high += p;
			}
		}
		// With this window the mean square gain is 3/8. Reject tonal
		// peaks, low-frequency rumble and noise dominated by the sibilant band.
		let power = sum * 2.0 / (0.375 * (WINDOW * WINDOW) as f64);
		frames.push(Frame {
			level: 10.0 * power.max(1e-12).log10(),
			diffuse: maximum < 0.18 * sum && low < 0.45 * sum && high < 0.63 * sum,
		});
	}
	if frames.is_empty() {
		return Vec::new();
	}
	let mut levels: Vec<_> = frames.iter().map(|f| f.level).collect();
	levels.sort_unstable_by(f64::total_cmp);
	let peak = levels[levels.len() - 1];
	// Bound the noise estimate for dense takes with very few true pauses.
	let noise = levels[levels.len() / 10];
	let floor = (noise + 8.0).min(peak - 24.0).max(peak - 44.0).max(-68.0);
	let active = |f: &Frame| f.diffuse && f.level > floor;
	let mut result = Vec::new();
	let mut i = 0;
	while i < frames.len() {
		if !active(&frames[i]) {
			i += 1;
			continue;
		}
		let first = i;
		while i < frames.len() && active(&frames[i]) {
			i += 1;
		}
		let run = &frames[first..i];
		let n = run.len();
		if !(16..=145).contains(&n) {
			continue;
		}
		let mean = |part: &[Frame]| part.iter().map(|f| f.level).sum::<f64>() / part.len() as f64;
		let edge = (n / 5).clamp(3, 10);
		let center = mean(&run[edge..n - edge]);
		let rise = center - mean(&run[..edge]);
		let fall = center - mean(&run[n - edge..]);
		// Require an audible rise or fall. Continuous hiss, even a long one,
		// is not enough evidence. A flat onset directly after speech is suspect.
		let shape = rise.max(fall);
		if shape < 3.0 || rise.min(fall) < -5.0 {
			continue;
		}
		let mut score = 0.45
			+ 0.20 * (n as f64 / 30.0).min(1.0)
			+ 0.2 * (shape / 9.0).min(1.0)
			+ 0.15 * (rise.min(fall) / 5.0).clamp(0.0, 1.0);
		// Frames straddling a cut into silence make even constant noise
		// look tapered. Check the envelope again using only whole windows
		// inside the sound. A flat interior is for review only.
		let guard = WINDOW.div_ceil(HOP);
		let inside = &run[guard..n - guard];
		let k = (inside.len() / 4).clamp(2, 8);
		let mid = mean(&inside[k..inside.len() - k]);
		let slope = mid - mean(&inside[..k]).min(mean(&inside[inside.len() - k..]));
		if slope < 2.0 {
			score = score.min(0.6);
		}
		// Keep a full window between the edit and the neighbouring sounds.
		let start = (first * HOP + WINDOW) as f64 / f64::from(RATE);
		let end = (i * HOP) as f64 / f64::from(RATE);
		result.push(Breath { start, end, score });
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;

	fn noise(n: usize) -> Vec<f32> {
		let mut x = 97u32;
		(0..n)
			.map(|_| {
				x = x.wrapping_mul(1664525).wrapping_add(1013904223);
				(x as f32 / u32::MAX as f32 - 0.5) * 0.2
			})
			.collect()
	}

	#[test]
	fn rejects_tone_hiss_silence_and_short_bursts() {
		assert!(detect(&[]).is_empty());
		assert!(detect(&vec![0.0; 32000]).is_empty());
		assert!(detect(&noise(16000)).is_empty());
		let tone: Vec<_> = (0..16000).map(|i| (i as f32 * 0.11).sin()).collect();
		assert!(detect(&tone).is_empty());
		let mut burst = vec![0.0; 3200];
		burst.extend(noise(1400));
		burst.extend(vec![0.0; 3200]);
		assert!(detect(&burst).is_empty());
	}

	#[test]
	fn silent_boundaries_do_not_turn_steady_hiss_into_an_inhale() {
		for duration in [3200, 8000, 12800] {
			let mut v = vec![0.0; 3200];
			v.extend(noise(duration));
			v.extend(vec![0.0; 3200]);
			let candidates = detect(&v);
			assert!(candidates.iter().all(|b| b.score < 0.75), "{candidates:?}");
			if duration == 3200 {
				assert_eq!(candidates.len(), 1);
			}
		}
	}

	#[test]
	fn fricatives_next_to_a_flat_noise_burst_are_never_editable() {
		let consonant: Vec<_> = noise(2401).windows(2).map(|w| w[0] - w[1]).collect();
		for (before, after) in [(true, false), (false, true), (true, true)] {
			let mut v = vec![0.0; 3200];
			if before {
				v.extend_from_slice(&consonant);
			}
			v.extend(noise(3200));
			if after {
				v.extend_from_slice(&consonant);
			}
			v.extend(vec![0.0; 3200]);
			let candidates = detect(&v);
			assert!(candidates.iter().all(|b| b.score < 0.75), "{candidates:?}");
		}
	}

	#[test]
	fn separates_inhale_from_adjacent_bright_consonant() {
		let mut v = vec![0.0; 3200];
		let n = noise(16000);
		for i in 0..8000 {
			let envelope = (std::f32::consts::PI * i as f32 / 8000.0).sin();
			v.push(envelope * (n[i] + n[i + 1]) * 0.4);
		}
		// A sustained bright fricative touches the inhale.
		v.extend(n.windows(2).take(4500).map(|w| w[0] - w[1]));
		v.extend(vec![0.0; 1600]);
		let found = detect(&v);
		assert_eq!(found.len(), 1, "{found:?}");
		let b = found[0];
		assert!(b.start > 0.2 && b.start < 0.32 && b.end > 0.58 && b.end < 0.7);
		assert!(b.score > 0.75);
	}
}
