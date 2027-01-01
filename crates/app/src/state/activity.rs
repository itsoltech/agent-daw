//! Transient producer feedback. Compare views held by sync_session or the job ledger,
//! after the session lock is released. Tool arguments can contain references to
//! untouched tracks, and even a successful tool can be a read or a no-op.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use cadenza_core::{ClipId, DeviceId, NoteId, ParamAddress, Tick, TrackId};
use cadenza_model::{Channel, Clip, Device, Project};

pub(crate) const LIFETIME: Duration = Duration::from_millis(2400);
// Large edits still mark the containing track and clip. Avoid painting every
// single note of a long performance or every clip in an imported arrangement.
const MAX_CLIPS: usize = 256;
const MAX_NOTES: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Target {
	Track(Option<TrackId>),
	Clip(ClipId),
	Note(ClipId, NoteId),
	Device(DeviceId),
	Gain(Option<TrackId>),
	Pan(Option<TrackId>),
	Mute(Option<TrackId>),
	Solo(Option<TrackId>),
	Sends(Option<TrackId>),
	Routing(Option<TrackId>),
	Marker(Tick),
	Tempo,
	Meter,
}

#[derive(Debug)]
pub(crate) struct Activity {
	pub agent: Option<cadenza_agent::observer::Subagent>,
	pub(crate) start: Instant,
	pub age: f32,
	/// The UI may hold the displaced snapshot until the pointer arrives.
	/// Editing, playback and serialization always read the live document.
	pub before: Option<Box<Project>>,
	pub revealed: Option<f32>,
	pub earlier: Vec<Self>,
	pub targets: HashSet<Target>,
	pub params: HashMap<DeviceId, HashSet<String>>,
	pub lanes: HashSet<ParamAddress>,
	/// One label per affected lane, even when a whole effect chain was added.
	pub added: HashMap<TrackId, DeviceId>,
}

/// The worker sends compact target sets, never its project snapshots. Keep
/// the last lead edit too, in case the batch starts in the same frame.
#[derive(Default)]
pub(crate) struct TeamActivity {
	pub active: bool,
	pub edits: std::collections::BTreeMap<usize, Activity>,
}

impl TeamActivity {
	pub fn record(&mut self, mut edit: Activity) {
		edit.reveal();
		let id = edit.agent.as_ref().map_or(0, |a| a.id);
		self.edits.insert(id, edit);
	}

	pub fn tick(&mut self, now: Instant) {
		self.edits.retain(|_, edit| edit.tick(now));
	}
}

impl Activity {
	pub fn id(&self) -> usize {
		self.agent.as_ref().map_or(0, |a| a.id)
	}

	pub fn prior(&self) -> Option<&Project> {
		self.earlier
			.iter()
			.chain([self])
			.find_map(|e| e.before.as_deref())
	}

	pub fn visible(&self) -> Option<&Self> {
		if self.revealed.is_some() {
			Some(self)
		} else {
			self.earlier.iter().rev().find(|e| e.revealed.is_some())
		}
	}

	pub fn reveal(&mut self) {
		self.revealed.get_or_insert(self.age);
		self.before = None;
		self.earlier.clear();
	}

	pub(super) fn stage(&mut self, before: Project, previous: Option<Self>) {
		self.before = Some(Box::new(before));
		if let Some(mut prev) = previous
			&& prev.before.is_some()
		{
			self.earlier = std::mem::take(&mut prev.earlier);
			// At most one flight and two waiting destinations.
			if self.earlier.len() == 2 {
				self.earlier.remove(0);
			}
			self.earlier.push(prev);
		}
	}

	pub(super) fn tick(&mut self, now: Instant) -> bool {
		let elapsed = now.saturating_duration_since(self.start);
		self.age = elapsed.as_secs_f32();
		self.earlier.retain_mut(|edit| edit.tick(now));
		elapsed < LIFETIME
	}

	pub(super) fn between(before: &Project, after: &Project, start: Instant) -> Option<Self> {
		let mut edit = Self {
			agent: None,
			start,
			age: 0.0,
			before: None,
			revealed: None,
			earlier: Vec::new(),
			targets: HashSet::new(),
			params: HashMap::new(),
			lanes: HashSet::new(),
			added: HashMap::new(),
		};
		if before.tempo != after.tempo {
			edit.targets.insert(Target::Tempo);
		}
		if before.time_signature != after.time_signature
			|| before.time_signature_changes != after.time_signature_changes
		{
			edit.targets.insert(Target::Meter);
		}
		if before.markers != after.markers {
			for marker in &after.markers {
				let old = before
					.markers
					.binary_search_by_key(&marker.tick, |m| m.tick);
				if !old.is_ok_and(|i| before.markers[i] == *marker) {
					edit.targets.insert(Target::Marker(marker.tick));
				}
			}
		}
		if before.automation != after.automation {
			let mut lanes: HashMap<_, _> =
				before.automation.iter().map(|l| (&l.address, l)).collect();
			for lane in &after.automation {
				if lanes.remove(&lane.address) != Some(lane) {
					edit.targets.insert(Target::Track(lane.address.track));
					edit.lanes.insert(lane.address.clone());
				}
			}
			for removed in lanes.keys() {
				edit.targets.insert(Target::Track(removed.track));
			}
		}
		if before.master != after.master {
			edit.targets.insert(Target::Track(None));
			edit.channel(None, &before.master, &after.master);
		}
		let tracks: HashMap<_, _> = before.tracks.iter().map(|t| (t.id, t)).collect();
		let default_channel = Channel::default();
		let (mut clips_left, mut notes_left) = (MAX_CLIPS, MAX_NOTES);
		for track in &after.tracks {
			let old = tracks.get(&track.id).copied();
			if old == Some(track) {
				continue;
			}
			let id = Some(track.id);
			edit.targets.insert(Target::Track(id));
			if let Some(d) = &track.instrument {
				edit.device(id, old.and_then(|t| t.device(d.id)), d);
			}
			edit.channel(
				id,
				old.map_or(&default_channel, |t| &t.channel),
				&track.channel,
			);
			let previous = old.map_or(&[][..], |t| t.clips.as_slice());
			if clips_left > 0 && !track.clips.is_empty() && previous != track.clips {
				let by_id: HashMap<_, _> = previous.iter().map(|c| (c.id, c)).collect();
				for clip in &track.clips {
					let was = by_id.get(&clip.id).copied();
					if was != Some(clip) {
						edit.targets.insert(Target::Clip(clip.id));
						if let Some(was) = was
							&& notes_left > 0
						{
							edit.notes(was, clip, &mut notes_left);
						}
						clips_left -= 1;
						if clips_left == 0 {
							break;
						}
					}
				}
			}
		}
		(!edit.targets.is_empty()).then_some(edit)
	}

	fn notes(&mut self, old: &Clip, clip: &Clip, remaining: &mut usize) {
		if old.notes() == clip.notes() {
			return;
		}
		let notes: HashMap<_, _> = old.notes().iter().map(|n| (n.id, n)).collect();
		for note in clip.notes() {
			if notes.get(&note.id).copied() != Some(note) {
				self.targets.insert(Target::Note(clip.id, note.id));
				*remaining -= 1;
				if *remaining == 0 {
					break;
				}
			}
		}
	}

	fn channel(&mut self, track: Option<TrackId>, old: &Channel, new: &Channel) {
		for (changed, target) in [
			(old.volume_db != new.volume_db, Target::Gain(track)),
			(old.pan != new.pan, Target::Pan(track)),
			(old.mute != new.mute, Target::Mute(track)),
			(old.solo != new.solo, Target::Solo(track)),
			(old.sends != new.sends, Target::Sends(track)),
			(old.output != new.output, Target::Routing(track)),
		] {
			if changed {
				self.targets.insert(target);
			}
		}
		if old.inserts == new.inserts {
			return;
		}
		// Inserting at the head shifts every slot. Match by ID so the old effects
		// remain quiet, unless the relative order of existing inserts changed.
		let previous: HashMap<_, _> = old
			.inserts
			.iter()
			.enumerate()
			.map(|(i, d)| (d.id, (i, d)))
			.collect();
		let mut last = None;
		for d in &new.inserts {
			let was = previous.get(&d.id);
			if let Some(&(i, _)) = was {
				if let Some((j, id)) = last
					&& j > i
				{
					self.targets
						.extend([Target::Device(id), Target::Device(d.id)]);
				}
				last = Some((i, d.id));
			}
			self.device(track, was.map(|&(_, device)| device), d);
		}
	}

	fn device(&mut self, track: Option<TrackId>, old: Option<&Device>, d: &Device) {
		if old == Some(d) {
			return;
		}
		self.targets.insert(Target::Device(d.id));
		if old.is_none()
			&& let Some(track) = track
		{
			self.added.insert(track, d.id);
		}
		for (key, value) in &d.params {
			if old.and_then(|prev| prev.params.get(key)) != Some(value) {
				self.params.entry(d.id).or_default().insert(key.clone());
			}
		}
		if let Some(old) = old {
			for key in old.params.keys().filter(|k| !d.params.contains_key(*k)) {
				self.params.entry(d.id).or_default().insert(key.clone());
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::TempoMap;
	use cadenza_model::{AutomationLane, AutomationPoint, Marker, Note, Track, TrackKind};

	#[test]
	fn adding_an_effect_marks_its_own_slot_even_if_every_other_index_shifts() {
		let mut song = Project::new("Inserts");
		let mut lead = Track::new("Lead", TrackKind::Instrument);
		let id = lead.id;
		lead.channel
			.inserts
			.push(Device::builtin("chorus", "Chorus"));
		song.tracks.push(lead);
		song.tracks.push(Track::new("Lead", TrackKind::Audio));
		let mut after = song.clone();
		let eq = Device::builtin("eq", "EQ").with_param("hp_freq", 100.);
		let device = eq.id;
		after.tracks[0].channel.inserts.insert(0, eq);
		let edit = Activity::between(&song, &after, Instant::now()).unwrap();
		assert_eq!(
			edit.targets,
			HashSet::from([Target::Track(Some(id)), Target::Device(device)])
		);
		assert_eq!(edit.added[&id], device);
		assert!(edit.params[&device].contains("hp_freq"));
		let removal = Activity::between(&after, &song, Instant::now()).unwrap();
		assert_eq!(removal.targets, HashSet::from([Target::Track(Some(id))]));
		assert!(removal.added.is_empty());
		let mut swapped = after.clone();
		swapped.tracks[0].channel.inserts.swap(0, 1);
		let reorder = Activity::between(&after, &swapped, Instant::now()).unwrap();
		assert!(reorder.added.is_empty());
		assert!(reorder.targets.contains(&Target::Device(device)));
	}

	#[test]
	fn only_the_edited_note_and_its_owners_light_up() {
		let mut song = Project::new("Notes");
		let mut track = Track::new("Keys", TrackKind::Instrument);
		let clip = Clip::midi("Hook", Tick::ZERO, Tick::from_beats(4.));
		let a = Note::new(60, Tick::ZERO, Tick::from_beats(1.), 0.6);
		let mut b = Note::new(63, Tick::ZERO, Tick::from_beats(1.), 0.6);
		let expected = HashSet::from([
			Target::Track(Some(track.id)),
			Target::Clip(clip.id),
			Target::Note(clip.id, b.id),
		]);
		track
			.clips
			.push(clip.clone().with_notes([a.clone(), b.clone()]));
		song.tracks.push(track);
		let mut after = song.clone();
		b.pitch = 64;
		after.tracks[0].clips[0] = clip.with_notes([a, b]);
		assert_eq!(
			Activity::between(&song, &after, Instant::now())
				.unwrap()
				.targets,
			expected
		);
	}

	#[test]
	fn simultaneous_mix_and_timeline_changes_share_one_highlight() {
		let mut song = Project::new("Mix");
		song.tracks.push(Track::new("Bass", TrackKind::Audio));
		let id = song.tracks[0].id;
		let mut after = song.clone();
		after.master.volume_db = -2.;
		after.tracks[0].channel.pan = 0.25;
		after.tempo = TempoMap::constant(96.);
		after.time_signature.numerator = 3;
		after.markers.push(Marker::new(Tick::ZERO, "Intro"));
		let lane = ParamAddress::track_volume(id);
		after.automation.push(AutomationLane::new(
			lane.clone(),
			vec![AutomationPoint::new(Tick::ZERO, 0.)],
		));
		let now = Instant::now();
		assert!(Activity::between(&song, &song, now).is_none());
		let edit = Activity::between(&song, &after, now).unwrap();
		assert_eq!(edit.lanes, HashSet::from([lane]));
		assert_eq!(
			edit.targets,
			HashSet::from([
				Target::Track(None),
				Target::Gain(None),
				Target::Track(Some(id)),
				Target::Pan(Some(id)),
				Target::Tempo,
				Target::Meter,
				Target::Marker(Tick::ZERO)
			])
		);
	}
}
