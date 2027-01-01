//! Preview the complete factory patch, including sample zones and modulation, without
//! changing the live device, redirects, project history or the current playhead.
use std::time::{Duration, Instant};

use cadenza_core::Tick;
use cadenza_dsp::{DeviceRole, FactoryPreset};
use cadenza_engine::{RenderOptions, StereoBuffer, factory, render_offline};
use cadenza_model::{Clip, Command, Device, Document, Note, Project, Track, TrackKind};

use super::{AppState, selection::DeviceRef};
use crate::jobs::Job;

#[derive(Clone, Copy)]
struct Request {
	device: DeviceRef,
	id: &'static str,
	preset: &'static FactoryPreset,
}

#[derive(Default)]
pub(super) struct Audition {
	wanted: Option<Request>,
	work: Option<Job<Result<StereoBuffer, String>>>,
	/// True until the most recent request starts rendering. A previous job may
	/// still be winding down. Its result is discarded, even if the device matches.
	pending: bool,
	until: Option<Instant>,
}

impl Audition {
	pub(super) fn active(&self) -> bool {
		self.wanted.is_some()
	}
}

impl AppState {
	pub fn auditioning_preset(&self, device: DeviceRef, name: &str) -> bool {
		self.preset_audition
			.wanted
			.is_some_and(|r| r.device == device && r.preset.name == name)
	}

	pub fn audition_preset(&mut self, device: DeviceRef, name: &str) {
		let replay = self.auditioning_preset(device, name);
		self.stop_preset_audition();
		if replay || self.is_playing() || self.play_intent() {
			return;
		}
		let Some(info) = self
			.device(device)
			.and_then(|d| d.builtin_id())
			.and_then(cadenza_dsp::device_info)
		else {
			return;
		};
		let Some(preset) = cadenza_dsp::factory_presets(info.id)
			.iter()
			.find(|p| p.name == name)
		else {
			return;
		};
		self.stop_pattern_preview();
		self.preset_audition.wanted = Some(Request {
			device,
			id: info.id,
			preset,
		});
		self.preset_audition.pending = true;
	}

	pub(super) fn stop_preset_audition(&mut self) {
		let a = &mut self.preset_audition;
		a.wanted = None;
		a.pending = false;
		if a.until.take().is_some()
			&& let Some(audio) = &self.audio
		{
			audio.stop_snippet();
		}
	}

	pub(super) fn poll_preset_audition(&mut self, now: Instant) {
		if let Some(r) = self.preset_audition.wanted
			&& (self.play_intent()
				|| self.is_playing()
				|| self.device(r.device).is_none()
				|| self.note_audition.busy()
				|| self.preset_audition.until.is_some_and(|end| now >= end))
		{
			self.stop_preset_audition();
		}
		let a = &mut self.preset_audition;
		if let Some(ready) = a.work.as_ref().and_then(Job::poll) {
			a.work = None;
			if a.active() && !a.pending {
				match ready {
					Some(Ok(buf)) => {
						a.until = Some(
							now + Duration::from_secs_f64(
								buf.len() as f64 / f64::from(buf.sample_rate),
							),
						);
						if let Some(audio) = &self.audio {
							audio.play_snippet(vec![buf.left, buf.right], buf.sample_rate, -6.0);
						}
					}
					other => {
						a.wanted = None;
						if let Some(Err(message)) = other {
							self.notices.warn(message);
						}
					}
				}
			}
		}
		if a.pending
			&& a.work.is_none()
			&& let Some(r) = a.wanted
		{
			a.pending = false;
			a.work = Some(Job::spawn(
				"preset-audition",
				self.waker.clone(),
				move || render(r.id, r.preset),
			));
		}
	}
}

/// Stay inside the recorded range, with separate strokes for repeated takes
/// and increasing velocities for the piano hammers and kettle drums.
fn recorded_phrase(name: &str) -> &'static [(u8, f64, f64, f32)] {
	match name {
		"Grand Piano" | "Upright Piano" => &[
			(60, 0.0, 0.6, 0.40),
			(60, 0.75, 0.6, 0.60),
			(60, 1.5, 1.6, 0.85),
			(67, 1.6, 1.5, 0.74),
			(75, 1.75, 1.4, 0.72),
		],
		"Timpani" => &[
			(42, 0.0, 0.35, 0.52),
			(42, 0.5, 0.35, 0.52),
			(42, 1.0, 0.35, 0.75),
			(42, 1.5, 0.35, 0.75),
			(49, 2.0, 1.0, 0.95),
		],
		"Staccato Violins" | "Staccato Trumpet" | "Staccato Horn" | "Staccato Cellos"
		| "Pizzicato Cellos" | "Muted Guitar" => &[
			(55, 0.0, 0.4, 0.83),
			(55, 0.5, 0.4, 0.83),
			(58, 1.0, 0.4, 0.73),
			(58, 1.5, 0.4, 0.73),
			(60, 2.0, 0.8, 0.91),
		],
		"Piccolo" | "Glockenspiel" | "Xylophone" | "Plucked Psaltery" => &[
			(79, 0.0, 0.56, 0.78),
			(82, 0.66, 0.52, 0.74),
			(84, 1.25, 1.4, 0.85),
		],
		"Bowed Bass" | "Pizzicato Bass" | "Electric Bass" | "Picked Bass" | "Tuba" | "Bassoon"
		| "Tenor Trombone" | "French Horn" => &[
			(36, 0.0, 0.9, 0.89),
			(43, 1.0, 0.6, 0.78),
			(48, 1.75, 1.2, 0.87),
		],
		"Pipe Organ" | "Concert Harp" | "Nylon Guitar" | "Archtop Guitar" | "Electric Guitar"
		| "Strumstick" | "Dan Tranh" | "Marimba" => &[
			(55, 0.0, 2.7, 0.78),
			(62, 0.5, 2.1, 0.74),
			(67, 1.0, 1.7, 0.81),
			(70, 1.5, 1.2, 0.76),
		],
		// Sustained strings, woodwinds and trumpet play a single melodic line.
		_ => &[
			(60, 0.0, 0.93, 0.78),
			(63, 1.0, 0.45, 0.74),
			(67, 1.5, 1.5, 0.85),
		],
	}
}

// A short dry keys phrase for inserts, a beat with a ghost stroke for kits,
// and a single line in the playable register for bass and lead patches.
fn render(id: &str, preset: &FactoryPreset) -> Result<StereoBuffer, String> {
	let info = cadenza_dsp::device_info(id).ok_or(id)?;
	let mut device = Device::builtin(id, info.name);
	factory::apply_preset(&mut device, preset).map_err(|e| e.to_string())?;
	let mut track = Track::new("Preview", TrackKind::Instrument);
	if info.role == DeviceRole::Effect {
		track = track
			.with_instrument(Device::builtin("electric_piano", "Keys").with_param("gain", -6.0));
		track.channel.inserts.push(device);
	} else {
		track = track.with_instrument(device);
	}
	let drums = matches!(id, "drum_machine" | "drum_sampler" | "drum_designer")
		|| id == "instrument_rack" && cadenza_dsp::KIT_CATEGORIES.contains(&preset.category);
	let hits: &[(u8, f64, f64, f32)] = match preset.category {
		"Acoustic" | "Guitar" if id == "sampler" => recorded_phrase(preset.name),
		_ if drums => &[
			(36, 0.0, 0.3, 0.9),
			(42, 0.0, 0.2, 0.67),
			(38, 0.75, 0.1, 0.25),
			(38, 1.0, 0.3, 0.92),
			(46, 1.5, 0.3, 0.68),
			(42, 2.0, 0.2, 0.55),
			(36, 2.0, 0.3, 0.79),
			(36, 2.5, 0.3, 0.95),
			(38, 3.0, 0.3, 0.84),
		],
		"Bass" | "808" => &[
			(36, 0.0, 1.3, 0.9),
			(43, 1.2, 0.5, 0.8),
			(39, 2.0, 1.1, 0.9),
		],
		"Lead" | "Arp" | "Pluck" => &[
			(60, 0.0, 0.7, 0.9),
			(63, 0.65, 0.6, 0.8),
			(67, 1.5, 1.2, 0.85),
		],
		_ => &[
			(48, 0.0, 2.6, 0.74),
			(55, 0.1, 2.5, 0.76),
			(63, 0.25, 2.3, 0.8),
			(67, 1.5, 1.0, 0.7),
		],
	};
	let end = Tick::from_beats(4.0);
	track.clips.push(
		Clip::midi("Preview", Tick::ZERO, end).with_notes(
			hits.iter()
				.map(|&(n, t, d, v)| Note::new(n, Tick::from_beats(t), Tick::from_beats(d), v)),
		),
	);
	let mut doc = Document::new(Project::new("Preview"));
	doc.execute(Command::AddTrack { track, index: None })
		.map_err(|e| e.to_string())?;
	render_offline(
		doc.project(),
		&RenderOptions {
			end: Some(end),
			..Default::default()
		},
	)
	.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
	#[test]
	fn recorded_previews_sound_in_their_natural_register() {
		crate::state::tests::factory_samples();
		for preset in cadenza_dsp::factory_presets("sampler")
			.iter()
			.filter(|p| matches!(p.category, "Acoustic" | "Guitar"))
		{
			let name = preset.name;
			let low = preset.zones.first().unwrap().root_key;
			let high = preset.zones.last().unwrap().root_key;
			for &(pitch, ..) in super::recorded_phrase(name) {
				assert!((low..=high).contains(&pitch), "{name} at {pitch}");
			}
			let buf = super::render("sampler", preset).unwrap();
			assert!(buf.left.iter().any(|v| v.abs() > 0.001), "{name}");
			assert!(
				buf.left.iter().chain(&buf.right).all(|s| s.abs() < 1.0),
				"{name}"
			);
		}
	}

	#[test]
	fn new_factory_previews_have_signal() {
		for (id, name) in [
			("drum_designer", "Warm Break"),
			("hybrid_synth", "Felt Keys"),
			("instrument_rack", "Warm Keys"),
			("instrument_rack", "Layer Bass"),
			("instrument_rack", "Attack and Body"),
			("vintage", "Gentle Tape"),
		] {
			let preset = cadenza_dsp::factory_presets(id)
				.iter()
				.find(|p| p.name == name)
				.unwrap();
			let buf = super::render(id, preset).unwrap();
			assert!(buf.left.iter().any(|v| v.abs() > 0.001), "{id} {name}");
			assert!(
				buf.left
					.iter()
					.chain(&buf.right)
					.all(|s| s.is_finite() && s.abs() < 1.5),
				"{id}"
			);
		}
	}
}
