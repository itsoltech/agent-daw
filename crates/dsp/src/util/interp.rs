//! Polyphase windowed-sinc resampling for sample playback. The same filter follows
//! pitch continuously in both directions. Integer reads at native speed bypass it.

use std::f64::consts::PI;
use std::sync::OnceLock;

/// Highest playback ratio tracked by the anti-alias filter.
pub const MAX_SINC_RATIO: f64 = 8.0;
/// Historical crossover retained for source compatibility. [`read`] no longer switches
/// to Hermite interpolation.
pub const HERMITE_MAX_RATIO: f64 = 1.25;

const TAPS: usize = 56;
const PHASES: usize = 64;
const STEPS: usize = 64;
const MARGIN: f64 = 0.085;

/// Pre-normalized kernels. Lower cutoff octaves need longer filters. Each
/// bank includes both endpoints on the same phase grid as its neighbours.
pub struct SincTable {
	high: Bank<TAPS>,
	mid: Bank<{ TAPS * 2 }>,
	low: Bank<{ TAPS * 4 }>,
}

impl SincTable {
	/// Warm once off the audio thread, as both sampler constructors do.
	pub fn global() -> &'static Self {
		static TABLE: OnceLock<SincTable> = OnceLock::new();
		TABLE.get_or_init(|| Self {
			high: Bank::new(0.5),
			mid: Bank::new(0.25),
			low: Bank::new((1.0 - MARGIN) / MAX_SINC_RATIO),
		})
	}
}

struct Bank<const N: usize> {
	rows: Vec<[f32; N]>,
}

impl<const N: usize> Bank<N> {
	const CUTOFF_SCALE: usize = STEPS * N / TAPS;

	fn new(min_cutoff: f64) -> Self {
		let steps = (STEPS as f64 - min_cutoff * Self::CUTOFF_SCALE as f64).ceil() as usize;
		let mut rows = Vec::with_capacity((steps + 1) * (PHASES + 1));
		for step in 0..=steps {
			let fc = (STEPS - step) as f64 / Self::CUTOFF_SCALE as f64;
			// Target 14 zero crossings on each side in the faster octaves.
			// At a bank boundary the longer kernel is exactly the shorter one
			// padded with zeros, so crossing it cannot make a timbre step.
			let half = (TAPS as f64 / (4.0 * fc)).clamp(TAPS as f64 / 2.0, N as f64 / 2.0);
			for phase in 0..=PHASES {
				let frac = phase as f64 / PHASES as f64;
				let mut row = [0.0; N];
				let mut norm = 0.0;
				for (i, w) in row.iter_mut().enumerate() {
					let x = i as f64 + 1.0 - (N / 2) as f64 - frac;
					if x.abs() >= half {
						continue;
					}
					let sinc = if x == 0.0 {
						fc
					} else {
						(PI * x * fc).sin() / (PI * x)
					};
					let c = (PI * x / half).cos();
					// Blackman window.
					let weight = sinc * (0.34 + c * (0.5 + 0.16 * c));
					*w = weight as f32;
					norm += weight;
				}
				for w in &mut row {
					*w /= norm as f32;
				}
				rows.push(row);
			}
		}
		Self { rows }
	}

	#[inline]
	fn read<const C: usize>(
		&self,
		data: [&[f32]; C],
		center: i64,
		phase: f64,
		fc: f64,
	) -> [f32; C] {
		// Interpolate first along phase (a), then cutoff (b). Phase 1 is the
		// shifted phase-0 kernel, so this also interpolates across frame wraps.
		let offset = STEPS as f64 - fc * Self::CUTOFF_SCALE as f64;
		let step = (offset as usize).min(self.rows.len() / (PHASES + 1) - 2);
		let b = (offset - step as f64) as f32;
		let p = phase * PHASES as f64;
		let phase = (p as usize).min(PHASES - 1);
		let a = (p - phase as f64) as f32;
		let i = step * (PHASES + 1) + phase;
		let rows = [
			&self.rows[i],
			&self.rows[i + 1],
			&self.rows[i + PHASES + 1],
			&self.rows[i + PHASES + 2],
		];
		let first = center + 1 - (N / 2) as i64;
		if first < 0 || data.iter().any(|d| d.len() < first as usize + N) {
			return edge(data, first, rows, a, b);
		}
		let src = data.map(|d| d[first as usize..].first_chunk::<N>().unwrap());
		convolve(src, rows, a, b)
	}
}

// Only the first and last few frames need a zero-padded copy.
#[cold]
fn edge<const C: usize, const N: usize>(
	data: [&[f32]; C],
	first: i64,
	rows: [&[f32; N]; 4],
	a: f32,
	b: f32,
) -> [f32; C] {
	let src = data.map(|d| std::array::from_fn(|j| at(d, first + j as i64)));
	convolve(src.each_ref(), rows, a, b)
}

#[inline]
fn convolve<const C: usize, const N: usize>(
	src: [&[f32; N]; C],
	[w00, w01, w10, w11]: [&[f32; N]; 4],
	a: f32,
	b: f32,
) -> [f32; C] {
	// Eight parallel partial sums allow SIMD without architecture-specific code.
	const { assert!(N.is_multiple_of(8)) };
	let mut acc = [[0.0; 8]; C];
	let (a00, a01, a10, a11) = ((1.0 - a) * (1.0 - b), a * (1.0 - b), (1.0 - a) * b, a * b);
	for (group, block) in w00.as_chunks::<8>().0.iter().enumerate() {
		for (lane, &base) in block.iter().enumerate() {
			let j = group * 8 + lane;
			let w = if b == 0.0 {
				base * a00 + w01[j] * a01
			} else {
				(base * a00 + w01[j] * a01) + (w10[j] * a10 + w11[j] * a11)
			};
			for c in 0..C {
				acc[c][lane] += src[c][j] * w;
			}
		}
	}
	acc.map(|v| v.into_iter().sum())
}

#[inline]
fn at(data: &[f32], i: i64) -> f32 {
	if i < 0 {
		0.0
	} else {
		data.get(i as usize).copied().unwrap_or(0.0)
	}
}

#[inline]
fn channels<const C: usize>(data: [&[f32]; C], pos: f64, ratio: f64) -> [f32; C] {
	let base = pos.floor();
	let phase = pos - base;
	if ratio <= 1.0 && phase == 0.0 {
		return data.map(|d| at(d, base as i64));
	}
	let reach = (TAPS * 2) as f64;
	if !(pos >= -reach && pos < data[0].len() as f64 + reach && ratio.is_finite()) {
		return [0.0; C];
	}
	// Leave room for the transition band below output Nyquist. Fade this
	// margin in from unity so small pitch bends cannot change filter abruptly.
	let rate = ratio.clamp(1.0, MAX_SINC_RATIO);
	let fc = (1.0 - MARGIN * ((rate - 1.0) * 10.0).min(1.0)) / rate;
	let table = SincTable::global();
	if fc >= 0.5 {
		table.high.read(data, base as i64, phase, fc)
	} else if fc >= 0.25 {
		table.mid.read(data, base as i64, phase, fc)
	} else {
		table.low.read(data, base as i64, phase, fc)
	}
}

/// Read at fractional frame `pos`, advancing `ratio` frames per output sample.
/// Out-of-range taps read as silence, without renormalizing the remaining taps.
/// Warm [`SincTable::global`] once before realtime use.
#[inline]
pub fn read(data: &[f32], pos: f64, ratio: f64) -> f32 {
	channels([data], pos, ratio)[0]
}

/// Share the same kernel and fractional position across both channels.
#[inline]
pub(crate) fn read_stereo(left: &[f32], right: &[f32], pos: f64, ratio: f64) -> (f32, f32) {
	let [l, r] = channels([left, right], pos, ratio);
	(l, r)
}

/// Catmull-Rom / cubic Hermite through `xm1, x0, x1, x2` at `t` in `0..1`.
#[inline]
pub fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
	let c1 = 0.5 * (x1 - xm1);
	let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
	let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
	((c3 * t + c2) * t + c1) * t + x0
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hermite_hits_the_samples_and_is_smooth() {
		assert_eq!(hermite(0.0, 1.0, 2.0, 3.0, 0.0), 1.0);
		assert!((hermite(0.0, 1.0, 2.0, 3.0, 0.5) - 1.5).abs() < 1e-6);
		assert!((hermite(0.0, 1.0, 2.0, 3.0, 1.0) - 2.0).abs() < 1e-6);
	}

	#[test]
	fn sinc_reads_dc_and_slow_sines_faithfully() {
		let dc = vec![0.5f32; 400];
		assert!((read(&dc, 200.3, 3.0) - 0.5).abs() < 1e-3);
		let sine: Vec<f32> = (0..2000).map(|n| (n as f32 * 0.01).sin()).collect();
		for pos in [500.25, 777.9, 1234.5] {
			let want = (pos as f32 * 0.01).sin();
			assert!((read(&sine, pos, 2.0) - want).abs() < 2e-3, "{pos}");
			assert!((read(&sine, pos, 1.0) - want).abs() < 1e-3, "{pos}");
		}
	}

	#[test]
	fn sinc_suppresses_content_above_the_output_nyquist() {
		// A tone at 0.4 cycles/frame read 3x faster would alias; the kernel removes it.
		let hf: Vec<f32> = (0..4000)
			.map(|n| (std::f32::consts::TAU * 0.4 * n as f32).sin())
			.collect();
		let peak = (0..300)
			.map(|k| read(&hf, 1000.0 + k as f64 * 3.0, 3.0).abs())
			.fold(0.0f32, f32::max);
		assert!(peak < 0.05, "aliasing {peak}");
	}

	#[test]
	fn outside_reads_silence() {
		assert_eq!(read(&[1.0, 1.0], -10.0, 1.0), 0.0);
		assert_eq!(read(&[1.0, 1.0], 50.0, 2.0), 0.0);
	}

	#[test]
	fn native_reads_are_exact_and_edges_are_zero_extended() {
		let data = [-0.0f32, 0.43, -1.0, 0.002, 0.99];
		for (i, &v) in data.iter().enumerate() {
			assert_eq!(read(&data, i as f64, 1.0).to_bits(), v.to_bits());
		}
		for &len in &[0, 1, data.len()] {
			let mut padded = [0.0; 320];
			padded[128..128 + len].copy_from_slice(&data[..len]);
			for rate in [0.75, 1.0, 1.2, 2.0, 5.3, 8.0] {
				for pos in [-1.25, -0.5, 0.0, 0.375, 4.25, 5.75] {
					assert_eq!(
						read(&data[..len], pos, rate),
						read(&padded, pos + 128.0, rate)
					);
				}
			}
		}
	}

	#[test]
	fn continuous_across_rate_boundaries_and_whole_frames() {
		let mut impulse = [0.0; 320];
		impulse[160] = 1.0;
		let alternating = std::array::from_fn::<_, 320, _>(|i| if i % 2 == 0 { 1.0 } else { -1.0 });
		let margin = 1.0 - MARGIN;
		let eps = 1e-9;
		for data in [&impulse, &alternating] {
			for rate in [
				1.0,
				1.1,
				1.25,
				margin / 0.75,
				margin / 0.5,
				margin / 0.25,
				MAX_SINC_RATIO,
			] {
				for frac in [0.0, 0.0078125, 0.291, 0.499, 0.801, 0.999] {
					let pos = 160.0 + frac;
					let sample = read(data, pos, rate);
					for delta in [-eps, eps] {
						assert!(
							(read(data, pos, rate + delta) - sample).abs() < 1e-6,
							"rate {rate} phase {frac}"
						);
						assert!(
							(read(data, pos + delta, rate) - sample).abs() < 1e-6,
							"phase {frac} rate {rate}"
						);
					}
				}
			}
		}
	}

	// Hann-windowed amplitude, allowing non-integer frequencies in the test window.
	fn amplitude(samples: &[f32], cycles_per_frame: f64) -> f64 {
		let (mut x, mut y) = (0.0, 0.0);
		for (i, &v) in samples.iter().enumerate() {
			let angle = 2.0 * PI * i as f64;
			let window = 1.0 - (angle / samples.len() as f64).cos();
			let (sin, cos) = (angle * cycles_per_frame).sin_cos();
			x += f64::from(v) * window * cos;
			y += f64::from(v) * window * sin;
		}
		2.0 * x.hypot(y) / samples.len() as f64
	}

	fn tone(hz: f64, rate: f64) -> Vec<f32> {
		let source: Vec<_> = (0..(4096.0 * rate) as usize + 256)
			.map(|i| (2.0 * PI * i as f64 * hz / 48_000.0).sin() as f32)
			.collect();
		(0..4096)
			.map(|i| read(&source, 128.0 + f64::from(i) * rate, rate))
			.collect()
	}

	#[test]
	fn transposition_preserves_the_tone_and_rejects_its_image() {
		// 16 kHz at +3 semitones should give 19.03 kHz, with the old 9.95 kHz
		// interpolation image (previously -16 dB) below -80 dB.
		for rate in [0.917, 1.05, 2.0f64.powf(0.25), 1.25, 1.25001] {
			let output = tone(16_000.0, rate);
			let main = amplitude(&output, rate / 3.0);
			let image = amplitude(&output, 2.0 * rate / 3.0);
			assert!((main - 1.0).abs() < 0.03, "{rate} main {main}");
			assert!(image < 1e-4, "{rate} image {image}");
		}
	}

	#[test]
	fn faster_reads_reject_foldover_even_at_integer_positions() {
		for (hz, rate) in [
			(21_000.0, 2.0f64.powf(0.25)),
			(16_000.0, 2.0),
			(6_500.0, 4.0),
			(6_500.0, 8.0),
		] {
			let alias = amplitude(&tone(hz, rate), hz * rate / 48_000.0);
			assert!(alias < 0.001, "rate {rate} alias {alias}");
		}
	}
}
