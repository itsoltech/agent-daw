use crate::jobs::FileAction;
use crate::state::samples::SampleSlot;
use cadenza_dsp::instruments::instrument_rack::macro_targets;

use super::*;

const PREFIXES: [&str; 4] = ["synth_", "ep_", "sample_", "drum_"];
const NAMES: [&str; 4] = ["Hybrid Synth", "Electric Piano", "Sampler", "Drum Designer"];
const INK: [Color32; 4] = [COLORS[6], COLORS[1], COLORS[4], COLORS[0]];

pub(super) fn shortcuts(ctx: &egui::Context, state: &mut AppState, r: DeviceRef) {
	let page = |prefix: &str, key: &str| {
		ctx.data(|d| d.get_temp::<usize>(Id::new((DOCK, r.device, prefix, key))))
			.unwrap_or_default()
	};
	match page("", "rack-page") {
		4 if page("sample_", "layer") == 0 => devices::sampler::shortcuts(ctx, state, r),
		5 if page("drum_", "layer") == 0 => drums::shortcuts(ctx, state, r),
		_ => (),
	}
}

pub(super) fn rack(
	ui: &mut Ui,
	state: &mut AppState,
	p: Patch,
	mut instrument: Option<&mut InstrumentEditorUi>,
) {
	let page = p.tabs(
		ui,
		"rack-page",
		&[
			mark("Layers"),
			mark("Macros"),
			NAMES[0],
			NAMES[1],
			NAMES[2],
			NAMES[3],
		],
	);
	if page != 4
		&& let Some(editor) = instrument.as_deref_mut()
	{
		editor.zones.release(state);
		editor.clear();
	}
	if page == 0 {
		overview(ui, state, p);
		return;
	}
	if page == 1 {
		macros(ui, state, p);
		return;
	}
	let i = page - 2;
	let layer = p.layer(PREFIXES[i]);
	let mut section = 0;
	ui.horizontal_wrapped(|ui| {
		section = if i == 2 {
			layer.tabs(
				ui,
				"layer",
				&[mark("Zones"), mark("Instrument"), mark("Layer FX")],
			)
		} else {
			layer.tabs(ui, "layer", &[mark("Instrument"), mark("Layer FX")])
		};
		ui.separator();
		layer.toggle(ui, state, "mute", mark("Mute"), theme::MUTE);
		layer.toggle(ui, state, "solo", mark("Solo"), theme::SOLO);
		if i == 2
			&& section == 0
			&& ui
				.button(tr("Load sample"))
				.on_hover_text(tr("Replace the selected zone or load the first sample"))
				.clicked()
		{
			let slot = state
				.device(p.cx.r)
				.filter(|d| !d.zones.is_empty())
				.map_or(SampleSlot::Keyboard, |d| {
					SampleSlot::Zone(state.view.instrument.zone.min(d.zones.len() - 1))
				});
			state.file_dialog(FileAction::RackSample(p.cx.r, slot));
		}
	});
	if page == 4
		&& section != 0
		&& let Some(editor) = instrument.as_deref_mut()
	{
		editor.release(state);
		editor.clear();
	}
	if section == if i == 2 { 2 } else { 1 } {
		strip_controls(ui, state, layer, i);
		return;
	}
	match i {
		0 => hybrid::synth(ui, state, layer),
		1 => piano(ui, state, layer),
		2 if section == 0 => {
			let h = if p.cx.salt != DOCK {
				devices::sampler::compact_zones_height(ui.available_width())
			} else if ui.available_width() >= 800. {
				ui.available_height().clamp(240., 420.)
			} else {
				500.
			};
			let cx = BodyCx {
				rect: strip(ui, h),
				..*p.cx
			};
			if let Some(editor) = instrument {
				editor.sampler_body(ui, state, &cx);
			} else {
				devices::sampler::sampler_body(
					ui,
					state,
					&cx,
					&mut devices::sampler::ZoneHits::default(),
				);
			}
		}
		2 => sample(ui, state, layer),
		_ => drums::kit(ui, state, layer, instrument),
	}
}

fn overview(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let ncols = if ui.available_width() >= 1040. {
		4
	} else if ui.available_width() >= 520. {
		2
	} else {
		1
	};
	let h = (ui.available_height() - 103.).clamp(221., 286.);
	let rect = strip(ui, h * (4 / ncols) as f32);
	let probe = state
		.probe_for(p.cx.r.device)
		.filter(|b| b.is_active())
		.map(|b| b.readings());
	let live = state.live_voices(p.cx.r.device);
	let held = state.lit_keys(p.cx.r, &live);
	for (i, prefix) in PREFIXES.into_iter().enumerate() {
		let layer = p.layer(prefix);
		let color = INK[i];
		let r = cell(rect, i, ncols, 4 / ncols).shrink(3.);
		let inner = panel(ui, r, "", color);
		let title = r.with_max_y(inner.top()).with_min_x(r.left() + 16.);
		let mut header = row(ui, title);
		header.spacing_mut().item_spacing.x = 3.;
		if header
			.add(
				egui::Button::new(
					egui::RichText::new(format!("{}  ›", NAMES[i]))
						.color(color)
						.font(theme::semibold(12.)),
				)
				.frame(false),
			)
			.on_hover_text(tr("Edit"))
			.clicked()
		{
			ui.data_mut(|d| d.insert_temp(p.id("rack-page"), i + 2));
		}
		header.with_layout(Layout::right_to_left(Align::Center), |ui| {
			ui.add_space(6.);
			layer.toggle(ui, state, "solo", "S", theme::SOLO);
			layer.toggle(ui, state, "mute", "M", theme::MUTE);
		});
		let peak = probe
			.as_ref()
			.and_then(|(readings, len)| (*len > i).then_some(readings[i]))
			.unwrap_or(0.);
		let meter = inner.with_max_y(inner.top() + 4.);
		ui.painter().rect_filled(meter, 2., theme::METER_BG);
		let fraction = (1. + peak.max(0.001).log10() / 3.).clamp(0., 1.);
		ui.painter().rect_filled(
			meter.with_max_x(meter.left() + meter.width() * fraction),
			2.,
			if peak >= 1. { theme::ERROR } else { color },
		);
		let knobs = inner.with_min_y(inner.bottom() - ROW);
		let ranges = inner
			.with_min_y(inner.top() + 8.)
			.with_max_y(knobs.top() - 4.);
		for j in 0..2 {
			split(
				ui,
				state,
				layer,
				cell(ranges, j, 1, 2),
				j == 0,
				color,
				&held,
			);
		}
		layer.knobs(
			ui,
			state,
			knobs,
			&[
				("level", mark("Level")),
				("pan", mark("Pan")),
				("shift", mark("Tune")),
				("fine", mark("Fine")),
			],
			color,
		);
	}
	let wide = ui.available_width() > 660.;
	let count: usize = 5;
	let w = if wide {
		ui.available_width() * 0.57
	} else {
		ui.available_width()
	};
	let area = strip(ui, ROW * count.div_ceil(columns(w, count)) as f32 + 8.);
	let knobs = area.with_max_x(area.left() + w);
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("macro1", mark("Macro 1")),
			("macro2", mark("Macro 2")),
			("macro3", mark("Macro 3")),
			("macro4", mark("Macro 4")),
			("gain", mark("Gain")),
		],
		theme::ACCENT_TEXT,
	);
	let side = if wide {
		area.with_min_x(knobs.right() + 12.)
	} else {
		strip(ui, 97.)
	};
	let mut tools = child(ui, side.shrink(5.));
	tools.horizontal_wrapped(|ui| {
		if ui.button(tr("Export Rack")).clicked() {
			state.file_dialog(FileAction::ExportRack(p.cx.r));
		}
		if ui.button(tr("Import Rack")).clicked() {
			state.file_dialog(FileAction::ImportRack(p.cx.r));
		}
	});
	tools.add(
		egui::Label::new(
			egui::RichText::new(tr(
				"Share only approved audio. Samples may contain metadata.",
			))
			.font(theme::small())
			.color(theme::TEXT_DIM),
		)
		.wrap(),
	);
}

/// Drag either handle to edit an inclusive split. The base range remains visible even
/// when a macro or an envelope is currently moving a boundary.
fn split(
	ui: &mut Ui,
	state: &mut AppState,
	p: Patch,
	rect: Rect,
	keys: bool,
	color: Color32,
	held: &[u8],
) {
	let (lo, hi, label, scale) = if keys {
		("key_low", "key_high", tr("Keys"), 1.)
	} else {
		("vel_low", "vel_high", tr("Velocity"), 127.)
	};
	let left = p.value(state, lo) * scale;
	let right = p.value(state, hi) * scale;
	let name = |v: f32| {
		if keys {
			cadenza_model::note_name(v.round().clamp(0., 127.) as u8)
		} else {
			format!("{v:.0}")
		}
	};
	let track = rect.shrink2(vec2(6., 4.));
	let valid = left <= right;
	let ink = if valid { color } else { theme::ERROR };
	let painter = ui.painter();
	painter.text(
		track.min,
		Align2::LEFT_TOP,
		label,
		theme::medium(11.),
		theme::TEXT_DIM,
	);
	painter.text(
		track.right_top(),
		Align2::RIGHT_TOP,
		format!("{} – {}", name(left), name(right)),
		theme::mono(11.),
		ink,
	);
	let bar = track
		.with_min_y(track.top() + 16.)
		.with_max_y(track.bottom() - 2.);
	let x = |v: f32| bar.left() + bar.width() * v / 127.;
	painter.rect_filled(bar, 2., theme::DISPLAY_BG);
	if valid {
		painter.rect_filled(
			bar.with_min_x(x(left)).with_max_x(x(right)),
			2.,
			ink.gamma_multiply(0.33),
		);
	}
	if keys {
		for key in (0..128).step_by(12) {
			painter.vline(
				x(key as f32),
				bar.y_range(),
				Stroke::new(1., theme::BG_PANEL),
			);
		}
		for note in held {
			painter.vline(
				x(f32::from(*note)),
				bar.y_range(),
				Stroke::new(2., theme::TEXT),
			);
		}
	}
	for (id, v) in [(lo, left), (hi, right)] {
		let handle =
			Rect::from_center_size(pos2(x(v), bar.center().y), vec2(12., bar.height() + 6.));
		let resp = ui
			.interact(handle, p.id(id), Sense::click_and_drag())
			.on_hover_cursor(CursorIcon::ResizeHorizontal);
		painter.rect_filled(
			handle.shrink2(vec2(4., 1.)),
			2.,
			if resp.hovered() { theme::TEXT } else { ink },
		);
		let label = p.param(id).name;
		resp.widget_info(|| {
			egui::WidgetInfo::slider(ui.is_enabled(), (v / scale).into(), tr_str(label))
		});
		if let Some(pos) = resp.interact_pointer_pos() {
			let to = ((pos.x - bar.left()) / bar.width() * 127.)
				.clamp(0., 127.)
				.round();
			p.gesture(
				ui,
				state,
				id,
				&resp,
				if id == lo {
					to.min(right)
				} else {
					to.max(left)
				} / scale,
			);
		}
		p.menu(ui, state, id, &resp);
	}
}

fn strip_controls(ui: &mut Ui, state: &mut AppState, p: Patch, i: usize) {
	let a = ui.available_width();
	let tall = if a < 825. { 290. } else { 240. };
	let [mix, range, fx] = sections(ui, [255., 255., 288.], tall);
	let color = INK[i];
	p.knobs(
		ui,
		state,
		panel(ui, mix, mark("Mixer"), color),
		&[
			("level", mark("Level")),
			("pan", mark("Pan")),
			("shift", mark("Tune")),
			("fine", mark("Fine")),
			("bus_attack", mark("Attack")),
			("bus_release", mark("Release")),
		],
		color,
	);
	let (display, knobs) = above_knobs(panel(ui, range, mark("Range"), color), 4);
	for j in 0..2 {
		split(ui, state, p, cell(display, j, 1, 2), j == 0, color, &[]);
	}
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("key_low", mark("Low Key")),
			("key_high", mark("High Key")),
			("vel_low", mark("Low Velocity")),
			("vel_high", mark("High Velocity")),
		],
		color,
	);
	p.knobs(
		ui,
		state,
		panel(ui, fx, mark("Layer FX"), color),
		&[
			("bus_hp", mark("Low Cut")),
			("bus_lp", mark("High Cut")),
			("bus_drive", mark("Drive")),
			("bus_chorus", mark("Chorus")),
			("bus_width", mark("Width")),
		],
		color,
	);
}

fn macros(ui: &mut Ui, state: &mut AppState, p: Patch) {
	ui.label(
		egui::RichText::new(tr(
			"Min and Max add a percentage of the target range. Reverse them to invert the control.",
		))
		.color(theme::TEXT_DIM)
		.font(theme::small()),
	);
	let page = p.tabs(
		ui,
		"macro-page",
		&[
			mark("Macro 1"),
			mark("Macro 2"),
			mark("Macro 3"),
			mark("Macro 4"),
		],
	);
	let name = format!("macro{}", page + 1);
	let color = INK[page];
	let [control, a, b] = sections(ui, [158., 274., 274.], 219.);
	p.knob(
		ui,
		state,
		panel(ui, control, p.param(&name).name, color),
		&name,
		p.param(&name).name,
		color,
	);
	for (area, suffix, tag) in [(a, "", "A"), (b, "2", "B")] {
		let label = format!("{} {tag}", tr("Target"));
		let area = panel(ui, area, &label, color);
		let target = format!("{name}_target{suffix}");
		let min = format!("{name}_min{suffix}");
		let max = format!("{name}_max{suffix}");
		let code = p.value(state, &target).round() as usize;
		let dest = macro_targets()
			.find(|&(key, _)| key == code)
			.map(|(_, info)| info);
		let selected = dest.map_or_else(|| tr("Off"), |info| tr_str(info.name));
		let mut child = child(ui, area);
		let combo = egui::ComboBox::from_id_salt(p.id(&target))
			.width(area.width() - 2.)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.selected_text(selected)
			.show_ui(&mut child, |ui| {
				let search = p.id(&format!("search-{target}"));
				let mut query = ui
					.data(|d| d.get_temp::<String>(search))
					.unwrap_or_default();
				ui.add(
					egui::TextEdit::singleline(&mut query)
						.hint_text(tr("Search"))
						.desired_width(ui.available_width()),
				)
				.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::WidgetType::TextEdit,
						ui.is_enabled(),
						tr("Search"),
					)
				});
				ui.data_mut(|d| d.insert_temp(search, query.clone()));
				let query = query.to_lowercase();
				if ui.selectable_label(code == 0, tr("Off")).clicked() {
					p.commit(state, &target, 0.);
					ui.close();
				}
				for (key, param) in macro_targets() {
					let label = tr_str(param.name);
					if query
						.split_whitespace()
						.all(|q| label.to_lowercase().contains(q) || param.id.contains(q))
						&& ui.selectable_label(key == code, label).clicked()
					{
						p.commit(state, &target, key as f32);
						ui.close();
					}
				}
			});
		combo.response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::WidgetType::ComboBox,
				ui.is_enabled(),
				tr_str(p.param(&target).name),
			)
		});
		// The ComboBox owns its popup ID. Bind the context menu and automation
		// badge to the target title so a left click can always open the list.
		let title = area
			.with_max_y(area.top() - 3.)
			.with_min_y(area.top() - 24.);
		let menu = ui.interact(title, p.id(&format!("menu-{target}")), Sense::click());
		p.menu(ui, state, &target, &menu);
		let line = area
			.with_min_y(area.top() + 39.)
			.with_max_y(area.top() + 85.);
		let painter = plot(ui, line);
		let x = line.left() + line.width() * p.value(state, &name) * 0.01;
		let start = p.value(state, &min);
		let finish = p.value(state, &max);
		let y = |v: f32| line.center().y - (line.height() - 8.) * v / 200.;
		let here = start + (finish - start) * p.value(state, &name) * 0.01;
		painter.line_segment(
			[pos2(line.left(), y(start)), pos2(line.right(), y(finish))],
			Stroke::new(1.5, color),
		);
		painter.circle_filled(pos2(x, y(here)), 4., theme::TEXT);
		p.knobs(
			ui,
			state,
			area.with_min_y(area.top() + 91.),
			&[(&min, mark("Min")), (&max, mark("Max"))],
			color,
		);
	}
}

fn sample(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let [amp, filter, output] = sections(ui, [265., 265., 268.], 305.);
	let color = INK[2];
	for (area, env, title) in [
		(amp, "amp_", mark("Amp")),
		(filter, "filter_", mark("Filter envelope")),
	] {
		let a = panel(ui, area, title, color);
		let (top, bottom) = above_knobs(a, 4);
		p.adsr(ui, state, top, env, color);
		if env == "amp_" {
			p.knobs(
				ui,
				state,
				bottom,
				&[
					("mode", mark("Trigger")),
					("polyphony", mark("Polyphony")),
					("transpose", mark("Tune")),
					("glide", mark("Glide")),
				],
				color,
			);
		} else {
			p.knobs(
				ui,
				state,
				bottom,
				&[
					("filter_type", mark("Filter")),
					("filter_cutoff", mark("Cutoff")),
					("filter_resonance", mark("Reso")),
					("filter_env_amount", mark("Amount")),
				],
				color,
			);
		}
	}
	let rect = panel(ui, output, mark("Output"), color);
	p.toggle(
		&mut row(ui, rect.with_max_y(rect.top() + 26.)),
		state,
		"legato",
		mark("Legato"),
		color,
	);
	p.knobs(
		ui,
		state,
		rect.with_min_y(rect.top() + 30.),
		&[
			("filter_velocity", mark("Filter Velocity")),
			("filter_key_track", mark("Key track")),
			("velocity_sensitivity", mark("Velocity")),
			("velocity_curve", mark("Velocity Curve")),
			("variation", tr("Variation")),
			("vibrato", tr("Vibrato")),
			("gain", mark("Gain")),
		],
		color,
	);
}

fn piano(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let [tone, trem] = sections(ui, [270., 270.], 250.);
	let color = INK[1];
	let (screen, knobs) = above_knobs(panel(ui, tone, mark("Tone"), color), 4);
	let paint = plot(ui, screen);
	let brightness = p.value(state, "brightness") * 0.01;
	let bell = p.value(state, "bell") * 0.01;
	for (i, h) in crate::state::electric_piano_editor::partials(brightness * 100., bell * 100.)
		.iter()
		.enumerate()
	{
		let r = cell(screen, i, crate::state::electric_piano_editor::PARTIALS, 1).shrink(4.);
		paint.rect_filled(r.with_min_y(r.bottom() - r.height() * h.level), 2., color);
	}
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("brightness", mark("Brightness")),
			("bell", mark("Bell")),
			("decay", mark("Decay")),
			("release", mark("Release")),
		],
		color,
	);
	let (screen, knobs) = above_knobs(panel(ui, trem, mark("Tremolo Depth"), color), 4);
	let paint = plot(ui, screen);
	let speed = p.value(state, "tremolo_rate");
	let depth = p.value(state, "tremolo_depth");
	for (sign, color) in [(1., color), (-1., COLORS[4])] {
		curve(&paint, screen, color, |t| {
			sign * depth * 0.01 * (t * speed * std::f32::consts::TAU).sin()
		});
	}
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("tremolo_rate", mark("Rate")),
			("tremolo_depth", mark("Depth")),
			("velocity_sensitivity", mark("Velocity")),
			("gain", mark("Gain")),
		],
		color,
	);
}
