//! Draw the 17 raw gains in one gesture. The second trace shows the same
//! interpolation at the current depth, before the processor smooths it.

use cadenza_core::ParamAddress;
use cadenza_dsp::effects::volume_shaper::{INFO, POINT_START, POINTS, curve_gain};
use cadenza_dsp::{Listen, ParamInfo, readings, response::delay_sync_steps};
use egui::{
	Align, Align2, CursorIcon, Id, Layout, PointerButton, Pos2, Rect, Response, Sense, Shape,
	Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::i18n::{mark, tr, tr_str, trf};
use crate::state::{AppState, compressor_editor, device, selection::DeviceRef};
use crate::theme;
use crate::ui::device_editor::BodyCx;
use crate::ui::device_kit::{self as kit, ControlInfo, KnobSize, ValueFmt};
use crate::ui::devices::{self, KnobDef};

const MODE: usize = 0;
const SYNC: usize = 1;
const TIME: usize = 2;
const THRESHOLD: usize = 3;
const DEPTH: usize = 6;
const GAP: f32 = 8.0;
const BAR: f32 = 24.0;
const SYNC_CAPTION_H: f32 = 20.0;
const SYNC_GRID_H: f32 = BAR * 3.0 + 4.0;
const KEY_METER_H: f32 = 22.0;
const HINT: &str = mark("Drag to draw. Right-click a point to automate it.");
const KEY_HINT: &str = mark("Choose a key track to trigger the curve.");
type Values = [f32; POINT_START + POINTS];

fn values(state: &AppState, r: DeviceRef) -> Values {
	std::array::from_fn(|i| {
		let p = &INFO.params[i];
		state
			.param_value(r.track, r.device, p.id)
			.and_then(|v| p.clamp(v))
			.unwrap_or(p.default)
	})
}

fn cycle_ms(params: &Values, bpm: f64) -> f32 {
	if params[MODE] >= 0.5 {
		params[TIME]
	} else {
		let step = params[SYNC].round() as usize;
		(delay_sync_steps()[step].1 * 60_000.0 / bpm.max(1.0)) as f32
	}
}

#[derive(Default, Clone, Copy)]
struct Live {
	phase: Option<f32>,
	reduction: f32,
	key_db: Option<f32>,
	hits: u32,
}

fn live(ui: &Ui, state: &AppState, r: DeviceRef) -> Live {
	let Some(probe) = state.probe_for(r.device).filter(|p| p.is_active()) else {
		return Live::default();
	};
	let (meters, count) = probe.readings();
	if count < 4 {
		return Live::default();
	}
	ui.ctx().request_repaint();
	let phase = meters[2];
	Live {
		phase: (0.0..=1.0).contains(&phase).then_some(phase),
		reduction: meters[readings::GAIN_REDUCTION_DB],
		key_db: Some(meters[readings::KEY_LEVEL_DB]),
		hits: meters[3] as u32,
	}
}

// A point keeps a fixed time. The two endpoints are independent, including
// when the pointer leaves the graph during a stroke.
fn point_at(plot: Rect, pos: Pos2) -> (usize, f32) {
	let phase = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
	let gain = ((plot.bottom() - pos.y) / plot.height()).clamp(0.0, 1.0);
	(
		(phase * (POINTS - 1) as f32).round() as usize,
		(gain * 1000.0).round() * 0.1,
	)
}

#[derive(Clone, Default)]
struct Drawing {
	last: Option<(usize, f32)>,
	// Only touched points belong in the undo step, even when other
	// parameters are changing under automation during the drag.
	touched: [Option<f32>; POINTS],
}

impl Drawing {
	fn line_to(&mut self, to: (usize, f32), mut preview: impl FnMut(usize, f32)) {
		let (start, a) = self.last.unwrap_or(to);
		let (end, b) = to;
		let steps = start.abs_diff(end);
		for i in start.min(end)..=start.max(end) {
			let v = if i == end {
				b
			} else {
				a + (b - a) * (i.abs_diff(start) as f32 / steps as f32)
			};
			if self.touched[i] != Some(v) {
				self.touched[i] = Some(v);
				preview(i, v);
			}
		}
		self.last = Some(to);
	}

	fn commit(self, state: &mut AppState, r: DeviceRef) {
		let changes: Vec<_> = self
			.touched
			.iter()
			.enumerate()
			.filter_map(|(i, v)| v.map(|value| (INFO.params[POINT_START + i].id, value)))
			.collect();
		let label = tr("Volume curve");
		if state.autowrite.has_pass() {
			// A Touch pass must release every preview, even a point that
			// finished on the same value it had in the document.
			state.commit_params(r.track, r.device, &changes, label);
		} else {
			devices::commit_changes(state, r, &INFO, &changes, |_| label.to_owned());
		}
	}
}

/// The same right-click automation, MIDI learn, reset and paste as the knobs.
fn control_menu(
	state: &mut AppState,
	r: DeviceRef,
	response: &Response,
	p: &ParamInfo,
	value: f32,
	fmt: ValueFmt<'_>,
) {
	if let Some(v) = kit::control_menu(
		response,
		state,
		ParamAddress::device(r.track, r.device, p.id),
		ControlInfo {
			value,
			min: p.min,
			max: p.max,
			default: p.default,
			fmt,
			tip: None,
		},
	) {
		let value = if fmt.choices.is_some() { v.round() } else { v };
		state.commit_param(r.track, r.device, p.id, value);
	}
}

fn edit_curve(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	plot: Rect,
	params: &mut Values,
) -> Option<usize> {
	let r = cx.r;
	let id = Id::new(("volume-curve", cx.salt, r.device));
	ui.interact(plot, id, Sense::hover()).widget_info(|| {
		egui::WidgetInfo::labeled(egui::WidgetType::Other, true, tr("Volume curve"))
	});
	let mut drawing = ui
		.data_mut(|d| d.remove_temp::<Drawing>(id))
		.unwrap_or_default();
	let spacing = plot.width() / (POINTS - 1) as f32;
	let mut hover = None;
	let mut draw = false;
	for (i, p) in INFO.params[POINT_START..].iter().enumerate() {
		// Each column has a stable address so moving into a context menu
		// cannot accidentally target a neighbouring point.
		let x = plot.left() + i as f32 * spacing;
		let cell = Rect::from_center_size(
			pos2(x, plot.center().y),
			vec2(spacing, plot.height() + 12.0),
		)
		.intersect(plot.expand(6.0));
		let resp = ui
			.interact(cell, id.with(i), Sense::click_and_drag())
			.on_hover_cursor(CursorIcon::Crosshair);
		let value = params[POINT_START + i];
		resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(value), tr_str(p.name)));
		control_menu(state, r, &resp, p, value, ValueFmt::unit(p.unit));
		if resp.hovered() {
			hover = Some(i);
		}
		draw |= resp.clicked()
			|| resp.dragged_by(PointerButton::Primary)
			|| resp.drag_stopped_by(PointerButton::Primary)
			|| (resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()));
	}
	let (down, pos) = ui.input(|i| {
		(
			i.pointer.primary_down() && i.focused,
			i.pointer.interact_pos(),
		)
	});
	if draw && let Some(pos) = pos {
		let to = point_at(plot, pos);
		let mut preview = |i: usize, value| {
			let k = POINT_START + i;
			params[k] = value;
			state.preview_param(r.device, INFO.params[k].id, value);
		};
		// Press and motion can arrive together on a busy UI frame.
		if drawing.last.is_none()
			&& let Some(origin) = ui.input(|i| i.pointer.press_origin())
		{
			drawing.line_to(point_at(plot, origin), &mut preview);
		}
		drawing.line_to(to, preview);
		hover = Some(to.0);
	}
	if drawing.last.is_some() {
		if down {
			ui.data_mut(|d| d.insert_temp(id, drawing));
		} else {
			drawing.commit(state, r);
		}
	}
	hover
}

fn curve(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, area: Rect, live: Live) {
	let plot = Rect::from_min_max(area.min + vec2(39.0, 33.0), area.max - vec2(12.0, 25.0));
	let mut params = values(state, cx.r);
	let hover = edit_curve(ui, state, cx, plot, &mut params);
	if !ui.is_rect_visible(area) {
		return;
	}
	let p = ui.painter_at(area);
	kit::paint_display(&p, area);
	let legend = [
		(tr("Volume curve"), theme::MOD),
		(tr("Output"), theme::LEVEL_OUTPUT),
	];
	let show_output = params[DEPTH] < 99.99;
	let items = if show_output {
		&legend[..]
	} else {
		&legend[..1]
	};
	let x = devices::legend(&p, area.min + vec2(9.0, 13.0), items);
	let reduction = device::minus(device::format_value(-live.reduction, "dB"));
	// Keep both traces labelled in the inspector. When space runs out
	// above the graph, put reduction between the two time labels.
	let below = area.right() - x < 72.0;
	let (at, align) = if below {
		(
			pos2(area.center().x + 8.0, plot.bottom() + 14.0),
			Align2::CENTER_CENTER,
		)
	} else {
		(area.right_top() + vec2(-10.0, 13.0), Align2::RIGHT_CENTER)
	};
	let readout = p.text(
		at,
		align,
		reduction,
		theme::mono_medium(11.0),
		theme::GAIN_REDUCTION_TEXT,
	);
	if !below && readout.left() - x > 155.0 {
		p.text(
			readout.left_center() - vec2(7.0, 0.0),
			Align2::RIGHT_CENTER,
			tr("Gain reduction"),
			theme::medium(11.0),
			theme::TEXT_DIM,
		);
	}
	let x = |phase: f32| plot.left() + phase * plot.width();
	let y = |gain: f32| plot.bottom() - gain * plot.height();
	let duration = cycle_ms(&params, state.project().tempo.bpm_at(state.position()));
	for i in 0..POINTS {
		let phase = i as f32 / (POINTS - 1) as f32;
		let color = if i % 4 == 0 {
			theme::BORDER
		} else {
			kit::GRID_MAJOR
		};
		p.vline(x(phase), plot.y_range(), Stroke::new(1.0, color));
		if i == 0 || i == POINTS - 1 || (i % 4 == 0 && plot.width() > 320.0) {
			let align = if i == POINTS - 1 {
				Align2::RIGHT_CENTER
			} else {
				Align2::CENTER_CENTER
			};
			p.text(
				pos2(x(phase), plot.bottom() + 14.0),
				align,
				device::format_value(duration * phase, "ms"),
				theme::mono(10.0),
				theme::TEXT_DIM,
			);
		}
	}
	for i in 0..=4 {
		let gain = i as f32 * 0.25;
		p.hline(
			plot.x_range(),
			y(gain),
			Stroke::new(1.0, theme::BORDER_SUBTLE),
		);
		if i % 2 == 0 {
			p.text(
				pos2(plot.left() - 9.0, y(gain)),
				Align2::RIGHT_CENTER,
				format!("{}%", 25 * i),
				theme::mono(10.0),
				theme::TEXT_DIM,
			);
		}
	}

	let trace = |v: &Values| {
		(0..=256)
			.map(|k| {
				let phase = k as f32 / 256.0;
				pos2(x(phase), y(curve_gain(v, phase)))
			})
			.collect::<Vec<_>>()
	};
	let mut raw = params;
	raw[DEPTH] = 100.0;
	let line = trace(&raw);
	p.add(kit::fill_to(
		&line,
		plot.bottom(),
		theme::MOD.gamma_multiply(0.11),
	));
	if show_output {
		p.add(Shape::line(
			trace(&params),
			Stroke::new(1.5, theme::LEVEL_OUTPUT),
		));
	}
	theme::glow_line(&p, line, theme::MOD);
	if let Some(phase) = live.phase {
		devices::playheads(&p, plot, &[x(phase)], false);
		p.circle_filled(
			pos2(x(phase), y(curve_gain(&params, phase))),
			4.0,
			theme::TEXT,
		);
	}
	for (i, point) in INFO.params[POINT_START..].iter().enumerate() {
		let phase = i as f32 / (POINTS - 1) as f32;
		let value = params[POINT_START + i];
		let at = pos2(x(phase), y(value * 0.01));
		let color = if state.is_automated(&ParamAddress::device(cx.r.track, cx.r.device, point.id))
		{
			theme::AUTOMATION
		} else if state.ai_change(cx.r.device, point.id).is_some() {
			theme::ACCENT
		} else {
			theme::MOD
		};
		let radius = if hover == Some(i) {
			5.0
		} else if plot.width() < 280.0 {
			2.8
		} else {
			3.8
		};
		p.circle_filled(at, radius + 1.0, theme::DISPLAY_BG);
		p.circle_stroke(at, radius, Stroke::new(1.6, color));
		if hover == Some(i) {
			p.circle_filled(at, 2.0, theme::TEXT);
			let label = crate::i18n::decimal(format!("{} · {:.1}%", tr_str(point.name), value));
			let offset = if value > 65.0 { 20.0 } else { -20.0 };
			kit::paint_value_tag(
				&p,
				at + vec2(0.0, offset),
				Align2::CENTER_CENTER,
				&label,
				theme::TEXT,
				plot,
			);
		}
	}
}

fn row(ui: &mut Ui, rect: Rect) -> Ui {
	ui.new_child(
		UiBuilder::new()
			.max_rect(rect)
			.layout(Layout::left_to_right(Align::Center)),
	)
}

fn choice(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, index: usize, labels: &[&str]) {
	let r = cx.r;
	let p = &INFO.params[index];
	let id = Id::new(("volume-shaper", cx.salt, r.device, p.id));
	let value = devices::shown(state, r, &INFO, p.id);
	let selected = (value.round() - p.min) as usize;
	let picked = if index == MODE {
		kit::segmented(ui, id, labels, selected)
	} else {
		let width = (ui.available_width() - 4.0) / 4.0;
		kit::grid_selector(ui, id, labels, selected, 4, vec2(width, BAR))
	};
	// Bind the entire selector to one automation address.
	if let Some(resp) = (0..labels.len())
		.filter_map(|i| ui.ctx().read_response(id.with(i)))
		.reduce(|a, b| a | b)
	{
		if state.is_automated(&ParamAddress::device(r.track, r.device, p.id)) {
			ui.painter().circle_filled(
				resp.rect.right_top() + vec2(-3.0, 3.0),
				2.5,
				theme::AUTOMATION,
			);
		}
		control_menu(state, r, &resp, p, value, ValueFmt::choices(labels));
	}
	if let Some(i) = picked
		&& i != selected
	{
		state.commit_param(r.track, r.device, p.id, p.min + i as f32);
	}
}

fn header(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect) {
	let mut bar = row(ui, rect);
	choice(&mut bar, state, cx, MODE, &[tr("Beat"), tr("Sidechain")]);
	bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
		let reset = tr("Reset curve");
		let label = if ui.available_width() >= 120.0 {
			reset
		} else {
			"↺"
		};
		let resp = ui.small_button(label).on_hover_text(reset);
		resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, reset));
		if resp.clicked() {
			let points: Vec<_> = INFO.params[POINT_START..]
				.iter()
				.map(|p| (p.id, p.default))
				.collect();
			devices::commit_changes(state, cx.r, &INFO, &points, |_| reset.to_owned());
		}
	});
}

/// The compressor's source validation also excludes routing loops. The shaper
/// has no self-key fallback, so the empty choice must mean no trigger.
fn key_picker(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect) {
	let r = cx.r;
	let key = state.device(r).and_then(|d| d.sidechain);
	let current = key.map(|s| s.track);
	let pre = key.is_some_and(|s| s.pre_fader);
	let mut bar = row(ui, rect);
	bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
		let on = state.listen_mode(r.device) == Listen::Key;
		ui.add_enabled_ui(key.is_some(), |ui| {
			if kit::glyph_toggle(ui, on, kit::Glyph::Headphones, tr("Listen"), theme::SOLO)
				.on_hover_text(tr("Listen to key"))
				.clicked()
			{
				state.set_listen(r.device, if on { Listen::Off } else { Listen::Key });
			}
		});
		let name = current
			.and_then(|id| state.project().track(id))
			.map_or(tr("Key source"), |t| &t.name);
		let mut pick = None;
		let resp = egui::ComboBox::from_id_salt(("volume-key", cx.salt, r.device))
			.width(ui.available_width())
			.truncate()
			.selected_text(name)
			.show_ui(ui, |ui| {
				if ui.selectable_label(key.is_none(), tr("None")).clicked() {
					pick = Some((None, false));
				}
				for s in compressor_editor::key_sources(state.project(), r.track, r.device) {
					let resp = ui.selectable_label(current == Some(s.track), &s.name);
					resp.widget_info(|| {
						egui::WidgetInfo::selected(
							egui::WidgetType::SelectableLabel,
							true,
							current == Some(s.track),
							trf("Key from {name}", &[("name", &s.name)]),
						)
					});
					if resp.clicked() {
						pick = Some((Some(s.track), pre));
					}
				}
				if key.is_some() {
					ui.separator();
					for (tap, label) in [(false, tr("Post-fader")), (true, tr("Pre-fader"))] {
						if ui.selectable_label(tap == pre, label).clicked() {
							pick = Some((current, tap));
						}
					}
				}
			})
			.response;
		resp.widget_info(|| {
			egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr("Key source"))
		});
		if let Some((track, tap)) = pick
			&& (track != current || tap != pre)
		{
			state.apply(compressor_editor::set_key(r.track, r.device, track, tap));
		}
	});
}

fn controls(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	area: Rect,
	sidechain: bool,
	live: Live,
) {
	let mut knobs = area;
	if sidechain {
		key_picker(ui, state, cx, area.with_max_y(area.top() + BAR));
		let strip = area
			.with_min_y(area.top() + BAR + 2.0)
			.with_max_y(area.top() + BAR + KEY_METER_H);
		if state.device(cx.r).is_some_and(|d| d.sidechain.is_some()) {
			let db = live.key_db.unwrap_or(-144.0);
			let threshold = devices::shown(state, cx.r, &INFO, INFO.params[THRESHOLD].id);
			let p = ui.painter_at(strip);
			let label = format!("{} {}", tr("Trigger"), live.hits);
			let hits = p.text(
				strip.right_center(),
				Align2::RIGHT_CENTER,
				label,
				theme::mono(10.5),
				theme::TEXT_DIM,
			);
			let level = if db < -100.0 {
				"−∞ dB".to_owned()
			} else {
				device::minus(device::format_value(db, "dB"))
			};
			p.text(
				strip.left_center(),
				Align2::LEFT_CENTER,
				level,
				theme::mono(10.5),
				theme::TEXT_DIM,
			);
			let meter = strip
				.with_min_x(strip.left() + 64.0)
				.with_max_x(hits.left() - 8.0)
				.shrink2(vec2(0.0, 7.0));
			if meter.is_positive() {
				let x =
					|db: f32| meter.left() + ((db + 60.0) / 60.0).clamp(0.0, 1.0) * meter.width();
				p.rect_filled(meter, 2.0, theme::BG_WIDGET);
				p.rect_filled(meter.with_max_x(x(db)), 2.0, theme::LEVEL_OUTPUT);
				p.vline(
					x(threshold),
					meter.expand(3.0).y_range(),
					Stroke::new(1.5, theme::TEXT),
				);
			}
		} else {
			row(ui, strip)
				.add(
					egui::Label::new(
						egui::RichText::new(tr_str(KEY_HINT))
							.color(theme::WARNING)
							.small(),
					)
					.truncate(),
				)
				.on_hover_text(tr_str(KEY_HINT));
		}
		knobs.min.y = strip.bottom() + GAP;
	} else {
		let caption = area.with_max_y(area.top() + SYNC_CAPTION_H);
		ui.painter().text(
			caption.left_center(),
			Align2::LEFT_CENTER,
			tr("Sync"),
			theme::medium(11.5),
			theme::TEXT_DIM,
		);
		let grid = area
			.with_min_y(caption.bottom())
			.with_max_y(caption.bottom() + SYNC_GRID_H);
		let labels: Vec<_> = device::delay_sync_choices()[1..]
			.iter()
			.map(|s| device::short_choice(s))
			.collect();
		let labels: Vec<_> = labels.iter().map(String::as_str).collect();
		choice(&mut row(ui, grid), state, cx, SYNC, &labels);
		knobs.min.y = grid.bottom() + GAP;
	}
	let row_height = knobs.height() / if sidechain { 2.0 } else { 1.0 };
	let size = if row_height >= 118.0 && knobs.width() >= 286.0 {
		KnobSize::L
	} else if row_height >= 102.0 && knobs.width() >= 230.0 {
		KnobSize::M
	} else {
		KnobSize::S
	};
	let defs = [
		KnobDef::new("time", mark("Time"), size),
		KnobDef::new("threshold", mark("Threshold"), size).step(0.5),
		KnobDef::new("hold", mark("Hold"), size),
		KnobDef::new("shape", mark("Shape"), size).color(theme::MOD),
		KnobDef::new("depth", mark("Depth"), size).color(theme::LEVEL_OUTPUT),
		KnobDef::new("smooth", mark("Smooth"), size),
	];
	let visible = if sidechain { &defs[..] } else { &defs[3..] };
	devices::knob_grid(ui, state, cx, knobs, visible, 3);
}

fn control_height(sidechain: bool) -> f32 {
	let knob = devices::knob_height(KnobSize::S) + 4.0;
	if sidechain {
		BAR + KEY_METER_H + GAP + knob * 2.0
	} else {
		SYNC_CAPTION_H + SYNC_GRID_H + GAP + knob
	}
}

pub fn compact_height(width: f32, state: &AppState, r: DeviceRef) -> f32 {
	let sidechain = devices::shown(state, r, &INFO, "mode") >= 0.5;
	BAR + GAP + (width * 0.5).clamp(150.0, 210.0) + GAP + control_height(sidechain)
}

pub fn body(ui: &mut Ui, state: &mut AppState, cx: &BodyCx) {
	if !cx.rect.is_positive() {
		return;
	}
	let sidechain = devices::shown(state, cx.r, &INFO, "mode") >= 0.5;
	let wide = cx.rect.width() >= 640.0;
	let height = if wide {
		control_height(sidechain)
	} else {
		compact_height(cx.rect.width(), state, cx.r)
	};
	let live = live(ui, state, cx.r);
	devices::compact_scroll(ui, cx, height, |ui, area| {
		let (left, right) = if wide {
			let w = (area.width() * 0.3).clamp(244.0, 340.0);
			(
				area.with_max_x(area.right() - w - GAP),
				area.with_min_x(area.right() - w),
			)
		} else {
			let top = area.bottom() - control_height(sidechain);
			(area.with_max_y(top - GAP), area.with_min_y(top))
		};
		header(ui, state, cx, left.with_max_y(left.top() + BAR));
		let mut display = left.with_min_y(left.top() + BAR + GAP);
		if wide && display.height() >= 190.0 {
			let footer = display.with_min_y(display.bottom() - 22.0);
			row(ui, footer).add(
				egui::Label::new(
					egui::RichText::new(tr_str(HINT))
						.color(theme::TEXT_DIM)
						.font(theme::medium(11.5)),
				)
				.truncate(),
			);
			display.max.y = footer.top() - 4.0;
		}
		curve(ui, state, cx, display, live);
		controls(ui, state, cx, right, sidechain, live);
	});
	// Never leave the key soloed after hiding its controls or disconnecting it.
	if state.listen_mode(cx.r.device) == Listen::Key
		&& (devices::shown(state, cx.r, &INFO, "mode") < 0.5
			|| state.device(cx.r).is_none_or(|d| d.sidechain.is_none()))
	{
		state.set_listen(cx.r.device, Listen::Off);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Command, Device};
	use egui::{Context, Event, Modifiers, RawInput};

	fn editor() -> (AppState, DeviceRef) {
		let mut state = AppState::headless();
		let device = Device::builtin(INFO.id, INFO.name);
		let r = DeviceRef {
			track: None,
			device: device.id,
		};
		assert!(state.apply(Command::InsertDevice {
			track: None,
			device,
			index: None
		}));
		(state, r)
	}

	fn button(pos: Pos2, pressed: bool) -> Event {
		Event::PointerButton {
			pos,
			button: PointerButton::Primary,
			pressed,
			modifiers: Modifiers::NONE,
		}
	}

	fn frame(ctx: &Context, state: &mut AppState, r: DeviceRef, width: f32, events: Vec<Event>) {
		let input = RawInput {
			events,
			..RawInput::default()
		};
		ctx.run_ui(input, |ui| {
			let height = if width < 640.0 {
				compact_height(width, state, r)
			} else {
				280.0
			};
			let cx = BodyCx {
				r,
				info: &INFO,
				rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(width, height)),
				frames: &[],
				compact: width < 640.0,
				accent: theme::ACCENT,
				salt: "test",
			};
			body(ui, state, &cx);
		})
		.textures_delta
		.clear();
	}

	#[test]
	fn fast_stroke_previews_then_commits_all_crossed_points_in_one_step() {
		for width in [230.0, 980.0] {
			let ctx = Context::default();
			theme::apply(&ctx);
			let (mut state, r) = editor();
			let before = values(&state, r);
			let history = state.document().history_labels().len();
			frame(&ctx, &mut state, r, width, vec![]);
			let id = Id::new(("volume-curve", "test", r.device));
			let plot = ctx.read_response(id).unwrap().rect;
			let start = plot.left_top();
			let end = plot.right_bottom();
			frame(
				&ctx,
				&mut state,
				r,
				width,
				vec![Event::PointerMoved(start), button(start, true)],
			);
			frame(&ctx, &mut state, r, width, vec![Event::PointerMoved(end)]);
			assert_eq!(state.document().history_labels().len(), history);
			assert_eq!(values(&state, r)[POINT_START + 8], 50.0);
			frame(&ctx, &mut state, r, width, vec![button(end, false)]);
			assert_eq!(state.document().history_labels().len(), history + 1);
			let after = values(&state, r);
			for (i, &v) in after[POINT_START..].iter().enumerate() {
				assert_eq!(v, 100.0 - 6.25 * i as f32);
			}
			assert_eq!(&after[..POINT_START], &before[..POINT_START]);
			state.undo();
			assert_eq!(values(&state, r), before, "all previews released");
		}
	}

	#[test]
	fn point_menu_stays_on_the_clicked_column_without_drawing() {
		let (mut state, r) = editor();
		let ctx = Context::default();
		theme::apply(&ctx);
		let width = 270.0;
		frame(&ctx, &mut state, r, width, vec![]);
		let before = values(&state, r);
		let id = Id::new(("volume-curve", "test", r.device)).with(7usize);
		let at = ctx.read_response(id).unwrap().rect.center();
		for pressed in [true, false] {
			let click = Event::PointerButton {
				pos: at,
				button: PointerButton::Secondary,
				pressed,
				modifiers: Modifiers::NONE,
			};
			frame(
				&ctx,
				&mut state,
				r,
				width,
				vec![Event::PointerMoved(at), click],
			);
		}
		frame(
			&ctx,
			&mut state,
			r,
			width,
			vec![Event::PointerMoved(at + vec2(30.0, 10.0))],
		);
		assert!(ctx.read_response(id).unwrap().context_menu_opened());
		assert_eq!(values(&state, r), before);
	}

	#[test]
	fn backward_strokes_fill_the_gaps_and_can_reverse() {
		let mut drawing = Drawing::default();
		let plot = Rect::from_min_size(Pos2::ZERO, vec2(160.0, 100.0));
		drawing.line_to(point_at(plot, pos2(170.0, -5.0)), |_, _| {});
		drawing.line_to(point_at(plot, pos2(120.0, 110.0)), |_, _| {});
		assert_eq!(drawing.touched[14], Some(50.0));
		drawing.line_to((14, 80.0), |_, _| {});
		drawing.line_to((14, 83.0), |_, _| {});
		assert_eq!(
			&drawing.touched[11..],
			&[
				None,
				Some(0.0),
				Some(40.0),
				Some(83.0),
				Some(75.0),
				Some(100.0)
			]
		);
	}

	#[test]
	fn beat_uses_the_delay_grid_without_free_and_sidechain_uses_time() {
		let (mut state, r) = editor();
		let ctx = Context::default();
		theme::apply(&ctx);
		let width = 250.0;
		frame(&ctx, &mut state, r, width, vec![]);
		let mut params = values(&state, r);
		assert_eq!(cycle_ms(&params, 120.0), 500.0);
		for (param, cell, expected) in [
			("sync", 0_usize, 62.5),
			("sync", 11, 2000.0),
			("mode", 1, 300.0),
		] {
			let id = Id::new(("volume-shaper", "test", r.device, param)).with(cell);
			let at = ctx.read_response(id).unwrap().rect.center();
			frame(
				&ctx,
				&mut state,
				r,
				width,
				vec![Event::PointerMoved(at), button(at, true)],
			);
			frame(&ctx, &mut state, r, width, vec![button(at, false)]);
			params = values(&state, r);
			assert_eq!(cycle_ms(&params, 120.0), expected);
		}
		params[TIME] = 612.0;
		assert_eq!(cycle_ms(&params, 75.0), 612.0);
		frame(&ctx, &mut state, r, width, vec![]);
	}
}
