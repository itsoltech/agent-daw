//! Strike history follows the physical surface, independently of voice stealing
//! and the per-key variation sequence. All offsets are in rendered samples.

use super::{Param, Parameters, Rng, Smoother};

#[derive(Clone, Copy, Default)]
struct Hit {
	frame: u64,
	velocity: f32,
	note: u8,
	off_hand: bool,
}

pub(super) struct Performance {
	frame: u64,
	surfaces: [Hit; 59 - 35 + 1],
	controls: [Smoother; 3],
}

impl Performance {
	pub(super) fn new(params: &Parameters) -> Self {
		Self {
			frame: 0,
			surfaces: [Hit::default(); 59 - 35 + 1],
			controls: [Param::Hands, Param::Position, Param::Rebound]
				.map(|param| Smoother::new(params.get(param as usize) * 0.01)),
		}
	}

	pub(super) fn prepare(&mut self, rate: f32) {
		for control in &mut self.controls {
			control.prepare(rate, 8.0);
		}
	}

	pub(super) fn reset(&mut self) {
		self.frame = 0;
		self.clear_hits();
		for control in &mut self.controls {
			control.snap();
		}
	}

	pub(super) fn clear_hits(&mut self) {
		self.surfaces.fill(Hit::default());
	}

	pub(super) fn set_param(&mut self, index: usize, value: f32) {
		let control = &mut self.controls[index - Param::Hands as usize];
		control.set_target(value * 0.01);
		if self.frame == 0 {
			control.snap();
		}
	}

	pub(super) fn advance(&mut self, frames: usize) {
		self.frame += frames as u64;
		// Use the same rounding for any partition of a live automation glide.
		for control in &mut self.controls {
			if !control.is_settled() {
				for _ in 0..frames {
					control.tick();
				}
			}
		}
	}

	pub(super) fn strike(&mut self, note: u8, velocity: f32, rate: f32, mut rng: Rng) -> Touch {
		let surface = match note {
			35 | 36 => 36,
			37 | 38 | 40 => 38,
			42 | 44 | 46 => 42,
			41..=53 | 55 | 57 | 59 => note,
			_ => return Touch::default(),
		};
		let last = &mut self.surfaces[usize::from(surface - 35)];
		if note == 44 {
			// Closing the plates damps their motion without using a stick.
			last.velocity = 0.0;
			return Touch::default();
		}

		let prev = *last;
		let simultaneous = prev.note != 0 && prev.frame == self.frame;
		let off_hand = if simultaneous {
			prev.off_hand
		} else {
			prev.note != 0 && !prev.off_hand
		};
		if !simultaneous {
			*last = Hit {
				frame: self.frame,
				velocity,
				note,
				off_hand,
			};
		}

		let [hands, position, rebound] = self.controls.map(|c| c.value());
		if hands == 0.0 && position == 0.0 && rebound == 0.0 {
			return Touch::default();
		}

		// A cross-stick loads the skin very little. Open plates keep moving
		// longer than closed ones. A strong incoming stroke resists the bounce.
		let recovery = match prev.note {
			35 | 36 => 0.42,
			37 => 0.24,
			42 => 0.56,
			46 => 0.85,
			_ => 0.65,
		};
		let gap = (self.frame - prev.frame) as f32 / rate;
		let residual = if simultaneous {
			0.0
		} else {
			prev.velocity * (1.0 - gap / recovery).max(0.0).powi(2)
		};
		let rebound = rebound * residual * (1.0 - 0.35 * velocity);

		// The lead stick lands more firmly and closer to the centre. Sample
		// a copy of the take RNG so the noise stream itself never advances.
		let hand = if surface == 36 {
			0.0
		} else {
			let grip = 0.82 - 0.12 * velocity + 0.10 * residual + 0.14 * rng.bipolar();
			hands * grip * if off_hand { -1.0 } else { 1.0 }
		};
		let reach = match note {
			35 | 36 => 0.21, // A mounted beater has little lateral play.
			37 | 40 => 0.83,
			42 | 46 => 0.41 + 0.36 * velocity + if note == 46 { 0.12 } else { 0.0 },
			_ => 0.93 - 0.38 * velocity,
		};
		let edge = position * (reach - 0.09 * hand + 0.16 * rng.bipolar()).clamp(0.0, 1.0);
		Touch {
			hand,
			edge,
			rebound,
		}
	}
}

#[derive(Default)]
pub(super) struct Touch {
	pub hand: f32,
	pub edge: f32,
	pub rebound: f32,
}

impl Touch {
	/// Relative excitation of a circular head at 0.3 to 0.8 of its radius.
	/// Sample J_m(z_mn * r) for modes (0,1), (1,1), (2,1) and (1,2), where
	/// z_mn is the nth zero of J_m. Normalise each column at the original
	/// strike point. The last mode reverses polarity across its nodal circle.
	pub(super) fn membrane(&self) -> [f32; 4] {
		const MODES: [[f32; 4]; 6] = [
			[1.000, 1.000, 1.000, 1.000],
			[0.894, 1.160, 1.506, 0.718],
			[0.766, 1.198, 1.879, 0.236],
			[0.622, 1.114, 2.008, -0.250],
			[0.466, 0.922, 1.840, -0.557],
			[0.307, 0.648, 1.387, -0.587],
		];
		if self.edge == 0.0 {
			return MODES[0];
		}
		let x = 5.0 * self.edge;
		let i = (x as usize).min(4);
		std::array::from_fn(|m| MODES[i][m] + (x - i as f32) * (MODES[i + 1][m] - MODES[i][m]))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::instruments::drum_designer::INFO;

	#[test]
	fn layered_notes_and_the_hat_pedal_do_not_advance_the_other_stick() {
		let mut p = Performance::new(&Parameters::new(&INFO));
		p.prepare(48_000.0);
		p.set_param(Param::Hands as usize, 100.0);
		p.set_param(Param::Rebound as usize, 100.0);
		let mut hit = |note, gap| {
			p.advance(gap);
			p.strike(note, 0.8, 48_000.0, Rng::new(1))
		};
		assert!(hit(38, 0).hand > 0.0);
		assert!(hit(40, 0).hand > 0.0);
		assert!(hit(46, 0).hand > 0.0);
		assert!(hit(37, 1_000).hand < 0.0);
		assert_eq!(hit(44, 500).hand, 0.0);
		let closed = hit(42, 500);
		assert!(closed.hand < 0.0);
		assert_eq!(closed.rebound, 0.0);
		assert!(hit(46, 500).rebound > 0.0);
	}

	#[test]
	fn touch_glides_in_real_time_then_settles_exactly() {
		for rate in [44_100.0, 96_000.0] {
			let mut p = Performance::new(&Parameters::new(&INFO));
			p.prepare(rate);
			p.advance(1);
			for param in [Param::Hands, Param::Position, Param::Rebound] {
				p.set_param(param as usize, 100.0);
			}
			assert!(p.controls.iter().all(|c| c.value() == 0.0));
			p.advance((rate * 0.008).round() as usize);
			assert!(p.controls.iter().all(|c| (0.62..0.64).contains(&c.value())));
			p.advance((rate * 0.2) as usize);
			assert!(p.controls.iter().all(Smoother::is_settled));
		}
	}
}
