//! Non-destructive velocity movement. Use the original score tick (or the
//! generated arp step) so render rate, transport jumps, loop count, block
//! sizes and the presence of other tracks never affect an attack.
use cadenza_model::Track;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Variation {
	amount: u8,
	/// Source pitch of the built-in GM kick pair, including a Rack shift.
	kick: Option<u8>,
}

impl Variation {
	pub fn from_track(track: &Track) -> Self {
		let kick = track
			.instrument
			.as_ref()
			.and_then(|d| match d.builtin_id() {
				Some("drum_machine" | "drum_sampler" | "drum_designer") => Some(35),
				Some("instrument_rack") if d.params.get("drum_mute").is_some_and(|&v| v < 0.5) => {
					let shift = d
						.params
						.get("drum_shift")
						.copied()
						.unwrap_or_default()
						.round()
						.clamp(-24., 24.);
					Some((35. - shift) as u8)
				}
				_ => None,
			});
		Self {
			amount: track.velocity_variation,
			kick,
		}
	}

	pub fn play(self, position: u64, pitch: u8, velocity: f32) -> f32 {
		if self.amount == 0
			|| velocity <= 0.0
			|| self.kick.is_some_and(|k| pitch == k || pitch == k + 1)
		{
			return velocity;
		}
		// Keep a chord's balance: most of the movement follows the hand;
		// the smaller independent part follows the individual finger.
		let hand = draw(position);
		let finger = draw(position ^ (u64::from(pitch) + 1).rotate_left(49));
		let offset = (hand * 0.72 + finger * 0.28) * f32::from(self.amount) * (0.1 / 127.);
		// Proportional on soft attacks so a ghost note stays soft.
		(velocity + offset * (velocity * 2.).min(1.)).min(1.)
	}
}

fn draw(position: u64) -> f32 {
	let mut x = position.wrapping_add(0x9e37_79b9_7f4a_7c15);
	x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	x ^= x >> 31;
	((x as u32) as f32 - (x >> 32) as f32) / u32::MAX as f32
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Device, TrackKind};

	#[test]
	fn bounded_and_repeatable_without_audible_zero_notes() {
		let v = Variation {
			amount: 100,
			kick: None,
		};
		let mut both = [false; 2];
		for i in 0..4096 {
			for input in [0., 0.002, 0.15, 0.7, 1.] {
				let output = v.play(i, 48, input);
				assert_eq!(output, v.play(i, 48, input));
				assert_eq!(input, Variation::default().play(i, 48, input));
				assert!((0.0..=1.0).contains(&output) && (input == 0.) == (output == 0.));
				assert!((input - output).abs() <= 10.0 / 127.);
				if output != input {
					both[usize::from(output > input)] = true;
				}
			}
		}
		assert_eq!(both, [true, true]);
	}

	#[test]
	fn only_kit_kicks_are_locked() {
		for id in [
			"drum_machine",
			"drum_designer",
			"drum_sampler",
			"poly_synth",
			"instrument_rack",
		] {
			let device = Device::builtin(id, id)
				.with_param("drum_mute", 0.)
				.with_param("drum_shift", 12.);
			let mut t = Track::new("x", TrackKind::Instrument).with_instrument(device);
			t.velocity_variation = 100;
			let v = Variation::from_track(&t);
			let first = if id == "instrument_rack" { 23 } else { 35 };
			for pitch in [first, first + 1, 42] {
				assert_eq!(
					v.play(480, pitch, 0.7) == 0.7,
					id != "poly_synth" && pitch != 42
				);
			}
		}
	}
}
