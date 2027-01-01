//! The Pitch Correct editor body: the live pitch display (the last 4 s of the sung pitch
//! faint, the corrected pitch in the accent, over semitone rows where the key and scale
//! notes are lit and the target note glows), the readout of the note now, the key strip
//! (click a note to make it the key; lit = in the scale), the scale grid, and Retune /
//! Humanize / Amount and timbre controls. The quick styles preserve the song key. Logic
//! lives in [`crate::state::pitch_correct_editor`].

use std::sync::{Arc, Mutex};

use cadenza_dsp::effects::pitch_correct::{PitchCorrect, VOCAL_STYLES, vocal_style};
use cadenza_dsp::readings;
use egui::{
	Align2, Color32, CornerRadius, Id, Rect, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, pos2,
	vec2,
};

use crate::i18n::{mark, tr, tr_str};
use crate::state::AppState;
use crate::state::pitch_correct_editor::{
	self as pc, AMOUNT, HUMANIZE, KEY, KEY_NAMES, PcValues, PitchPoint, PitchTrace, REFERENCE,
	RETUNE, SCALE, SCALE_LABELS, TRANSPOSE,
};
use crate::state::selection::DeviceRef;
use crate::theme;
use crate::ui::device_editor::BodyCx;
use crate::ui::device_kit::{self, KnobSize};
use crate::ui::devices::{self, FOOTER_H, KnobDef};

/// The design's natural width; wider docks centre it.
pub const NATURAL_WIDTH: f32 = 1500.0;
const SCALE_W: f32 = 390.0;
const KNOBS_W: f32 = 350.0;
const GAP: f32 = 12.0;
const READOUT_H: f32 = 26.0;
const KEYS_H: f32 = 40.0;
const SCALE_CELL: egui::Vec2 = vec2(124.0, 24.0);
const SCALE_COLS: usize = 3;
const LABEL_W: f32 = 34.0;
/// Range easing per frame.
const EASE: f32 = 0.12;

struct PcView {
	trace: PitchTrace,
	synthetic: bool,
}

type Shared = Arc<Mutex<PcView>>;

fn view_id(salt: &str, r: DeviceRef) -> Id {
	Id::new(("pitch-correct-editor", salt, r.device))
}

fn view(ctx: &egui::Context, id: Id) -> Shared {
	ctx.data_mut(|d| {
		d.get_temp_mut_or_insert_with(id, || {
			Arc::new(Mutex::new(PcView {
				trace: PitchTrace::default(),
				synthetic: false,
			}))
		})
		.clone()
	})
}

fn lock(view: &Shared) -> std::sync::MutexGuard<'_, PcView> {
	view.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows `points` as if the probe had delivered them (screenshots): times relative to
/// the newest point.
pub fn set_display(ctx: &egui::Context, salt: &str, r: DeviceRef, points: &[PitchPoint]) {
	let v = view(ctx, view_id(salt, r));
	let mut v = lock(&v);
	v.trace = PitchTrace::default();
	for p in points {
		v.trace.push(*p);
	}
	v.trace.range = None;
	v.synthetic = true;
}

fn values(state: &AppState, r: DeviceRef) -> PcValues {
	PcValues::from_fn(|p| {
		state
			.param_value(r.track, r.device, p.id)
			.unwrap_or(p.default)
	})
}

pub fn pitch_correct_body(ui: &mut Ui, state: &mut AppState, cx: &BodyCx) {
	let shared = view(ui.ctx(), view_id(cx.salt, cx.r));
	let mut v = lock(&shared);
	listen(ui, state, cx, &mut v);
	if cx.compact || cx.rect.width() < 920.0 || cx.rect.height() < 218.0 {
		let height = compact_height(cx.rect.width());
		devices::compact_scroll(ui, cx, height, |ui, rect| {
			compact(ui, state, cx, &mut v, rect);
		});
	} else {
		dock(ui, state, cx, &mut v);
	}
}

/// Samples the device's readings once per frame while it is probed and audio passes.
fn listen(ui: &Ui, state: &AppState, cx: &BodyCx, v: &mut PcView) {
	if v.synthetic || cx.frames.is_empty() {
		return;
	}
	let Some(probe) = state.probe_for(cx.r.device) else {
		return;
	};
	let read = |i| probe.reading(i).unwrap_or(-1.0);
	v.trace.push(PitchPoint::from_readings(
		ui.input(|i| i.time),
		read(readings::PITCH_DETECTED),
		read(readings::PITCH_OUTPUT),
		read(readings::PITCH_TARGET),
	));
	ui.ctx().request_repaint();
}

// --- Pitch display ---------------------------------------------------------------------

fn pitch_display(ui: &mut Ui, cx: &BodyCx, values: &PcValues, v: &mut PcView, rect: Rect) {
	let id = Id::new(("pitch-correct-display", cx.salt, cx.r.device));
	ui.interact(rect, id, Sense::hover());
	if !ui.is_rect_visible(rect) {
		return;
	}
	let (lo, hi) = v.trace.ease_range(if v.synthetic { 1.0 } else { EASE });
	let p = ui.painter_at(rect);
	p.rect_filled(
		rect,
		CornerRadius::same(theme::RADIUS_MD),
		theme::DISPLAY_BG,
	);
	let plot = Rect::from_min_max(pos2(rect.left() + LABEL_W, rect.top()), rect.max);
	let row_h = plot.height() / (hi - lo).max(1.0);
	let y_of = |pitch: f32| plot.bottom() - (pitch - lo) / (hi - lo).max(1.0) * plot.height();
	let target = v.trace.current().and_then(|c| c.target);
	let font = theme::mono(9.5);
	for n in lo.ceil() as i32..=hi.floor() as i32 {
		let pitch = n as f32;
		let pc = n.rem_euclid(12) as u8;
		let row = Rect::from_x_y_ranges(plot.x_range(), y_of(pitch + 0.5)..=y_of(pitch - 0.5));
		let lit = values.in_scale(pc);
		let fill = if target.is_some_and(|t| t.round() as i32 == n) {
			theme::ACCENT.gamma_multiply(0.22)
		} else if lit && pc == values.key && values.scale != 0 {
			Color32::from_white_alpha(14)
		} else if lit {
			Color32::from_white_alpha(7)
		} else {
			Color32::TRANSPARENT
		};
		p.rect_filled(row, 0.0, fill);
		if pc == 0 {
			p.hline(
				plot.x_range(),
				row.bottom(),
				Stroke::new(1.0, theme::BORDER_SUBTLE),
			);
		}
		let y = row.center().y;
		// In the inspector leave room for octave and root labels even when a
		// full semitone ladder would overlap. Avoid half-clipped boundary labels.
		let distance_to_root = (pc.abs_diff(values.key)).min(12 - pc.abs_diff(values.key));
		let octave = pc == 0 && distance_to_root as f32 * row_h >= 11.0;
		let show = if row_h >= 11.0 {
			lit
		} else {
			pc == values.key || octave
		};
		if show && y >= rect.top() + 6.0 && y <= rect.bottom() - 6.0 {
			p.text(
				pos2(rect.left() + 4.0, row.center().y),
				Align2::LEFT_CENTER,
				crate::state::poly_synth_editor::note_name(n.clamp(0, 127) as u8),
				font.clone(),
				if pc == values.key {
					theme::TEXT
				} else {
					theme::TEXT_FAINT
				},
			);
		}
	}
	let Some(now) = v.trace.points.back().map(|p| p.time) else {
		hint(&p, plot);
		return;
	};
	if !v.trace.heard() {
		hint(&p, plot);
		return;
	}
	let x_of = |t: f64| plot.right() - ((now - t) / pc::TRACE_SECONDS) as f32 * plot.width();
	let line = |pick: fn(&PitchPoint) -> Option<f32>, stroke: Stroke| {
		let mut run: Vec<egui::Pos2> = Vec::new();
		let mut shapes = Vec::new();
		for point in &v.trace.points {
			match pick(point) {
				Some(pitch) if (lo..=hi).contains(&pitch) => {
					run.push(pos2(x_of(point.time), y_of(pitch)))
				}
				_ => {
					if run.len() > 1 {
						shapes.push(Shape::line(std::mem::take(&mut run), stroke));
					}
					run.clear();
				}
			}
		}
		if run.len() > 1 {
			shapes.push(Shape::line(run, stroke));
		}
		shapes
	};
	p.extend(line(|p| p.detected, Stroke::new(1.2, theme::TEXT_FAINT)));
	let accent = if cx.accent == theme::DEFAULT_TRACK {
		theme::ACCENT_TEXT
	} else {
		cx.accent
	};
	p.extend(line(|p| p.output, Stroke::new(2.0, accent)));
	devices::legend(
		&p,
		pos2(plot.left() + 8.0, plot.top() + 10.0),
		&[(tr("Sung"), theme::TEXT_FAINT), (tr("Corrected"), accent)],
	);
}

fn hint(p: &egui::Painter, plot: Rect) {
	p.text(
		plot.center(),
		Align2::CENTER_CENTER,
		if plot.width() < 300.0 {
			tr("Play or monitor a solo voice")
		} else {
			tr("Play or monitor a solo voice to see the pitch")
		},
		theme::medium(12.0),
		theme::TEXT_FAINT,
	);
}

// --- Readout, key strip, scale grid -----------------------------------------------------

fn readout(ui: &Ui, v: &PcView, rect: Rect) {
	let p = ui.painter_at(rect);
	let mut x = rect.left();
	let mut put = |text: String, color: Color32, font: egui::FontId| {
		let r = p.text(
			pos2(x, rect.center().y),
			Align2::LEFT_CENTER,
			text,
			font,
			color,
		);
		x = r.right() + 14.0;
	};
	match v.trace.current() {
		Some(now) => {
			put(
				pc::pitch_text(now.detected.unwrap_or_default()),
				theme::TEXT_DIM,
				theme::mono_medium(13.0),
			);
			if let Some(t) = now.target {
				put(
					format!(
						"\u{2192} {}",
						crate::state::poly_synth_editor::note_name(
							t.round().clamp(0.0, 127.0) as u8
						)
					),
					theme::TEXT,
					theme::mono_medium(13.0),
				);
			}
			if let Some(c) = pc::correction_cents(now) {
				put(
					format!("{} c", crate::i18n::num(c.round() as f64, 0)),
					theme::TEXT_FAINT,
					theme::mono(11.5),
				);
			}
		}
		None => put(
			tr("Pitch").to_owned(),
			theme::TEXT_FAINT,
			theme::semibold(10.5),
		),
	}
}

fn style_picker(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, values: &PcValues, compact: bool) {
	let current = values.style();
	let mut clicked = None;
	if compact {
		egui::ComboBox::from_id_salt(("vocal-style", cx.salt, cx.r.device))
			.width(110.0)
			.selected_text(current.map_or(tr("Custom"), |i| VOCAL_STYLES[i]))
			.show_ui(ui, |ui| {
				for (i, name) in VOCAL_STYLES.iter().enumerate() {
					if ui.selectable_label(Some(i) == current, *name).clicked() {
						clicked = Some(i);
					}
				}
			});
	} else {
		ui.label(
			egui::RichText::new(tr("Style"))
				.font(theme::medium(12.0))
				.color(theme::TEXT_DIM),
		);
		clicked = device_kit::segmented_with(
			ui,
			Id::new(("vocal-style", cx.salt, cx.r.device)),
			&VOCAL_STYLES,
			current.unwrap_or(usize::MAX),
			&[],
			&theme::medium(12.0),
		);
	}
	if clicked != current
		&& let Some(i) = clicked
		&& let Some(settings) = vocal_style(VOCAL_STYLES[i])
	{
		state.commit_params(cx.r.track, cx.r.device, &settings, "Change vocal style");
	}
}

fn mode_picker(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, values: &PcValues) {
	let recording = state.is_recording();
	let mode = device_kit::segmented_with(
		ui,
		Id::new(("tune-mode", cx.salt, cx.r.device)),
		&[mark("Studio"), mark("Live")],
		usize::from(values.live),
		&[!recording; 2],
		&theme::medium(12.0),
	);
	if let Some(i) = mode
		&& i != usize::from(values.live)
	{
		state.commit_param(cx.r.track, cx.r.device, pc::LIVE, i as f32);
	}
	let rate = state
		.probe_for(cx.r.device)
		.map(|p| p.sample_rate() as f32)
		.filter(|r| *r >= 8000.0)
		.unwrap_or(48_000.0);
	let frames = if values.live {
		PitchCorrect::live_latency_for(rate)
	} else {
		PitchCorrect::latency_for(rate)
	};
	let ms = crate::i18n::decimal(format!("{:.1} ms", frames as f32 * 1000.0 / rate));
	ui.label(egui::RichText::new(ms).font(theme::mono(11.5)).color(theme::TEXT_DIM))
		.on_hover_text(if recording {
			tr("Stop recording before switching modes")
		} else {
			tr("Effect latency only. Live tracks voices from 80 Hz. Use Studio for lower voices and final mixing.")
		});
}

fn toolbar(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	values: &PcValues,
	rect: Rect,
	compact: bool,
) {
	let line = Rect::from_min_size(rect.min, vec2(rect.width(), READOUT_H));
	let row = |ui: &mut Ui, r| {
		ui.new_child(
			UiBuilder::new()
				.max_rect(r)
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		)
	};
	let mut bar = row(ui, line);
	style_picker(&mut bar, state, cx, values, compact);
	let right = Rect::from_min_max(pos2(bar.next_widget_position().x, line.top()), line.max);
	let midi = midi_menu(ui, state, cx, values, right);
	if compact {
		bar = row(ui, line.translate(vec2(0.0, READOUT_H + 4.0)));
	} else {
		bar.separator();
	}
	mode_picker(&mut bar, state, cx, values);
	let end = if compact { line.right() } else { midi };
	if end - bar.next_widget_position().x > 92.0
		&& let Some(clip) = cx.r.track.and_then(|t| state.note_editor_target(t))
		&& bar
			.button(tr("Edit notes"))
			.on_hover_text(tr(
				"Open the selected take for manual pitch and timing edits",
			))
			.clicked()
	{
		state.open_note_editor(clip);
	}
}

/// The MIDI input menu at the right end of `rect` (the melody track whose held notes are
/// the targets, and how they are used); returns its left edge.
fn midi_menu(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, values: &PcValues, rect: Rect) -> f32 {
	let source = state
		.project()
		.device(cx.r.track, cx.r.device)
		.and_then(|d| d.midi_input);
	let tracks: Vec<(cadenza_core::TrackId, String)> = state
		.project()
		.tracks
		.iter()
		.filter(|t| t.kind == cadenza_model::TrackKind::Instrument)
		.map(|t| (t.id, t.name.clone()))
		.collect();
	let name = source
		.and_then(|s| tracks.iter().find(|(id, _)| *id == s))
		.map_or_else(|| tr("none").to_owned(), |(_, n)| n.clone());
	let mut child = ui.new_child(
		UiBuilder::new()
			.max_rect(rect)
			.layout(egui::Layout::right_to_left(egui::Align::Center)),
	);
	let label = crate::i18n::trf("MIDI: {track}", &[("track", &name)]);
	let label = crate::ui::mixer::elide(
		ui,
		&label,
		&theme::medium(12.0),
		(rect.width() - 20.0).clamp(50.0, 164.0),
	);
	let response = child
		.menu_button(label, |ui| {
			ui.label(tr("Target notes from the melody track"));
			if ui
				.selectable_label(source.is_none(), tr("No MIDI input"))
				.clicked()
			{
				state.set_midi_input(cx.r, None);
				ui.close();
			}
			for (id, track) in &tracks {
				if ui
					.selectable_label(source == Some(*id), track.as_str())
					.clicked()
				{
					state.set_midi_input(cx.r, Some(*id));
					ui.close();
				}
			}
			if tracks.is_empty() {
				ui.label(tr("Add an instrument track with the melody's MIDI first"));
			}
			ui.separator();
			for (i, mode) in pc::MIDI_MODES.iter().enumerate() {
				if ui
					.selectable_label(values.midi == i as u8, tr_str(mode))
					.clicked()
				{
					state.commit_param(cx.r.track, cx.r.device, pc::MIDI, i as f32);
					ui.close();
				}
			}
		})
		.response
		.on_hover_text(tr(
			"Tune each sung note to the note a melody track holds (in the singer's octave)",
		));
	response.rect.left()
}

/// One octave of notes: click = key; lit = in the scale, the key outlined.
fn key_strip(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, values: &PcValues, rect: Rect) {
	let w = rect.width() / 12.0;
	for (i, name) in KEY_NAMES.iter().enumerate() {
		let cell = Rect::from_min_size(rect.min + vec2(i as f32 * w, 0.0), vec2(w, rect.height()))
			.shrink(1.0);
		let id = Id::new(("pitch-correct-key", cx.salt, cx.r.device, i));
		let resp = ui
			.interact(cell, id, Sense::click())
			.on_hover_text(tr("Click to make this note the key"));
		resp.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::WidgetType::SelectableLabel,
				true,
				i == values.key as usize,
				format!("{} {name}", tr("Key")),
			)
		});
		let black = matches!(i, 1 | 3 | 6 | 8 | 10);
		let lit = values.in_scale(i as u8);
		let is_key = i == values.key as usize;
		let fill = match (lit, black) {
			(true, _) if is_key && values.scale != 0 => cx.accent.gamma_multiply(0.55),
			(true, false) => theme::BG_RAISED,
			(true, true) => theme::BG_HOVER,
			(false, _) => theme::BG_DEEP,
		};
		let p = ui.painter();
		p.rect(
			cell,
			CornerRadius::same(theme::RADIUS),
			if resp.hovered() {
				fill.gamma_multiply(1.3)
			} else {
				fill
			},
			Stroke::new(
				1.0,
				if is_key {
					cx.accent
				} else {
					theme::BORDER_SUBTLE
				},
			),
			StrokeKind::Inside,
		);
		p.text(
			cell.center(),
			Align2::CENTER_CENTER,
			*name,
			theme::mono_medium(11.0),
			if lit { theme::TEXT } else { theme::TEXT_FAINT },
		);
		if resp.clicked() && !is_key {
			state.commit_param(cx.r.track, cx.r.device, KEY, i as f32);
		}
	}
}

fn scale_grid(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, values: &PcValues, rect: Rect) {
	let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
	let cols = ((rect.width() / SCALE_CELL.x).floor() as usize).clamp(2, SCALE_COLS);
	let cell = vec2((rect.width() - 4.0) / cols as f32, SCALE_CELL.y);
	let id = Id::new(("pitch-correct-scale", cx.salt, cx.r.device));
	if let Some(i) =
		device_kit::grid_selector(&mut child, id, &SCALE_LABELS, values.scale, cols, cell)
		&& i != values.scale
	{
		state.commit_param(cx.r.track, cx.r.device, SCALE, i as f32);
	}
}

fn scale_grid_height(width: f32) -> f32 {
	let cols = ((width / SCALE_CELL.x).floor() as usize).clamp(2, SCALE_COLS);
	SCALE_LABELS.len().div_ceil(cols) as f32 * SCALE_CELL.y + 4.0
}

fn caption(ui: &Ui, at: egui::Pos2, text: &str) {
	ui.painter().text(
		at,
		Align2::LEFT_BOTTOM,
		tr_str(text),
		theme::semibold(10.5),
		theme::TEXT_FAINT,
	);
}

// --- Dock --------------------------------------------------------------------------------

const KNOBS: [KnobDef; 7] = [
	KnobDef::new(RETUNE, mark("Retune"), KnobSize::M),
	KnobDef::new(HUMANIZE, mark("Humanize"), KnobSize::M),
	KnobDef::new(AMOUNT, mark("Amount"), KnobSize::M),
	KnobDef::new(pc::TOLERANCE, mark("Tolerance"), KnobSize::S).step(1.0),
	KnobDef::new(pc::FORMANT, mark("Formant"), KnobSize::S).step(0.1),
	KnobDef::new(TRANSPOSE, mark("Transpose"), KnobSize::S).step(1.0),
	KnobDef::new(REFERENCE, mark("Reference"), KnobSize::S).step(1.0),
];

fn key_and_scale(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	values: &PcValues,
	rect: Rect,
) -> f32 {
	let y = rect.top() + 14.0;
	caption(ui, pos2(rect.left(), y), mark("KEY"));
	let summary = format!(
		"{} · A4 {}",
		values.scale_text(),
		pc::reference_text(values.reference)
	);
	ui.painter().text(
		pos2(rect.right(), y),
		Align2::RIGHT_BOTTOM,
		crate::ui::mixer::elide(ui, &summary, &theme::medium(11.5), rect.width() - 40.0),
		theme::medium(11.5),
		theme::TEXT_DIM,
	);
	let keys = Rect::from_min_size(pos2(rect.left(), y + 3.0), vec2(rect.width(), KEYS_H));
	key_strip(ui, state, cx, values, keys);
	let y = keys.bottom() + 19.0;
	caption(ui, pos2(rect.left(), y), mark("SCALE"));
	let grid = Rect::from_min_size(
		pos2(rect.left(), y + 3.0),
		vec2(rect.width(), scale_grid_height(rect.width())),
	);
	scale_grid(ui, state, cx, values, grid);
	grid.bottom()
}

fn dock(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, v: &mut PcView) {
	let values = values(state, cx.r);
	let body = cx.rect;
	let width = body.width().min(NATURAL_WIDTH);
	let content = Rect::from_center_size(body.center(), vec2(width, body.height()));
	let footer = body.height() >= 218.0 + FOOTER_H + 4.0;
	let bottom = if footer {
		content.bottom() - FOOTER_H - 4.0
	} else {
		content.bottom()
	};
	toolbar(ui, state, cx, &values, content, false);
	let top = content.top() + READOUT_H + 10.0;
	let knobs_w = KNOBS_W.min(width * 0.308);
	let knobs = Rect::from_min_max(
		pos2(content.right() - knobs_w, top),
		pos2(content.right(), bottom),
	);
	let side = Rect::from_min_max(
		pos2(knobs.left() - GAP - SCALE_W, top),
		pos2(knobs.left() - GAP, bottom),
	);
	let display = Rect::from_min_max(pos2(content.left(), top), pos2(side.left() - GAP, bottom));
	readout(
		ui,
		v,
		Rect::from_min_size(display.min, vec2(display.width(), READOUT_H)),
	);
	pitch_display(
		ui,
		cx,
		&values,
		v,
		Rect::from_min_max(display.min + vec2(0.0, READOUT_H), display.max),
	);
	key_and_scale(ui, state, cx, &values, side);
	let top_h = devices::knob_height(KnobSize::M);
	let small_h = devices::knob_height(KnobSize::S);
	let y0 = knobs.top() + ((knobs.height() - top_h - small_h) * 0.5).max(0.0);
	devices::knob_grid(
		ui,
		state,
		cx,
		Rect::from_min_size(pos2(knobs.left(), y0), vec2(knobs.width(), top_h)),
		&KNOBS[..3],
		3,
	);
	devices::knob_grid(
		ui,
		state,
		cx,
		Rect::from_min_size(pos2(knobs.left(), y0 + top_h), vec2(knobs.width(), small_h)),
		&KNOBS[3..],
		4,
	);
	if footer {
		devices::footer(
			ui,
			body,
			if values.live {
				tr(
					"Live tracks a single voice from 80 Hz. Use headphones for input monitoring. Switch to Studio for lower voices.",
				)
			} else {
				tr(
					"Choose a key and scale. Set Retune to 0 ms for hard tuning or raise Tolerance to keep small pitch variations.",
				)
			},
		);
	}
}

// --- Compact -----------------------------------------------------------------------------

const DISPLAY_COMPACT_H: f32 = 110.0;
const COMPACT_TOOLBAR_H: f32 = 2.0 * (READOUT_H + 4.0);

pub fn compact_height(width: f32) -> f32 {
	COMPACT_TOOLBAR_H
		+ READOUT_H
		+ DISPLAY_COMPACT_H
		+ 8.0 + 17.0
		+ KEYS_H
		+ 22.0 + scale_grid_height(width)
		+ 8.0 + devices::small_rows_height(width, KNOBS.len())
		+ 4.0
}

fn compact(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, v: &mut PcView, rect: Rect) {
	let values = values(state, cx.r);
	let w = rect.width();
	toolbar(ui, state, cx, &values, rect, true);
	let read = Rect::from_min_size(rect.min + vec2(0.0, COMPACT_TOOLBAR_H), vec2(w, READOUT_H));
	readout(ui, v, read);
	let display = Rect::from_min_size(pos2(rect.left(), read.bottom()), vec2(w, DISPLAY_COMPACT_H));
	pitch_display(ui, cx, &values, v, display);
	let side = Rect::from_min_max(pos2(rect.left(), display.bottom() + 8.0), rect.max);
	let bottom = key_and_scale(ui, state, cx, &values, side);
	let knobs = KNOBS.map(|k| k.sized(KnobSize::S));
	let k = Rect::from_min_size(
		pos2(rect.left(), bottom + 8.0),
		vec2(w, devices::small_rows_height(w, knobs.len())),
	);
	devices::knob_grid(
		ui,
		state,
		cx,
		k,
		&knobs,
		devices::small_columns(w, knobs.len()),
	);
}
