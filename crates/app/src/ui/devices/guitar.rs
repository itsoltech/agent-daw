//! Guitar Amp and Wah. A two-axis pad pairs Drive with Cabinet, or the pedal
//! position with Resonance. The shaded Wah band shows the available sweep.

use cadenza_core::ParamAddress;
use egui::{Align2, CursorIcon, Id, PointerButton, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::i18n::{decimal, mark, tr};
use crate::state::{AppState, device, device_display};
use crate::theme;
use crate::ui::activity;
use crate::ui::device_editor::{BodyCx, row};
use crate::ui::device_kit::{self, ControlInfo, KnobSize, ValueFmt};
use crate::ui::devices::{self, FOOTER_H, KnobDef};

const GAP: f32 = 8.0;
const MODE_H: f32 = 24.0 + GAP;
const MIX: KnobDef = KnobDef::new("mix", mark("Mix"), KnobSize::S);

// The first two controls are also the horizontal and vertical axes of the pad.
const AMP: [KnobDef; 7] = [
	KnobDef::new("drive", mark("Drive"), KnobSize::L).color(theme::BAND_COLORS[1]),
	KnobDef::new("cabinet", mark("Cabinet"), KnobSize::L).color(theme::EQ_SIDE),
	KnobDef::new("master", mark("Master"), KnobSize::L).step(0.5),
	KnobDef::new("bass", mark("Bass"), KnobSize::M).step(0.5),
	KnobDef::new("mid", mark("Mid"), KnobSize::M).step(0.5),
	KnobDef::new("treble", mark("Treble"), KnobSize::M).step(0.5),
	MIX,
];
const WAH: [KnobDef; 7] = [
	KnobDef::new("position", mark("Position"), KnobSize::L).color(theme::MOD),
	KnobDef::new("resonance", mark("Resonance"), KnobSize::L).color(theme::LEVEL_OUTPUT),
	KnobDef::new("output", mark("Output"), KnobSize::L).step(0.5),
	KnobDef::new("depth", mark("Depth"), KnobSize::M).color(theme::MOD),
	KnobDef::new("sensitivity", mark("Sensitivity"), KnobSize::M).step(0.5),
	KnobDef::new("rate", mark("Rate"), KnobSize::M),
	MIX,
];

fn compact_panel(width: f32, id: &str) -> f32 {
	(width * 0.46).clamp(112.0, 152.0) + if id == "wah" { MODE_H } else { 0.0 }
}

pub fn compact_height(width: f32, id: &str) -> f32 {
	compact_panel(width, id) + GAP + devices::small_rows_height(width, AMP.len())
}

pub fn body(ui: &mut Ui, state: &mut AppState, cx: &BodyCx) {
	let width = cx.rect.width();
	let id = cx.info.id;
	if cx.compact {
		let cols = devices::small_columns(width, AMP.len());
		let height = compact_height(width, id);
		devices::compact_scroll(ui, cx, height, |ui, rect| {
			let rect = Rect::from_center_size(rect.center(), vec2(rect.width(), height));
			let panel = rect.with_max_y(rect.top() + compact_panel(width, id));
			let knobs = rect.with_min_y(panel.bottom() + GAP);
			controls(ui, state, cx, panel, knobs, cols);
		});
		return;
	}

	// A shallow dock leaves the six controls in one row. Mix is already in the header.
	devices::compact_scroll(ui, cx, 130.0, |ui, rect| {
		let short = rect.height() < FOOTER_H + 180.0;
		let top = if short {
			rect
		} else {
			devices::footer(ui, rect, &hint(if id == "wah" { &WAH } else { &AMP }));
			rect.with_max_y(rect.bottom() - FOOTER_H - 4.0)
		};
		let area = Rect::from_center_size(top.center(), top.size().min(vec2(1060.0, 284.0)));
		let split = if short { 0.40 } else { 0.55 };
		let panel = area.with_max_x(area.left() + area.width() * split);
		let knobs = area.with_min_x(panel.right() + GAP);
		controls(ui, state, cx, panel, knobs, if short { 6 } else { 3 });
	});
}

fn controls(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	mut panel: Rect,
	grid: Rect,
	cols: usize,
) {
	let mut knobs = AMP;
	let mut sweep = 0.0;
	if cx.info.id == "wah" {
		let mode = wah_mode(ui, state, cx, panel.with_max_y(panel.top() + 24.0));
		panel.min.y += MODE_H;
		knobs = WAH;
		// Inactive parameters stay editable, including their automation and MIDI menus.
		for k in &mut knobs {
			if matches!(
				(mode, k.id),
				(0, "depth") | (0 | 2, "sensitivity") | (0 | 1, "rate")
			) {
				k.color = theme::TEXT_FAINT;
			}
		}
		if mode != 0 {
			sweep = devices::shown(state, cx.r, cx.info, "depth") * 0.01;
		}
	}
	pad(ui, state, cx, panel, &knobs, sweep);
	let count = if cx.compact {
		knobs.len()
	} else {
		knobs.len() - 1
	};
	// Keep the tone controls or modulation controls together on the second row.
	if cols == 4 {
		knobs[3..].rotate_right(1);
	}
	let cell = grid.size() / vec2(cols as f32, count.div_ceil(cols) as f32);
	for k in &mut knobs[..count] {
		if cx.compact || cell.y < devices::knob_height(KnobSize::M) + 4.0 || cell.x < 76.0 {
			k.size = KnobSize::S;
		} else if cell.y < devices::knob_height(KnobSize::L) + 4.0 || cell.x < 94.0 {
			k.size = KnobSize::M;
		}
	}
	// Centre the last row, giving longer labels like Sensitivity more room.
	for (i, row) in knobs[..count].chunks(cols).enumerate() {
		let at = grid.min + vec2(0.0, i as f32 * cell.y);
		let area = Rect::from_min_size(at, vec2(grid.width(), cell.y));
		devices::knob_grid(ui, state, cx, area, row, row.len());
	}
}

fn wah_mode(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect) -> usize {
	let r = cx.r;
	let Some(info) = cx.info.param("mode") else {
		return 0;
	};
	let labels = device::param_choices(cx.info.id, info.id).unwrap_or_default();
	let selected = devices::shown(state, r, cx.info, info.id).round() as usize;
	let id = Id::new(("wah-mode", cx.salt, r.device));
	let mut bar = row(ui, rect);
	let font = theme::medium(if rect.width() < 220.0 { 10.0 } else { 12.0 });
	let mut picked = device_kit::segmented_with(&mut bar, id, labels, selected, &[], &font);
	// One menu and MIDI learn badge for all the kit selector's hit targets.
	if let Some(resp) = (0..labels.len())
		.filter_map(|i| ui.ctx().read_response(id.with(i)))
		.reduce(|a, b| a | b)
	{
		let address = ParamAddress::device(r.track, r.device, info.id);
		activity::param(ui.painter(), state, r.device, info.id, resp.rect);
		if state.is_automated(&address) {
			ui.painter().hline(
				resp.rect.x_range(),
				resp.rect.bottom(),
				Stroke::new(1.5, theme::AUTOMATION),
			);
		}
		if let Some(value) = device_kit::control_menu(
			&resp,
			state,
			address,
			ControlInfo {
				value: selected as f32,
				min: info.min,
				max: info.max,
				default: info.default,
				fmt: ValueFmt::choices(labels),
				tip: None,
			},
		) {
			picked = Some(value.round() as usize);
		}
	}
	if let Some(i) = picked
		&& i != selected
	{
		state.commit_param(r.track, r.device, info.id, i as f32);
	}
	devices::shown(state, r, cx.info, info.id).round() as usize
}

fn hint(knobs: &[KnobDef]) -> String {
	let vertical = match knobs[1].id {
		"cabinet" => format!("{} ({} → {})", tr(knobs[1].label), tr("Open"), tr("Closed")),
		_ => tr(knobs[1].label).to_owned(),
	};
	format!(
		"{}    ↔ {}    ↕ {vertical}     ·     {} → {}",
		tr("Drag point"),
		tr(knobs[0].label),
		tr("Double-click"),
		tr("Reset"),
	)
}

fn pad(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect, knobs: &[KnobDef], sweep: f32) {
	let (x, y) = (knobs[0], knobs[1]);
	let plot = rect.shrink2(vec2(14.0, 28.0));
	let resp = ui
		.interact(
			rect,
			Id::new(("guitar-pad", cx.salt, cx.r.device)),
			Sense::click_and_drag(),
		)
		.on_hover_cursor(CursorIcon::Move);
	resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, hint(knobs)));
	if resp.dragged_by(PointerButton::Primary)
		&& let Some(at) = resp.interact_pointer_pos()
	{
		let u = ((at.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
		let v = ((plot.bottom() - at.y) / plot.height()).clamp(0.0, 1.0);
		state.preview_param(cx.r.device, x.id, 100.0 * u);
		state.preview_param(cx.r.device, y.id, 100.0 * v);
	}
	let reset = resp.double_clicked();
	if reset || resp.drag_stopped_by(PointerButton::Primary) {
		let changes = [x, y].map(|k| {
			let value = if reset {
				cx.info.param(k.id).map_or(0.0, |p| p.default)
			} else {
				devices::shown(state, cx.r, cx.info, k.id)
			};
			(k.id, value)
		});
		devices::commit_changes(state, cx.r, cx.info, &changes, |_| {
			format!("{} · {}", tr(x.label), tr(y.label))
		});
	}
	if !ui.is_rect_visible(rect) {
		return;
	}
	let p = ui.painter_at(rect);
	device_kit::paint_display(&p, rect);
	let value = |k: KnobDef| devices::shown(state, cx.r, cx.info, k.id) * 0.01;
	let (u, v) = (value(x), value(y));
	let at = plot.lerp_inside(vec2(u, 1.0 - v));
	let grid = Stroke::new(1.0, device_kit::GRID_MAJOR);
	for i in 0..=4 {
		p.hline(
			plot.x_range(),
			plot.top() + i as f32 * plot.height() / 4.0,
			grid,
		);
	}
	if cx.info.id == "wah" {
		wah_scale(&p, plot, at, sweep);
	} else {
		amp_scale(ui, &p, plot, u);
	}
	p.hline(
		plot.x_range(),
		at.y,
		Stroke::new(1.0, y.color.gamma_multiply(0.58)),
	);
	p.vline(
		at.x,
		plot.y_range(),
		Stroke::new(1.0, x.color.gamma_multiply(0.8)),
	);
	if resp.hovered() || resp.dragged() {
		p.circle_filled(at, 12.0, x.color.gamma_multiply(0.18));
	}
	p.circle_filled(at, 6.0, x.color);
	p.circle_stroke(at, 6.0, Stroke::new(1.5, theme::DISPLAY_BG));
	p.circle_filled(at, 2.0, theme::DISPLAY_BG);
	for (k, dir, val, px, align) in [
		(x, "↔", u, plot.left(), Align2::LEFT_CENTER),
		(y, "↕", v, plot.right(), Align2::RIGHT_CENTER),
	] {
		let label = tr(k.label);
		let text = if k.id == "position" && rect.width() >= 360.0 {
			let start = pedal_hz(u);
			let end = pedal_hz(u + (1.0 - u) * sweep);
			if start == end {
				format!("{dir} {label}  {start}")
			} else {
				format!("{dir} {label}  {start} → {end}")
			}
		} else if rect.width() >= 280.0 {
			format!("{dir} {label}  {}", device::format_value(val * 100.0, "%"))
		} else {
			format!("{dir} {label}")
		};
		p.text(
			pos2(px, rect.top() + 13.0),
			align,
			text,
			theme::medium(11.0),
			k.color,
		);
	}
	if cx.compact {
		resp.on_hover_text(hint(knobs));
	}
}

// The Wah processor maps equal pedal steps to equal pitch intervals.
fn pedal_hz(position: f32) -> String {
	decimal(device_display::short_hz(350.0 * (3.0 * position).exp2()))
}

fn wah_scale(p: &egui::Painter, plot: Rect, at: egui::Pos2, sweep: f32) {
	let grid = Stroke::new(1.0, device_kit::GRID_MAJOR);
	let baseline = plot.bottom() + 16.0;
	// Three octaves from heel to toe. Depth uses only the remaining travel.
	for i in 0..=3 {
		let px = plot.left() + plot.width() * i as f32 / 3.0;
		p.vline(px, plot.y_range(), grid);
		if plot.width() < 200.0 && (1..=2).contains(&i) {
			continue;
		}
		let align = match i {
			0 => Align2::LEFT_CENTER,
			3 => Align2::RIGHT_CENTER,
			_ => Align2::CENTER_CENTER,
		};
		p.text(
			pos2(px, baseline),
			align,
			pedal_hz(i as f32 / 3.0),
			theme::mono(10.0),
			theme::TEXT_FAINT,
		);
	}
	let end = at.x + (plot.right() - at.x) * sweep;
	p.rect_filled(
		Rect::from_x_y_ranges(at.x..=end, plot.y_range()),
		0.0,
		theme::MOD.gamma_multiply(0.10),
	);
	if end - at.x > 1.0 {
		p.vline(
			end,
			plot.y_range(),
			Stroke::new(1.0, theme::MOD.gamma_multiply(0.6)),
		);
		theme::glow_line(p, vec![at, pos2(end, at.y)], theme::MOD);
	}
}

fn amp_scale(ui: &Ui, p: &egui::Painter, plot: Rect, drive: f32) {
	let grid = Stroke::new(1.0, device_kit::GRID_MAJOR);
	let baseline = plot.bottom() + 16.0;
	// Approximate drive regions for an input peaking around −18 dBFS.
	let edges = [0.0, 0.225, 0.425, 0.675, 1.0];
	for (i, name) in [tr("Clean"), tr("Edge"), tr("Crunch"), tr("Lead")]
		.into_iter()
		.enumerate()
	{
		let left = plot.left() + edges[i] * plot.width();
		let right = plot.left() + edges[i + 1] * plot.width();
		let active = drive >= edges[i] && (drive < edges[i + 1] || i == 3);
		let band = Rect::from_x_y_ranges(left..=right, plot.y_range());
		p.rect_filled(
			band,
			0.0,
			theme::BAND_COLORS[1].gamma_multiply(if active { 0.13 } else { 0.025 }),
		);
		p.vline(left, plot.y_range(), grid);
		let font = theme::medium(11.0);
		let text = crate::ui::mixer::elide(ui, name, &font, band.width() - 3.0);
		p.text(
			pos2(band.center().x, baseline),
			Align2::CENTER_CENTER,
			text,
			font,
			if active {
				theme::BAND_COLORS[1]
			} else {
				theme::TEXT_DIM
			},
		);
	}
}
