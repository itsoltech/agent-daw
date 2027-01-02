//! Mechanical sources and the common piano bridge. Each resonating wire receives
//! the other voices' audio, never its own output or feedback from the wet mix.

use super::{Controls, HeldNotes, Mode, Param::*, VoiceSlot, rolloff};
use crate::util::envelope::decay_coeff;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{Rng, TAU, flush};

/// The frame and felt return have different frequency bands and settling times.
/// These little impacts outlive the amp envelope, even on very short releases.
#[derive(Clone, Copy, Default)]
struct Knock {
	filter: Svf,
	coeffs: SvfCoeffs,
	level: f32,
	decay: f32,
	damper: bool,
}

impl Knock {
	fn start(&mut self, sr: f32, hz: f32, level: f32, ms: f32, damper: bool) {
		self.filter.reset();
		self.coeffs = SvfCoeffs::new(hz, 0.73, sr);
		self.level = level * (sr / 48_000.0).sqrt();
		self.decay = decay_coeff(ms, sr);
		self.damper = damper;
	}

	fn tick(&mut self, rng: &mut Rng) -> f32 {
		let hit = self.filter.process(&self.coeffs, rng.bipolar());
		let sample = self.level
			* if self.damper {
				0.8 * hit.low + 0.2 * hit.band
			} else {
				hit.band
			};
		self.level *= self.decay;
		sample
	}
}

pub(super) struct Keyboard {
	pub frame: u64,
	pub lifted: Option<(u8, u64)>,
	pub pressed: [Option<u64>; 128],
	/// The pedal can still hold the damper up after the corresponding voice
	/// has decayed or been stolen.
	pub dampers: HeldNotes,
	pub pedal: f32,
	pub pedal_loss: f32,
	open: f32,
	closed: f32,
	drive: f32,
	pub bridge: f32,
	knocks: [Knock; 12],
	knocking: bool,
	rng: Rng,
}

impl Keyboard {
	pub fn new(sr: f32) -> Self {
		Self {
			frame: 0,
			lifted: None,
			pressed: [None; 128],
			dampers: HeldNotes::default(),
			pedal: 0.0,
			pedal_loss: 1.0,
			open: decay_coeff(2600.0, sr),
			closed: decay_coeff(76.0, sr),
			drive: 13.0 / sr,
			bridge: 0.0,
			knocks: [Knock::default(); 12],
			knocking: false,
			rng: Rng::new(0x210f_f405),
		}
	}

	pub fn set_pedal(&mut self, depth: f32, release_ms: f32, sr: f32) {
		self.pedal = depth.clamp(0.0, 1.0);
		// Decreasing contact area and felt pressure both slow the energy loss.
		self.pedal_loss = if self.pedal >= 0.98 {
			1.0
		} else {
			decay_coeff(
				(release_ms + self.pedal * 160.0) / (1.0 - self.pedal).powi(2),
				sr,
			)
		};
	}

	pub fn since_strike(&self, pitch: u8, sr: f32) -> f32 {
		self.pressed[pitch as usize]
			.map_or(10.0, |start| self.frame.saturating_sub(start) as f32 / sr)
	}

	pub fn contact(&mut self, pitch: u8, velocity: f32, damper: bool, sr: f32) {
		let key = pitch as f32 / 127.0;
		let travel = if damper {
			1.0 / (1.0 + self.since_strike(pitch, sr) * 1.8)
		} else {
			(self.since_strike(pitch, sr) * 30.0).min(1.0)
		};
		let (freq, gain, decay) = if damper {
			(195.0 + 365.0 * key, 0.19, 80.0)
		} else {
			(880.0 + 1460.0 * key, 0.061, 38.0)
		};
		let level = gain * (0.35 + 0.65 * travel) * (0.4 + velocity * 0.6);
		let mut quietest = 0;
		for i in 1..self.knocks.len() {
			if self.knocks[i].level < self.knocks[quietest].level {
				quietest = i;
			}
		}
		self.knocks[quietest].start(sr, freq, level, decay, damper);
		self.knocking = true;
	}

	pub fn key_noise(&mut self) -> f32 {
		if !self.knocking {
			return 0.0;
		}
		self.knocking = false;
		let mut noise = 0.0;
		for k in &mut self.knocks {
			if k.level > 0.00001 {
				self.knocking = true;
				noise += k.tick(&mut self.rng);
			}
		}
		noise
	}
}

#[derive(Default)]
pub(super) struct Strings {
	modes: [Mode; 4],
	tuning: f32,
	last: f32,
}

impl Strings {
	pub fn tune(&mut self, inc: f32) {
		if inc == self.tuning {
			return;
		}
		self.tuning = inc;
		// The first three modes belong to this key. An open lower octave has
		// a slightly sharp second partial, free to ring only with pedal lift.
		for (m, ratio) in self.modes.iter_mut().zip([1.0, 2.001, 3.005, 1.002]) {
			let f = inc * ratio;
			(m.s, m.c) = (TAU * f.min(0.48)).sin_cos();
			m.weight = rolloff(f);
		}
	}

	pub fn tick(&mut self, keyboard: &Keyboard, slot: &VoiceSlot, dry: f32) -> f32 {
		// One common sample delay gives a simultaneous, order-independent exchange.
		let other = keyboard.bridge - self.last;
		self.last = dry;
		let contact = if slot.released {
			0.0
		} else if slot.pedal {
			keyboard.pedal
		} else {
			1.0
		};
		let mut sum = 0.0;
		for (i, m) in self.modes.iter_mut().enumerate() {
			let (input, lift) = if i == 3 {
				(
					keyboard.bridge,
					if slot.released { 0.0 } else { keyboard.pedal },
				)
			} else {
				(other, contact)
			};
			let decay = keyboard.open + (keyboard.closed - keyboard.open) * (1.0 - lift).powi(2);
			m.x = m.x * decay + input * keyboard.drive * lift;
			m.y *= decay;
			sum += m.tick() * [1.0, 0.72, 0.47, 0.65][i];
		}
		sum * 0.29
	}
}

#[derive(Default)]
pub(super) struct Articulation {
	pressure: f32,
	stroke: f32,
	contact: f32,
	contact_step: f32,
	snap: f32,
	snap_decay: f32,
	mute: f32,
	mute_decay: f32,
	noise: Svf,
	colour: SvfCoeffs,
	seed: u32,
	travel: f32,
	travel_step: f32,
	distance: f32,
	friction: Svf,
	rub: SvfCoeffs,
}

#[derive(Default)]
pub(super) struct Touch {
	pub impact: f32,
	pub hardness: f32,
	pub point: f32,
	pub brightness: f32,
	pub mute: f32,
}

impl Articulation {
	pub fn in_motion(&self) -> bool {
		self.mute > 0.0001 || (self.travel_step > 0.0 && self.travel < 1.0)
	}

	pub fn strike(&mut self, slot: &VoiceSlot, velocity: f32, gap: f32, sr: f32) {
		*self = Self::default();
		self.seed = (slot.started as u32).wrapping_mul(0x9e37_79b9) ^ u32::from(slot.note);
		let mut rng = Rng::new(self.seed);
		// A repeated hammer has less travel until the action has recovered.
		let recovery = 1.0 - 0.42 * (-gap * 10.0).exp();
		self.pressure = velocity * recovery;
		let variation = rng.bipolar();
		self.stroke = (if slot.started.is_multiple_of(2) {
			-0.75
		} else {
			0.75
		}) + variation * 0.25;
		let contact_ms = 9.0 - 6.7 * self.pressure;
		self.contact_step = 1000.0 / (contact_ms * sr);
		self.snap = 1.0;
		self.snap_decay = decay_coeff(74.0 + 37.0 * self.pressure, sr);
		self.mute = 1.0;
		self.mute_decay = decay_coeff(227.0 + 85.0 * self.pressure, sr);
		self.colour = SvfCoeffs::new(
			530.0 + 2640.0 * self.pressure.powi(2) + 115.0 * variation,
			0.68,
			sr,
		);
	}

	pub fn move_finger(&mut self, interval: f32, frames: u32, sr: f32) {
		self.travel = 0.0;
		self.travel_step = 1.0 / (frames as f32).clamp(sr * 0.016, sr * 0.32);
		self.distance = interval.abs().clamp(0.5, 24.0);
		self.rub = SvfCoeffs::new(if interval > 0.0 { 1770.0 } else { 1050.0 }, 0.72, sr);
	}

	pub fn tick(&mut self, p: &Controls, phase: f32, inc: f32) -> Touch {
		let mut t = Touch::default();
		if p[PalmMute] > 0.0 {
			t.mute = p[PalmMute] * (1.0 - self.mute);
		}
		self.mute = flush(self.mute * self.mute_decay);
		let force = self.pressure;
		let pluck = p[Pluck];
		let action = p[Action];
		let moving = self.travel_step > 0.0 && self.travel < 1.0;
		if self.contact_step > 0.0 && self.contact < 1.0 || self.snap > 0.0001 || moving {
			let mut rng = Rng::new(self.seed);
			self.seed = rng.next_u32();
			let noise = rng.bipolar();
			let edge = self.noise.process(&self.colour, noise).band;
			// A compact pulse of hammer force followed by the felt leaving the wire.
			if self.contact_step > 0.0 && self.contact < 1.0 {
				let bell = self.contact * (1.0 - self.contact) * 4.0;
				let impulse = bell * (1.0 - 2.0 * self.contact);
				t.impact += action * (0.23 + force) * (0.62 * impulse + 0.39 * bell * edge);
				self.contact += self.contact_step;
			}
			let finger = pluck * self.snap * (0.38 + force) * (1.0 + 0.16 * self.stroke);
			t.brightness = self.snap * action * (force - 0.48) + finger * 0.42;
			if finger > 0.0 {
				t.impact +=
					finger * (0.25 * edge + 0.27 * (phase * TAU * 6.0).sin() * rolloff(3.0 * inc));
			}
			if moving {
				// Wound string friction pulses as the finger passes successive frets.
				let rub = self.friction.process(&self.rub, noise).band;
				let ripple = (TAU * self.travel * self.distance).cos();
				let envelope = self.travel * (1.0 - self.travel) * 4.0;
				t.impact += p[Slide] * envelope * (0.34 + 0.18 * ripple) * rub;
				self.travel += self.travel_step;
			}
			self.snap *= self.snap_decay;
		}
		t.hardness =
			action * (force - 0.52) * 0.85 + pluck * (0.11 + force * 0.55 + self.stroke * 0.15);
		t.point = 0.066 * pluck * self.stroke + 0.07 * action * (0.5 - force);
		t
	}
}
