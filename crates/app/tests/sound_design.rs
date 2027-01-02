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

const DEVICES: [&str; 5] = [
	"hybrid_synth",
	"drum_designer",
	"instrument_rack",
	"vintage",
	"studio_room",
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

fn load_factory(h: &mut Editor, r: DeviceRef, name: &str) {
	let state = &mut h.state_mut().state;
	let id = state.device(r).unwrap().builtin_id().unwrap();
	let preset = cadenza_dsp::factory_presets(id)
		.iter()
		.find(|p| p.name == name)
		.unwrap();
	state.load_factory_preset(r, preset);
	h.run_steps(3);
	assert_eq!(h.state().state.preset_status(r).name.as_deref(), Some(name));
}

fn edit_once(h: &mut Editor, r: DeviceRef, id: &str, label: &str, delta: Vec2) {
	let initial = h.state().state.device(r).unwrap().clone();
	let before = undo_depth(h);
	move_control(h, label, delta);
	let value = h.state().state.device(r).unwrap().params.get(id).copied();
	assert!(value.is_some(), "{id}");
	assert_ne!(value, initial.params.get(id).copied(), "{id}");
	assert_eq!(undo_depth(h), before + 1, "{label}");
	h.state_mut().state.undo();
	h.run_steps(2);
	assert_eq!(h.state().state.device(r).unwrap(), &initial);
}

#[test]
fn acoustic_touch_is_editable_on_the_instrument_and_in_the_rack() {
	for (id, prefix, preset) in [
		("hybrid_synth", "", "Felt Upright"),
		("instrument_rack", "synth_", "Room Keys"),
	] {
		let (mut h, r) = editor(id, vec2(1440., 890.), false, false);
		load_factory(&mut h, r, preset);
		if !prefix.is_empty() {
			click(&mut h, "Hybrid Synth");
		}
		click(&mut h, "Acoustic");
		for (param, label) in [
			("sympathy", "Sympathy"),
			("action", "Action"),
			("key_off", "Key Off"),
			("pluck", "Pluck"),
			("palm_mute", "Palm Mute"),
			("slide", "Slide"),
		] {
			if param == "pluck" && prefix.is_empty() {
				load_factory(&mut h, r, "Finger Bass");
			}
			edit_once(
				&mut h,
				r,
				&format!("{prefix}{param}"),
				label,
				vec2(0., -16.),
			);
		}
		edit_once(
			&mut h,
			r,
			&format!("{prefix}pluck_position"),
			"Position",
			vec2(0., -16.),
		);
	}
}

#[test]
fn repeated_strikes_are_a_view_option_and_kit_edits_keep_sample_layers() {
	for (id, prefix, preset) in [
		("drum_designer", "", "Live Pocket"),
		("instrument_rack", "drum_", "Organic Drums"),
	] {
		let (mut h, r) = editor(id, vec2(1440., 890.), false, false);
		load_factory(&mut h, r, preset);
		let zones = h.state().state.device(r).unwrap().zones.clone();
		if !prefix.is_empty() {
			assert!(!zones.is_empty());
			click(&mut h, "Drum Designer");
		}
		let before = undo_depth(&h);
		click(&mut h, "4 hits");
		assert_eq!(undo_depth(&h), before);
		assert!(h.state().state.previewing.is_empty());
		for (param, label) in [
			("hands", "Hands"),
			("position", "Position"),
			("rebound", "Rebound"),
		] {
			edit_once(
				&mut h,
				r,
				&format!("{prefix}{param}"),
				label,
				vec2(0., -16.),
			);
		}
		assert_eq!(h.state().state.device(r).unwrap().zones, zones);
	}
}

#[test]
fn studio_room_gestures_and_mix_shortcuts_are_individually_undoable() {
	let (mut h, r) = editor("studio_room", vec2(1440., 900.), true, false);
	let initial = h.state().state.device(r).unwrap().clone();
	let before = undo_depth(&h);
	click(&mut h, "Return · 100%");
	assert_eq!(h.state().state.device(r).unwrap().params["mix"], 100.);
	click(&mut h, "Insert · 16%");
	assert_eq!(h.state().state.device(r).unwrap().params, initial.params);
	assert_eq!(undo_depth(&h), before + 2);
	for (param, label) in [
		("size", "Room length"),
		("distance", "Move source"),
		("decay", "Decay time"),
	] {
		edit_once(&mut h, r, param, label, vec2(45., 0.));
	}
	for (param, label) in [
		("early", "Early"),
		("low_cut", "Low cut"),
		("damping", "Damping"),
		("width", "Width"),
	] {
		edit_once(&mut h, r, param, label, vec2(0., -23.));
	}
	let (mut h, r) = editor("studio_room", vec2(530., 770.), false, false);
	edit_once(&mut h, r, "mix", "Mix", vec2(0., -16.));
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
fn browser_filters_by_category_and_finds_factory_patches() {
	let (mut h, _) = editor("vintage", vec2(1440., 900.), true, false);
	h.state_mut()
		.state
		.view
		.panels
		.set(PanelKind::Browser, true);
	h.run_steps(5);
	h.get_by_label("Browser Devices").click();
	h.run_steps(10);
	h.get_by_label("Device category").click();
	h.run_steps(4);
	h.get_by_label("Space & modulation").click();
	h.run_steps(4);
	h.get_by_label("Browser Studio Room");
	h.get_by_label("Browser Reverb");
	assert!(h.query_by_label("Browser Hybrid Synth").is_none());
	h.get_by_label("Search devices…").click();
	h.run_steps(2);
	h.event(egui::Event::Text("intimate studio".into()));
	h.run_steps(4);
	h.get_by_label("Browser Studio Room");
	assert!(h.query_by_label("Browser Reverb").is_none());
}

#[test]
fn new_touch_controls_are_searchable_macro_destinations() {
	let (mut h, r) = editor("instrument_rack", vec2(1440., 890.), false, false);
	click(&mut h, "Macros");
	for (slot, target, param) in [
		("A", "Synth Sympathy", "macro1_target"),
		("B", "Drum Rebound", "macro1_target2"),
	] {
		click(&mut h, &format!("Macro 1 Target {slot}"));
		h.get_by_label("Search").click();
		h.run_steps(2);
		h.event(egui::Event::Text(target.into()));
		h.run_steps(4);
		let pos = h.get_by_label(target).rect().center();
		click_at(&mut h, pos);
		let code = cadenza_dsp::instruments::instrument_rack::macro_targets()
			.find(|(_, p)| p.name == target)
			.unwrap()
			.0;
		assert_eq!(
			h.state().state.device(r).unwrap().params[param],
			code as f32
		);
	}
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
fn sampler_expression_survives_the_rack_editor_update() {
	let (mut h, r) = editor("instrument_rack", vec2(1520., 960.), false, false);
	load_factory(&mut h, r, "Organic Drums");
	click(&mut h, "Sampler");
	click(&mut h, "Instrument");
	for (param, label) in [
		("sample_variation", "Variation"),
		("sample_vibrato", "Vibrato"),
	] {
		edit_once(&mut h, r, param, label, vec2(0., -23.));
	}
}

#[test]
fn rack_sample_zones_can_be_edited_and_undone() {
	let (mut h, r) = editor("instrument_rack", vec2(1520., 960.), false, false);
	load_factory(&mut h, r, "Layer Bass");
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
			// A headless frame can finish before the isolated DSP preview does.
			let start = std::time::Instant::now();
			while h.query_by_label("rendering…").is_some() {
				assert!(start.elapsed().as_secs() < 15, "preview for {name}");
				std::thread::sleep(std::time::Duration::from_millis(10));
				h.run_steps(1);
			}
			h.render()
				.unwrap()
				.save(dir.join(format!("{name}.png")))
				.unwrap();
		};
		shot(&mut h, id);
		if id == "studio_room" {
			let (mut dock, _) = editor(id, vec2(530., 820.), false, true);
			shot(&mut dock, "studio_compact");
			let state = &mut h.state_mut().state;
			state.view.panels.set(PanelKind::Browser, true);
			state.selection.select_device(r);
			h.run_steps(5);
			h.get_by_label("Browser Devices").click();
			h.run_steps(10);
			h.get_by_label("Device category").click();
			h.run_steps(4);
			h.get_by_label("Space & modulation").click();
			shot(&mut h, "studio_browser");
		}
		let pages: &[(&str, &str)] = match id {
			"drum_designer" => &[("4 hits", "live_pocket")],
			"hybrid_synth" => &[
				("Oscillators", "oscillators"),
				("Acoustic", "physical"),
				("Acoustic", "finger_bass"),
				("Additive", "partials"),
				("FM", "fm"),
			],
			"instrument_rack" => &[
				("Macros", "rack_macros"),
				("Sampler", "rack_zones"),
				("Drum Designer", "rack_drums"),
				("4 hits", "rack_organic"),
				("Hybrid Synth", "room_keys"),
				("Acoustic", "rack_physical"),
			],
			"vintage" => &[("Sampler", "vintage_sampler")],
			_ => &[],
		};
		for &(page, name) in pages {
			if let Some(preset) = match name {
				"live_pocket" => Some("Live Pocket"),
				"physical" => Some("Felt Upright"),
				"finger_bass" => Some("Finger Bass"),
				"rack_zones" => Some("Layer Bass"),
				"rack_drums" => Some("Attack and Body"),
				"rack_organic" => Some("Organic Drums"),
				"room_keys" => Some("Room Keys"),
				_ => None,
			} {
				load_factory(&mut h, r, preset);
			}
			click(&mut h, page);
			shot(&mut h, name);
		}
	}
}
