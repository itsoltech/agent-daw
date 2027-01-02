//! Optional accompaniment for a Pocket take. The active clip retains its own
//! piano-roll selection. A second clip must be opted in explicitly.
use super::{
	AppState, Audition, CLOSED, ClipId, Comparison, NoteId, Profile, Project, Settings, plan, tr,
};
use cadenza_model::{Command, TrackKind};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

pub const ROLES: [Profile; 4] = [
	Profile::PocketDrums,
	Profile::PocketKeys,
	Profile::PocketBass,
	Profile::PocketMelody,
];

pub struct Part {
	pub id: ClipId,
	pub label: String,
	ids: BTreeSet<NoteId>,
}

// Cache the selection and rendered commands only for the lifetime of the
// comparison. The existing session revision check applies to the whole batch.
#[derive(Default)]
pub(super) struct Ensemble {
	roles: BTreeMap<ClipId, Profile>,
	planned: OnceCell<Result<Vec<Command>, String>>,
}

impl Ensemble {
	pub(super) fn invalidate(&mut self, profile: Profile) {
		self.planned.take();
		if !profile.is_pocket() {
			self.roles.clear();
		}
	}

	fn commands(
		&self,
		project: &Project,
		parts: &[Part],
		settings: Settings,
	) -> Result<&[Command], String> {
		self.planned
			.get_or_init(|| {
				let mut out = Vec::new();
				for part in parts {
					let Some(&role) = self.roles.get(&part.id) else {
						continue;
					};
					let part_settings = Settings {
						amount: settings.amount,
						seed: settings.seed,
						..Settings::preset(role)
					};
					if let Some(cmd) =
						plan(project, part.id, &part.ids, &part_settings)?.command(part.id)
					{
						out.push(cmd);
					}
				}
				Ok(out)
			})
			.as_deref()
			.map_err(Clone::clone)
	}
}

impl Comparison {
	fn parts(&self, project: &Project) -> &[Part] {
		self.parts.get_or_init(|| {
			let Some((source, anchor)) = project.find_clip(self.clip) else {
				return Vec::new();
			};
			let meter = project.meter();
			let mut parts = Vec::new();
			for (row, t) in project.tracks.iter().enumerate() {
				if t.id == source.id || t.kind != TrackKind::Instrument || t.freeze.is_some() {
					continue;
				}
				for clip in t.clips.iter().take_while(|c| c.start < anchor.end()) {
					if !clip.is_midi()
						|| !clip.sounds() || clip.link.is_some()
						|| clip.end() <= anchor.start
					{
						continue;
					}
					let from = anchor.start - clip.start;
					let to = (anchor.end() - clip.start).min(clip.length);
					let notes = clip.notes();
					let first = notes.partition_point(|n| n.start < from);
					let last = notes.partition_point(|n| n.start < to);
					if first >= last {
						continue;
					}
					// Empty is the model's "all" sentinel. Never pass it for an empty intersection.
					let ids = if first == 0 && last == notes.len() {
						BTreeSet::new()
					} else {
						notes[first..last].iter().map(|n| n.id).collect()
					};
					let (bar, beat, tick) = meter.bbt(clip.start);
					let name = if clip.name.is_empty() || clip.name == t.name {
						t.name.clone()
					} else {
						format!("{} / {}", t.name, clip.name)
					};
					let label = format!("{} · {name}   @ {bar}.{beat}.{tick:03}", row + 1);
					parts.push(Part {
						id: clip.id,
						label,
						ids,
					});
				}
			}
			parts
		})
	}

	fn accompaniment(&self, project: &Project, which: Audition) -> Result<&[Command], String> {
		let v = &self.variants[which as usize];
		if v.ensemble.roles.is_empty() {
			return Ok(&[]);
		}
		v.ensemble
			.commands(project, self.parts(project), v.settings)
	}

	pub(super) fn command(
		&self,
		project: &Project,
		which: Audition,
	) -> Result<Option<Command>, String> {
		let source = self.plan(project, which)?.command(self.clip);
		let others = self.accompaniment(project, which)?;
		if others.is_empty() {
			return Ok(source);
		}
		Ok(Some(Command::Batch {
			label: tr("Humanize").into(),
			commands: source.into_iter().chain(others.iter().cloned()).collect(),
		}))
	}
}

impl AppState {
	pub fn humanize_parts(&self, which: Audition) -> &[Part] {
		let Some(h) = &self.humanize else { return &[] };
		if !h.variants[which as usize].settings.profile.is_pocket() {
			return &[];
		}
		h.parts(self.project())
	}

	pub fn humanize_role(&self, which: Audition, id: ClipId) -> Option<Profile> {
		self.humanize.as_ref()?.variants[which as usize]
			.ensemble
			.roles
			.get(&id)
			.copied()
	}

	pub fn set_humanize_role(
		&mut self,
		which: Audition,
		id: ClipId,
		role: Option<Profile>,
	) -> Result<(), String> {
		if role.is_some_and(|p| !p.is_pocket())
			|| !self.humanize_parts(which).iter().any(|part| part.id == id)
		{
			return Err("Choose a Pocket role and a parallel MIDI clip".into());
		}
		let h = self.humanize.as_mut().ok_or(CLOSED)?;
		let ensemble = &mut h.variants[which as usize].ensemble;
		if let Some(p) = role {
			ensemble.roles.insert(id, p);
		} else {
			ensemble.roles.remove(&id);
		}
		ensemble.planned.take();
		self.audition_humanize(which)
	}

	pub fn humanize_accompaniment_changed(&self, which: Audition) -> bool {
		self.humanize.as_ref().is_some_and(|h| {
			h.accompaniment(self.project(), which)
				.is_ok_and(|c| !c.is_empty())
		})
	}
}

#[cfg(test)]
mod tests {
	use super::super::Audition::{A, B, Original};
	use super::*;
	use cadenza_core::{LinkId, Tick};
	use cadenza_model::{Clip, Device, Document, Note, Track};

	fn session() -> (AppState, ClipId) {
		let mut p = Project::new("Ensemble");
		for (i, name) in ["Kit", "Piano", "Outside", "Linked", "Frozen"]
			.into_iter()
			.enumerate()
		{
			let drum = i == 0;
			let mut t = Track::new(name, TrackKind::Instrument).with_instrument(Device::builtin(
				if drum {
					"drum_designer"
				} else {
					"hybrid_synth"
				},
				name,
			));
			let (start, len) = match i {
				0 => (4., 4.),
				2 => (8., 4.),
				_ => (0., 12.),
			};
			let mut clip = Clip::midi(name, Tick::from_beats(start), Tick::from_beats(len))
				.with_notes((0..(2. * len) as usize).map(|k| {
					Note::new(
						if drum { 42 } else { 52 },
						Tick::from_beats(k as f64 / 2.),
						Tick::from_beats(0.35),
						0.7,
					)
				}));
			if i == 3 {
				clip.link = Some(LinkId::new())
			}
			if i == 4 {
				t.freeze = Some(Box::new(cadenza_model::Freeze {
					file: "freeze.wav".into(),
					source: None,
				}));
			}
			t.clips.push(clip);
			p.tracks.push(t);
		}
		let mut s = AppState::headless();
		let main = p.tracks[0].clips[0].id;
		let part = p.tracks[1].clips[0].id;
		s.load_document(Document::new(p), None);
		assert!(s.open_piano_roll(main));
		assert!(s.open_humanize(main, BTreeSet::new()));
		s.set_humanize_settings(A, Settings::preset(Profile::PocketDrums));
		assert_eq!(s.humanize_parts(A).len(), 1);
		assert_eq!(s.humanize_parts(A)[0].label, "2 · Piano   @ 1.1.000");
		assert!(s.humanize_parts(B).is_empty());
		assert!(
			s.set_humanize_role(A, main, Some(Profile::PocketDrums))
				.is_err()
		);
		s.set_humanize_role(A, part, Some(Profile::PocketKeys))
			.unwrap();
		(s, part)
	}

	#[test]
	fn only_the_played_window_is_changed_and_committed_together() {
		let (mut s, part) = session();
		let original = s.project().clone();
		let heard = s.playback_project().clone();
		assert_ne!(original.tracks[0].clips, heard.tracks[0].clips);
		let before = original.find_clip(part).unwrap().1.notes();
		let after = heard.find_clip(part).unwrap().1.notes();
		assert_eq!(&after[..8], &before[..8]);
		assert_ne!(&after[8..16], &before[8..16]);
		assert_eq!(&after[16..], &before[16..]);
		assert_eq!(&heard.tracks[2..], &original.tracks[2..]);
		s.audition_humanize(Original).unwrap();
		assert_eq!(s.playback_project(), &original);
		s.audition_humanize(B).unwrap();
		assert_eq!(s.playback_project().tracks[1], original.tracks[1]);
		s.audition_humanize(A).unwrap();
		assert_eq!(s.playback_project(), &heard);
		assert_eq!(s.project(), &original);
		assert!(s.commit_humanize(A));
		assert_eq!(s.project(), &heard);
		s.undo();
		assert_eq!(s.project(), &original);
		s.redo();
		assert_eq!(s.project(), &heard);
	}

	#[test]
	fn the_accompaniment_follows_shared_controls_and_can_be_removed() {
		let (mut s, part) = session();
		let heard = s.playback_project().clone();
		let mut a = s.humanize_settings(A);
		a.seed += 1;
		s.set_humanize_settings(A, a);
		s.audition_humanize(A).unwrap();
		assert_ne!(s.playback_project().tracks[1], heard.tracks[1]);
		a.amount = 0.;
		s.set_humanize_settings(A, a);
		s.audition_humanize(A).unwrap();
		assert_eq!(s.project(), s.playback_project());
		assert!(!s.commit_humanize(A));
		s.set_humanize_settings(A, Settings::preset(Profile::PocketDrums));
		s.set_humanize_role(A, part, None).unwrap();
		assert_eq!(s.playback_project().tracks[0], heard.tracks[0]);
		assert_eq!(s.playback_project().tracks[1], s.project().tracks[1]);
		s.set_humanize_role(A, part, Some(Profile::PocketBass))
			.unwrap();
		s.set_humanize_settings(A, Settings::default());
		s.audition_humanize(A).unwrap();
		assert_eq!(s.humanize_role(A, part), None);
		assert_eq!(s.playback_project().tracks[1], s.project().tracks[1]);
		s.cancel_humanize();
		assert!(!s.document().can_undo());
	}
}
