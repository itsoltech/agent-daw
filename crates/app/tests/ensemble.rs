//! Exercise role assignment, listening and one-step Apply in the native dialog.
use cadenza_app::{
	CadenzaApp,
	state::{AppState, humanize::Audition},
};
use cadenza_model::{
	Document, Project,
	humanize::{Profile, Settings},
};
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;

#[test]
fn play_together_keeps_original_and_two_independent_takes() {
	let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/after_hours.cdz");
	let song = Project::load_json(source).unwrap();
	let anchor = song.tracks[0].clips[0].id;
	let mut s = AppState::headless();
	s.load_document(Document::new(song.clone()), None);
	assert!(s.open_piano_roll(anchor));
	assert!(s.open_humanize(anchor, Default::default()));
	s.set_humanize_settings(Audition::A, Settings::preset(Profile::PocketDrums));
	s.audition_humanize(Audition::A).unwrap();
	let mut builder = Harness::builder().with_size(vec2(1440., 960.));
	let dir = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from);
	if dir.is_some() {
		builder = builder.wgpu();
	}
	let mut h = builder.build_ui_state(
		|ui, a: &mut CadenzaApp| {
			a.logic(ui.ctx());
			a.ui(ui);
		},
		CadenzaApp::with_state(s),
	);
	h.run_steps(6);
	for (i, p) in [
		Profile::PocketKeys,
		Profile::PocketBass,
		Profile::PocketMelody,
	]
	.into_iter()
	.enumerate()
	{
		h.get_all_by_value("Off")
			.next()
			.expect("unassigned MIDI part")
			.click();
		h.run_steps(4);
		h.get_by_label(["Pocket Keys", "Pocket Bass", "Pocket Melody"][i])
			.click();
		h.run_steps(4);
		assert_eq!(
			h.state()
				.state
				.humanize_role(Audition::A, song.tracks[i + 1].clips[0].id),
			Some(p)
		);
		assert_eq!(h.state().state.project(), &song);
	}
	if let Some(dir) = dir {
		std::fs::create_dir_all(&dir).unwrap();
		h.render().unwrap().save(dir.join("ensemble.png")).unwrap();
	}
	for name in ["B", "Original", "A"] {
		h.get_by_label(name).click();
		h.run_steps(4);
		assert_eq!(h.state().state.project(), &song);
	}
	h.set_size(vec2(960., 600.));
	h.run_steps(6);
	assert!(h.get_by_label("Apply A").rect().bottom() < 600.);
	h.get_by_label("Apply A").click();
	h.run_steps(4);
	let s = &mut h.state_mut().state;
	assert!(!s.humanize_open());
	for (before, after) in song.tracks.iter().zip(&s.project().tracks) {
		assert_ne!(before.clips, after.clips);
		assert_eq!(before.instrument, after.instrument);
	}
	s.undo();
	assert_eq!(s.project(), &song);
}
