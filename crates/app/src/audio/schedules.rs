//! A linked edit can fill the player's schedule ring in a single frame. Keep the
//! newest clips per track on the worker until the callback has room, including a
//! final Cancel or undo that might never be followed by another edit.

use super::{AudioEvent, Clip, Duration, Instant, Player, TempoMap, TrackId};
use cadenza_engine::EngineError;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Schedules {
	pending: VecDeque<(TrackId, Vec<Clip>, TempoMap)>,
	retry_at: Option<Instant>,
	retries: u32,
}

impl Schedules {
	pub(super) fn send(
		&mut self,
		player: &mut Player,
		emit: &impl Fn(AudioEvent),
		track: TrackId,
		clips: Vec<Clip>,
		tempo: TempoMap,
	) {
		// Keep queue order so a continuously edited track cannot starve the others.
		let update = (track, clips, tempo);
		if let Some(old) = self.pending.iter_mut().find(|old| old.0 == track) {
			*old = update;
		} else {
			self.pending.push_back(update);
		}
		if self.retry_at.is_none() {
			self.flush(player, emit);
		}
	}

	/// Wake for retries even when the UI has stopped sending requests.
	pub(super) fn poll(
		&mut self,
		player: &mut Player,
		emit: &impl Fn(AudioEvent),
		now: Instant,
	) -> Option<Instant> {
		if self.retry_at.is_some_and(|at| now >= at) {
			self.flush(player, emit);
		}
		self.retry_at
	}

	fn flush(&mut self, player: &mut Player, emit: &impl Fn(AudioEvent)) {
		self.retry_at = None;
		while let Some((track, clips, tempo)) = self.pending.front() {
			match player.set_track_clips(*track, clips, tempo) {
				Ok(true) => {}
				Ok(false) => emit(AudioEvent::ReloadNeeded),
				// Back off from 2 to 64 ms without blocking transport or editor requests.
				Err(EngineError::Busy) if self.retries < 6 => {
					self.retry_at = Some(Instant::now() + Duration::from_millis(2 << self.retries));
					self.retries += 1;
					return;
				}
				Err(error) => {
					// A stalled callback or a permanent error needs one fresh snapshot
					// of the current playback project, including any intervening edits.
					*self = Self::default();
					emit(AudioEvent::Error(error.to_string()));
					emit(AudioEvent::ReloadNeeded);
					return;
				}
			}
			self.pending.pop_front();
			self.retries = 0;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::{ClipId, LinkId, PPQ, Tick};
	use cadenza_engine::{AuditionScope, VirtualDevice};
	use cadenza_model::{Device, Note, Project, Track, TrackKind};
	use std::cell::RefCell;

	fn full_ring() -> (Player, VirtualDevice, Project) {
		let mut project = Project::new("Linked layers");
		let note = Note::new(60, Tick::ZERO, Tick(PPQ), 0.8);
		let mut clip = Clip::midi("Attack", Tick::ZERO, Tick(4 * PPQ)).with_notes([note]);
		clip.link = Some(LinkId::new());
		for name in ["Keys", "Layer"] {
			let mut track = Track::new(name, TrackKind::Instrument)
				.with_instrument(Device::builtin("poly_synth", "Synth"));
			track.clips.push(clip.clone());
			project.tracks.push(track);
			clip.id = ClipId::new();
		}
		let (mut player, mut device) = Player::virtual_device(48_000, 0);
		player.load(&project).unwrap();
		device.process(&mut [0.0; 512], &[]);
		// Silence both tracks and hold the callback until the ring reports pressure.
		for track in project.tracks.iter().cycle().take(1024) {
			match player.set_track_clips(track.id, &[], &project.tempo) {
				Ok(true) => {}
				Err(EngineError::Busy) => return (player, device, project),
				other => panic!("unexpected schedule result: {other:?}"),
			}
		}
		panic!("expected a bounded schedule ring");
	}

	#[test]
	fn cancel_replaces_pending_previews_and_restores_every_layer_without_more_requests() {
		let (mut player, mut device, project) = full_ring();
		let mut schedules = Schedules::default();
		let emit = |_| panic!("transient pressure should need no reload or error");
		for track in &project.tracks {
			schedules.send(&mut player, &emit, track.id, vec![], project.tempo.clone());
		}
		for track in &project.tracks {
			schedules.send(
				&mut player,
				&emit,
				track.id,
				track.clips.clone(),
				project.tempo.clone(),
			);
		}
		assert_eq!(schedules.pending.len(), 2);
		let retry = schedules.retry_at.unwrap();
		device.process(&mut [0.0; 512], &[]);
		assert_eq!(
			schedules.poll(&mut player, &emit, retry - Duration::from_millis(1)),
			Some(retry)
		);
		assert!(schedules.poll(&mut player, &emit, retry).is_none());
		for track in &project.tracks {
			player.set_audition(Some(AuditionScope {
				tracks: vec![track.id],
			}));
			player.seek(Tick::ZERO).unwrap();
			player.play().unwrap();
			let mut out = [0.0; 4096];
			device.process(&mut out, &[]);
			assert!(
				out.iter().any(|sample| sample.abs() > 0.001),
				"{}",
				track.name
			);
			player.stop().unwrap();
			player.cut_tails().unwrap();
			device.process(&mut [0.0; 512], &[]);
		}
	}

	#[test]
	fn missing_track_requests_a_reload_without_retrying() {
		let (mut player, _device) = Player::virtual_device(48_000, 0);
		let project = Project::new("Empty");
		player.load(&project).unwrap();
		let mut schedules = Schedules::default();
		let events = RefCell::new(Vec::new());
		let emit = |event| events.borrow_mut().push(event);
		schedules.send(&mut player, &emit, TrackId::new(), vec![], project.tempo);
		assert!(schedules.pending.is_empty() && schedules.retry_at.is_none());
		assert!(matches!(
			events.borrow().as_slice(),
			[AudioEvent::ReloadNeeded]
		));
	}

	#[test]
	fn stalled_ring_reports_the_error_and_requests_one_fresh_snapshot() {
		let (mut player, _device, project) = full_ring();
		let mut schedules = Schedules::default();
		let events = RefCell::new(Vec::new());
		let emit = |event| events.borrow_mut().push(event);
		for track in &project.tracks {
			schedules.send(&mut player, &emit, track.id, vec![], project.tempo.clone());
		}
		for _ in 0..10 {
			let Some(at) = schedules.retry_at else { break };
			schedules.poll(&mut player, &emit, at);
		}
		assert!(schedules.pending.is_empty() && schedules.retry_at.is_none());
		assert!(matches!(
			events.borrow().as_slice(),
			[AudioEvent::Error(_), AudioEvent::ReloadNeeded]
		));
	}
}
