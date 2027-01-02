//! Initial A for a new comparison. Use the actual patch and the visible MIDI
//! selection. Track, clip and device labels can all be freely renamed.

use crate::state::{browser, device};
use cadenza_core::{NoteId, PPQ};
use cadenza_dsp::{FactoryPreset, device_info, factory_presets};
use cadenza_model::humanize::{Profile, Settings};
use cadenza_model::{Clip, Device, Note, Project, Track};
use std::collections::BTreeSet;

pub(super) fn initial(
	project: &Project,
	track: &Track,
	clip: &Clip,
	ids: &BTreeSet<NoteId>,
) -> Settings {
	// Even a tiny strum can miss an arp tick. A linked instance on another
	// track receives the same note edits, so protect its held keys too.
	let arp = |t: &Track| t.arpeggiator.as_ref().is_some_and(|a| a.enabled);
	if arp(track)
		|| clip.link.is_some()
			&& project
				.tracks
				.iter()
				.any(|t| arp(t) && t.clips.iter().any(|c| c.link == clip.link))
	{
		return Settings {
			timing_ms: 0.0,
			bias_ms: 0.0,
			strum_ms: 0.0,
			swing: 0.0,
			length_pct: 0.0,
			..Settings::preset(Profile::Pulse)
		};
	}
	Settings::preset(initial_profile(track, clip, ids).unwrap_or_default())
}

pub(super) fn initial_profile(
	track: &Track,
	clip: &Clip,
	ids: &BTreeSet<NoteId>,
) -> Option<Profile> {
	let d = track.instrument.as_ref()?;
	let selected = || {
		clip.notes()
			.iter()
			.take_while(|n| n.start < clip.length)
			.filter(|n| n.velocity > 0.0 && (ids.is_empty() || ids.contains(&n.id)))
			.collect::<Vec<_>>()
	};
	match d.builtin_id() {
		Some("sampler") => recorded_profile(d),
		Some("electric_piano") => Some(Profile::Keys),
		Some("drum_sampler") if d.zones.iter().any(|z| !z.is_single_key()) => None,
		Some("drum_machine" | "drum_designer" | "drum_sampler") => Some(kit(d, clip)),
		Some("poly_synth" | "hybrid_synth") => synth(d, &selected()),
		Some("instrument_rack") => rack(d, &selected(), clip),
		_ => None,
	}
}

fn recorded_profile(device: &Device) -> Option<Profile> {
	if device.zones.is_empty() {
		return None;
	}

	// Collect Files preserves the original sample names even on collisions.
	// Accept reordered or trimmed maps, but leave mixed instruments alone.
	let samples: Vec<_> = device
		.zones
		.iter()
		.map(|z| z.sample.display_name())
		.collect();
	let preset = factory_presets("sampler").iter().find(|p| {
		matches!(p.category, "Acoustic" | "Guitar")
			&& samples
				.iter()
				.all(|sample| p.zones.iter().any(|z| z.sample == sample.as_str()))
	})?;
	let family = browser::instrument_family(preset.name);
	Some(match (family, preset.name) {
		(_, "Electric Bass" | "Picked Bass" | "Pizzicato Bass") => Profile::Bass,
		(_, "Pizzicato Violins" | "Pizzicato Cellos") => Profile::Strings,
		("Strings", _) => Profile::Bowing,
		("Woodwinds" | "Brass", _) => Profile::Winds,
		("Guitar", _) | (_, "Strumstick") => Profile::Strumming,
		("Plucked strings", _) => Profile::Guitar,
		(_, "Timpani") => Profile::Natural,
		("Keys", _) => Profile::Keys,
		("Percussion", _) => Profile::Percussion,
		_ => return None,
	})
}

// Use the same effective parameter comparison as the preset bar, including
// omitted defaults and the imported-table check. Never trust a stale load name.
fn patch(d: &Device) -> Option<&'static FactoryPreset> {
	let id = d.builtin_id()?;
	let bank = factory_presets(id);
	if id == "drum_sampler" {
		// Many kits share their only parameter (gain). Match the actual pads.
		let mut pads: Vec<_> = d
			.zones
			.iter()
			.map(|z| (z.key_low, z.sample.display_name()))
			.collect();
		pads.sort_unstable();
		return bank.iter().find(|p| {
			if pads.is_empty() || p.zones.len() != pads.len() {
				return false;
			}
			let mut expected: Vec<_> = p.zones.iter().map(|z| (z.key_low, z.sample)).collect();
			expected.sort_unstable();
			pads.iter()
				.map(|(key, name)| (*key, name.as_str()))
				.eq(expected)
		});
	}
	if d.params.is_empty() {
		return None;
	}
	let name = device::preset_status(device_info(id)?, d, None, bank).name?;
	bank.iter().find(|p| p.name == name)
}

// A hat-only selection can still sit over a four-on-the-floor kick. Check the
// visible kit pattern in song time and tolerate a small performance offset.
fn four_on_floor(clip: &Clip) -> bool {
	let mut last = None;
	let mut run = 0;
	for n in clip.notes().iter().take_while(|n| n.start < clip.length) {
		if !matches!(n.pitch, 35 | 36) || n.velocity <= 0.0 {
			continue;
		}
		let tick = clip.start.0.saturating_add(n.start.0);
		let beat = tick.saturating_add(PPQ / 2).div_euclid(PPQ);
		if tick.abs_diff(beat * PPQ) > (PPQ / 32) as u64 {
			run = 0;
			last = None;
		} else if last != Some(beat) {
			run = if last == Some(beat - 1) { run + 1 } else { 1 };
			if run == 4 {
				return true;
			}
			last = Some(beat);
		}
	}
	false
}

fn kit(d: &Device, clip: &Clip) -> Profile {
	let electronic = patch(d).is_some_and(|p| {
		matches!(p.category, "House" | "Techno" | "Dance" | "Trap" | "Retro")
			|| matches!(
				p.name,
				"Electro 808 Kit" | "Synth Pop Kit" | "Afro House Kit"
			)
	});
	if electronic || four_on_floor(clip) {
		Profile::ClubDrums
	} else {
		Profile::BoomBap
	}
}

fn synth(d: &Device, notes: &[&Note]) -> Option<Profile> {
	if let Some(p) = patch(d) {
		return match (p.name, p.category) {
			("Finger Bass", _) => Some(Profile::Bass),
			("Courtyard Bars" | "Afro Marimba", _) | (_, "Bell") => Some(Profile::Percussion),
			(_, "Bass" | "808") => Some(Profile::SubBass),
			(_, "Lead") => Some(Profile::Lead),
			(_, "Keys") => Some(Profile::Keys),
			(_, "Pad" | "Choir") => Some(Profile::Pads),
			(_, "Pluck" | "Arp") => Some(Profile::Pulse),
			(_, "Strings") => Some(Profile::Strings),
			(_, "Brass") => Some(Profile::Winds),
			_ => None,
		};
	}
	let value = |key: &str| d.params.get(key).copied().unwrap_or_default();
	if ["sympathy", "action", "key_off"]
		.iter()
		.any(|key| value(key) > 0.0)
	{
		return Some(Profile::Keys);
	}
	if value("pluck") > 0.0 && value("mono") >= 0.5 {
		return Some(Profile::Bass);
	}
	from_notes(notes, value("mono") >= 0.5)
}

// Require several attacks or an audible chord before assigning a role to
// an unknown synth. A low pitched line is never evidence for a GM drum kit.
fn from_notes(notes: &[&Note], mono: bool) -> Option<Profile> {
	if notes.len() < 3 {
		return None;
	}
	let chord = notes.windows(2).any(|p| p[0].start == p[1].start);
	if !chord && notes.iter().all(|n| n.pitch < 48) {
		return Some(Profile::SubBass);
	}
	if !mono && chord && notes.iter().all(|n| n.length.0 >= 2 * PPQ) {
		return Some(Profile::Pads);
	}
	if notes.len() >= 4 && !chord && notes.iter().all(|n| n.length.0 <= PPQ / 2) {
		let step = (notes[1].start - notes[0].start).0;
		if (PPQ / 8..=PPQ / 2).contains(&step)
			&& notes
				.windows(2)
				.all(|p| (p[1].start - p[0].start).0.abs_diff(step) <= (PPQ / 32) as u64)
		{
			return Some(Profile::Pulse);
		}
	}
	if mono && !chord && notes.iter().all(|n| n.pitch >= 48) {
		return Some(Profile::Lead);
	}
	None
}

fn rack(d: &Device, notes: &[&Note], clip: &Clip) -> Option<Profile> {
	// Test the selected notes against the layer splits. Pocket Ensemble,
	// for example, has kit keys below its keyboard range in a single clip.
	let info = device_info("instrument_rack")?;
	let value = |id: &str| {
		d.params
			.get(id)
			.copied()
			.unwrap_or_else(|| info.param(id).unwrap().default)
	};
	let solo = ["drum_solo", "synth_solo", "ep_solo", "sample_solo"]
		.iter()
		.any(|id| value(id) >= 0.5);
	let [drum, synth, ep, sample] = ["drum", "synth", "ep", "sample"].map(|layer| {
		let get = |key: &str| value(&format!("{layer}_{key}"));
		if get("mute") >= 0.5 || solo && get("solo") < 0.5 {
			return false;
		}
		let keys = get("key_low").round()..=get("key_high").round();
		let velocity = get("vel_low")..=get("vel_high");
		notes
			.iter()
			.any(|n| keys.contains(&f32::from(n.pitch)) && velocity.contains(&n.velocity))
	});
	if drum {
		// A transposed pad or a split mixing keys and drums no longer has a
		// single GM interpretation. Keep the neutral starting point.
		if synth
			|| ep || value("drum_shift").round() != 0.0
			|| sample && d.zones.iter().any(|z| !z.is_single_key())
		{
			return None;
		}
		return Some(kit(d, clip));
	}
	if !synth && !ep {
		return sample.then(|| recorded_profile(d)).flatten();
	}
	if let Some(p) = patch(d) {
		return match p.name {
			"Left Hand Split" if synth && !ep => Some(Profile::Bass),
			"Left Hand Split" if synth && ep => None,
			"Pocket Ensemble" | "Left Hand Split" | "Room Keys" | "Warm Keys" => {
				Some(Profile::Keys)
			}
			"Layer Bass" => Some(Profile::SubBass),
			"Slow Horizon" => Some(Profile::Pads),
			"Velocity Glass" => Some(Profile::Percussion),
			_ => None,
		};
	}
	if ep || value("synth_action") > 0.0 {
		return Some(Profile::Keys);
	}
	from_notes(notes, value("synth_mono") >= 0.5)
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{SampleZone, TrackKind};

	fn factory(id: &str, name: &str) -> Device {
		let p = factory_presets(id).iter().find(|p| p.name == name).unwrap();
		let mut d = Device::builtin(id, "Renamed");
		d.params = device::factory_params(p);
		d.zones = p
			.zones
			.iter()
			.rev()
			.map(|z| {
				let mut zone = SampleZone::pad(z.sample, z.root_key);
				zone.key_low = z.key_low;
				zone.key_high = z.key_high;
				zone
			})
			.collect();
		d
	}

	fn clip(pitches: &[u8], step: i64, duration: i64) -> Clip {
		Clip::midi("Techno", Tick::ZERO, Tick(4 * PPQ)).with_notes(
			pitches
				.iter()
				.enumerate()
				.map(|(i, &pitch)| Note::new(pitch, Tick(i as i64 * step), Tick(duration), 0.7)),
		)
	}

	fn profile(device: Device, clip: &Clip, ids: &[NoteId]) -> Profile {
		let track = Track::new("Kick bass lead", TrackKind::Instrument).with_instrument(device);
		let settings = initial(
			&Project::new("Test"),
			&track,
			clip,
			&ids.iter().copied().collect(),
		);
		assert_eq!(settings.expression, 0.0);
		settings.profile
	}

	#[test]
	fn renamed_patches_suggest_their_instrument_role() {
		let c = clip(&[60, 67], PPQ, PPQ / 2);
		for (id, name, expected) in [
			("poly_synth", "808 Door Slam", Profile::SubBass),
			("poly_synth", "Skyline Supersaw", Profile::Lead),
			("poly_synth", "Warm Pad", Profile::Pads),
			("poly_synth", "Orbit Arp", Profile::Pulse),
			("poly_synth", "Mandarin Pick", Profile::Pulse),
			("poly_synth", "Afro Marimba", Profile::Percussion),
			("hybrid_synth", "Felt Upright", Profile::Keys),
			("hybrid_synth", "Finger Bass", Profile::Bass),
			("hybrid_synth", "Phase Bass", Profile::SubBass),
			("hybrid_synth", "Courtyard Bars", Profile::Percussion),
			("hybrid_synth", "Glass Beads", Profile::Pulse),
			("instrument_rack", "Room Keys", Profile::Keys),
			("instrument_rack", "Layer Bass", Profile::SubBass),
			("instrument_rack", "Slow Horizon", Profile::Pads),
			("instrument_rack", "Velocity Glass", Profile::Percussion),
			("electric_piano", "Classic Tine", Profile::Keys),
			("drum_designer", "Electronic Pulse", Profile::ClubDrums),
			("drum_designer", "Live Pocket", Profile::BoomBap),
			("drum_machine", "House Kit", Profile::ClubDrums),
			("drum_sampler", "Deep House Kit", Profile::ClubDrums),
			("drum_sampler", "Studio Kit", Profile::BoomBap),
		] {
			assert_eq!(profile(factory(id, name), &c, &[]), expected, "{name}");
		}
	}

	#[test]
	fn unknown_synth_uses_the_visible_selection_and_never_kit_names() {
		let synth = || Device::builtin("poly_synth", "Electronic Pulse");
		let low = clip(&[36, 36, 36, 36, 79], PPQ, PPQ / 2);
		assert_eq!(profile(synth(), &low, &[]), Profile::SubBass);
		for id in ["sampler", "drum_sampler"] {
			let d = Device::builtin(id, "Club Kit")
				.with_zones(vec![SampleZone::full_keyboard("Kick.wav", 36)]);
			assert_eq!(profile(d, &low, &[]), Profile::Natural);
		}
		assert_eq!(
			profile(synth(), &low, &[low.notes()[0].id]),
			Profile::Natural
		);
		let pad = clip(&[48, 60, 64], 0, 3 * PPQ);
		assert_eq!(profile(synth(), &pad, &[]), Profile::Pads);
		let fast = clip(&[60, 67, 63, 67], PPQ / 4, PPQ / 5);
		assert_eq!(profile(synth(), &fast, &[]), Profile::Pulse);
		let line = clip(&[60, 63, 67], PPQ, PPQ);
		assert_eq!(profile(synth(), &line, &[]), Profile::Natural);
		assert_eq!(
			profile(synth().with_param("mono", 1.0), &line, &[]),
			Profile::Lead
		);
	}

	#[test]
	fn only_an_on_grid_run_of_four_kicks_changes_the_kit_suggestion() {
		let kit = || Device::builtin("drum_designer", "Electronic Pulse");
		let mut c = clip(&[36, 35, 36, 35], PPQ, PPQ / 4).with_notes([Note::new(
			42,
			Tick(PPQ / 2),
			Tick(PPQ / 4),
			0.5,
		)]);
		assert_eq!(profile(kit(), &c, &[c.notes()[1].id]), Profile::ClubDrums);
		c.length = Tick(3 * PPQ);
		assert_eq!(profile(kit(), &c, &[]), Profile::BoomBap);
		c.length = Tick(4 * PPQ);
		c.start = Tick(PPQ / 2);
		assert_eq!(profile(kit(), &c, &[]), Profile::BoomBap);
		let rapid = clip(&[36; 8], PPQ / 2, PPQ / 4);
		assert_eq!(profile(kit(), &rapid, &[]), Profile::BoomBap);
	}

	#[test]
	fn drum_controls_stay_on_the_drum_side_of_a_split() {
		let rack = || factory("instrument_rack", "Pocket Ensemble");
		let c = clip(&[36, 60], PPQ, PPQ / 4);
		let low = [c.notes()[0].id];
		let high = [c.notes()[1].id];
		assert_eq!(profile(rack(), &c, &low), Profile::BoomBap);
		assert_eq!(profile(rack(), &c, &high), Profile::Keys);
		assert_eq!(profile(rack(), &c, &[]), Profile::Natural);
		assert_eq!(
			profile(rack().with_param("drum_shift", 12.0), &c, &low),
			Profile::Natural
		);
		assert_eq!(
			profile(rack().with_param("ep_solo", 1.0), &c, &high),
			Profile::Keys
		);
		let layered = Device::builtin("instrument_rack", "Keys").with_param("drum_mute", 0.0);
		assert_eq!(profile(layered.clone(), &c, &low), Profile::Natural);
		assert_eq!(
			profile(layered.with_param("drum_solo", 1.0), &c, &low),
			Profile::BoomBap
		);
		let keyboard = || factory("instrument_rack", "Left Hand Split");
		assert_eq!(profile(keyboard(), &c, &low), Profile::Bass);
		assert_eq!(profile(keyboard(), &c, &high), Profile::Keys);
		assert_eq!(profile(keyboard(), &c, &[]), Profile::Natural);
	}
}
