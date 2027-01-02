//! Stereo gain envelope played from the song grid or restarted by an external key.
//! The last point belongs to the end of the curve. It is independent of the first
//! point, so a wrap can be a hard gate, a short smoothed cut or a seamless loop.

use super::delay::delay_sync_steps;
use crate::processor::{
	DeviceInfo, DeviceRole, Listen, MidiEvent, ParamInfo, Processor, Transport,
};
use crate::util::smoother::Smoother;
use crate::util::{ParamValues, db_to_gain, flush, gain_to_db, one_pole_coeff};

const MODE: usize = 0;
const SYNC: usize = 1;
const TIME: usize = 2;
const THRESHOLD: usize = 3;
const HOLD: usize = 4;
const SHAPE: usize = 5;
const DEPTH: usize = 6;
const SMOOTH: usize = 7;

/// First curve ordinate in [`INFO`]'s parameter order.
pub const POINT_START: usize = 8;
/// Equally spaced control points including both endpoints.
pub const POINTS: usize = 17;
const N_PARAMS: usize = POINT_START + POINTS;
const _: () = assert!(N_PARAMS <= u32::BITS as usize);

macro_rules! point {
	($n:literal, $value:literal) => {
		ParamInfo::new(
			concat!("p", $n),
			concat!("Point ", $n),
			0.0,
			100.0,
			$value,
			"%",
			concat!(
				"Gain at ",
				$n,
				"/16 of the cycle before Depth. 0 mutes, 100 passes full level."
			),
		)
	};
}

static PARAMS: [ParamInfo; N_PARAMS] = [
	ParamInfo::new(
		"mode",
		"Mode",
		0.0,
		1.0,
		0.0,
		"",
		"0 = Beat, loop on the song grid. 1 = Sidechain, play once per hit on the external key.",
	),
	ParamInfo::new(
		"sync",
		"Sync",
		1.0,
		12.0,
		9.0,
		"",
		"Beat cycle length. 1 = 1/32, 2 = 1/16 triplet, 3 = 1/16, 4 = dotted 1/16, \
		 5 = 1/8 triplet, 6 = 1/8, 7 = dotted 1/8, 8 = 1/4 triplet, 9 = 1/4, \
		 10 = dotted 1/4, 11 = 1/2, 12 = 1 bar (4/4).",
	),
	ParamInfo::new(
		"time",
		"Time",
		10.0,
		2_000.0,
		300.0,
		"ms",
		"Sidechain curve duration. Gain returns to unity after each pass.",
	),
	ParamInfo::new(
		"threshold",
		"Threshold",
		-60.0,
		0.0,
		-24.0,
		"dB",
		"Sidechain peak that starts a pass. The key must fall 6 dB below this for 8 ms to re-arm.",
	),
	ParamInfo::new(
		"hold",
		"Hold",
		0.0,
		500.0,
		80.0,
		"ms",
		"Minimum spacing between sidechain triggers. Raise it to ignore double hits on a kick.",
	),
	ParamInfo::new(
		"shape",
		"Shape",
		0.0,
		100.0,
		65.0,
		"%",
		"Interpolation from straight lines (0) to rounded corners (100). Every point stays fixed.",
	),
	ParamInfo::new(
		"depth",
		"Depth",
		0.0,
		100.0,
		85.0,
		"%",
		"Amount of gain shaping. 0 is dry, 50 limits the deepest cut to 6 dB, 100 follows the curve.",
	),
	ParamInfo::new(
		"smooth",
		"Smooth",
		0.0,
		20.0,
		1.0,
		"ms",
		"Gain smoothing time constant. Use 1-3 ms to soften clicks at a wrap or hit. 0 disables it.",
	),
	point!(0, 0.0),
	point!(1, 0.0),
	point!(2, 6.0),
	point!(3, 20.0),
	point!(4, 40.0),
	point!(5, 60.0),
	point!(6, 76.0),
	point!(7, 88.0),
	point!(8, 96.0),
	point!(9, 100.0),
	point!(10, 100.0),
	point!(11, 100.0),
	point!(12, 100.0),
	point!(13, 100.0),
	point!(14, 100.0),
	point!(15, 100.0),
	point!(16, 100.0),
];

pub static INFO: DeviceInfo = DeviceInfo {
	id: "volume_shaper",
	name: "Volume Shaper",
	role: DeviceRole::Effect,
	description: "Draw a stereo volume envelope with 17 equally spaced gains (p0 through p16). \
		In Beat mode use sync 9 for a quarter-note pump or 12 for a bar of rhythmic gates. \
		For an irregular kick, route it to the sidechain and set mode 1. Each hit restarts \
		the curve for Time ms. An unconnected key leaves the audio dry. Both channels share \
		one gain and Smooth adds no look-ahead latency.",
	params: &PARAMS,
};

/// Interpolated linear gain (0..=1) for a phase in 0..=1, after Shape and Depth
/// and before time smoothing. Pass plain values in [`INFO`] order. Missing entries
/// use their defaults. Set Depth to 100 to draw the editable envelope itself.
pub fn curve_gain(params: &[f32], phase: f32) -> f32 {
	let phase = if phase.is_nan() { 0.0 } else { phase };
	interpolate(phase, |i| {
		params
			.get(i)
			.and_then(|&v| PARAMS[i].clamp(v))
			.unwrap_or(PARAMS[i].default)
	})
}

// Equal-spacing monotone Hermite tangents. A sign change or plateau is a
// stationary point. The harmonic mean prevents overshoot on steep transitions.
fn tangent(left: f32, right: f32) -> f32 {
	if left * right > 0.0 {
		2.0 * left * right / (left + right)
	} else {
		0.0
	}
}

fn interpolate(phase: f32, value: impl Fn(usize) -> f32) -> f32 {
	let x = phase.clamp(0.0, 1.0) * (POINTS - 1) as f32;
	let i = (x as usize).min(POINTS - 2);
	let t = x - i as f32;
	let a = value(POINT_START + i);
	let b = value(POINT_START + i + 1);
	let d = b - a;
	let left = tangent(a - value(POINT_START + i.saturating_sub(1)), d);
	let right = tangent(d, value(POINT_START + (i + 2).min(POINTS - 1)) - b);
	let bend = t * (1.0 - t) * ((1.0 - t) * (left - d) + t * (d - right));
	let percent = a + t * d + value(SHAPE) * 0.01 * bend;
	1.0 - value(DEPTH) * 0.01 * (1.0 - percent.clamp(0.0, 100.0) * 0.01)
}

#[derive(Default)]
struct Trigger {
	high: bool,
	quiet: usize,
	lockout: usize,
	phase: Option<f64>,
}

impl Trigger {
	fn hit(&mut self, peak: f32, threshold: f32, hold: f32, rate: f32) -> bool {
		// Track the gate even during lockout. A suppressed hit cannot trigger
		// late when Hold expires. Brief zero crossings cannot retrigger a bass note.
		let rising = !self.high && peak >= threshold;
		if rising {
			self.high = true;
		}
		if self.high && peak < threshold * 0.5 {
			self.quiet += 1;
			if self.quiet >= (0.008 * rate).round() as usize {
				self.high = false;
			}
		} else {
			self.quiet = 0;
		}
		let hit = rising && self.lockout == 0;
		if hit {
			self.phase = Some(0.0);
			self.lockout = (hold * 0.001 * rate).round() as usize;
		}
		self.lockout = self.lockout.saturating_sub(1);
		hit
	}

	fn advance(&mut self, time: f32, rate: f32) -> f32 {
		let Some(phase) = self.phase else {
			return -1.0;
		};
		// Integrate speed so a Time edit cannot move the playhead backwards.
		let next = phase + 1_000.0 / (time as f64 * rate as f64);
		self.phase = (next < 1.0 - 1e-9).then_some(next);
		phase as f32
	}
}

pub struct VolumeShaper {
	params: ParamValues<N_PARAMS>,
	rate: f32,
	controls: [Smoother; N_PARAMS],
	/// One bit per control still gliding. Drawing one point leaves the other 16 alone.
	moving: u32,
	// Step zero denotes a one-shot, all other steps use the delay's beat divisions.
	last_step: Option<usize>,
	preview_beat: Option<f64>,
	transition: usize,
	gain: f64,
	key: Vec<[f32; 2]>,
	key_len: usize,
	listen: bool,
	trigger: Trigger,
	key_fall: f32,
	key_meter: f32,
	reduction_db: f32,
	phase: f32,
	hits: u32,
}

impl Default for VolumeShaper {
	fn default() -> Self {
		Self::new()
	}
}

impl VolumeShaper {
	pub fn new() -> Self {
		let mut shaper = Self {
			params: ParamValues::new(&INFO),
			rate: 48_000.0,
			controls: [Smoother::new(0.0); N_PARAMS],
			moving: 0,
			last_step: None,
			preview_beat: None,
			transition: 0,
			gain: 1.0,
			key: Vec::new(),
			key_len: 0,
			listen: false,
			trigger: Trigger::default(),
			key_fall: 1.0,
			key_meter: 0.0,
			reduction_db: 0.0,
			phase: -1.0,
			hits: 0,
		};
		shaper.prepare(48_000.0, 0);
		shaper
	}

	fn target(&self, index: usize) -> f32 {
		let v = self.params.get(index);
		match index {
			THRESHOLD => db_to_gain(v),
			SMOOTH => one_pole_coeff(v, self.rate),
			_ => v,
		}
	}

	fn advance_controls(&mut self) {
		let mut mask = self.moving;
		while mask != 0 {
			let i = mask.trailing_zeros() as usize;
			let control = &mut self.controls[i];
			control.tick();
			if control.is_settled() {
				self.moving &= !(1 << i);
			}
			mask &= mask - 1;
		}
	}

	fn smooth_gain(&mut self, target: f32) -> f32 {
		let mut alpha = self.controls[SMOOTH].value() as f64;
		// Switching clock sources or divisions can skip across the curve.
		// Crossfade that edit even when the user has chosen hard gate edges.
		if self.transition > 0 {
			alpha = alpha.min(1.0 / self.transition as f64);
			self.transition -= 1;
		}
		let delta = target as f64 - self.gain;
		if alpha == 1.0 || delta.abs() < 1e-9 {
			self.gain = target as f64;
		} else {
			self.gain += alpha * delta;
		}
		self.gain as f32
	}
}

impl Processor for VolumeShaper {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, max_block: usize) {
		self.rate = sample_rate.max(1.0);
		self.key.resize(max_block, [0.0; 2]);
		self.key_fall = db_to_gain(-20.0 / (0.3 * self.rate));
		for s in &mut self.controls[TIME..] {
			s.prepare(self.rate, 4.0);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		if self.params.set(&INFO, index, value).is_some() && index >= TIME {
			let target = self.target(index);
			if self.last_step.is_none() {
				self.controls[index].set_immediate(target);
			} else if target != self.controls[index].target() {
				self.controls[index].set_target(target);
				self.moving |= 1 << index;
			}
		}
	}

	fn has_sidechain(&self) -> bool {
		true
	}

	fn set_sidechain(&mut self, left: &[f32], right: &[f32]) {
		self.key_len = left.len().min(right.len()).min(self.key.len());
		for (frame, (&l, &r)) in self.key.iter_mut().zip(left.iter().zip(right)) {
			*frame = [l, r];
		}
	}

	fn set_listen(&mut self, mode: Listen) -> bool {
		match mode {
			Listen::Key | Listen::Off => {
				self.listen = mode == Listen::Key;
				true
			}
			Listen::Band(_) => false,
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		_events: &[MidiEvent],
		transport: &Transport,
	) {
		let step = if self.params.flag(MODE) {
			0
		} else {
			self.params.choice(SYNC)
		};
		let old = self.last_step.replace(step);
		if old.is_some_and(|s| s != step) {
			self.transition = (0.004 * self.rate).round() as usize;
			self.trigger = Trigger::default();
		}
		let bpm = if transport.bpm.is_finite() && transport.bpm > 0.0 {
			transport.bpm
		} else {
			120.0
		};
		let beat_inc = bpm / (60.0 * self.rate as f64);
		let mut beat = if transport.beat_position.is_finite() {
			transport.beat_position
		} else {
			0.0
		};
		// The host holds position during stopped note previews. Run the grid
		// there as well, and lock back to the song as soon as playback resumes.
		if transport.playing {
			self.preview_beat = None;
		} else {
			beat = self.preview_beat.unwrap_or(beat);
			self.preview_beat = Some(beat + beat_inc * left.len() as f64);
		}
		let cycles_per_beat = if step == 0 {
			0.0
		} else {
			delay_sync_steps()[step].1.recip()
		};
		let cycle_start = beat * cycles_per_beat;
		let cycle_inc = beat_inc * cycles_per_beat;
		let key_len = std::mem::take(&mut self.key_len);
		let mut min_gain = 1.0_f32;
		for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
			self.advance_controls();
			let [kl, kr] = if i < key_len { self.key[i] } else { [0.0; 2] };
			let peak = kl.abs().max(kr.abs());
			self.key_meter = flush(peak.max(self.key_meter * self.key_fall));
			self.phase = if step == 0 {
				if self.trigger.hit(
					peak,
					self.controls[THRESHOLD].value(),
					self.controls[HOLD].value(),
					self.rate,
				) {
					self.hits = self.hits.wrapping_add(1);
				}
				self.trigger.advance(self.controls[TIME].value(), self.rate)
			} else {
				// Absolute location at every block handles seeks, loops and tempo changes.
				// Round away sub-sample error on exact downbeats (including triplets).
				let cycles = cycle_start + cycle_inc * i as f64;
				let phase = cycles - cycles.floor();
				if phase > 1.0 - 1e-9 {
					0.0
				} else {
					phase as f32
				}
			};
			let target = if self.phase < 0.0 {
				1.0
			} else {
				interpolate(self.phase, |j| self.controls[j].value())
			};
			if i == 0 && old.is_none() && step != 0 {
				self.gain = target as f64;
			}
			let gain = self.smooth_gain(target);
			min_gain = min_gain.min(gain);
			if self.listen {
				*l = kl;
				*r = kr;
			} else {
				*l *= gain;
				*r *= gain;
			}
		}
		self.reduction_db = (-gain_to_db(min_gain)).min(144.0);
	}

	/// Peak gain reduction (dB), key level (dBFS), last phase (-1 when idle)
	/// and cumulative sidechain hits since reset.
	fn readings(&self, out: &mut [f32]) -> usize {
		let readings = [
			self.reduction_db,
			gain_to_db(self.key_meter).max(-144.0),
			self.phase,
			self.hits as f32,
		];
		let n = readings.len().min(out.len());
		out[..n].copy_from_slice(&readings[..n]);
		n
	}

	fn reset(&mut self) {
		for i in TIME..N_PARAMS {
			let target = self.target(i);
			self.controls[i].set_immediate(target);
		}
		self.moving = 0;
		self.last_step = None;
		self.preview_beat = None;
		self.transition = 0;
		self.gain = 1.0;
		self.key_len = 0;
		self.trigger = Trigger::default();
		self.key_meter = 0.0;
		self.reduction_db = 0.0;
		self.phase = -1.0;
		self.hits = 0;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const RATE: f32 = 48_000.0;

	fn ramp(sidechain: bool) -> VolumeShaper {
		let mut fx = VolumeShaper::new();
		fx.set_param(MODE, f32::from(sidechain));
		fx.set_param(TIME, 100.0);
		fx.set_param(THRESHOLD, -12.0);
		fx.set_param(HOLD, 40.0);
		fx.set_param(SHAPE, 0.0);
		fx.set_param(DEPTH, 100.0);
		fx.set_param(SMOOTH, 0.0);
		for n in 0..POINTS {
			fx.set_param(POINT_START + n, n as f32 * 6.25);
		}
		fx.prepare(RATE, 512);
		fx
	}

	#[test]
	fn interpolation_preserves_the_drawn_points_and_stays_between_them() {
		let mut params = PARAMS.map(|p| p.default);
		let points = [0, 100, 1, 5, 6, 90, 90, 2, 0, 99, 1, 60, 44, 34, 33, 2, 97];
		for (i, &v) in points.iter().enumerate() {
			params[POINT_START + i] = v as f32;
		}
		for shape in [0.0, 35.0, 100.0] {
			params[SHAPE] = shape;
			for depth in [0.0, 72.0, 100.0] {
				params[DEPTH] = depth;
				let gain = |x: i32| 1.0 - depth * 0.01 * (1.0 - x as f32 * 0.01);
				for (i, pair) in points.windows(2).enumerate() {
					let (a, b) = (gain(pair[0]), gain(pair[1]));
					for j in 0..=64 {
						let t = j as f32 / 64.0;
						let g = curve_gain(&params, (i as f32 + t) / 16.0);
						assert!(g >= a.min(b) - 1e-6 && g <= a.max(b) + 1e-6);
						if shape == 0.0 || j == 0 || j == 64 {
							assert!((g - (a + t * (b - a))).abs() < 1e-6);
						}
					}
				}
			}
		}
		assert!(curve_gain(&params, 0.25 / 16.0) < 0.2);
	}

	#[test]
	fn all_divisions_follow_seeks_and_tempo_with_one_stereo_gain() {
		let mut fx = ramp(false);
		fx.set_param(SHAPE, 100.0);
		fx.set_param(POINT_START + 6, 99.0);
		assert_eq!(fx.latency(), 0);
		for (step, &(_, beats)) in delay_sync_steps().iter().enumerate().skip(1) {
			fx.set_param(SYNC, step as f32);
			fx.reset();
			for (beat_position, bpm) in [(12.0, 120.0), (0.36 * beats, 147.0), (-0.002, 88.0)] {
				let t = Transport {
					playing: true,
					beat_position,
					bpm,
					..Transport::default()
				};
				let mut l = [1.0; 512];
				let mut r = [-0.5; 512];
				fx.process(&mut l, &mut r, &[], &t);
				for (i, (&a, &b)) in l.iter().zip(&r).enumerate() {
					let beat = beat_position + i as f64 * bpm / (60.0 * RATE as f64);
					let phase = (beat / beats).rem_euclid(1.0) as f32;
					assert!((curve_gain(fx.params.values(), phase) - a).abs() < 1e-6);
					assert_eq!(b, -0.5 * a);
				}
			}
		}
	}

	#[test]
	fn triplet_wraps_are_sample_accurate_across_blocks_and_in_preview() {
		for playing in [true, false] {
			for block in [1, 37, 512] {
				let mut fx = ramp(false);
				fx.set_param(SYNC, 5.0);
				fx.reset();
				let mut l = vec![1.0; 24_001];
				for (i, chunk) in l.chunks_mut(block).enumerate() {
					let t = Transport {
						playing,
						beat_position: if playing {
							(i * block) as f64 / 24_000.0
						} else {
							0.0
						},
						..Transport::default()
					};
					fx.process(chunk, &mut [1.0; 512][..chunk.len()], &[], &t);
				}
				for (i, &g) in l.iter().enumerate() {
					assert!(
						(g - (i % 8_000) as f32 / 8_000.0).abs() < 1e-6,
						"sample {i}, block {block}"
					);
				}
			}
		}
	}

	#[test]
	fn external_hits_only_restart_on_eligible_edges_and_stop_at_time() {
		for block in [1, 127, 512] {
			let mut fx = ramp(true);
			assert!(fx.has_sidechain());
			let mut l = vec![1.0; 8_000];
			let mut r = vec![-0.5; l.len()];
			let mut key = vec![0.0; l.len()];
			key[2] = 0.2; // below threshold
			key[37] = -0.8;
			key[1_000] = 0.8; // inside the 40 ms hold
			key[1_957] = 0.8; // exactly 40 ms after the first hit
			let mut meter = [0.0; 4];
			for i in (0..l.len()).step_by(block) {
				let end = (i + block).min(l.len());
				if i < 2_000 {
					fx.set_sidechain(&[0.0; 512][..end - i], &key[i..end]);
				}
				fx.process(&mut l[i..end], &mut r[i..end], &[], &Transport::default());
				assert_eq!(fx.readings(&mut meter), 4);
				if i <= 37 && end > 37 {
					assert!(meter[0] > 100.0 && (meter[1] - gain_to_db(0.8)).abs() < 1.0);
				}
			}
			assert_eq!(&meter[2..], &[-1.0, 2.0]);
			for (i, (&a, &b)) in l.iter().zip(&r).enumerate() {
				let expected = match i {
					37..1_957 => (i - 37) as f32 / 4_800.0,
					1_957..6_757 => (i - 1_957) as f32 / 4_800.0,
					_ => 1.0,
				};
				assert!((a - expected).abs() < 1e-6, "sample {i}, gain {a}");
				assert_eq!(b, -0.5 * a);
			}
		}
	}

	#[test]
	fn sustained_key_does_not_retrigger_at_zero_crossings_and_listen_is_one_block_only() {
		let mut fx = ramp(true);
		fx.set_param(HOLD, 0.0);
		fx.set_param(THRESHOLD, -1.0);
		fx.reset();
		let mut l = [1.0; 512];
		let mut r = [-0.5; 512];
		for i in 0..30 {
			let key: [f32; 512] = std::array::from_fn(|j| {
				(std::f32::consts::TAU * 30.0 * (i * 512 + j) as f32 / RATE).sin()
			});
			fx.set_sidechain(&key, &[0.0; 512]);
			fx.process(&mut l, &mut r, &[], &Transport::default());
		}
		let mut meter = [0.0; 4];
		fx.readings(&mut meter);
		assert_eq!(&meter[2..], &[-1.0, 1.0]);
		assert!(fx.set_listen(Listen::Key));
		assert!(!fx.set_listen(Listen::Band(0)));
		fx.set_sidechain(&[0.6; 512], &[-0.3; 512]);
		fx.process(&mut l, &mut r, &[], &Transport::default());
		assert_eq!(l, [0.6; 512]);
		assert_eq!(r, [-0.3; 512]);
		fx.process(&mut l, &mut r, &[], &Transport::default());
		assert_eq!(l, [0.0; 512]);
		assert_eq!(r, [0.0; 512]);
		assert!(fx.set_listen(Listen::Off));
		fx.set_sidechain(&[1.0; 512], &[1.0; 512]);
		fx.reset();
		l.fill(1.0);
		fx.process(&mut l, &mut r, &[], &Transport::default());
		assert_eq!(l, [1.0; 512]);
		fx.readings(&mut meter);
		assert_eq!(meter, [0.0, -144.0, -1.0, 0.0]);
	}

	#[test]
	fn smoothing_is_causal_and_automation_glides_even_with_hard_edges() {
		let mut fx = ramp(true);
		fx.set_param(SMOOTH, 2.0);
		for i in POINT_START..N_PARAMS {
			fx.set_param(i, 0.0);
		}
		fx.reset();
		let mut key = [0.0; 512];
		key[100] = 1.0;
		fx.set_sidechain(&key, &key);
		let mut l = [1.0; 512];
		fx.process(&mut l, &mut [1.0; 512], &[], &Transport::default());
		assert_eq!(&l[..100], &[1.0; 100]);
		assert!(l[100] < 1.0 && l[100] > 0.98);
		assert!((l[195] - (-1.0_f32).exp()).abs() < 1e-5);

		fx.set_param(SMOOTH, 0.0);
		fx.set_param(MODE, 0.0);
		fx.reset();
		fx.set_param(DEPTH, 0.0);
		l.fill(1.0);
		fx.process(&mut l, &mut [1.0; 512], &[], &Transport::default());
		assert_eq!(l, [1.0; 512]);
		let mut last = 1.0;
		for (index, v, expected) in [
			(DEPTH, 100.0, 0.0),
			(POINT_START, 100.0, 1.0),
			(POINT_START, 0.0, 0.0),
			(MODE, 1.0, 1.0),
		] {
			fx.set_param(index, v);
			let t = Transport {
				playing: true,
				..Transport::default()
			};
			for _ in 0..6_400 {
				l[0] = 1.0;
				fx.process(&mut l[..1], &mut [1.0], &[], &t);
				assert!((l[0] - last).abs() < 0.01);
				last = l[0];
			}
			assert_eq!(last, expected);
		}
	}
}
