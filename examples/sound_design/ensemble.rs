//! Play a rhythm section from the original four clips. Each plan reads the
//! unedited performance, including the kick positions that inform the bass.
use super::{archive, beats, levels, listen, patch, render};
use anyhow::{Result, ensure};
use cadenza_core::ParamAddress;
use cadenza_model::humanize::{Profile, Settings, plan};
use cadenza_model::{
	Command, Controller, ControllerPoint, Document, Project, Send, Track, TrackKind,
};
use std::path::Path;

pub(super) fn build(dir: &Path, source: &Project) -> Result<()> {
	let mut p = source.clone();
	p.name = "After Hours • Ensemble".into();
	let mut room = Track::new("Studio Room", TrackKind::Bus);
	room.color = Some("#86B2ED".into());
	room.channel
		.inserts
		.push(patch("studio_room", "Intimate Studio")?.with_param("mix", 100.));
	for (i, (kind, name, trim, send)) in [
		("instrument_rack", "Organic Drums", -3.3, -16.),
		("instrument_rack", "Room Keys", -1.5, -12.),
		("hybrid_synth", "Finger Bass", -1.5, -25.),
		("hybrid_synth", "Paper Harp", -8., -10.),
	]
	.into_iter()
	.enumerate()
	{
		let t = &mut p.tracks[i];
		let mut d = patch(kind, name)?;
		d.id = t.instrument.as_ref().unwrap().id;
		if i == 3 {
			d = d
				.with_param("drift", 2.)
				.with_param("hammer", 25.)
				.with_param("phase_reset", 0.)
				.with_param("width", 43.);
		}
		// The electric layer on Room Keys is controlled by its third macro.
		if i == 1 {
			p.automation[0].address = ParamAddress::device(Some(t.id), d.id, "macro3");
		}
		t.name = name.into();
		t.clips[0].name = name.into();
		t.instrument = Some(d);
		t.channel.volume_db = trim;
		t.channel.sends.push(Send::new(room.id, send));
	}
	p.tracks.push(room);
	let mut doc = Document::new(p);
	let keyboard = doc.project().tracks[1].clips[0].id;
	doc.execute(Command::SetControllerLane {
		clip: keyboard,
		controller: Controller::SUSTAIN,
		points: [
			(0.39, 0.82),
			(1.72, 0.38),
			(2.12, 0.),
			(4.4, 0.95),
			(6.15, 0.),
			(8.43, 0.42),
			(9.83, 0.),
			(12.5, 0.84),
			(14.6, 0.3),
			(14.82, 0.),
		]
		.map(|(beat, value)| ControllerPoint::new(beats(beat), value))
		.into(),
	})?;
	let before = doc.project().clone();
	let mut commands = Vec::new();
	for (track, role) in before.tracks.iter().zip([
		Profile::PocketDrums,
		Profile::PocketKeys,
		Profile::PocketBass,
		Profile::PocketMelody,
	]) {
		let clip = track.clips[0].id;
		let settings = Settings {
			seed: 71,
			amount: 0.88,
			..Settings::preset(role)
		};
		let take =
			plan(&before, clip, &Default::default(), &settings).map_err(anyhow::Error::msg)?;
		if let Some(cmd) = take.command(clip) {
			commands.push(cmd);
		}
	}
	ensure!(commands.len() == 4);
	doc.execute(Command::Batch {
		label: "Humanize".into(),
		commands,
	})?;
	let played = doc.project().clone();
	doc.undo()?;
	ensure!(doc.project() == &before);
	doc.redo()?;
	ensure!(doc.project() == &played);
	ensure!(levels(&render(&played)?).true_peak_db < -1.);
	listen(dir, "Ensemble-performance", &before, &played)?;
	let mut dry = played.clone();
	dry.tracks.last_mut().unwrap().channel.mute = true;
	listen(dir, "Ensemble-room", &dry, &played)?;
	let mut starter = before;
	starter.name = "After Hours • Before Pocket".into();
	archive(dir, "Before-Pocket", starter)?;
	archive(dir, "Ensemble", played)
}
