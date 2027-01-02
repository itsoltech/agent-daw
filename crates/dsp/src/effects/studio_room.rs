//! Stereo studio ambience with image-source reflections and a diffuse late field.

use crate::processor::{DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport};
use crate::util::delay_line::{Allpass, DelayLine};
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{ParamValues, TAU, flush};

const SIZE: usize = 0;
const DISTANCE: usize = 1;
const DECAY: usize = 2;
const DAMPING: usize = 3;
const EARLY: usize = 4;
const LOW_CUT: usize = 5;
const WIDTH: usize = 6;
const MIX: usize = 7;
const N_PARAMS: usize = 8;
static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"size",
		"Room length",
		2.0,
		16.0,
		5.4,
		"m",
		"Length of the room in metres. The side walls and ceiling follow the room proportions.",
	),
	ParamInfo::new(
		"distance",
		"Distance",
		0.0,
		100.0,
		32.0,
		"%",
		"Source distance from the listening position. Higher values move the player back and soften the first reflections.",
	),
	ParamInfo::new(
		"decay",
		"Decay",
		0.12,
		2.5,
		0.56,
		"s",
		"Approximate time for the diffuse tail to fall by 60 dB in the low midrange.",
	),
	ParamInfo::new(
		"damping",
		"Damping",
		0.0,
		100.0,
		58.0,
		"%",
		"High-frequency absorption. Increase to soften bright drums and shorten the upper end of the tail.",
	),
	ParamInfo::new(
		"early",
		"Early",
		0.0,
		100.0,
		56.0,
		"%",
		"Balance of early reflections and the diffuse tail. Zero isolates the tail and 100 isolates the reflections.",
	),
	ParamInfo::new(
		"low_cut",
		"Low cut",
		20.0,
		600.0,
		145.0,
		"Hz",
		"High-pass filter on the room sound. Raise this to keep kick and bass clear.",
	),
	ParamInfo::new(
		"width",
		"Width",
		0.0,
		150.0,
		100.0,
		"%",
		"Stereo spread of the room. Zero gives a mono room and 100 keeps its natural width.",
	),
	ParamInfo::new(
		"mix",
		"Mix",
		0.0,
		100.0,
		16.0,
		"%",
		"Dry and room balance. Set to 100 for a shared effects return, or 0 for the unprocessed input.",
	),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "studio_room",
	name: "Studio Room",
	role: DeviceRole::Effect,
	description: "Place several players in one recording space with stereo wall reflections and a short diffuse tail. Try Intimate Studio at 100% mix on a shared return, sending more keys and snare than bass. Use a light mix on an insert.",
	params: &PARAMS,
};

const SOUND_SPEED: f32 = 343.0;
const IMAGES: usize = 10;

// Fractional arrival time is fixed for the lifetime of a geometry. Fold the
// linear interpolation weights into the two gains once per source and ear.
#[derive(Clone, Copy, Default)]
struct Tap {
	delay: usize,
	a: f32,
	b: f32,
}

impl Tap {
	fn new(samples: f32, gain: f32) -> Self {
		let fraction = samples.fract();
		Self {
			delay: samples as usize,
			a: gain * (1.0 - fraction),
			b: gain * fraction,
		}
	}

	fn read(&self, line: &DelayLine) -> f32 {
		self.a * line.read_int(self.delay) + self.b * line.read_int(self.delay + 1)
	}
}

#[derive(Default)]
struct Geometry {
	// Two source positions, two ears, six walls and four second-order paths.
	taps: [[[Tap; IMAGES]; 2]; 2],
	diffuse: [Tap; 2],
}

impl Geometry {
	fn new(sr: f32, length: f32, distance: f32) -> Self {
		let mut room = Self::default();
		let width = 0.76 * length + 0.6;
		let height = 2.1 + 0.16 * length;
		let listener = [0.46 * width, 0.225 * length, 1.23];
		let samples_per_metre = sr / SOUND_SPEED;
		for (ch, side) in [-1.0, 1.0].into_iter().enumerate() {
			let x = (0.50 + side * 0.145) * width;
			let y = (0.36 + distance * 0.43) * length;
			let z = 1.1 + side * 0.045;
			let path = |x: f32, y: f32, z: f32| {
				let dx = x - listener[0];
				let dy = y - listener[1];
				let dz = z - listener[2];
				(dx * dx + dy * dy + dz * dz).sqrt()
			};
			let images = [
				(-x, y, z, 0.68),
				(2.0 * width - x, y, z, 0.63),
				(x, -y, z, 0.51),
				(x, 2.0 * length - y, z, 0.58),
				(x, y, -z, 0.49),
				(x, y, 2.0 * height - z, 0.39),
				(-x, -y, z, 0.32),
				(2.0 * width - x, -y, z, 0.29),
				(-x, 2.0 * length - y, z, 0.35),
				(2.0 * width - x, 2.0 * length - y, z, 0.31),
			];
			let rays = images.map(|(ix, iy, iz, reflection)| {
				let metres = path(ix, iy, iz);
				(metres, (ix - listener[0]) / metres, reflection / metres)
			});
			// Normalise total reflection energy so enlarging the room does
			// not turn the return down. Retain the relative path losses.
			let power = rays.iter().map(|(_, _, gain)| gain * gain).sum::<f32>();
			let scale = (0.93 - 0.26 * distance) / (2.0 * power).sqrt();
			for (i, (metres, lateral, gain)) in rays.into_iter().enumerate() {
				let pan = (0.82 * lateral + 0.22 * side).clamp(-0.95, 0.95);
				for (ear, dir) in [-1.0, 1.0].into_iter().enumerate() {
					// Project half the ear spacing onto the arriving ray.
					let arrival = metres - dir * 0.08 * lateral;
					room.taps[ch][ear][i] = Tap::new(
						samples_per_metre * arrival,
						gain * scale * (1.0 + dir * pan).sqrt(),
					);
				}
			}
			// Excite the diffuse field separately, after about one extra
			// room crossing. This avoids feeding the early combs back in.
			room.diffuse[ch] = Tap::new(
				samples_per_metre * (path(x, y, z) + 0.64 * length),
				0.9 + 0.25 * distance,
			);
		}
		room
	}

	fn read(&self, lines: &[DelayLine; 2]) -> [f32; 4] {
		let mut out = [0.0; 4];
		for (ch, line) in lines.iter().enumerate() {
			for (ear, taps) in self.taps[ch].iter().enumerate() {
				for tap in taps {
					out[ear] += tap.read(line);
				}
			}
			out[2 + ch] = self.diffuse[ch].read(line);
		}
		out
	}
}

// Integer delays avoid interpolation loss inside the feedback loop. Choose
// distinct primes after conversion to the host rate to avoid common periods.
fn prime_delay(sr: f32, ms: f32) -> usize {
	let mut n = (sr * 0.001 * ms).round() as usize | 1;
	while (3..)
		.step_by(2)
		.take_while(|d| d * d <= n)
		.any(|d| n.is_multiple_of(d))
	{
		n += 2;
	}
	n
}

const LINE_MS: [f32; 8] = [8.33, 10.43, 12.67, 14.81, 17.27, 19.93, 23.41, 26.83];
const DIFFUSER_MS: [[f32; 3]; 2] = [[1.73, 2.77, 4.87], [2.41, 3.83, 5.93]];

struct Branch {
	line: DelayLine,
	length: usize,
	low: f32,
	feedback: Smoother,
	input: Smoother,
}

impl Default for Branch {
	fn default() -> Self {
		Self {
			line: DelayLine::default(),
			length: 1,
			low: 0.0,
			feedback: Smoother::new(0.0),
			input: Smoother::new(0.0),
		}
	}
}

impl Branch {
	fn tune(&mut self, sr: f32, decay: f32) {
		// 60 dB of loss over the requested time. Match steady-state
		// energy across decay times by reducing the injection as g rises.
		let g = 10.0_f32.powf(-3.0 * self.length as f32 / (sr * decay));
		self.feedback.set_target(g);
		self.input.set_target((1.0 - g * g).sqrt());
	}
}

fn hadamard(mut values: [f32; 8]) -> [f32; 8] {
	for stride in [1, 2, 4] {
		for group in values.chunks_exact_mut(2 * stride) {
			let (a, b) = group.split_at_mut(stride);
			for (u, v) in a.iter_mut().zip(b) {
				(*u, *v) = (*u + *v, *u - *v);
			}
		}
	}
	values.map(|v| v * std::f32::consts::FRAC_1_SQRT_2 * 0.5)
}

#[derive(Default)]
struct Field {
	diffusers: [[Allpass; 3]; 2],
	branches: [Branch; 8],
	phase: [f32; 2],
	step: [f32; 2],
}

impl Field {
	fn prepare(&mut self, sr: f32, decay: f32) {
		for (channel, delays) in self.diffusers.iter_mut().zip(DIFFUSER_MS) {
			for (ap, ms) in channel.iter_mut().zip(delays) {
				ap.allocate(prime_delay(sr, ms));
			}
		}
		for (b, ms) in self.branches.iter_mut().zip(LINE_MS) {
			b.length = prime_delay(sr, ms);
			b.line.allocate(b.length);
			b.tune(sr, decay);
			b.feedback.prepare(sr, 24.0);
			b.input.prepare(sr, 24.0);
		}
		self.step = [0.39 / sr, 0.61 / sr];
	}

	fn reset(&mut self) {
		for ap in self.diffusers.iter_mut().flatten() {
			ap.clear();
		}
		for b in &mut self.branches {
			b.line.clear();
			b.low = 0.0;
		}
		self.phase = [0.16, 0.73];
	}

	fn tick(&mut self, mut excitation: [f32; 2], absorption: f32) -> [f32; 2] {
		for (x, channel) in excitation.iter_mut().zip(&mut self.diffusers) {
			for (ap, g) in channel.iter_mut().zip([0.58, -0.54, 0.61]) {
				*x = ap.process(*x, g);
			}
		}
		let mut mixed = hadamard(self.branches.each_mut().map(|b| {
			let x = b.line.read_int(b.length);
			b.low = flush(b.low + absorption * (x - b.low));
			b.low
		}));
		let mid = 0.82 * mixed[3];
		let side = 0.65 * mixed[5];

		// Slowly rotate orthogonal pairs to disperse stationary modes
		// without bending the pitch of sustained notes. The half-angle
		// formula preserves energy at every point of the modulation.
		for (k, pairs) in [[(0, 5), (2, 7)], [(1, 6), (4, 3)]].into_iter().enumerate() {
			let t = 0.28 * (4.0 * (self.phase[k] - 0.5).abs() - 1.0);
			let inv = 1.0 / (1.0 + t * t);
			let (c, s) = ((1.0 - t * t) * inv, 2.0 * t * inv);
			for (i, j) in pairs {
				let (a, b) = (mixed[i], mixed[j]);
				mixed[i] = c * a - s * b;
				mixed[j] = s * a + c * b;
			}
			self.phase[k] += self.step[k];
			if self.phase[k] >= 1.0 {
				self.phase[k] -= 1.0;
			}
		}
		let [l, r] = excitation;
		for ((b, x), y) in self
			.branches
			.iter_mut()
			.zip([l, r, l, -r, -l, r, -l, -r])
			.zip(mixed)
		{
			b.line
				.push(flush(x * b.input.tick() + y * b.feedback.tick()));
		}
		[mid + side, mid - side]
	}
}

pub struct StudioRoom {
	params: ParamValues<N_PARAMS>,
	sr: f32,
	controls: [Smoother; 8],
	low_cut: [Svf; 2],
	cutoff: f32,
	highpass: SvfCoeffs,
	air: [f32; 2],
	lines: [DelayLine; 2],
	room: Geometry,
	next: Geometry,
	fade: f32,
	fade_step: f32,
	dirty: bool,
	started: bool,
	field: Field,
}

impl Default for StudioRoom {
	fn default() -> Self {
		Self::new()
	}
}

impl StudioRoom {
	pub fn new() -> Self {
		Self {
			params: ParamValues::new(&INFO),
			sr: 48_000.0,
			controls: [Smoother::new(0.0); 8],
			low_cut: [Svf::default(); 2],
			cutoff: 0.0,
			highpass: SvfCoeffs::default(),
			air: [0.0; 2],
			lines: Default::default(),
			room: Geometry::default(),
			next: Geometry::default(),
			fade: 0.0,
			fade_step: 1.0,
			dirty: true,
			started: false,
			field: Field::default(),
		}
	}

	fn set_targets(&mut self) {
		let p = &self.params;
		let distance = p.get(DISTANCE) * 0.01;
		let damping = p.get(DAMPING) * 0.01;
		let early = p.get(EARLY) * 0.01;
		let mix = p.get(MIX) * 0.01;
		let norm = 1.0 / ((1.0 - mix).powi(2) + mix * mix).sqrt();
		let pole = |hz: f32| 1.0 - (-TAU * hz / self.sr).exp();
		let targets = [
			(1.0 - mix) * norm,
			mix * norm,
			early.sqrt(),
			(1.0 - early).sqrt(),
			p.get(WIDTH) * 0.01,
			p.get(LOW_CUT),
			pole(19_000.0 - 10_000.0 * damping - 4_000.0 * distance),
			pole(19_000.0 * 0.08_f32.powf(damping)),
		];
		for (s, target) in self.controls.iter_mut().zip(targets) {
			s.set_target(target);
		}
	}

	fn geometry(&self) -> Geometry {
		Geometry::new(
			self.sr,
			self.params.get(SIZE),
			self.params.get(DISTANCE) * 0.01,
		)
	}

	fn arrivals(&mut self) -> [f32; 4] {
		// Keep taps stationary during a 40 ms crossfade. Coalesce further
		// edits until it ends, leaving the existing diffuse tail running.
		if self.dirty && self.fade == 0.0 {
			self.next = self.geometry();
			self.fade = self.fade_step;
			self.dirty = false;
		}
		let mut arrivals = self.room.read(&self.lines);
		if self.fade > 0.0 {
			for (x, y) in arrivals.iter_mut().zip(self.next.read(&self.lines)) {
				*x += self.fade * (y - *x);
			}
			self.fade += self.fade_step;
			if self.fade >= 1.0 {
				std::mem::swap(&mut self.room, &mut self.next);
				self.fade = 0.0;
			}
		}
		arrivals
	}
}

impl Processor for StudioRoom {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.sr = if sample_rate.is_finite() {
			sample_rate.clamp(8_000.0, 384_000.0)
		} else {
			48_000.0
		};
		let max = (2.0 * PARAMS[SIZE].max * self.sr / SOUND_SPEED).ceil() as usize;
		for line in &mut self.lines {
			line.allocate(max + 1);
		}
		self.fade_step = 1.0 / (0.04 * self.sr);
		self.field.prepare(self.sr, self.params.get(DECAY));
		self.set_targets();
		for s in &mut self.controls {
			s.prepare(self.sr, 12.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(p) = PARAMS.get(index) else { return };
		if p.clamp(value) == Some(self.params.get(index)) {
			return;
		}
		let Some(v) = self.params.set(&INFO, index, value) else {
			return;
		};
		if matches!(index, SIZE | DISTANCE) {
			self.dirty = true;
		}
		if index == DECAY {
			for b in &mut self.field.branches {
				b.tune(self.sr, v);
			}
		} else if index != SIZE {
			self.set_targets();
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		_events: &[MidiEvent],
		_transport: &Transport,
	) {
		if !self.started && !left.is_empty() {
			for s in &mut self.controls {
				s.snap();
			}
			for b in &mut self.field.branches {
				b.feedback.snap();
				b.input.snap();
			}
			self.room = self.geometry();
			self.dirty = false;
			self.started = true;
		}
		for (l, r) in left.iter_mut().zip(right) {
			let [dry, wet, early, late, width, cutoff, air, absorption] =
				self.controls.each_mut().map(Smoother::tick);
			if cutoff != self.cutoff {
				self.cutoff = cutoff;
				self.highpass = SvfCoeffs::new(cutoff, 0.3, self.sr);
			}
			let input = [*l, *r].map(|x| if x.is_finite() { x } else { 0.0 });
			let [a, b, send_l, send_r] = self.arrivals();
			for (i, x) in input.into_iter().enumerate() {
				let high = self.low_cut[i]
					.process(&self.highpass, x.clamp(-8.0, 8.0))
					.high;
				self.air[i] = flush(self.air[i] + air * (high - self.air[i]));
				self.lines[i].push(self.air[i]);
			}
			let [u, v] = self.field.tick([send_l, send_r], absorption);
			let wl = early * a + late * u;
			let wr = early * b + late * v;
			let mid = 0.5 * (wl + wr);
			let side = 0.5 * (wl - wr) * width;
			// A linked soft knee protects the return on loud stacked sends.
			let peak = mid.abs() + side.abs();
			let gain = if peak > 0.68 {
				let excess = peak - 0.68;
				wet * (0.68 + excess / (1.0 + 5.0 * excess)) / peak
			} else {
				wet
			};
			[*l, *r] = if wet == 0.0 {
				input
			} else {
				[
					dry * input[0] + gain * (mid + side),
					dry * input[1] + gain * (mid - side),
				]
			};
		}
	}

	fn reset(&mut self) {
		self.started = false;
		self.fade = 0.0;
		self.low_cut = [Svf::default(); 2];
		self.cutoff = 0.0;
		self.air = [0.0; 2];
		for line in &mut self.lines {
			line.clear();
		}
		self.field.reset();
	}

	fn tail_seconds(&self) -> f32 {
		// Cover about 80 dB of decay plus propagation and diffusion time.
		0.2 + 1.35 * self.params.get(DECAY)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::util::gain_to_db;

	const SR: usize = 48_000;
	type Stereo = [Vec<f32>; 2];

	fn room(sr: usize, values: &[(usize, f32)]) -> StudioRoom {
		let mut fx = StudioRoom::new();
		fx.prepare(sr as f32, 512);
		fx.set_param(MIX, 100.0);
		for &(id, v) in values {
			fx.set_param(id, v);
		}
		fx
	}

	fn play(fx: &mut StudioRoom, [mut l, mut r]: Stereo, block: usize) -> Stereo {
		for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
			fx.process(a, b, &[], &Transport::default());
		}
		[l, r]
	}

	fn impulse(sr: usize, input: [f32; 2], values: &[(usize, f32)]) -> Stereo {
		let mut fx = room(sr, values);
		let frames = (fx.tail_seconds() * sr as f32).ceil() as usize + 512;
		let mut audio = [vec![0.0; frames], vec![0.0; frames]];
		for (x, v) in audio.iter_mut().zip(input) {
			x[0] = v;
		}
		play(&mut fx, audio, 127)
	}

	fn energy(x: &[f32]) -> f32 {
		x.iter().map(|x| x * x).sum()
	}

	fn level(signal: &Stereo) -> f32 {
		(energy(&signal[0]) + energy(&signal[1])).sqrt()
	}

	fn peak(signal: &Stereo) -> f32 {
		signal.iter().flatten().fold(0.0_f32, |p, x| {
			assert!(x.is_finite());
			p.max(x.abs())
		})
	}

	#[test]
	fn reflections_follow_the_room_and_the_tail_starts_after_them() {
		for sr in [8_000, 44_100, 48_000, 96_000] {
			let first = |ir: &Stereo| ir[0].iter().position(|&x| x != 0.0).unwrap();
			let early = |length, distance| {
				impulse(
					sr,
					[0.3, 0.0],
					&[(EARLY, 100.0), (SIZE, length), (DISTANCE, distance)],
				)
			};
			let close = early(5.4, 32.0);
			// The shortest path here is the floor image, about 2.75 m.
			let arrival = first(&close) as f32 / sr as f32;
			assert!((0.0078..0.0082).contains(&arrival), "{sr} Hz, {arrival} s");
			assert!(first(&early(10.0, 32.0)) > first(&close));
			assert!(first(&early(5.4, 90.0)) > first(&close));
			assert!(energy(&close[0][sr / 12..]) < 1e-12);
			let tail = impulse(sr, [0.3, 0.0], &[(EARLY, 0.0)]);
			assert!(first(&tail) > sr / 50);
			assert!(energy(&tail[0][sr / 12..]) > 1e-6);
		}
	}

	#[test]
	fn width_preserves_mono_and_stereo_sources_remain_distinct() {
		let mono = impulse(SR, [0.2, 0.2], &[(WIDTH, 0.0)]);
		let wide = impulse(SR, [0.2, 0.2], &[(WIDTH, 150.0)]);
		assert_eq!(mono[0], mono[1]);
		for ((l, r), m) in wide[0].iter().zip(&wide[1]).zip(&mono[0]) {
			assert!((0.5 * (l + r) - m).abs() < 1e-6);
		}
		let retained = level(&mono) / level(&wide);
		assert!((0.45..0.95).contains(&retained), "{retained}");
		let opposite = impulse(SR, [0.2, -0.2], &[(WIDTH, 150.0)]);
		assert!(level(&opposite) > 0.25 * level(&wide));
	}

	#[test]
	fn shared_return_preserves_the_balance_of_independent_sends() {
		// Below the protection knee, sending both players to one room should
		// give the same result as summing two synchronized room returns.
		let keys = [0.025, 0.02].map(|amplitude| {
			(0..SR / 3)
				.map(|i| amplitude * (TAU * 330.0 * i as f32 / SR as f32).sin())
				.collect::<Vec<_>>()
		});
		let mut drums = [vec![0.0; SR / 3], vec![0.0; SR / 3]];
		drums[0][2300] = 0.25;
		drums[1][2300] = 0.35;
		let mut both = keys.clone();
		for (sum, hit) in both.iter_mut().flatten().zip(drums.iter().flatten()) {
			*sum += hit;
		}
		let piano = play(&mut room(SR, &[]), keys, 512);
		let kit = play(&mut room(SR, &[]), drums, 31);
		let sum = play(&mut room(SR, &[]), both, 127);
		for ((a, b), combined) in piano
			.iter()
			.flatten()
			.zip(kit.iter().flatten())
			.zip(sum.iter().flatten())
		{
			assert!((a + b - combined).abs() < 1e-6);
		}
	}

	// Estimate RT60 from the -5 to -35 dB portion of the backwards-integrated
	// impulse-response energy (T30), avoiding both the attack and the floor.
	fn rt60([l, r]: &Stereo) -> f32 {
		let total = energy(l) + energy(r);
		let mut sum = 0.0;
		let mut count = 0;
		for (&a, &b) in l.iter().zip(r).rev() {
			sum += a * a + b * b;
			if (0.0003162..0.3162).contains(&(sum / total)) {
				count += 1;
			}
		}
		2.0 * count as f32 / SR as f32
	}

	#[test]
	fn decay_tracks_time_and_diffusion_breaks_up_repeats() {
		for decay in [0.12, 0.56, 1.35, 2.5] {
			let tail = impulse(
				SR,
				[0.4, 0.4],
				&[(EARLY, 0.0), (DECAY, decay), (DAMPING, 35.0)],
			);
			let measured = rt60(&tail);
			assert!(
				(0.68..1.35).contains(&(measured / decay)),
				"decay {decay}, T30 {measured}"
			);
			for ch in &tail {
				assert!(ch[ch.len() - 512..].iter().all(|v| v.abs() < 1e-5));
			}
		}
		let tail = impulse(SR, [0.4, 0.4], &[(EARLY, 0.0)]);
		let x = &tail[0][SR / 12..SR / 6];
		let rms = (energy(x) / x.len() as f32).sqrt();
		assert!(x.iter().filter(|v| v.abs() > rms).count() > x.len() / 5);
		for ms in LINE_MS {
			let lag = prime_delay(SR as f32, ms);
			let (a, b) = (&x[..x.len() - lag], &x[lag..]);
			let corr =
				a.iter().zip(b).map(|(u, v)| u * v).sum::<f32>() / (energy(a) * energy(b)).sqrt();
			assert!(corr.abs() < 0.3, "{ms} ms repeat, correlation {corr}");
		}
	}

	#[test]
	fn low_cut_preserves_the_midrange_and_damping_softens_the_tail() {
		let tone = |hz: f32, cutoff| {
			let signal: Vec<_> = (0..SR / 3)
				.map(|i| 0.05 * (TAU * hz * i as f32 / SR as f32).sin())
				.collect();
			level(&play(
				&mut room(SR, &[(LOW_CUT, cutoff)]),
				[signal.clone(), signal],
				128,
			))
		};
		assert!(tone(55.0, 240.0) < 0.08 * tone(55.0, 20.0));
		assert!(tone(880.0, 240.0) > 0.95 * tone(880.0, 20.0));
		let brightness = |damping| {
			let ir = impulse(SR, [0.2, 0.2], &[(DAMPING, damping), (EARLY, 0.0)]);
			let tail = &ir[0][SR / 12..];
			tail.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / energy(tail)
		};
		assert!(brightness(100.0) < 0.2 * brightness(0.0));
	}

	#[test]
	fn inserts_and_full_wet_returns_keep_a_piano_chord_in_balance() {
		let mut keys = crate::create("electric_piano").unwrap();
		keys.set_param(keys.info().param_index("gain").unwrap(), -6.0);
		keys.prepare(SR as f32, SR / 2);
		let chord = [48, 55, 64, 67].map(|pitch| MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity: 0.85,
		});
		let mut source = [vec![0.0; SR / 2], vec![0.0; SR / 2]];
		let [l, r] = &mut source;
		keys.process(l, r, &chord, &Transport::default());
		let presets = crate::factory_presets(INFO.id);
		assert_eq!(presets[0].name, "Intimate Studio");
		for p in presets {
			let mut fx = StudioRoom::new();
			for &(id, v) in p.params {
				fx.set_param(INFO.param_index(id).unwrap(), v);
			}
			fx.prepare(SR as f32, 512);
			let insert = play(&mut fx, source.clone(), 512);
			fx.set_param(MIX, 100.0);
			fx.reset();
			let wet = play(&mut fx, source.clone(), 73);
			let insert_db = gain_to_db(level(&insert) / level(&source));
			let wet_db = gain_to_db(level(&wet) / level(&source));
			if std::env::var_os("CADENZA_PRINT_LEVELS").is_some() {
				eprintln!(
					"{} insert {insert_db:.2} dB, return {wet_db:.2} dB, peak {:.3}",
					p.name,
					peak(&wet)
				);
			}
			assert!(insert_db.abs() < 1.5, "{} {insert_db} dB", p.name);
			assert!((-9.0..4.0).contains(&wet_db), "{} {wet_db} dB", p.name);
			assert!(peak(&insert).max(peak(&wet)) < 0.8);
		}
	}

	#[test]
	fn dry_bypass_is_bit_exact_and_reset_is_repeatable_across_block_sizes() {
		let mut input = [vec![0.0; SR / 4], vec![0.0; SR / 4]];
		input[0][..4].copy_from_slice(&[-0.0, 1.3, -0.2, -1.7]);
		input[1][200] = -0.3;
		let mut fx = room(SR, &[(MIX, 0.0)]);
		let dry = play(&mut fx, input.clone(), 64);
		assert!(
			dry.iter()
				.flatten()
				.zip(input.iter().flatten())
				.all(|(a, b)| a.to_bits() == b.to_bits())
		);
		fx.set_param(MIX, 100.0);
		fx.reset();
		let a = play(&mut fx, input.clone(), 512);
		fx.reset();
		assert_eq!(a, play(&mut fx, input, 31));
		fx.reset();
		assert_eq!(
			peak(&play(&mut fx, [vec![0.0; SR], vec![0.0; SR]], 257)),
			0.0
		);
	}

	#[test]
	fn changing_geometry_is_continuous_and_peak_protection_handles_hot_sends() {
		let mut fx = room(SR, &[]);
		let mut previous = 0.0;
		for n in 0..250 {
			for i in [SIZE, DISTANCE, DECAY, DAMPING, EARLY, LOW_CUT, WIDTH] {
				let p = &PARAMS[i];
				fx.set_param(i, if (n / 7 + i) % 2 == 0 { p.min } else { p.max });
			}
			let mut l: [f32; 127] = std::array::from_fn(|i| {
				0.1 * (TAU * 220.0 * (127 * n + i) as f32 / SR as f32).sin()
			});
			let mut r = l;
			fx.process(&mut l, &mut r, &[], &Transport::default());
			for v in l {
				assert!((v - previous).abs() < 0.035);
				previous = v;
			}
		}
		for sr in [8_000, 48_000, 192_000, 384_000] {
			fx.prepare(sr as f32, 128);
			for n in 0..180 {
				let mut l = [if n % 2 == 0 { f32::MAX } else { -16.0 }; 128];
				let mut r = l;
				r[2] = f32::INFINITY;
				l[5] = f32::NAN;
				fx.process(&mut l, &mut r, &[], &Transport::default());
				assert!(l.iter().chain(&r).all(|x| x.abs() <= 0.881));
			}
		}
	}
}
