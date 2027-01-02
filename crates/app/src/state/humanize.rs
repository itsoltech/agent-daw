//! Non-destructive comparison of two performances against the same MIDI selection.
//! Only the player's project changes while listening. The shared document, exports,
//! undo history and the piano roll keep using the originals until Apply.

pub mod ensemble;
mod suggest;

use super::{AppState, live, transport};
use crate::i18n::tr;
use cadenza_core::{ClipId, NoteId, Tick};
use cadenza_mcp::McpError;
use cadenza_model::humanize::{Plan, Profile, Settings, frozen_track, plan};
use cadenza_model::{Document, Project};
use std::cell::OnceCell;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audition {
	Original,
	A,
	B,
}

impl Audition {
	fn defaults(self) -> Settings {
		match self {
			Self::Original => Settings {
				amount: 0.0,
				..Settings::default()
			},
			Self::A => Settings::default(),
			Self::B => Settings::preset(Profile::Tight),
		}
	}
}

struct Variant {
	ensemble: ensemble::Ensemble,
	settings: Settings,
	// Stats and overlays can be requested on every frame. Recompute only on edit.
	plan: OnceCell<Result<Plan, String>>,
}

pub(super) struct Comparison {
	parts: OnceCell<Vec<ensemble::Part>>,
	clip: ClipId,
	ids: BTreeSet<NoteId>,
	variants: [Variant; 3],
	current: Audition,
	/// The effective player snapshot. Also used for loads while comparing.
	preview: Option<Project>,
	/// Original position and cue flag, only when we started local playback.
	return_to: Option<(Tick, bool)>,
}

impl Comparison {
	fn plan(&self, project: &Project, which: Audition) -> Result<&Plan, String> {
		let variant = &self.variants[which as usize];
		variant
			.plan
			.get_or_init(|| plan(project, self.clip, &self.ids, &variant.settings))
			.as_ref()
			.map_err(Clone::clone)
	}
}

const CLOSED: &str = "The humanize dialog is closed";

impl AppState {
	/// A shorter linked instance can still have hidden notes in a Select All.
	/// Keep the editor's selection intact and never expand an empty intersection.
	fn visible_humanize_ids(
		&self,
		clip: ClipId,
		mut ids: BTreeSet<NoteId>,
	) -> Option<BTreeSet<NoteId>> {
		if !ids.is_empty()
			&& let Some((_, c)) = self.project().find_clip(clip)
		{
			for n in c.notes().iter().rev().take_while(|n| n.start >= c.length) {
				ids.remove(&n.id);
			}
			if ids.is_empty() {
				return None;
			}
		}
		Some(ids)
	}

	pub fn open_humanize(&mut self, clip: ClipId, ids: BTreeSet<NoteId>) -> bool {
		if self.is_recording() {
			self.notices.info(tr("Stop recording (Ctrl+R)"));
			return false;
		}
		let Some(ids) = self.visible_humanize_ids(clip, ids) else {
			self.notices.info(tr("No notes yet"));
			return false;
		};
		let mut comparison = Box::new(Comparison {
			parts: OnceCell::new(),
			clip,
			ids,
			variants: [Audition::Original, Audition::A, Audition::B].map(|which| Variant {
				ensemble: Default::default(),
				settings: which.defaults(),
				plan: OnceCell::new(),
			}),
			current: Audition::Original,
			preview: None,
			return_to: None,
		});
		if let Some((track, c)) = self.project().find_clip(clip) {
			if let Some(frozen) = frozen_track(self.project(), c) {
				self.notices.warn(format!(
					"{} · {}",
					frozen.name,
					tr("Frozen: the track plays its render (Unfreeze to edit)")
				));
				return false;
			}
			// Suggest A once. Audition, selection and manual changes keep their own settings.
			comparison.variants[Audition::A as usize].settings =
				suggest::initial(self.project(), track, c, &comparison.ids);
		}
		match comparison.plan(self.project(), Audition::Original) {
			Err(e) => {
				self.notices.error(e);
				return false;
			}
			Ok(p) if p.stats.selected == 0 => {
				self.notices.info(tr("No notes yet"));
				return false;
			}
			Ok(_) => {}
		}
		self.cancel_humanize();
		self.humanize = Some(comparison);
		true
	}

	pub fn humanize_open(&self) -> bool {
		self.humanize.is_some()
	}

	pub fn humanize_clip(&self) -> Option<ClipId> {
		self.humanize.as_ref().map(|h| h.clip)
	}

	pub fn humanize_selection(&self) -> BTreeSet<NoteId> {
		self.humanize
			.as_ref()
			.map(|h| h.ids.clone())
			.unwrap_or_default()
	}

	/// Switch between the piano-roll selection and all visible notes. The caller
	/// re-auditions the active variant, exactly as for a settings edit.
	pub fn set_humanize_selection(&mut self, ids: BTreeSet<NoteId>) {
		let Some(clip) = self.humanize_clip() else {
			return;
		};
		let Some(ids) = self.visible_humanize_ids(clip, ids) else {
			self.notices.info(tr("No notes yet"));
			return;
		};
		let Some(h) = &mut self.humanize else { return };
		if h.ids == ids {
			return;
		}
		let original = &mut h.variants[Audition::Original as usize];
		match plan(&self.doc.project, h.clip, &ids, &original.settings) {
			Ok(p) => original.plan = OnceCell::from(Ok(p)),
			Err(e) => {
				self.notices.error(e);
				return;
			}
		}
		h.ids = ids;
		h.variants[Audition::A as usize].plan.take();
		h.variants[Audition::B as usize].plan.take();
	}

	pub fn humanize_current(&self) -> Audition {
		self.humanize
			.as_ref()
			.map_or(Audition::Original, |h| h.current)
	}

	pub fn humanize_settings(&self, which: Audition) -> Settings {
		self.humanize
			.as_ref()
			.map_or_else(|| which.defaults(), |h| h.variants[which as usize].settings)
	}

	pub fn set_humanize_settings(&mut self, which: Audition, settings: Settings) {
		let Some(h) = &mut self.humanize else { return };
		let variant = &mut h.variants[which as usize];
		if which == Audition::Original || variant.settings == settings {
			return;
		}
		if let Err(e) = settings.validate() {
			self.notices.error(e);
			return;
		}
		variant.ensemble.invalidate(settings.profile);
		variant.settings = settings;
		variant.plan.take();
	}

	pub fn humanize_plan(&self, which: Audition) -> Result<Plan, String> {
		self.humanize
			.as_ref()
			.ok_or(CLOSED)?
			.plan(self.project(), which)
			.cloned()
	}

	/// Use the actual model command on a private copy, including all linked instances.
	/// Changing slots never re-seeks, restarts or compounds a previous performance.
	pub fn audition_humanize(&mut self, which: Audition) -> Result<(), String> {
		let h = self.humanize.as_ref().ok_or(CLOSED)?;
		let command = h.command(self.project(), which)?;
		let preview = if let Some(cmd) = command {
			let mut doc = Document::new(self.project().clone());
			doc.execute(cmd).map_err(|e| e.to_string())?;
			Some(doc.into_project())
		} else {
			None
		};
		let h = self.humanize.as_mut().ok_or(CLOSED)?;
		h.current = which;
		let previous = std::mem::replace(&mut h.preview, preview);
		self.sync_humanize(previous.as_ref());
		Ok(())
	}

	pub(super) fn playback_project(&self) -> &Project {
		self.humanize
			.as_ref()
			.and_then(|h| h.preview.as_ref())
			.unwrap_or(self.project())
	}

	fn sync_humanize(&mut self, previous: Option<&Project>) {
		let from = previous.unwrap_or(self.project());
		let to = self.playback_project();
		if std::ptr::eq(from, to) {
			return;
		}
		// MIDI-fed effects have their own compiled schedules. Use the same fallback
		// as ordinary piano-roll edits. All other changes swap track clips live.
		match live::diff(from, to, &|_, _| false) {
			Some(changes) => self.send_live(&changes),
			None => self.schedule_reload(),
		}
	}

	pub fn commit_humanize(&mut self, which: Audition) -> bool {
		let Some(h) = &self.humanize else {
			return false;
		};
		if which == Audition::Original {
			return false;
		}
		let cmd = match h.command(self.project(), which) {
			Ok(cmd) => cmd,
			Err(e) => {
				self.notices.error(e);
				return false;
			}
		};
		let Some(cmd) = cmd else { return false };
		// Check under the same lock as execute. A concurrent MCP edit may have
		// landed between the last frame and clicking Apply.
		let key = self.session_key;
		self.edit_session(|session| {
			if session.change_key() != key {
				return Err(McpError::Invalid(
					"The project changed. Reopen Humanize to compare the new notes.".into(),
				));
			}
			session.document_mut().execute(cmd)?;
			Ok(())
		})
		.is_some()
	}

	pub fn cancel_humanize(&mut self) {
		if let Some(previous) = self.finish_humanize() {
			self.sync_humanize(Some(&previous));
		}
	}

	pub(super) fn finish_humanize(&mut self) -> Option<Project> {
		self.stop_humanize_loop();
		self.humanize.take()?.preview
	}

	/// Toggle playback. A new play loops the clip in the current mix (in Pattern
	/// mode, the instrument alone), leaving the user's arrange loop untouched.
	pub fn play_humanize(&mut self) -> Result<(), String> {
		let id = self.humanize_clip().ok_or(CLOSED)?;
		if self.play_intent() || self.is_playing() {
			self.stop();
			return Ok(());
		}
		let start = self.project().find_clip(id).ok_or(CLOSED)?.1.start;
		let cue = (self.position(), self.cued);
		self.humanize.as_mut().ok_or(CLOSED)?.return_to = Some(cue);
		self.play_transport(Some(start));
		Ok(())
	}

	pub(super) fn humanize_loop(&self) -> Option<transport::PlayConfig> {
		let h = self.humanize.as_ref()?;
		h.return_to?;
		let (track, clip) = self.project().find_clip(h.clip)?;
		let pattern = self.view.transport.mode == transport::PlayMode::Pattern;
		Some(transport::PlayConfig {
			loop_range: Some((clip.start, clip.end())),
			audition: pattern.then(|| vec![track.id]),
			pattern: pattern.then_some(h.clip),
		})
	}

	pub(super) fn take_humanize_cue(&mut self) -> Option<(Tick, bool)> {
		self.humanize.as_mut()?.return_to.take()
	}

	pub(super) fn stop_humanize_loop(&mut self) {
		if self
			.humanize
			.as_ref()
			.is_some_and(|h| h.return_to.is_some())
		{
			self.stop();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::Audition::{A, B, Original};
	use super::*;
	use crate::state::RELOAD_DEBOUNCE;
	use cadenza_core::{LinkId, PPQ};
	use cadenza_model::{Clip, Command, Device, Note, SampleZone, Track, TrackKind};
	use std::time::Instant;

	fn song() -> (AppState, ClipId, NoteId) {
		let mut state = AppState::headless();
		let mut project = Project::new("Take");
		let note = Note::new(60, Tick(PPQ / 2), Tick(PPQ / 4), 0.6);
		let id = note.id;
		let mut clip = Clip::midi("Chords", Tick(4 * PPQ), Tick(2 * PPQ))
			.with_notes([note, Note::new(64, Tick(PPQ), Tick(PPQ / 4), 0.8)]);
		clip.link = Some(LinkId::new());
		let source = clip.id;
		for name in ["Keys", "Layer"] {
			let mut track = Track::new(name, TrackKind::Instrument)
				.with_instrument(Device::builtin("poly_synth", "Synth"));
			track.clips.push(clip.clone());
			project.tracks.push(track);
			clip.id = ClipId::new();
		}
		state.load_document(Document::new(project), None);
		state.tick(Instant::now() + RELOAD_DEBOUNCE);
		assert!(state.open_piano_roll(source));
		(state, source, id)
	}

	fn shift(ms: f64) -> Settings {
		Settings {
			timing_ms: 0.0,
			velocity: 0,
			accents: 0.0,
			length_pct: 0.0,
			bias_ms: ms,
			..Settings::default()
		}
	}

	#[test]
	fn only_recorded_sampler_presets_get_instrument_profiles() {
		let mut track = Track::new("Renamed", TrackKind::Instrument);
		let clip = Clip::midi("Solo", Tick::ZERO, Tick(PPQ));
		let mut mapped = std::collections::BTreeMap::new();
		for preset in cadenza_dsp::factory_presets("sampler") {
			let mut sampler = Device::builtin("sampler", "Sampler");
			sampler.zones = preset
				.zones
				.iter()
				.rev()
				.map(|z| SampleZone::full_keyboard(format!("Samples/{}", z.sample), z.root_key))
				.collect();
			track.instrument = Some(sampler);
			let profile = suggest::initial_profile(&track, &clip, &BTreeSet::new());
			if matches!(preset.category, "Acoustic" | "Guitar") {
				let profile = profile.expect(preset.name);
				assert!(!profile.is_drums(), "{}", preset.name);
				mapped.insert(preset.name, profile);
			} else {
				assert_eq!(profile, None, "{}", preset.name);
			}
		}
		assert_eq!(mapped.len(), 40);
		for (name, expected) in [
			("Grand Piano", Profile::Keys),
			("Pipe Organ", Profile::Keys),
			("Solo Violin", Profile::Bowing),
			("Bowed Bass", Profile::Bowing),
			("Staccato Cellos", Profile::Bowing),
			("Pizzicato Violins", Profile::Strings),
			("Pizzicato Bass", Profile::Bass),
			("Picked Bass", Profile::Bass),
			("Alto Sax", Profile::Winds),
			("Solo Trumpet", Profile::Winds),
			("Nylon Guitar", Profile::Strumming),
			("Strumstick", Profile::Strumming),
			("Concert Harp", Profile::Guitar),
			("Timpani", Profile::Natural),
			("Marimba", Profile::Percussion),
			("Glockenspiel", Profile::Percussion),
			("Xylophone", Profile::Percussion),
		] {
			assert_eq!(mapped[name], expected, "{name}");
		}
	}

	#[test]
	fn collected_samples_choose_only_a_and_mixed_maps_keep_the_default() {
		let (mut s, clip, _) = song();
		let mut project = s.project().clone();
		let track = &mut project.tracks[0];
		track.name = "Grand Piano".into();
		let mut sampler = Device::builtin("sampler", "Grand Piano");
		let mut renamed = SampleZone::full_keyboard("Concert Flute 60.flac", 60);
		renamed.sample.path = "Samples/Concert Flute 60 (2).flac".into();
		let mut unnamed = SampleZone::full_keyboard("Samples/Concert Flute 64.flac", 64);
		unnamed.sample.name.clear();
		sampler.zones = vec![renamed, unnamed];
		track.instrument = Some(sampler.clone());
		s.load_document(Document::new(project.clone()), None);
		assert!(s.open_humanize(clip, BTreeSet::new()));
		assert_eq!(s.humanize_settings(A), Settings::preset(Profile::Winds));
		assert_eq!(s.humanize_settings(B), Settings::preset(Profile::Tight));

		sampler
			.zones
			.push(SampleZone::full_keyboard("Concert Flute solo.flac", 60));
		project.tracks[0].instrument = Some(sampler);
		s.load_document(Document::new(project), None);
		assert!(s.open_humanize(clip, BTreeSet::new()));
		assert_eq!(s.humanize_settings(A), Settings::default());
	}

	#[test]
	fn profiles_respect_the_instrument_and_frozen_links_cannot_be_auditioned() {
		let (mut s, clip, _) = song();
		assert!(s.open_humanize(clip, BTreeSet::new()));
		assert_eq!(s.humanize_settings(A).profile, Profile::Natural);
		assert_eq!(s.humanize_settings(B).profile, Profile::Tight);
		s.cancel_humanize();
		let mut p = s.project().clone();
		p.tracks[0].instrument = Some(Device::builtin("drum_machine", "Drums"));
		s.load_document(Document::new(p.clone()), None);
		assert!(s.open_humanize(clip, BTreeSet::new()));
		assert_eq!(s.humanize_settings(A).profile, Profile::BoomBap);
		s.set_humanize_settings(A, shift(20.0));
		s.audition_humanize(B).unwrap();
		s.audition_humanize(A).unwrap();
		assert_eq!(s.humanize_settings(A), shift(20.0));
		p.tracks[1].freeze = Some(Box::new(cadenza_model::Freeze {
			file: "frozen.wav".into(),
			source: None,
		}));
		s.load_document(Document::new(p), None);
		assert!(!s.commit_humanize(A));
		assert!(!s.open_humanize(clip, BTreeSet::new()));
	}

	#[test]
	fn held_arp_chords_keep_their_schedule_and_manual_choices_survive() {
		let (mut s, clip, id) = song();
		let mut p = s.project().clone();
		let chord = p.tracks[0].clips[0].clone().with_notes([
			Note::new(64, Tick(PPQ / 2), Tick(PPQ / 4), 0.6),
			Note::new(67, Tick(PPQ / 2), Tick(PPQ / 4), 0.6),
		]);
		for track in &mut p.tracks {
			track.clips[0].content = chord.content.clone();
			track.instrument = Some(Device::builtin("electric_piano", "Keys"));
		}
		for arp_track in [0, 1] {
			let mut project = p.clone();
			project.tracks[arp_track].arpeggiator = Some(Box::default());
			s.load_document(Document::new(project.clone()), None);
			assert!(s.open_humanize(clip, BTreeSet::new()));
			assert_eq!(s.humanize_current(), Original);
			assert_eq!(s.humanize_settings(B), Settings::preset(Profile::Tight));
			let a = s.humanize_settings(A);
			assert_eq!(a.profile, Profile::Pulse);
			assert_eq!(
				[
					a.timing_ms,
					a.bias_ms,
					a.swing,
					a.strum_ms,
					a.length_pct,
					a.expression
				],
				[0.0; 6]
			);
			let plan = s.humanize_plan(A).unwrap();
			assert!(
				plan.patches
					.iter()
					.all(|edit| edit.start.is_none() && edit.length.is_none())
			);
			assert_eq!(s.playback_project(), &project);
			assert!(!s.document().can_undo());
			s.set_humanize_settings(A, shift(12.));
			s.set_humanize_selection(BTreeSet::from([id]));
			assert_eq!(s.humanize_settings(A), shift(12.));
			s.cancel_humanize();
			project.tracks[arp_track]
				.arpeggiator
				.as_mut()
				.unwrap()
				.enabled = false;
			s.load_document(Document::new(project), None);
			assert!(s.open_humanize(clip, BTreeSet::new()));
			assert_eq!(s.humanize_settings(A), Settings::preset(Profile::Keys));
			s.cancel_humanize();
		}
	}

	#[test]
	fn switching_live_reschedules_links_from_original_without_editing_or_seeking() {
		let (mut s, clip, id) = song();
		let original = s.project().clone();
		s.seek(Tick(5 * PPQ));
		s.play();
		assert!(s.open_humanize(clip, BTreeSet::from([id])));
		assert_eq!(s.humanize_current(), Original);
		assert_eq!(s.humanize_selection(), BTreeSet::from([id]));
		s.set_humanize_settings(A, shift(20.0));
		s.set_humanize_settings(B, shift(-20.0));
		assert_eq!(s.humanize_plan(A).unwrap().stats.changed, 1);
		s.audition_humanize(A).unwrap();
		let a = s.playback_project().clone();
		let diff = live::diff(&original, &a, &|_, _| false).unwrap();
		assert_eq!(diff.clips.len(), 2);
		for track in &a.tracks {
			let notes = track.clips[0].notes();
			assert!(notes[0].start > Tick(PPQ / 2));
			assert_eq!(notes[1], original.tracks[0].clips[0].notes()[1]);
		}
		s.audition_humanize(B).unwrap();
		assert!(s.playback_project().tracks[0].clips[0].notes()[0].start < Tick(PPQ / 2));
		s.set_humanize_selection(BTreeSet::new());
		assert_eq!(s.humanize_plan(A).unwrap().stats.changed, 2);
		assert_eq!(s.humanize_plan(B).unwrap().stats.changed, 2);
		s.set_humanize_selection(BTreeSet::from([id]));
		s.audition_humanize(Original).unwrap();
		assert_eq!(s.playback_project(), &original);
		s.audition_humanize(A).unwrap();
		assert_eq!(s.playback_project(), &a);
		assert_eq!(s.session().document().project(), &original);
		assert_eq!(s.project(), &original);
		s.cancel_humanize();
		assert_eq!(s.playback_project(), &original);
		assert_eq!(s.position(), Tick(5 * PPQ));
		assert!(s.play_intent());
		assert!(!s.dirty && !s.reload_pending() && !s.document().can_undo());
	}

	#[test]
	fn routed_midi_uses_the_same_preview_for_reloads_and_reverts_after_cancel() {
		let (mut s, clip, _) = song();
		let mut project = s.project().clone();
		let mut receiver = Device::builtin("pitch_correct", "Pitch");
		receiver.midi_input = Some(project.tracks[0].id);
		project.master.inserts.push(receiver);
		s.load_document(Document::new(project), None);
		s.tick(Instant::now() + RELOAD_DEBOUNCE);
		assert!(s.open_humanize(clip, BTreeSet::new()));
		s.set_humanize_settings(A, shift(10.0));
		s.audition_humanize(A).unwrap();
		assert!(s.reload_pending());
		s.tick(Instant::now() + RELOAD_DEBOUNCE);
		assert!(!s.reload_pending());
		assert_ne!(s.playback_project(), s.project());
		s.cancel_humanize();
		assert!(s.reload_pending());
		assert_eq!(s.playback_project(), s.project());
		assert!(!s.dirty);
	}

	#[test]
	fn explicit_transport_changes_replace_the_temporary_loop() {
		let (mut s, clip, _) = song();
		assert!(s.open_humanize(clip, BTreeSet::new()));
		s.play_humanize().unwrap();
		let range = Some((Tick(PPQ), Tick(2 * PPQ)));
		s.set_loop_range(range);
		s.seek(Tick(PPQ));
		s.cancel_humanize();
		assert_eq!(s.play_config().unwrap().loop_range, range);
		assert_eq!(s.position(), Tick(PPQ));
		assert!(s.play_intent());
	}

	#[test]
	fn clip_loop_survives_ticks_then_restores_cue_and_arrange_loop() {
		let (mut s, clip, _) = song();
		let range = Some((Tick::ZERO, Tick(PPQ)));
		s.set_loop_range(range);
		s.seek(Tick(42));
		s.record.mode = true;
		assert!(s.open_humanize(clip, BTreeSet::new()));
		for cancel in [false, true] {
			s.play_humanize().unwrap();
			s.tick(Instant::now());
			assert!(s.play_intent() && !s.is_recording());
			assert_eq!(s.position(), Tick(4 * PPQ));
			assert_eq!(
				s.play_config().unwrap().loop_range,
				Some((Tick(4 * PPQ), Tick(6 * PPQ)))
			);
			assert_eq!(s.view.transport.loop_range, range);
			if cancel {
				s.cancel_humanize();
			} else {
				s.play_humanize().unwrap();
				assert!(s.humanize_open());
			}
			assert!(!s.play_intent());
			assert_eq!(s.play_config().unwrap().loop_range, range);
			assert_eq!(s.position(), Tick(42));
			assert!(s.cued && s.record.mode);
		}
	}

	#[test]
	fn apply_either_performance_is_one_undo_and_stops_only_local_play() {
		for heard in [A, B] {
			let (mut s, clip, _) = song();
			let original = s.project().clone();
			s.set_play_mode(transport::PlayMode::Pattern);
			let config = s.play_config().cloned();
			assert!(s.open_humanize(clip, BTreeSet::new()));
			s.set_humanize_settings(A, shift(10.0));
			s.set_humanize_settings(B, shift(-20.0));
			s.audition_humanize(A).unwrap();
			let expected = s.playback_project().clone();
			s.audition_humanize(heard).unwrap();
			s.play_humanize().unwrap();
			assert_eq!(
				s.play_config().unwrap().audition,
				Some(vec![original.tracks[0].id])
			);
			assert!(s.commit_humanize(A));
			assert_eq!(s.play_config(), config.as_ref());
			assert!(!s.humanize_open() && !s.play_intent());
			assert_eq!(s.document().history_labels().len(), 1);
			assert_eq!(s.project(), &expected);
			assert_eq!(s.playback_project(), &expected);
			s.undo();
			assert_eq!(s.project(), &original);
			s.redo();
			assert_eq!(s.project(), &expected);
		}
	}

	#[test]
	fn concurrent_edits_and_replacement_never_commit_stale_notes() {
		let (mut s, clip, _) = song();
		assert!(s.open_humanize(clip, BTreeSet::new()));
		s.set_humanize_settings(A, shift(20.0));
		s.audition_humanize(A).unwrap();
		s.session()
			.document_mut()
			.execute(Command::SetTempo {
				tick: Tick::ZERO,
				bpm: 91.0,
			})
			.unwrap();
		assert!(!s.commit_humanize(A));
		assert!(!s.humanize_open());
		assert_eq!(s.document().history_labels().len(), 1);
		assert_eq!(s.playback_project(), s.project());
		assert!(s.open_humanize(clip, BTreeSet::new()));
		s.audition_humanize(B).unwrap();
		s.play_humanize().unwrap();
		s.load_document(Document::new(Project::new("Another")), None);
		assert!(!s.humanize_open() && !s.play_intent() && !s.dirty);
		assert!(s.playback_project().tracks.is_empty());
	}

	#[test]
	fn closed_empty_and_identity_comparisons_are_safe() {
		let (mut s, clip, _) = song();
		assert!(!s.open_humanize(ClipId::new(), BTreeSet::new()));
		assert!(!s.open_humanize(clip, BTreeSet::from([NoteId::new()])));
		assert_eq!(s.humanize_clip(), None);
		assert!(s.humanize_selection().is_empty());
		assert!(s.audition_humanize(A).is_err());
		assert!(s.play_humanize().is_err());
		assert!(s.open_humanize(clip, BTreeSet::new()));
		assert_eq!(s.humanize_plan(A).unwrap().stats.selected, 2);
		s.set_humanize_settings(A, shift(0.0));
		s.audition_humanize(A).unwrap();
		assert_eq!(s.playback_project(), s.project());
		assert!(!s.commit_humanize(A) && !s.commit_humanize(Original));
		assert!(s.humanize_open());
		s.close_piano_roll();
		assert!(!s.humanize_open() && !s.dirty);
	}
}
