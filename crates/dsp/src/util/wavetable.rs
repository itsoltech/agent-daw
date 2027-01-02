//! Built-in and imported morphing wavetables (the poly synth's "Wavetable" oscillator).
//!
//! Each table is [`FRAMES`] single-cycle frames; a position `0..=1` morphs
//! linearly between neighbouring frames. Every frame is stored as [`LEVELS`]
//! band-limited copies (mipmaps by harmonic truncation: level `k` keeps the
//! first `MAX_HARMONICS >> k` harmonics), and the player picks the level whose
//! highest harmonic stays below Nyquist, so high notes do not alias. The
//! built-ins are generated once per process on first use. Imported tables are
//! compiled separately. Both use FFTs off the audio thread.
//! Levels brighter than a table's spectrum share its full-band cycle.
//! Playback only reads the selected table and two adjacent frames.

use std::f64::consts::{PI, TAU};
use std::sync::OnceLock;

/// Frames per table.
pub const FRAMES: usize = 32;
/// Harmonics of the brightest mipmap level.
pub const MAX_HARMONICS: usize = 512;
/// Mipmap levels: 512, 256, ... 1 harmonics.
pub const LEVELS: usize = 10;
/// Smallest stored cycle (keeps linear interpolation oversampled).
const MIN_SIZE: usize = 64;
/// Samples per mono cycle in an embedded user table.
const USER_CYCLE: usize = 2_048;

/// Names of the built-in tables, by index (the `oscN_table` param).
pub const TABLE_NAMES: [&str; 16] = [
	"Basic",
	"PWM",
	"Formant",
	"Harmonics",
	"Digital",
	"Sub Drive",
	"Reese",
	"Growl",
	"Acid",
	"Wavefold",
	"FM Bell",
	"Pluck",
	"Glass",
	"Brass",
	"Air",
	"Comb Saw",
];
pub const N_TABLES: usize = TABLE_NAMES.len();
/// What each table morphs through as its position goes 0 -> 1 (for the AI and tooltips).
pub const TABLE_DESCRIPTIONS: [&str; N_TABLES] = [
	"sine -> triangle -> saw -> square",
	"square -> narrow pulse (pulse-width sweep)",
	"vowel formants a -> e -> i -> o -> u",
	"a bright partial sweeping up the harmonic series over a fundamental",
	"hard-synced, bit-reduced saw (sync ratio 1 -> 7.5)",
	"sine sub -> asymmetrically saturated bass",
	"twin saws moving apart in phase over a steady bass fundamental",
	"two throat resonances moving towards each other over a low drone",
	"resonant low-pass sweep opening over a saw",
	"rounded sine -> deep wavefolding",
	"bell tone with widening FM sidebands (5:1 ratio)",
	"muted string -> bright pluck near the bridge",
	"soft chime -> shimmering octaves and fifths",
	"mellow horn -> bright brass buzz",
	"soft tone -> diffuse high harmonics",
	"saw with moving comb-filter notches",
];

/// One mipmap level: `FRAMES` cycles of `size` samples, each followed by a
/// guard sample (= its first) so interpolation never wraps.
struct Level {
	size: usize,
	data: Vec<f32>,
}

pub struct Table {
	first_level: usize,
	levels: Vec<Level>,
}

impl Table {
	/// The level whose highest harmonic stays below Nyquist at `inc`
	/// cycles/sample.
	#[inline]
	pub fn level_for(inc: f32) -> usize {
		let mut k = 0;
		while k < LEVELS - 1 && (MAX_HARMONICS >> k) as f32 * inc > 0.5 {
			k += 1;
		}
		k
	}

	/// One sample at `phase` (cycles, `0..1`) and morph `position` (`0..=1`)
	/// from mipmap `level`: linear between samples and between frames.
	#[inline]
	pub fn sample(&self, level: usize, position: f32, phase: f32) -> f32 {
		let lv = &self.levels[level.min(LEVELS - 1).saturating_sub(self.first_level)];
		let fpos = position.clamp(0.0, 1.0) * (FRAMES - 1) as f32;
		let f0 = (fpos as usize).min(FRAMES - 2);
		let ff = fpos - f0 as f32;
		let x = phase.rem_euclid(1.0) * lv.size as f32;
		let i = (x as usize).min(lv.size - 1);
		let fr = x - i as f32;
		let stride = lv.size + 1;
		let a0 = lv.data[f0 * stride + i];
		let a1 = lv.data[f0 * stride + i + 1];
		let b0 = lv.data[(f0 + 1) * stride + i];
		let b1 = lv.data[(f0 + 1) * stride + i + 1];
		let s0 = a0 + (a1 - a0) * fr;
		let s1 = b0 + (b1 - b0) * fr;
		s0 + (s1 - s0) * ff
	}
}

pub struct Wavetables {
	tables: Vec<Table>,
}

impl Wavetables {
	/// Table `index` (clamped to the last one).
	#[inline]
	pub fn table(&self, index: usize) -> &Table {
		&self.tables[index.min(self.tables.len() - 1)]
	}
}

/// The built-in tables, generated on first call (call it off the audio thread
/// first: `PolySynth::new` does).
pub fn tables() -> &'static Wavetables {
	static TABLES: OnceLock<Wavetables> = OnceLock::new();
	TABLES.get_or_init(|| Wavetables {
		tables: (0..N_TABLES).map(build_table).collect(),
	})
}

/// Compile 1–32 concatenated mono cycles of 2048 samples each, off the audio thread.
/// Remove DC and normalize each source cycle before interpolating its mipmaps
/// across [`FRAMES`]. The first and last cycles stay at positions 0 and 1.
pub fn user_table(frames: &[f32]) -> Result<Table, &'static str> {
	let (cycles, remainder) = frames.as_chunks::<USER_CYCLE>();
	if cycles.is_empty() || cycles.len() > FRAMES || !remainder.is_empty() {
		return Err("Use 1 to 32 wavetable cycles of 2048 samples each");
	}
	if !frames.iter().all(|x| (-1.0..=1.0).contains(x)) {
		return Err("Wavetable samples must be finite and between -1 and 1");
	}
	let mut spectra = Vec::with_capacity(frames.len() / USER_CYCLE);
	for cycle in frames.as_chunks::<USER_CYCLE>().0 {
		let samples = cycle.iter().copied().map(f64::from).collect();
		let spectrum = analyze_samples(samples, MAX_HARMONICS);
		// Ignore rounding noise below -140 dB relative to a full-scale sine.
		// Otherwise discarding DC or upper bins can turn a silent cycle into
		// full-scale noise when its remaining harmonics are normalized.
		let power: f64 = spectrum.iter().map(|&(a, b)| a * a + b * b).sum();
		if power <= 1e-14 {
			return Err("Wavetable cycle is silent or has no usable harmonics");
		}
		spectra.push(spectrum);
	}
	Ok(build_levels(&spectra, 8))
}

/// The waveform of `table` at `position` over one cycle, `out.len()` points
/// (`out[i]` at phase `i / len`), read from the brightest level exactly as
/// the oscillator plays a low note. For the editor's picture.
pub fn wavetable_frame(table: usize, position: f32, out: &mut [f32]) {
	let t = tables().table(table);
	let n = out.len().max(1) as f32;
	for (i, y) in out.iter_mut().enumerate() {
		*y = t.sample(0, position, i as f32 / n);
	}
}

/// A phase accumulator reading a [`Table`].
#[derive(Debug, Clone, Copy, Default)]
pub struct WavetableOsc {
	phase: f32,
}

impl WavetableOsc {
	pub fn set_phase(&mut self, phase: f32) {
		self.phase = phase.rem_euclid(1.0);
	}

	/// One sample, then advances by `inc` cycles/sample. `level` comes from
	/// [`Table::level_for`] (computed at control rate by the caller).
	#[inline]
	pub fn next(&mut self, table: &Table, level: usize, position: f32, inc: f32) -> f32 {
		let y = table.sample(level, position, self.phase);
		self.phase += inc;
		if self.phase >= 1.0 {
			self.phase -= self.phase.floor();
		}
		y
	}
}

/// Harmonic `n` (1-based) of a frame: `(cos, sin)` amplitudes.
type Spectrum = Vec<(f64, f64)>;

fn build_table(index: usize) -> Table {
	let spectra: Vec<Spectrum> = (0..FRAMES)
		.map(|f| frame_spectrum(index, f as f64 / (FRAMES - 1) as f64))
		.collect();
	// Keep the original tables' sampling grid intact. Oversample newer
	// tones more densely to reduce interpolation images on strong partials.
	build_levels(&spectra, if index < 5 { 4 } else { 8 })
}

fn build_levels(spectra: &[Spectrum], oversampling: usize) -> Table {
	// Short spectra do not need ten separate buffers.
	let bandwidth = spectra.iter().map(Vec::len).max().unwrap();
	let first_level = (MAX_HARMONICS / bandwidth).ilog2() as usize;
	let mut levels = Vec::with_capacity(LEVELS - first_level);
	let mut scales = vec![1.0_f64; spectra.len()];
	for k in first_level..LEVELS {
		let harmonics = MAX_HARMONICS >> k;
		let size = (harmonics * oversampling).max(MIN_SIZE);
		let mut data = Vec::with_capacity(FRAMES * (size + 1));
		for (f, spectrum) in spectra.iter().enumerate() {
			let cycle = synthesize(spectrum, harmonics, size);
			if k == first_level {
				// Normalize every frame's full-band peak to 1 (all levels share
				// the scale, so switching level never jumps in loudness).
				let peak = cycle.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
				scales[f] = if peak > 1e-9 { 1.0 / peak } else { 1.0 };
			}
			data.extend(cycle.iter().map(|x| (x * scales[f]) as f32));
			data.push((cycle[0] * scales[f]) as f32);
		}
		if spectra.len() < FRAMES {
			expand_cycles(&mut data, size + 1);
		}
		levels.push(Level { size, data });
	}
	Table {
		first_level,
		levels,
	}
}

/// Expand normalized cycles including their guard samples. Interpolating after
/// synthesis avoids repeated FFTs and preserves cancellation between opposite
/// phases instead of amplifying near-silent differences.
fn expand_cycles(data: &mut Vec<f32>, stride: usize) {
	let count = data.len() / stride;
	data.resize(FRAMES * stride, 0.0);
	// The sources for frame f are at or before f. Work backwards in place.
	for f in (1..FRAMES).rev() {
		let pos = f * (count - 1);
		let start = (pos / (FRAMES - 1)) * stride;
		let fraction = pos % (FRAMES - 1);
		if fraction == 0 {
			data.copy_within(start..start + stride, f * stride);
		} else {
			let t = fraction as f32 / (FRAMES - 1) as f32;
			for j in 0..stride {
				let a = data[start + j];
				let b = data[start + stride + j];
				data[f * stride + j] = a + t * (b - a);
			}
		}
	}
}

/// One cycle of `size` samples holding harmonics `1..=harmonics` of `spectrum`.
fn synthesize(spectrum: &Spectrum, harmonics: usize, size: usize) -> Vec<f64> {
	let mut re = vec![0.0; size];
	let mut im = vec![0.0; size];
	for (n, &(a, b)) in spectrum
		.iter()
		.enumerate()
		.take(harmonics.min(size / 2 - 1))
	{
		let h = n + 1;
		re[h] = a * 0.5;
		im[h] = -b * 0.5;
		re[size - h] = a * 0.5;
		im[size - h] = b * 0.5;
	}
	fft(&mut re, &mut im, 1.0);
	re
}

fn frame_spectrum(table: usize, pos: f64) -> Spectrum {
	match table {
		0 => analyze(MAX_HARMONICS, |t| basic(pos, t)),
		1 => analyze(MAX_HARMONICS, |t| {
			let width = 0.5 - 0.45 * pos;
			if t < width { 1.0 } else { -1.0 }
		}),
		2 => formant(pos),
		3 => harmonic_sweep(pos),
		4 => analyze(MAX_HARMONICS, |t| {
			let ratio = 1.0 + 6.5 * pos;
			let saw = 2.0 * (ratio * t).fract() - 1.0;
			let steps = 16.0 - 12.0 * pos;
			(saw * steps).round() / steps
		}),
		5 => analyze(64, |t| {
			let sub = (TAU * t).sin();
			let drive = 1.0 + 5.0 * pos;
			let driven = (drive * (sub + 0.22 * pos)).tanh();
			sub + pos * (driven - sub)
		}),
		6 => reese(pos),
		7 => growl(pos),
		8 => acid(pos),
		9 => analyze(32, |t| {
			let sine = (TAU * t).sin();
			// The dry component keeps the root audible through the folds.
			1.15 * sine + ((1.2 + 8.5 * pos) * sine).sin()
		}),
		10 => analyze(64, |t| {
			let phase = TAU * t;
			let modulator = (5.0 * phase).sin();
			0.95 * phase.sin() + (phase + (0.5 + 4.0 * pos) * modulator).sin()
		}),
		11 => pluck(pos),
		12 => glass(pos),
		13 => brass(pos),
		14 => air(pos),
		15 => comb_saw(pos),
		_ => unreachable!("only built-in tables are generated"),
	}
}

/// Sine -> triangle -> saw -> square, all rising through zero at phase 0.
fn basic(pos: f64, t: f64) -> f64 {
	let sine = (TAU * t).sin();
	let tri = if t < 0.25 {
		4.0 * t
	} else if t < 0.75 {
		2.0 - 4.0 * t
	} else {
		4.0 * t - 4.0
	};
	let saw = 2.0 * (t + 0.5).fract() - 1.0;
	let square = if t < 0.5 { 1.0 } else { -1.0 };
	let shapes = [sine, tri, saw, square];
	let x = pos.clamp(0.0, 1.0) * 3.0;
	let i = (x as usize).min(2);
	let f = x - i as f64;
	shapes[i] + (shapes[i + 1] - shapes[i]) * f
}

/// Vowel formants a, e, i, o, u (F1, F2, F3 in Hz) on a 110 Hz voice.
fn formant(pos: f64) -> Spectrum {
	const VOWELS: [[f64; 3]; 5] = [
		[800.0, 1_200.0, 2_500.0],
		[400.0, 2_000.0, 2_600.0],
		[300.0, 2_300.0, 3_000.0],
		[450.0, 800.0, 2_600.0],
		[325.0, 700.0, 2_500.0],
	];
	let x = pos.clamp(0.0, 1.0) * 4.0;
	let i = (x as usize).min(3);
	let f = x - i as f64;
	let formants: Vec<f64> = (0..3)
		.map(|k| (VOWELS[i][k] + (VOWELS[i + 1][k] - VOWELS[i][k]) * f) / 110.0)
		.collect();
	let gains = [1.0, 0.6, 0.25];
	(1..=MAX_HARMONICS)
		.map(|n| {
			let n = n as f64;
			let env: f64 = formants
				.iter()
				.zip(gains)
				.map(|(&h, g)| {
					let bw = 0.8 + 0.06 * h;
					g * (-0.5 * ((n - h) / bw).powi(2)).exp()
				})
				.sum();
			(0.0, (env + 0.03) / n.powf(0.6))
		})
		.collect()
}

/// A fundamental plus a bright partial cluster sweeping harmonics 2 -> 48.
fn harmonic_sweep(pos: f64) -> Spectrum {
	let centre = 2.0 + 46.0 * pos.clamp(0.0, 1.0);
	(1..=MAX_HARMONICS)
		.map(|n| {
			let n = n as f64;
			let fundamental = if n == 1.0 { 1.0 } else { 0.0 };
			let cluster = 0.8 * (-0.5 * ((n - centre) / 2.0).powi(2)).exp();
			(0.0, fundamental + cluster)
		})
		.collect()
}

/// Equal and opposite phase shifts on the saws give a cosine envelope.
/// Scanning the table produces beating without detuning the low end.
fn reese(pos: f64) -> Spectrum {
	let offset = 0.01 + 0.15 * pos;
	(1..=256)
		.map(|h| {
			let n = h as f64;
			let bass = if h == 1 { 0.5 } else { 0.0 };
			(0.0, bass + (TAU * offset * n).cos() / n.powf(0.9))
		})
		.collect()
}

fn growl(pos: f64) -> Spectrum {
	let throat = 3.5 + 8.0 * pos;
	let rasp = 29.0 - 12.0 * pos;
	(1..=64)
		.map(|h| {
			let n = h as f64;
			let drone = if h == 1 { 1.0 } else { 0.0 };
			let low = 0.48 * (-0.5 * ((n - throat) / 1.4).powi(2)).exp();
			let high = 0.22 * (-0.5 * ((n - rasp) / 2.5).powi(2)).exp();
			// Alternate the upper band's polarity to space the two bursts
			// half a cycle apart.
			(if h % 2 == 0 { high } else { -high }, drone + low)
		})
		.collect()
}

/// Apply a resonant second-order low-pass response to each saw partial,
/// including its phase lag, so the resonance passes smoothly between bins.
fn acid(pos: f64) -> Spectrum {
	let cutoff = 2.5 * (4.0 * pos).exp2();
	(1..=128)
		.map(|h| {
			let n = h as f64;
			let r = n / cutoff;
			let re = 1.0 - r * r;
			let im = r * 0.22;
			let gain = 1.0 / (n * (re * re + im * im));
			(-im * gain, re * gain)
		})
		.collect()
}

/// A triangular string displacement has nodes at multiples of the
/// reciprocal pluck position. Moving towards the bridge opens up the tone.
fn pluck(pos: f64) -> Spectrum {
	let distance = 0.025 + 0.4 * (1.0 - pos).powi(2);
	(1..=128)
		.map(|h| {
			let n = h as f64;
			((PI * n * distance).sin() / (n * n), 0.0)
		})
		.collect()
}

fn glass(pos: f64) -> Spectrum {
	let mut spectrum = vec![(0.0, 0.0); 32];
	spectrum[0].1 = 1.0;
	for octave in 0..5 {
		let n = 1 << octave;
		let shimmer = (0.25 + 0.75 * pos).powi(octave + 1);
		spectrum[2 * n - 1].1 = 0.46 * shimmer;
		if 3 * n <= spectrum.len() {
			spectrum[3 * n - 1].0 = 0.3 * shimmer;
		}
	}
	spectrum
}

fn brass(pos: f64) -> Spectrum {
	let cutoff = 3.0 + 38.0 * pos * pos;
	(1..=128)
		.map(|h| {
			let n = h as f64;
			let bell = 1.0 + 2.0 * pos * (-0.5 * ((n - 6.0) / 2.0).powi(2)).exp();
			(0.0, bell / (n * (1.0 + (n / cutoff).powi(2))))
		})
		.collect()
}

/// Fixed, dispersed phases give a noise-like texture that remains periodic
/// and phase coherent across neighbouring frames.
fn air(pos: f64) -> Spectrum {
	let centre = 12.0 + 110.0 * pos;
	(1..=256)
		.map(|h| {
			let n = h as f64;
			let body = if h == 1 { 1.0 } else { 0.0 };
			let spread =
				(0.015 + 0.095 * pos) * (-0.5 * ((n - centre) / (0.34 * centre)).powi(2)).exp();
			let (s, c) = (TAU * 0.381_966 * n * n).sin_cos();
			(c * spread, body + s * spread)
		})
		.collect()
}

/// A delayed, inverted tap cuts notches in the saw. Negative feedback
/// sharpens the peaks between them while a dry root anchors the pitch.
fn comb_saw(pos: f64) -> Spectrum {
	let delay = 0.48 - 0.39 * pos;
	let tap = 0.8;
	let feedback = 0.55;
	(1..=256)
		.map(|h| {
			let n = h as f64;
			let (s, c) = (TAU * delay * n).sin_cos();
			let root = if h == 1 { 0.65 } else { 0.0 };
			let gain = 1.0 / (n * (1.0 + feedback * feedback + 2.0 * feedback * c));
			let re = 1.0 - tap * feedback + (feedback - tap) * c;
			let im = (feedback + tap) * s;
			(gain * im, root + gain * re)
		})
		.collect()
}

/// Harmonics `1..=harmonics` of a time-domain cycle `shape(t)`, `t` in `0..1`.
fn analyze(harmonics: usize, shape: impl Fn(f64) -> f64) -> Spectrum {
	let analysis = 16 * harmonics;
	let samples = (0..analysis)
		.map(|m| shape(m as f64 / analysis as f64))
		.collect();
	analyze_samples(samples, harmonics)
}

fn analyze_samples(mut re: Vec<f64>, harmonics: usize) -> Spectrum {
	let analysis = re.len();
	let mut im = vec![0.0; analysis];
	fft(&mut re, &mut im, -1.0);
	let scale = 2.0 / analysis as f64;
	(1..=harmonics)
		.map(|n| (re[n] * scale, -im[n] * scale))
		.collect()
}

/// In-place radix-2 complex FFT: `X[k] = sum x[m] e^(sign * i 2 pi k m / n)`.
fn fft(re: &mut [f64], im: &mut [f64], sign: f64) {
	let n = re.len();
	debug_assert!(n.is_power_of_two() && im.len() == n);
	let mut j = 0;
	for i in 1..n {
		let mut bit = n >> 1;
		while j & bit != 0 {
			j ^= bit;
			bit >>= 1;
		}
		j |= bit;
		if i < j {
			re.swap(i, j);
			im.swap(i, j);
		}
	}
	let mut len = 2;
	while len <= n {
		let half = len / 2;
		for k in 0..half {
			let ang = sign * TAU * k as f64 / len as f64;
			let (wi, wr) = ang.sin_cos();
			for start in (0..n).step_by(len) {
				let a = start + k;
				let b = a + half;
				let tr = re[b] * wr - im[b] * wi;
				let ti = re[b] * wi + im[b] * wr;
				re[b] = re[a] - tr;
				im[b] = im[a] - ti;
				re[a] += tr;
				im[a] += ti;
			}
		}
		len <<= 1;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn spectrum_power(x: &[f32]) -> Vec<f64> {
		let n = x.len();
		let mut re: Vec<f64> = x
			.iter()
			.enumerate()
			.map(|(i, &v)| {
				let w = 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos();
				v as f64 * w
			})
			.collect();
		let mut im = vec![0.0; n];
		fft(&mut re, &mut im, -1.0);
		(0..n / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect()
	}

	/// Share of the power that is not within a few bins of a harmonic of `freq`.
	fn inharmonic_share(x: &[f32], freq: f64, sr: f64) -> f64 {
		let power = spectrum_power(x);
		let n = x.len() as f64;
		let total: f64 = power.iter().sum();
		let mut harmonic = 0.0;
		for (k, p) in power.iter().enumerate() {
			let f = k as f64 * sr / n;
			let h = (f / freq).round();
			if h >= 1.0 && ((f - h * freq) * n / sr).abs() <= 4.0 {
				harmonic += p;
			}
		}
		(total - harmonic) / total
	}

	fn play(table: usize, position: f32, freq: f32, sr: f32, level: Option<usize>) -> Vec<f32> {
		let t = tables().table(table);
		let inc = freq / sr;
		let lvl = level.unwrap_or_else(|| Table::level_for(inc));
		let mut osc = WavetableOsc::default();
		(0..16_384)
			.map(|_| osc.next(t, lvl, position, inc))
			.collect()
	}

	fn user_cycle(shape: impl Fn(f64) -> f64) -> Vec<f32> {
		(0..USER_CYCLE)
			.map(|i| shape(TAU * i as f64 / USER_CYCLE as f64) as f32)
			.collect()
	}

	#[test]
	fn user_table_rejects_bad_lengths_samples_and_empty_spectra() {
		let mut cycle = user_cycle(f64::sin);
		assert!(user_table(&[]).is_err());
		assert!(user_table(&cycle[1..]).is_err());
		assert!(user_table(&cycle.repeat(FRAMES + 1)).is_err());
		for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.01, 1.01] {
			cycle[USER_CYCLE - 1] = bad;
			assert!(user_table(&cycle).is_err());
		}
		let mut pair = user_cycle(f64::sin);
		pair.resize(2 * USER_CYCLE, 0.0);
		assert!(user_table(&pair).is_err());
		pair[USER_CYCLE..].fill(0.25);
		assert!(user_table(&pair).is_err());
		// Neither Nyquist nor the quantization noise of a discarded sine
		// should turn into a playable tone after normalization.
		assert!(user_table(&[1.0, -1.0].repeat(USER_CYCLE / 2)).is_err());
		assert!(user_table(&user_cycle(|x| (513.0 * x).sin())).is_err());
	}

	#[test]
	fn user_table_normalizes_sources_and_preserves_phase_when_morphing() {
		let up = user_cycle(|x| 0.25 + 0.5 * x.sin());
		let down = user_cycle(|x| -0.5 - 0.125 * x.sin());
		for count in [1, 2, 3, FRAMES - 1, FRAMES] {
			let mut frames = Vec::new();
			for i in 0..count {
				frames.extend_from_slice(if i % 2 == 0 { &up } else { &down });
			}
			let table = user_table(&frames).unwrap();
			for f in 0..FRAMES {
				let pos = f as f32 / (FRAMES - 1) as f32;
				let x = pos * (count - 1) as f32;
				let expected = 2.0 * (x % 2.0 - 1.0).abs() - 1.0;
				for k in 0..LEVELS {
					let sample = table.sample(k, pos, 0.25);
					assert!(
						(sample - expected).abs() < 1e-5,
						"{count} cycles, frame {f}, level {k}"
					);
					assert!(table.sample(k, pos, 0.0).abs() < 1e-6);
				}
			}
			if count == 2 {
				assert!(table.sample(0, 0.5, 0.25).abs() < 1e-6);
			}
		}
	}

	#[test]
	fn user_mipmaps_remove_aliases_and_keep_the_same_fundamental_level() {
		// All three cosines peak together. Bin 800 is beyond the full-band
		// limit, bin 17 drops out at high pitches and bin 1 keeps its gain.
		let source = user_cycle(|x| 0.25 * (x.cos() + (17.0 * x).cos() + (800.0 * x).cos()));
		let table = user_table(&source).unwrap();
		let inc = 2_093.0 / 48_000.0;
		let level = Table::level_for(inc);
		assert!((table.sample(0, 0.0, 0.0) - 1.0).abs() < 1e-6);
		assert!((table.sample(level, 1.0, 0.0) - 0.5).abs() < 1e-6);
		let mut osc = WavetableOsc::default();
		let audio: Vec<_> = (0..16_384)
			.map(|_| osc.next(&table, level, 0.35, inc))
			.collect();
		assert!(inharmonic_share(&audio, 2_093.0, 48_000.0) < 1e-3);
	}

	#[test]
	fn high_notes_do_not_alias() {
		let sr = 48_000.0;
		// Include bright endpoints and a position between frames. The lower
		// note exercises dense upper partials, especially the Air table.
		let cases = [(0, 0.66), (0, 1.0), (1, 0.8), (4, 1.0), (2, 0.5)];
		for (table, pos) in cases
			.into_iter()
			.chain((5..N_TABLES).flat_map(|i| [(i, 0.5), (i, 1.0)]))
		{
			for freq in [187.0_f32, 2_093.0, 4_978.0] {
				let x = play(table, pos, freq, sr, None);
				let share = inharmonic_share(&x, freq as f64, sr as f64);
				assert!(share < 1e-3, "table {table} pos {pos} {freq} Hz: {share}");
				// The full-band level would alias badly: the mipmap is what fixes it.
				if table == 0 && pos == 1.0 && freq > 2_000.0 {
					let raw = play(table, pos, freq, sr, Some(0));
					assert!(inharmonic_share(&raw, freq as f64, sr as f64) > 1e-2);
				}
			}
		}
	}

	#[test]
	fn morph_is_continuous_and_frames_are_normalized() {
		let mut a = vec![0.0; 256];
		let mut b = vec![0.0; 256];
		for table in 0..N_TABLES {
			for step in 0..200 {
				let p = step as f32 / 200.0;
				wavetable_frame(table, p, &mut a);
				wavetable_frame(table, p + 0.0005, &mut b);
				let diff = a
					.iter()
					.zip(&b)
					.fold(0.0_f32, |m, (x, y)| m.max((x - y).abs()));
				assert!(diff < 0.05, "table {table} at {p}: jump {diff}");
				let peak = a.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
				assert!(
					peak > 0.5 && peak < 1.3,
					"table {table} at {p}: peak {peak}"
				);
			}
		}
		// Basic starts on a sine and ends on a square.
		wavetable_frame(0, 0.0, &mut a);
		assert!((a[64] - 1.0).abs() < 0.01 && a[0].abs() < 0.01);
		wavetable_frame(0, 1.0, &mut a);
		assert!(a[32] > 0.8 && a[160] < -0.8);
	}

	#[test]
	fn new_tables_have_distinct_tones_and_preserve_the_root() {
		assert_eq!(
			&TABLE_NAMES[..5],
			&["Basic", "PWM", "Formant", "Harmonics", "Digital"]
		);
		assert_eq!(N_TABLES, 16);
		let mut signatures: Vec<Vec<f32>> = Vec::new();
		for (i, name) in TABLE_NAMES.iter().enumerate() {
			assert!(!TABLE_NAMES[..i].contains(name));
			let mut signature = Vec::new();
			for position in [0.0, 0.5, 1.0] {
				let mut frame = [0.0; 256];
				wavetable_frame(i, position, &mut frame);
				signature.extend_from_slice(&frame);
			}
			if i >= 5 {
				let rms_diff = |a: &[f32], b: &[f32]| {
					let power: f32 = a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum();
					(power / a.len() as f32).sqrt()
				};
				assert!(
					rms_diff(&signature[..256], &signature[512..]) > 0.15,
					"{name} hardly changes"
				);
				for other in &signatures {
					assert!(
						rms_diff(&signature, other) > 0.1,
						"{name} duplicates another tone"
					);
				}
				// Cutting down to one partial should still produce a usable
				// tone, without DC or excessive peaks on any intermediate level.
				let table = tables().table(i);
				for k in 0..LEVELS {
					for f in 0..FRAMES {
						let position = f as f32 / (FRAMES - 1) as f32;
						let mut dc = 0.0;
						let mut power = 0.0;
						for step in 0..512 {
							let y = table.sample(k, position, step as f32 / 512.0);
							assert!(y.abs() < 1.4, "{name} level {k} frame {f}: {y}");
							dc += y;
							power += y * y;
						}
						assert!((dc / 512.0).abs() < 1e-5, "{name} level {k} frame {f}: DC");
						assert!(
							power / 512.0 > 0.01,
							"{name} level {k} frame {f}: weak root"
						);
					}
				}
			}
			signatures.push(signature);
		}
	}

	#[test]
	fn level_choice_keeps_harmonics_under_nyquist() {
		assert_eq!(Table::level_for(20.0 / 48_000.0), 0);
		for inc in [0.001_f32, 0.01, 0.05, 0.2, 0.45] {
			let k = Table::level_for(inc);
			assert!(((MAX_HARMONICS >> k) as f32 * inc <= 0.5) || k == LEVELS - 1);
		}
	}
}
