//! Exercise the real floating and docked controls through AccessKit and pointer input.
use std::path::PathBuf;

use cadenza_app::{
	CadenzaApp,
	state::{AppState, layout::PanelKind, selection::DeviceRef},
};
use cadenza_dsp::DeviceRole;
use cadenza_model::{Command, Device, Track, TrackKind};
use egui::{Key, Pos2, Vec2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

type Editor = Harness<'static, CadenzaApp>;

const DEVICES: [&str; 4] = [
	"hybrid_synth",
	"drum_designer",
	"instrument_rack",
	"vintage",
];

fn editor(id: &str, size: Vec2, floating: bool, render: bool) -> (Editor, DeviceRef) {
	let mut state = AppState::headless();
	let info = cadenza_dsp::device_info(id).unwrap();
	let mut track = Track::new("Studio", TrackKind::Instrument);
	let mut device = Device::builtin(id, info.name);
	let r = DeviceRef {
		track: Some(track.id),
		device: device.id,
	};
	cadenza_engine::factory::apply_preset(&mut device, &cadenza_dsp::factory_presets(id)[0])
		.unwrap();
	if info.role == DeviceRole::Effect {
		track = track.with_instrument(Device::builtin("electric_piano", "Electric Piano"));
		track.channel.inserts.push(device);
	} else {
		track = track.with_instrument(device);
	}
	assert!(state.apply(Command::AddTrack { track, index: None }));
	state.view.panels.set(PanelKind::Inspector, false);
	state.view.panels.set(PanelKind::Browser, false);
	if floating {
		assert!(state.open_device_editor(r));
	} else {
		assert!(state.open_device_in_dock(r));
		state
			.view
			.panels
			.toggle_maximize_panel(PanelKind::PianoRoll);
	}
	let mut builder = Harness::builder().with_size(size).with_step_dt(1. / 60.);
	if render {
		builder = builder.wgpu();
	}
	let mut h = builder.build_ui_state(
		|ui, a: &mut CadenzaApp| {
			a.logic(ui.ctx());
			a.ui(ui);
		},
		CadenzaApp::with_state(state),
	);
	h.run_steps(5);
	(h, r)
}

fn at(h: &Editor, label: &str) -> Pos2 {
	let area = h.state().device_body_rect().unwrap();
	h.get_all_by_label(label)
		.map(|n| n.rect().center())
		.find(|c| area.contains(*c))
		.unwrap_or_else(|| panic!("missing {label} in {area:?}"))
}

fn click(h: &mut Editor, label: &str) {
	let pos = at(h, label);
	click_at(h, pos);
}

fn click_at(h: &mut Editor, pos: Pos2) {
	h.hover_at(pos);
	h.run_steps(1);
	h.drag_at(pos);
	h.run_steps(1);
	h.drop_at(pos);
	h.run_steps(3);
}

fn drag(h: &mut Editor, label: &str) {
	move_control(h, label, vec2(0., -32.));
}

fn move_control(h: &mut Editor, label: &str, delta: Vec2) {
	let start = at(h, label);
	h.hover_at(start);
	h.run_steps(1);
	h.drag_at(start);
	h.run_steps(1);
	for t in [0.3, 0.65, 1.] {
		h.hover_at(start + delta * t);
		h.run_steps(1);
	}
	h.drop_at(start + delta);
	h.run_steps(3);
}

fn undo_depth(h: &Editor) -> usize {
	h.state().state.document().history_labels().len()
}

#[test]
fn hybrid_and_rack_play_preview_notes_and_edit_their_own_synth() {
	for (id, prefix) in [("hybrid_synth", ""), ("instrument_rack", "synth_")] {
		let (mut h, r) = editor(id, vec2(1440., 890.), false, false);
		if !prefix.is_empty() {
			click(&mut h, "Hybrid Synth");
		}
		let key = h.get_by_label("Keyboard").rect().left_bottom() + vec2(7., -4.);
		h.hover_at(key);
		h.run_steps(1);
		h.drag_at(key);
		h.run_steps(1);
		assert_eq!(h.state().state.previewing, vec![(r.track.unwrap(), 48)]);
		h.drop_at(key);
		h.run_steps(2);
		assert!(h.state().state.previewing.is_empty());
		let before = undo_depth(&h);
		let initial = h.state().state.device(r).unwrap().clone();
		drag(&mut h, "Cutoff");
		assert_eq!(undo_depth(&h), before + 1);
		let after = h.state().state.device(r).unwrap().clone();
		assert_ne!(
			initial.params.get(&format!("{prefix}cutoff")),
			after.params.get(&format!("{prefix}cutoff"))
		);
		h.state_mut().state.undo();
		assert_eq!(&initial, h.state().state.device(r).unwrap());
		h.state_mut().state.redo();
		assert_eq!(&after, h.state().state.device(r).unwrap());
		for page in ["Oscillators", "FM", "Additive", "Acoustic", "Modulation"] {
			click(&mut h, page);
		}
		click(&mut h, "FM");
		drag(&mut h, "Index");
		assert_eq!(undo_depth(&h), before + 2);
	}
}

#[test]
fn pad_audition_does_not_write_midi_and_kit_edits_are_undoable() {
	let (mut h, r) = editor("drum_designer", vec2(1450., 900.), true, false);
	let before = undo_depth(&h);
	let pos = at(&h, "Kick · GM 36");
	h.hover_at(pos);
	h.run_steps(1);
	h.drag_at(pos);
	h.run_steps(2);
	assert_eq!(h.state().state.previewing, vec![(r.track.unwrap(), 36)]);
	h.drop_at(pos);
	h.run_steps(2);
	assert!(h.state().state.previewing.is_empty());
	at(&h, "Beater");
	click(&mut h, "Ghost note");
	at(&h, "Wires");
	assert!(h.state().state.previewing.is_empty());
	assert_eq!(undo_depth(&h), before);
	drag(&mut h, "Wires");
	assert_eq!(undo_depth(&h), before + 1);
	assert!(
		h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("snare_wires")
	);
	click(&mut h, "Open Hat · GM 46");
	click(&mut h, "Closed Hat · GM 42");
	at(&h, "Metal");
}

#[test]
fn rack_mutes_macros_and_sample_map_are_live() {
	let (mut h, r) = editor("instrument_rack", vec2(1520., 960.), false, false);
	let before = undo_depth(&h);
	drag(&mut h, "Macro 1");
	assert_eq!(undo_depth(&h), before + 1);
	click(&mut h, "Macros");
	click(&mut h, "Macro 3");
	drag(&mut h, "Min");
	assert!(
		h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("macro3_min")
	);
	click(&mut h, "Electric Piano");
	click(&mut h, "Mute");
	assert!(
		h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("ep_mute")
	);
	click(&mut h, "Layer FX");
	at(&h, "Drive");
	click(&mut h, "Sampler");
	assert!(h.state().zone_map().is_some());
	click(&mut h, "Drum Designer");
	assert!(h.state().zone_map().is_none());
	click(&mut h, "Ghost note");
	drag(&mut h, "Wires");
	assert!(
		h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("drum_snare_wires")
	);
}

#[test]
fn vintage_modes_and_offline_preview_leave_separate_histories() {
	let (mut h, r) = editor("vintage", vec2(1400., 840.), false, false);
	let before = undo_depth(&h);
	click(&mut h, "Vinyl");
	assert_eq!(h.state().state.device(r).unwrap().params["mode"], 1.);
	h.state_mut().state.view.panels.focus = Some(PanelKind::PianoRoll);
	h.key_press(Key::Num3);
	h.run_steps(2);
	assert_eq!(h.state().state.device(r).unwrap().params["mode"], 2.);
	assert_eq!(undo_depth(&h), before + 2);
	let state = &mut h.state_mut().state;
	state.audition_preset(r, "Gentle Tape");
	assert!(state.auditioning_preset(r, "Gentle Tape"));
	state.audition_preset(r, "Gentle Tape");
	assert!(!state.auditioning_preset(r, "Gentle Tape"));
	assert_eq!(undo_depth(&h), before + 2);
	h.state_mut().state.undo();
	assert_eq!(h.state().state.device(r).unwrap().params["mode"], 1.);
}

#[test]
fn drag_harmonics_and_layer_ranges_once_per_gesture() {
	let (mut h, r) = editor("hybrid_synth", vec2(1440., 890.), false, false);
	let before = undo_depth(&h);
	click(&mut h, "Additive");
	drag(&mut h, "Partial 6");
	assert!(h.state().state.device(r).unwrap().params["partial6"] > 50.);
	assert_eq!(undo_depth(&h), before + 1);
	let (mut h, r) = editor("instrument_rack", vec2(1440., 890.), false, false);
	let before = undo_depth(&h);
	move_control(&mut h, "Synth Low Key", vec2(74., 0.));
	let low = h.state().state.device(r).unwrap().params["synth_key_low"];
	assert!(low > 5. && low < 127. && low.fract() == 0.);
	assert_eq!(undo_depth(&h), before + 1);
	h.state_mut().state.undo();
	assert!(
		!h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("synth_key_low")
	);
}

#[test]
fn audition_presets_in_menu_and_browser_without_loading() {
	for browser in [false, true] {
		let (mut h, r) = editor("vintage", vec2(1440., 900.), true, false);
		if browser {
			let state = &mut h.state_mut().state;
			state.view.panels.set(PanelKind::Browser, true);
			state.selection.select_device(r);
			h.run_steps(5);
			h.get_by_label("Browser Devices").click();
			h.run_steps(5);
		} else {
			let at = h.get_by_label("Presets").rect().center();
			click_at(&mut h, at);
		}
		let before = undo_depth(&h);
		let current = h.state().state.device(r).unwrap().clone();
		let play = h.get_by_label("Preview · Hot Reel").rect().center();
		click_at(&mut h, play);
		assert!(h.state().state.auditioning_preset(r, "Hot Reel"));
		assert_eq!(h.state().state.device(r).unwrap(), &current);
		assert_eq!(undo_depth(&h), before);
		let load = h.get_by_label("Hot Reel").rect().center();
		click_at(&mut h, load);
		assert!(!h.state().state.auditioning_preset(r, "Hot Reel"));
		assert_ne!(h.state().state.device(r).unwrap(), &current);
		assert_eq!(
			undo_depth(&h),
			before + 1,
			"browser {browser}: {:?}",
			h.state().state.document().history_labels()
		);
	}
}

#[test]
fn browser_overlay_separates_device_clicks_from_drops() {
	let (mut h, r) = editor("vintage", vec2(1440., 900.), true, false);
	let state = &mut h.state_mut().state;
	state.view.panels.set(PanelKind::Browser, true);
	state.selection.select_device(r);
	h.run_steps(5);
	h.get_by_label("Browser Devices").click();
	h.run_steps(30);
	let before = undo_depth(&h);
	let position = h.get_by_label("Browser Hybrid Synth").rect().center();
	click_at(&mut h, position);
	assert_eq!(undo_depth(&h), before);
	click_at(&mut h, position);
	assert_eq!(undo_depth(&h), before + 1);
	let track = h.state().state.project().track(r.track.unwrap()).unwrap();
	assert_eq!(
		track.instrument.as_ref().unwrap().builtin_id(),
		Some("hybrid_synth")
	);
}

#[test]
fn macro_destinations_use_the_stable_registry_codes() {
	let (mut h, r) = editor("instrument_rack", vec2(1440., 890.), false, false);
	click(&mut h, "Macros");
	let before = undo_depth(&h);
	click(&mut h, "Macro 1 Target B");
	let pos = h.get_by_label("Synth Pan").rect().center();
	click_at(&mut h, pos);
	let code = cadenza_dsp::instruments::instrument_rack::macro_targets()
		.find(|(_, p)| p.id == "synth_pan")
		.unwrap()
		.0;
	assert_eq!(
		h.state().state.device(r).unwrap().params["macro1_target2"],
		code as f32
	);
	assert_eq!(undo_depth(&h), before + 1);
}

#[test]
fn rack_sample_zones_can_be_edited_and_undone() {
	let (mut h, r) = editor("instrument_rack", vec2(1520., 960.), false, false);
	let preset = cadenza_dsp::factory_presets("instrument_rack")
		.iter()
		.find(|p| p.name == "Layer Bass")
		.unwrap();
	h.state_mut().state.load_factory_preset(r, preset);
	h.run_steps(3);
	click(&mut h, "Sampler");
	assert!(h.state().zone_map().is_some());
	let initial = h.state().state.device(r).unwrap().zones.clone();
	assert!(!initial.is_empty());
	let before = undo_depth(&h);
	h.state_mut().state.view.panels.focus = Some(PanelKind::PianoRoll);
	h.key_press(Key::ArrowUp);
	h.run_steps(2);
	assert!(h.state().state.device(r).unwrap().zones[0].gain_db > initial[0].gain_db);
	assert_eq!(undo_depth(&h), before + 1);
	h.state_mut().state.undo();
	assert_eq!(h.state().state.device(r).unwrap().zones, initial);
	click(&mut h, "Instrument");
	drag(&mut h, "Reso");
	assert!(
		h.state()
			.state
			.device(r)
			.unwrap()
			.params
			.contains_key("sample_filter_resonance")
	);
	click(&mut h, "Layer FX");
	drag(&mut h, "Pan");
	let pan = h.state().state.device(r).unwrap().params["sample_pan"];
	assert!(pan > 0. && pan < 1.);
}

#[test]
fn editors_fit_narrow_docks() {
	for id in DEVICES {
		let (h, _) = editor(id, vec2(530., 770.), false, false);
		let area = h.state().device_body_rect().unwrap();
		assert!(area.width() < 540. && area.height() > 60.);
	}
}

#[test]
#[ignore]
fn render_sound_design_screens() {
	let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from) else {
		return;
	};
	std::fs::create_dir_all(&dir).unwrap();
	for id in DEVICES {
		let (mut h, r) = editor(id, vec2(1440., 900.), true, true);
		let shot = |h: &mut Editor, name: &str| {
			h.run_steps(5);
			h.render()
				.unwrap()
				.save(dir.join(format!("{name}.png")))
				.unwrap();
		};
		shot(&mut h, id);
		let pages: &[(&str, &str)] = match id {
			"hybrid_synth" => &[
				("Oscillators", "oscillators"),
				("Acoustic", "physical"),
				("Additive", "partials"),
				("FM", "fm"),
			],
			"instrument_rack" => &[
				("Macros", "rack_macros"),
				("Sampler", "rack_zones"),
				("Drum Designer", "rack_drums"),
			],
			"vintage" => &[("Sampler", "vintage_sampler")],
			_ => &[],
		};
		for &(page, name) in pages {
			if let Some(preset) = match name {
				"rack_zones" => Some("Layer Bass"),
				"rack_drums" => Some("Attack and Body"),
				_ => None,
			} {
				let preset = cadenza_dsp::factory_presets(id)
					.iter()
					.find(|p| p.name == preset)
					.unwrap();
				h.state_mut().state.load_factory_preset(r, preset);
				h.run_steps(3);
			}
			click(&mut h, page);
			shot(&mut h, name);
		}
	}
}
