//! The Poly Synth editor body (design `17 Instruments`, 17a), laid out left to right as
//! the signal flows: OSC 1 + OSC 2 + NOISE (wave cards, osc 2 semitones / cents dragged
//! ⇕, unison, phase, drift, pitch envelope, mono / legato) → FILTER (five modes, 12 / 24 dB,
//! one response node: ⇔ cutoff, ⇕ resonance, wheel = env amount, dashed = env peak) → AMP and
//! FILTER ENVELOPE (kit ADSR editors) → OUTPUT (trigger-aligned scope of the probe,
//! velocity / glide / gain), over an on-screen keyboard (A–K on the computer keyboard
//! while the editor has the focus, Z / X octave). The sections wrap into two rows when
//! space is tight and stack below 600 px. Each envelope has A / D / S / R
//! knobs under its picture (one row, 2 × 2 when narrow), so every stage carries the
//! control menu, automation and the modulation ring. Compact (inspector): wave cards,
//! the filter display, both envelopes small with their stage knobs, and S knobs. The
//! editor state lives in [`crate::state::poly_synth_editor`].

use crate::i18n::{tr, trf};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use egui::{
	Align, Align2, Color32, CornerRadius, CursorIcon, Id, Layout, Pos2, Rect, Sense, Shape, Stroke,
	StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use crate::state::AppState;
use crate::state::device_display::{self, AdsrStage, DbRange, VoicePos};
use crate::state::poly_synth_editor::{
	self as ps, CUTOFF, DRIFT, ENV_AMOUNT, Env, FILTER_MODE, FILTER_MODES, GAIN, GLIDE, KEY_TRACK,
	LEGATO, MONO, NOISE, NodeStart, OSC_MIX, OSC2_CENTS, OSC2_SEMI, PHASE_SPREAD, PITCH_DECAY,
	PITCH_ENV, RESONANCE, SLOPE, UNISON, UNISON_DETUNE, UNISON_WIDTH, VEL_SENS, WAVE_NAMES,
	WAVE_PARAMS,
};
use crate::state::selection::DeviceRef;
use crate::theme;
use crate::ui::device_editor::BodyCx;
use crate::ui::device_kit::{
	self, ControlInfo, FreqDisplay, FreqEvent, FreqNode, KnobSize, ReadoutLook, ReadoutState,
	ValueFmt, Wave,
};
pub use crate::ui::devices::keyboard::SynthKeys;
use crate::ui::devices::{self, KnobDef, keyboard};
use crate::ui::widgets::Gesture;

const GAP: f32 = 8.0;
const TITLE_H: f32 = 22.0;
/// Below this width the sections stack vertically (responsive rule 5).
pub const STACK_BELOW: f32 = 650.0;
/// Minimum width of one row before adding the optional wavetable column.
const ROW_MIN: f32 = 1100.0;
const OSC_MIN_W: f32 = 448.0;
const OSC_KNOBS_W: f32 = 8.0 * 56.0;
/// Two wave rows, tuning readouts and a row of S knobs below the voice switches.
const OSC_MIN_H: f32 = 218.0;
/// Below this width the knobs shrink and the arrows narrow.
const SMALL_BELOW: f32 = 1150.0;
/// Scope: the probe's output, every `DECIMATE`th sample (25 ms on 300 points at 48 kHz).
const DECIMATE: usize = 4;
const SCOPE_KEEP: usize = 2048;
const LIVE_FOR: f64 = 0.3;
const SILENCE: f32 = 1e-5;
const WHEEL_REST: f64 = 0.5;

const VIOLET: Color32 = theme::BAND_COLORS[6];
const VIOLET_LIGHT: Color32 = Color32::from_rgb(0xc3, 0xb8, 0xff);
const AMP_GREEN: Color32 = theme::PLAYING;
const SCOPE_GREEN: Color32 = theme::BAND_COLORS[3];
const SCOPE_LIGHT: Color32 = Color32::from_rgb(0xa6, 0xf0, 0xa3);
const ARROW: Color32 = Color32::from_rgb(0x3c, 0x3f, 0x46);

fn env_color(env: Env) -> Color32 {
	match env {
		Env::Amp => AMP_GREEN,
		Env::Filter => VIOLET,
	}
}

fn wave(i: usize) -> Option<Wave> {
	[Wave::Sine, Wave::Saw, Wave::Square, Wave::Triangle]
		.get(i)
		.copied()
}

// --- View state (egui memory) --------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct WheelEdit {
	param: &'static str,
	start: f32,
	notches: f32,
	value: f32,
	last: f64,
}

#[derive(Default)]
struct SynthView {
	scope: VecDeque<f32>,
	decimate: usize,
	heard: f64,
	/// Test frames: the scope stays live without a probe.
	synthetic: bool,
	node: Option<NodeStart>,
	tune: Option<(&'static str, f32, f32)>,
	wheel: Option<WheelEdit>,
	/// A wavetable picture drag: (osc, start position, travel).
	position: Option<(usize, f32, f32)>,
	/// Both oscillators share a single embedded table, including after undo.
	custom: ps::CustomTableCache,
}

type Shared = Arc<Mutex<SynthView>>;

fn view_id(salt: &str, r: DeviceRef) -> Id {
	Id::new(("poly-synth-editor", salt, r.device))
}

fn view(ctx: &egui::Context, id: Id) -> Shared {
	ctx.data_mut(|d| {
		d.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(SynthView::default())))
			.clone()
	})
}

fn lock(view: &Shared) -> std::sync::MutexGuard<'_, SynthView> {
	view.lock().unwrap_or_else(|e| e.into_inner())
}

/// Feeds the scope as if the probe had heard `samples` (mono, at the probe's rate):
/// screenshots and tests.
pub fn set_scope(ctx: &egui::Context, salt: &str, r: DeviceRef, samples: &[f32]) {
	let v = view(ctx, view_id(salt, r));
	let mut v = lock(&v);
	v.scope = samples.iter().step_by(DECIMATE).copied().collect();
	while v.scope.len() > SCOPE_KEEP {
		v.scope.pop_front();
	}
	v.synthetic = true;
}

fn listen(cx: &BodyCx, state: &AppState, v: &mut SynthView, now: f64) {
	if state.probe_for(cx.r.device).is_none() || cx.frames.is_empty() {
		return;
	}
	if !cx
		.frames
		.iter()
		.any(|f| f.output.iter().any(|s| s.abs() > SILENCE))
	{
		return;
	}
	v.heard = now;
	v.synthetic = false;
	for f in cx.frames {
		v.decimate = (v.decimate + 1) % DECIMATE;
		if v.decimate != 0 {
			continue;
		}
		if v.scope.len() == SCOPE_KEEP {
			v.scope.pop_front();
		}
		v.scope.push_back((f.output[0] + f.output[1]) * 0.5);
	}
}

fn value(state: &AppState, cx: &BodyCx, id: &str) -> f32 {
	devices::shown(state, cx.r, cx.info, id)
}

// --- Body ------------------------------------------------------------------------------

/// The body; `keys` is the dock's keyboard state (`None`: the inspector's compact form).
pub fn poly_synth_body(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	keys: Option<&mut SynthKeys>,
) {
	let shared = view(ui.ctx(), view_id(cx.salt, cx.r));
	let mut v = lock(&shared);
	let now = ui.input(|i| i.time);
	listen(cx, state, &mut v, now);
	finish_wheel(ui, state, cx, &mut v);
	match keys {
		None => {
			let height = compact_height(cx.rect.width(), wavetable_oscs(state, cx).len());
			devices::compact_scroll(ui, cx, height, |ui, rect| {
				compact(ui, state, cx, &mut v, rect);
			});
		}
		Some(keys) => {
			keys.begin(ui, state, cx.r);
			dock(ui, state, cx, &mut v, keys, now);
		}
	}
}

fn dock(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	keys: &mut SynthKeys,
	now: f64,
) {
	let rect = cx.rect;
	let kb = Rect::from_min_max(
		pos2(rect.left(), rect.bottom() - keyboard::KEYS_H),
		rect.max,
	);
	let top = Rect::from_min_max(rect.min, pos2(rect.right(), kb.top() - 6.0));
	// The processor's voices when the editor's probe runs (playback, MIDI input,
	// previews), else the keys the editor holds.
	let live = state.live_voices(cx.r.device);
	let voices = if live.voices.is_empty() {
		keys.voices(now)
	} else {
		live.envelope_dots()
	};
	if !live.is_idle() {
		ui.ctx().request_repaint();
	}
	let wavetable = !wavetable_oscs(state, cx).is_empty();
	let side_w = if wavetable {
		wavetable_column_for(rect.width()) + 14.0
	} else {
		0.0
	};
	if rect.width() < STACK_BELOW {
		let mut inner = ui.new_child(
			UiBuilder::new()
				.max_rect(top)
				.layout(Layout::top_down(Align::Min)),
		);
		egui::ScrollArea::vertical()
			.id_salt(("poly-synth-stack", cx.salt, cx.r.device))
			.auto_shrink([false, false])
			.show(&mut inner, |ui| {
				let w = ui.available_width();
				let (area, _) = ui.allocate_exact_size(
					vec2(w, stacked_height(wavetable, w - 4.0)),
					Sense::hover(),
				);
				stacked(ui, state, cx, v, &voices, area, now);
			});
	} else if rect.width() < ROW_MIN + side_w {
		let mut inner = ui.new_child(
			UiBuilder::new()
				.max_rect(top)
				.layout(Layout::top_down(Align::Min)),
		);
		egui::ScrollArea::vertical()
			.id_salt(("poly-synth-wrap", cx.salt, cx.r.device))
			.auto_shrink([false, false])
			.show(&mut inner, |ui| {
				let w = ui.available_width();
				let min = WRAP_ROW_MIN + if wavetable { WT_H + GAP } else { 0.0 };
				let row_h = top.height().max(min);
				let second_h = wrap_second_h(w - 4.0, row_h);
				let (area, _) =
					ui.allocate_exact_size(vec2(w, row_h + second_h + 18.0), Sense::hover());
				wrapped(ui, state, cx, v, &voices, area, row_h, now);
			});
	} else {
		// In a shallow dock the second row of ADSR knobs must scroll above the keyboard.
		let height = top.height().max(OSC_MIN_H);
		let [_, _, _, env_w, _] = row_widths(top.width(), side_w);
		let needed =
			height.max(TITLE_H + 2.0 * GAP + ENV_DISPLAY_MIN + env_knobs_h(env_col(env_w)));
		let body = BodyCx { rect: top, ..*cx };
		devices::compact_scroll(ui, &body, needed, |ui, area| {
			let main = area.with_max_y(area.top() + height);
			row(ui, state, cx, v, &voices, main, now);
		});
	}
	ui.painter().hline(
		(rect.left() - 8.0)..=(rect.right() + 8.0),
		kb.top(),
		Stroke::new(1.0, theme::BORDER_SUBTLE),
	);
	keyboard::keyboard_row(ui, state, cx, keys, kb, now);
}

/// Reserve room for two columns of ADSR knobs and three output knobs even when
/// a wavetable opens beside the oscillators.
fn row_widths(width: f32, side_w: f32) -> [f32; 5] {
	let arrow = if width - side_w < SMALL_BELOW {
		18.0
	} else {
		28.0
	};
	let osc = (width * 0.25).clamp(OSC_MIN_W, 480.0) + side_w;
	let rest = width - osc - 3.0 * arrow;
	let env = (rest * 0.43).max(252.0);
	let out = (rest * 0.24).max(168.0);
	[osc, arrow, rest - env - out, env, out]
}

/// The sections left to right with → between them.
fn row(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	voices: &[VoicePos],
	area: Rect,
	now: f64,
) {
	let side_w = if wavetable_oscs(state, cx).is_empty() {
		0.0
	} else {
		wavetable_column_for(area.width()) + 14.0
	};
	let [osc_w, arrow, filter_w, env_w, out_w] = row_widths(area.width(), side_w);
	let small = out_w < 3.0 * (KnobSize::M.diameter() + 8.0);
	let knob = KnobSize::S;
	let display_h = (area.height() - TITLE_H - 2.0 * GAP - devices::knob_height(knob)).max(80.0);
	let mut x = area.left();
	let mut next = |w: f32| {
		let r = Rect::from_min_size(pos2(x, area.top()), vec2(w, area.height()));
		x += w;
		r
	};
	let osc = next(osc_w);
	let a1 = next(arrow);
	let filter = next(filter_w);
	let a2 = next(arrow);
	let env_h = TITLE_H + 2.0 * GAP + ENV_DISPLAY_MIN + env_knobs_h(env_col(env_w));
	let env = next(env_w).with_max_y(area.top() + area.height().max(env_h));
	let a3 = next(arrow);
	let out = next(out_w);
	for a in [a1, a2, a3] {
		arrow_at(
			ui,
			pos2(a.center().x, area.top() + TITLE_H + GAP + display_h * 0.5),
		);
	}
	osc_section(ui, state, cx, v, osc, side_w);
	filter_section(ui, state, cx, v, filter, display_h, knob);
	envelopes(ui, state, cx, env, display_h, voices);
	let knob = output_knob(small, area.height(), display_h);
	output_section(ui, state, cx, v, out, display_h * 0.7, knob, now);
}

fn arrow_at(ui: &Ui, center: Pos2) {
	ui.painter().text(
		center,
		Align2::CENTER_CENTER,
		"\u{2192}",
		egui::FontId::proportional(18.0),
		ARROW,
	);
}

/// AMP and FILTER ENVELOPE side by side in `rect`.
#[allow(clippy::too_many_arguments)]
fn envelopes(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	rect: Rect,
	display_h: f32,
	voices: &[VoicePos],
) {
	let col = env_col(rect.width());
	let gap = rect.width() - 2.0 * col;
	for (i, e) in Env::ALL.into_iter().enumerate() {
		let r = Rect::from_min_size(
			pos2(rect.left() + i as f32 * (col + gap), rect.top()),
			vec2(col, rect.height()),
		);
		env_section(ui, state, cx, e, r, display_h, voices);
	}
}

fn output_knob(small: bool, height: f32, display_h: f32) -> KnobSize {
	if small || height - TITLE_H - display_h * 0.7 < devices::knob_height(KnobSize::M) + 2.0 * GAP {
		KnobSize::S
	} else {
		KnobSize::M
	}
}

/// Rows never get shorter than this when the sections wrap.
const WRAP_ROW_MIN: f32 = 240.0;
const WRAP_ARROW: f32 = 18.0;
/// The share of the wrapped second row the envelopes take (OUTPUT gets the rest).
const WRAP_ENV_SHARE: f32 = 0.62;
const WRAP_ENV_DISPLAY_MIN: f32 = 90.0;

/// The wrapped second row (envelopes → OUTPUT) in `width`: `row_h`, taller when the
/// envelopes' knobs wrap 2 × 2.
fn wrap_second_h(width: f32, row_h: f32) -> f32 {
	let col = env_col((width - WRAP_ARROW) * WRAP_ENV_SHARE);
	row_h.max(TITLE_H + GAP + WRAP_ENV_DISPLAY_MIN + GAP + env_knobs_h(col))
}

/// Mid-width docks: OSC → FILTER on one row, the envelopes → OUTPUT on the next (scrolls).
#[allow(clippy::too_many_arguments)]
fn wrapped(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	voices: &[VoicePos],
	area: Rect,
	row_h: f32,
	now: f64,
) {
	let area = area.shrink2(vec2(2.0, 0.0));
	let arrow = WRAP_ARROW;
	let knob = KnobSize::S;
	let display_h = (row_h - TITLE_H - 2.0 * GAP - devices::knob_height(knob)).max(80.0);
	let first = Rect::from_min_size(area.min, vec2(area.width(), row_h));
	let second = Rect::from_min_size(
		pos2(area.left(), first.bottom() + 18.0),
		vec2(area.width(), wrap_second_h(area.width(), row_h)),
	);
	ui.painter().hline(
		second.x_range(),
		second.top() - 9.0,
		Stroke::new(1.0, theme::BORDER_SUBTLE),
	);
	let osc_w = ((area.width() - arrow) * 0.48).clamp(OSC_MIN_W, 540.0);
	let osc = first.with_max_x(first.left() + osc_w);
	let filter = first.with_min_x(osc.right() + arrow);
	arrow_at(
		ui,
		pos2(
			osc.right() + arrow * 0.5,
			first.top() + TITLE_H + GAP + display_h * 0.5,
		),
	);
	osc_section(ui, state, cx, v, osc, 0.0);
	filter_section(ui, state, cx, v, filter, display_h, knob);
	let env = second.with_max_x(second.left() + (area.width() - arrow) * WRAP_ENV_SHARE);
	let out = second.with_min_x(env.right() + arrow);
	arrow_at(
		ui,
		pos2(
			env.right() + arrow * 0.5,
			second.top() + TITLE_H + GAP + display_h * 0.5,
		),
	);
	envelopes(ui, state, cx, env, display_h, voices);
	output_section(
		ui,
		state,
		cx,
		v,
		out,
		display_h * 0.7,
		output_knob(true, row_h, display_h),
		now,
	);
}

const STACK_FILTER_DISPLAY: f32 = 150.0;
const STACK_ENV_DISPLAY: f32 = 110.0;
const STACK_SCOPE: f32 = 96.0;

/// The sections' heights stacked in `width` (the envelopes' knobs wrap 2 × 2 when narrow).
fn stack_heights(wavetable: bool, width: f32) -> [f32; 4] {
	let knob = devices::knob_height(KnobSize::S);
	[
		OSC_MIN_H
			+ if width < OSC_KNOBS_W { knob + GAP } else { 0.0 }
			+ if wavetable { WT_H + GAP } else { 0.0 },
		TITLE_H + GAP + STACK_FILTER_DISPLAY + GAP + knob,
		TITLE_H + GAP + STACK_ENV_DISPLAY + GAP + env_knobs_h(env_col(width)),
		TITLE_H + GAP + STACK_SCOPE + GAP + knob,
	]
}

fn stacked_height(wavetable: bool, width: f32) -> f32 {
	stack_heights(wavetable, width).iter().sum::<f32>() + 3.0 * 18.0 + 8.0
}

/// Narrow docks: OSC / FILTER / AMP + FILTER ENVELOPE / OUTPUT stacked (scrolls).
fn stacked(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	voices: &[VoicePos],
	area: Rect,
	now: f64,
) {
	let wavetable = !wavetable_oscs(state, cx).is_empty();
	let area = area.shrink2(vec2(2.0, 0.0));
	let [osc_h, filter_h, env_h, out_h] = stack_heights(wavetable, area.width());
	let mut y = area.top();
	let mut next = |h: f32| {
		let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), h));
		y += h + 18.0;
		r
	};
	let osc = next(osc_h);
	let filter = next(filter_h);
	let env = next(env_h);
	let out = next(out_h);
	for r in [filter, env, out] {
		ui.painter().hline(
			r.x_range(),
			r.top() - 9.0,
			Stroke::new(1.0, theme::BORDER_SUBTLE),
		);
	}
	osc_section(ui, state, cx, v, osc, 0.0);
	filter_section(ui, state, cx, v, filter, STACK_FILTER_DISPLAY, KnobSize::S);
	envelopes(ui, state, cx, env, STACK_ENV_DISPLAY, voices);
	output_section(ui, state, cx, v, out, STACK_SCOPE, KnobSize::S, now);
}

fn title(ui: &Ui, rect: Rect, text: &str) -> Rect {
	ui.painter().text(
		pos2(rect.left(), rect.top() + TITLE_H * 0.5),
		Align2::LEFT_CENTER,
		text,
		theme::semibold(10.5),
		theme::TEXT_FAINT,
	)
}

fn knob_cells(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect, knobs: &[KnobDef]) {
	devices::knob_grid(ui, state, cx, rect, knobs, knobs.len());
}

// --- OSC ------------------------------------------------------------------------------

const OSC_NAME_W: f32 = 40.0;
const READOUT_W: f32 = 58.0;
const TUNING_H: f32 = 24.0;

/// A long localized oscillator name must leave room for all five wave cards.
fn osc_label(ui: &Ui, row: Rect, osc: usize) {
	let font = theme::semibold(11.5);
	let label = trf("Osc {n}", &[("n", &(osc + 1))]);
	let text = ui
		.painter()
		.layout_no_wrap(label, font.clone(), theme::TEXT);
	let text = if text.size().x > OSC_NAME_W - 3.0 {
		ui.painter()
			.layout_no_wrap(format!("OSC {}", osc + 1), font, theme::TEXT)
	} else {
		text
	};
	ui.painter().galley(
		row.left_center() - vec2(0.0, text.size().y * 0.5),
		text,
		theme::TEXT,
	);
}

fn voice_switches(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, head: Rect) {
	let mut bar = ui.new_child(
		UiBuilder::new()
			.max_rect(head)
			.layout(Layout::right_to_left(Align::Center)),
	);
	bar.spacing_mut().item_spacing.x = 6.0;
	// Keep legato editable in poly mode, including its MIDI and automation menu.
	for (param, label) in [(LEGATO, tr("Legato")), (MONO, tr("Mono"))] {
		device_kit::param_toggle(&mut bar, state, cx.r, param, label, VIOLET_LIGHT);
	}
}

fn oscillator_knobs() -> [KnobDef; 8] {
	let s = KnobSize::S;
	[
		KnobDef::new(OSC_MIX, tr("Osc mix"), s),
		KnobDef::new(UNISON, tr("Unison"), s).step(1.0),
		KnobDef::new(UNISON_DETUNE, tr("Detune"), s),
		KnobDef::new(UNISON_WIDTH, tr("Width"), s),
		KnobDef::new(PHASE_SPREAD, tr("Phase"), s),
		KnobDef::new(DRIFT, tr("Drift"), s),
		KnobDef::new("variation", tr("Variation"), s),
		KnobDef::new(NOISE, tr("Noise"), s),
	]
}

fn pitch_knobs() -> [KnobDef; 2] {
	[
		KnobDef::new(PITCH_ENV, tr("Pitch env"), KnobSize::S).step(1.0),
		KnobDef::new(PITCH_DECAY, tr("Pitch decay"), KnobSize::S),
	]
}

fn osc_section(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	side_w: f32,
) {
	let tables = wavetable_oscs(state, cx);
	// Wide docks put the wavetable panels in a column right of the cards.
	let rect = if side_w > 0.0 {
		let split = rect.right() - side_w;
		let column = rect.with_min_x(split + 14.0);
		wavetable_column_panels(ui, state, cx, v, column, &tables);
		rect.with_max_x(split)
	} else {
		rect
	};
	title(ui, rect, "OSC 1 + OSC 2 + NOISE");
	voice_switches(ui, state, cx, rect.with_max_y(rect.top() + TITLE_H));
	let knob_h = devices::knob_height(KnobSize::S);
	let (cols, height) = if rect.width() < OSC_KNOBS_W {
		(4, knob_h * 2.0 + GAP)
	} else {
		(8, knob_h)
	};
	let knobs = rect.with_min_y(rect.bottom() - height);
	let mut upper = Rect::from_min_max(
		pos2(rect.left(), rect.top() + TITLE_H + GAP),
		pos2(rect.right(), knobs.top() - GAP),
	);
	if !tables.is_empty() && side_w == 0.0 {
		let strip = upper.with_min_y(upper.bottom() - WT_H);
		wavetable_strip(ui, state, cx, v, strip, &tables);
		upper.max.y = strip.top() - GAP;
	}
	// The pitch envelope affects both oscillators. Give it a shared column
	// beside the wave cards and keep the tuning fields directly below osc 2.
	let pitch_w = (upper.width() * 0.36).clamp(144.0, 164.0);
	let pitch = upper.with_min_x(upper.right() - pitch_w);
	let waves = upper.with_max_x(pitch.left() - GAP);
	let gap = 4.0;
	let row_h = ((waves.height() - TUNING_H) * 0.5 - gap).min(48.0);
	for (osc, param) in WAVE_PARAMS.into_iter().enumerate() {
		let row = Rect::from_min_size(
			pos2(waves.left(), waves.top() + osc as f32 * (row_h + gap)),
			vec2(waves.width(), row_h),
		);
		osc_label(ui, row, osc);
		let step = (row.width() - OSC_NAME_W + gap) / WAVE_NAMES.len() as f32;
		let selected = ps::wave_index(value(state, cx, param));
		for w in 0..WAVE_NAMES.len() {
			let card = Rect::from_min_size(
				pos2(row.left() + OSC_NAME_W + w as f32 * step, row.top()),
				vec2(step - gap, row_h),
			);
			wave_card(
				ui,
				state,
				cx,
				card,
				osc,
				w,
				w == selected,
				card.width() >= 36.0 && row_h >= 32.0,
			);
		}
	}
	let y = waves.top() + 2.0 * (row_h + gap);
	for (i, (id, label)) in [(OSC2_SEMI, tr("Semi")), (OSC2_CENTS, tr("Cents"))]
		.into_iter()
		.enumerate()
	{
		let right = waves.left() + waves.width() * (i + 1) as f32 * 0.5;
		let r = Rect::from_min_size(pos2(right - READOUT_W, y), vec2(READOUT_W, TUNING_H));
		ui.painter().text(
			r.left_center() - vec2(gap, 0.0),
			Align2::RIGHT_CENTER,
			crate::ui::mixer::elide(
				ui,
				label,
				&theme::medium(10.5),
				waves.width() * 0.5 - READOUT_W - gap,
			),
			theme::medium(10.5),
			theme::TEXT_FAINT,
		);
		tune_readout(ui, state, cx, v, r, id);
	}
	let pitch = pitch.with_max_y(y + TUNING_H);
	knob_cells(ui, state, cx, pitch, &pitch_knobs());
	devices::knob_grid(ui, state, cx, knobs, &oscillator_knobs(), cols);
}

#[allow(clippy::too_many_arguments)]
fn wave_card(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	rect: Rect,
	osc: usize,
	w: usize,
	selected: bool,
	caption: bool,
) {
	let name = crate::i18n::tr_str(WAVE_NAMES[w]);
	let label = trf("Osc {n} {name}", &[("n", &(osc + 1)), ("name", &name)]);
	let resp = ui
		.interact(
			rect,
			Id::new(("poly-synth-wave", cx.salt, cx.r.device, osc, w)),
			Sense::click(),
		)
		.on_hover_cursor(CursorIcon::PointingHand);
	resp.widget_info(|| {
		egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, &label)
	});
	let param = WAVE_PARAMS[osc];
	if resp.clicked() && !selected {
		state.commit_param(cx.r.track, cx.r.device, param, w as f32);
	}
	resp.context_menu(|ui| {
		if ui.button(tr("Copy to other osc")).clicked() {
			let (other, wave) = ps::copy_wave(osc, value(state, cx, param));
			state.commit_param(cx.r.track, cx.r.device, other, wave);
			ui.close();
		}
	});
	let resp = resp.on_hover_text(trf(
		"{name} (right-click: copy to the other osc)",
		&[("name", &name)],
	));
	if !ui.is_rect_visible(rect) {
		return;
	}
	let ai = state.ai_change(cx.r.device, param).is_some() && selected;
	let p = ui.painter();
	let (fill, ring, width) = if selected {
		(
			theme::BG_HOVER,
			if ai { theme::ACCENT } else { VIOLET },
			1.5,
		)
	} else if resp.hovered() {
		(theme::BG_WIDGET, theme::BORDER_STRONG, 1.0)
	} else {
		(theme::BG_RAISED, theme::BORDER, 1.0)
	};
	p.rect(
		rect,
		CornerRadius::same(5),
		fill,
		Stroke::new(width, ring),
		StrokeKind::Inside,
	);
	let ink = if selected {
		VIOLET_LIGHT
	} else {
		theme::TEXT_FAINT
	};
	let pic_h = rect.height() - if caption { 21.0 } else { 10.0 };
	let pic = Rect::from_min_size(
		pos2(rect.left() + 5.0, rect.top() + 5.0),
		vec2(rect.width() - 10.0, pic_h),
	);
	match wave(w) {
		Some(shape) => device_kit::paint_wave(&p.with_clip_rect(rect), pic, shape, ink),
		None => paint_wavetable_icon(&p.with_clip_rect(rect), pic, ink),
	}
	if caption {
		// Long names ("Wavetable") shrink to fit the card.
		let full = p.layout_no_wrap(name.to_owned(), theme::medium(10.0), theme::TEXT);
		let size = (10.0 * (rect.width() - 4.0) / full.size().x.max(1.0)).clamp(7.5, 10.0);
		p.text(
			pos2(rect.center().x, rect.bottom() - 8.0),
			Align2::CENTER_CENTER,
			crate::ui::mixer::elide(ui, name, &theme::medium(size), rect.width() - 3.0),
			theme::medium(size),
			if selected {
				theme::TEXT
			} else {
				theme::TEXT_FAINT
			},
		);
	}
}

/// Osc 2 semitones / cents: a boxed readout dragged ⇕ (Shift fine on cents), click to
/// type, right-click for the control menu.
fn tune_readout(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	id: &'static str,
) {
	let Some(info) = cx.info.param(id) else {
		return;
	};
	let r = cx.r;
	let current = value(state, cx, id);
	let base = Id::new(("poly-synth-tune", cx.salt, r.device, id));
	let shown = if v.tune.is_some_and(|(p, _, _)| p == id) {
		ReadoutState::Active
	} else if state.ai_change(r.device, id).is_some() {
		ReadoutState::Ai
	} else {
		ReadoutState::Rest
	};
	let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
	let (typed, resp) = device_kit::readout(
		&mut child,
		base,
		current,
		info.min,
		info.max,
		ValueFmt::unit(info.unit),
		ReadoutLook::Boxed,
		rect.size(),
		shown,
	);
	if let Some(t) = typed {
		state.commit_param(r.track, r.device, id, t);
	}
	let menu = device_kit::control_menu(
		&resp,
		state,
		cadenza_core::ParamAddress::device(r.track, r.device, id),
		ControlInfo {
			value: current,
			min: info.min,
			max: info.max,
			default: info.default,
			fmt: ValueFmt::unit(info.unit),
			tip: Some(info.description),
		},
	);
	if let Some(m) = menu {
		state.commit_param(r.track, r.device, id, m);
	}
	let drag = ui
		.interact(rect, base.with("drag"), Sense::drag())
		.on_hover_cursor(CursorIcon::ResizeVertical);
	let fine = ui.input(|i| i.modifiers.shift);
	let to = |start: f32, dy: f32| {
		if id == OSC2_SEMI {
			ps::drag_semitones(start, dy)
		} else {
			ps::drag_cents(start, dy, fine)
		}
	};
	if drag.drag_started() {
		v.tune = Some((id, current, 0.0));
	}
	if drag.dragged()
		&& let Some((_, start, dy)) = v.tune.as_mut().filter(|(p, _, _)| *p == id)
	{
		*dy += drag.drag_delta().y;
		state.preview_param(r.device, id, to(*start, *dy));
	}
	if drag.drag_stopped()
		&& let Some((_, start, dy)) = v.tune.take().filter(|(p, _, _)| *p == id)
	{
		let name = info.name;
		devices::commit_changes(state, r, cx.info, &[(id, to(start, dy))], |_| {
			name.to_owned()
		});
	}
}

// --- Filter ---------------------------------------------------------------------------

fn finish_wheel(ui: &Ui, state: &mut AppState, cx: &BodyCx, v: &mut SynthView) {
	let Some(w) = v.wheel else {
		return;
	};
	let idle = ui.input(|i| i.time) - w.last;
	if idle >= WHEEL_REST {
		v.wheel = None;
		let name = cx.info.param(w.param).map_or(w.param, |p| p.name);
		devices::commit_changes(state, cx.r, cx.info, &[(w.param, w.value)], |_| {
			name.to_owned()
		});
	} else {
		ui.ctx()
			.request_repaint_after(std::time::Duration::from_secs_f64(WHEEL_REST - idle));
	}
}

fn finish_wheel_now(state: &mut AppState, cx: &BodyCx, v: &mut SynthView) {
	if let Some(w) = v.wheel.take() {
		let name = cx.info.param(w.param).map_or(w.param, |p| p.name);
		devices::commit_changes(state, cx.r, cx.info, &[(w.param, w.value)], |_| {
			name.to_owned()
		});
	}
}

fn wheel_env(ui: &Ui, state: &mut AppState, cx: &BodyCx, v: &mut SynthView, notches: f32) {
	let now = ui.input(|i| i.time);
	let start = value(state, cx, ENV_AMOUNT);
	if v.wheel.is_some_and(|w| w.param != ENV_AMOUNT) {
		finish_wheel_now(state, cx, v);
	}
	let w = v.wheel.get_or_insert(WheelEdit {
		param: ENV_AMOUNT,
		start,
		notches: 0.0,
		value: start,
		last: now,
	});
	w.notches += notches;
	w.last = now;
	w.value = ps::wheel_env(w.start, w.notches);
	state.preview_param(cx.r.device, ENV_AMOUNT, w.value);
	ui.ctx()
		.request_repaint_after(std::time::Duration::from_secs_f64(WHEEL_REST));
}

/// One control menu for each discrete parameter, including all its individual
/// segments. Reset and paste only ever write whole indices.
fn choice_menu(
	ui: &Ui,
	state: &mut AppState,
	cx: &BodyCx,
	param: &'static str,
	resp: &egui::Response,
) {
	let Some(info) = cx.info.param(param) else {
		return;
	};
	let r = cx.r;
	let address = cadenza_core::ParamAddress::device(r.track, r.device, param);
	crate::ui::activity::param(ui.painter(), state, r.device, param, resp.rect);
	if state.is_automated(&address) {
		ui.painter().hline(
			resp.rect.x_range(),
			resp.rect.bottom(),
			Stroke::new(1.5, theme::AUTOMATION),
		);
	}
	let current = value(state, cx, param).round();
	let fmt = crate::state::device::param_choices(cx.info.id, param)
		.map_or(ValueFmt::unit(info.unit), ValueFmt::choices);
	let menu = device_kit::control_menu(
		resp,
		state,
		address,
		ControlInfo {
			value: current,
			min: info.min,
			max: info.max,
			default: info.default,
			fmt,
			tip: matches!(param, FILTER_MODE | SLOPE).then_some(info.description),
		},
	);
	if let Some(to) = menu {
		state.commit_param(r.track, r.device, param, to.round());
	}
}

/// Use the same picker in the dock and inspector. The menu gets a separate
/// popup ID from right-click automation, even on a narrow panel.
fn choice_picker(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	rect: Rect,
	param: &'static str,
	label: &str,
	name: &str,
) -> egui::Response {
	let id = Id::new(("poly-synth-choice", cx.salt, cx.r.device, param));
	let resp = ui
		.interact(rect, id, Sense::click())
		.on_hover_cursor(CursorIcon::PointingHand);
	resp.widget_info(|| {
		egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), label)
	});
	let p = ui.painter();
	p.rect(
		rect,
		CornerRadius::same(4),
		if resp.hovered() {
			theme::BG_WIDGET
		} else {
			theme::BG_RAISED
		},
		Stroke::new(1.0, theme::BORDER),
		StrokeKind::Inside,
	);
	p.text(
		pos2(rect.left() + 7.0, rect.center().y),
		Align2::LEFT_CENTER,
		crate::ui::mixer::elide(ui, name, &theme::medium(10.5), rect.width() - 24.0),
		theme::medium(10.5),
		theme::TEXT,
	);
	p.text(
		pos2(rect.right() - 7.0, rect.center().y),
		Align2::RIGHT_CENTER,
		"\u{25be}",
		theme::medium(10.0),
		theme::TEXT_FAINT,
	);
	choice_menu(ui, state, cx, param, &resp);
	resp
}

fn filter_header(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, rect: Rect) {
	let mut bar = ui.new_child(
		UiBuilder::new()
			.max_rect(rect.with_max_y(rect.top() + TITLE_H))
			.layout(Layout::right_to_left(Align::Center)),
	);
	bar.spacing_mut().item_spacing.x = 6.0;
	let slope = if rect.width() >= 215.0 {
		["12 dB", "24 dB"]
	} else {
		["12", "24"]
	};
	let id = Id::new(("poly-synth-slope", cx.salt, cx.r.device));
	let selected = usize::from(value(state, cx, SLOPE) >= 0.5);
	if let Some(i) = device_kit::segmented(&mut bar, id, &slope, selected)
		&& i != selected
	{
		state.commit_param(cx.r.track, cx.r.device, SLOPE, i as f32);
	}
	if let Some(resp) = (0..slope.len())
		.filter_map(|i| ui.ctx().read_response(id.with(i)))
		.reduce(|a, b| a | b)
	{
		choice_menu(ui, state, cx, SLOPE, &resp);
	}

	let selected = ps::filter_mode(value(state, cx, FILTER_MODE));
	let (picker, _) =
		bar.allocate_exact_size(vec2(bar.available_width().min(112.0), 20.0), Sense::hover());
	if bar.available_width() >= 60.0 {
		title(ui, rect, tr("FILTER"));
	}
	let resp = choice_picker(
		&mut bar,
		state,
		cx,
		picker,
		FILTER_MODE,
		tr("Filter Mode"),
		tr(FILTER_MODES[selected]),
	);
	egui::Popup::menu(&resp)
		.id(resp.id.with("modes"))
		.show(|ui| {
			ui.set_min_width(picker.width());
			for (i, label) in FILTER_MODES.iter().enumerate() {
				if ui.selectable_label(i == selected, tr(label)).clicked() {
					if i != selected {
						state.commit_param(cx.r.track, cx.r.device, FILTER_MODE, i as f32);
					}
					ui.close();
				}
			}
		});
}

/// The filter response with its node; `caption` adds the gesture hint at the bottom.
fn filter_display(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	caption: bool,
) {
	let r = cx.r;
	let cutoff = value(state, cx, CUTOFF);
	let res = value(state, cx, RESONANCE);
	let slope = value(state, cx, SLOPE) >= 0.5;
	let env = value(state, cx, ENV_AMOUNT);
	let mode = ps::filter_mode(value(state, cx, FILTER_MODE));
	let response = |f: f32| ps::mode_response_db(mode, cutoff, res, slope, f);
	let node_db = response(cutoff);
	let ai = [CUTOFF, RESONANCE, ENV_AMOUNT, FILTER_MODE, SLOPE]
		.iter()
		.any(|p| state.ai_change(r.device, p).is_some());
	let nodes = [FreqNode {
		label: "F",
		freq: cutoff,
		db: node_db,
		color: VIOLET,
		dormant: false,
		x_only: false,
		ai,
		dynamic: None,
	}];
	let range = DbRange::FILTER;
	let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
	let mut display = FreqDisplay::new(
		Id::new(("poly-synth-filter", cx.salt, r.device)),
		rect.size(),
	)
	.range(range)
	.sum(&response, VIOLET_LIGHT)
	.sum_fill(0.12)
	.nodes(&nodes);
	if cx.salt != crate::ui::device_editor::DOCK {
		display = display.small_nodes();
	}
	let out = display.show(&mut child);
	for e in out.events {
		match e {
			FreqEvent::Move {
				freq, db, commit, ..
			} => {
				let start = *v.node.get_or_insert(NodeStart {
					resonance: res,
					db: node_db,
				});
				let changes = ps::node_drag(start, freq, db);
				if commit {
					v.node = None;
					devices::commit_changes(state, r, cx.info, &changes, |ids| {
						if ids.len() == 2 {
							"Filter cutoff and resonance".to_owned()
						} else if ids == [CUTOFF] {
							"Filter cutoff".to_owned()
						} else {
							"Filter resonance".to_owned()
						}
					});
				} else {
					for (id, x) in changes {
						state.preview_param(r.device, id, x);
					}
				}
			}
			FreqEvent::Reset { .. } => {
				v.node = None;
				devices::commit_changes(state, r, cx.info, &ps::reset_node(), |_| {
					"Reset filter".to_owned()
				});
			}
			FreqEvent::Wheel { notches, .. } => wheel_env(ui, state, cx, v, notches),
			_ => {}
		}
	}
	if out.dragging.is_none() && !ui.input(|i| i.pointer.any_down()) {
		v.node = None;
	}
	out.response.on_hover_text_at_pointer(tr(
		"Drag the node: \u{21d4} cutoff, \u{21d5} resonance (Shift fine) \u{b7} wheel over it: \
		 env amount \u{b7} double-click resets",
	));
	if !ui.is_rect_visible(rect) {
		return;
	}
	// The same mapping as the display's plot (no piano strip).
	let plot = rect.shrink(1.0);
	let x_of = |f: f32| plot.left() + device_display::freq_to_x(f, plot.width());
	let y_of = |db: f32| plot.top() + device_display::db_to_y(db, range, plot.height());
	let p = ui.painter().with_clip_rect(plot);
	if env.abs() >= 0.5 {
		let peak = ps::env_peak_cutoff(cutoff, env);
		let n = 120;
		let pts: Vec<Pos2> = (0..=n)
			.map(|i| {
				let f = 20.0 * 1000f32.powf(i as f32 / n as f32);
				pos2(
					x_of(f),
					y_of(
						ps::mode_response_db(mode, peak, res, slope, f)
							.clamp(range.min - 6.0, range.max + 6.0),
					),
				)
			})
			.collect();
		p.extend(Shape::dashed_line(
			&pts,
			Stroke::new(1.25, VIOLET.gamma_multiply(0.6)),
			4.0,
			4.0,
		));
	}
	let node = pos2(
		x_of(cutoff),
		y_of(node_db.clamp(range.min, range.max)).clamp(plot.top() + 10.0, plot.bottom() - 10.0),
	);
	let tag = ps::filter_tag(cutoff, res);
	let (anchor, align) = if node.x > plot.right() - 170.0 {
		(node + vec2(-16.0, -14.0), Align2::RIGHT_BOTTOM)
	} else {
		(node + vec2(16.0, -14.0), Align2::LEFT_BOTTOM)
	};
	device_kit::paint_value_tag(
		&p,
		anchor,
		align,
		&tag,
		if out.dragging.is_some() {
			theme::TEXT
		} else {
			VIOLET_LIGHT
		},
		Rect::from_min_max(plot.min + vec2(30.0, 24.0), plot.max - vec2(0.0, 14.0)),
	);
	if caption {
		let text = if env.abs() >= 0.5 {
			trf(
				"⇔ cutoff · ⇕ resonance · dashed = env peak {env_label}",
				&[("env_label", &ps::env_label(env))],
			)
		} else {
			tr("\u{21d4} cutoff \u{b7} \u{21d5} resonance \u{b7} wheel = env amount").to_owned()
		};
		let g = p.layout_no_wrap(text, theme::medium(10.5), theme::TEXT_FAINT);
		if g.size().x < plot.width() * 0.62 {
			p.galley(
				pos2(plot.right() - 8.0 - g.size().x, plot.top() + 6.0),
				g,
				theme::TEXT_FAINT,
			);
		}
	}
}

fn filter_section(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	display_h: f32,
	knob: KnobSize,
) {
	filter_header(ui, state, cx, rect);
	let display = Rect::from_min_size(
		pos2(rect.left(), rect.top() + TITLE_H + GAP),
		vec2(rect.width(), display_h),
	);
	filter_display(ui, state, cx, v, display, true);
	let knobs = Rect::from_min_max(pos2(rect.left(), display.bottom() + GAP), rect.max);
	let mut defs = vec![
		KnobDef::new(ENV_AMOUNT, tr("Env amount"), knob).color(VIOLET_LIGHT),
		KnobDef::new(KEY_TRACK, tr("Key track"), knob).color(VIOLET_LIGHT),
	];
	if rect.width() >= 250.0 {
		defs.insert(
			0,
			KnobDef::new(RESONANCE, tr("Resonance"), knob).color(VIOLET_LIGHT),
		);
		defs.insert(
			0,
			KnobDef::new(CUTOFF, tr("Cutoff"), knob).color(VIOLET_LIGHT),
		);
	}
	knob_cells(ui, state, cx, knobs, &defs);
}

// --- Envelopes ------------------------------------------------------------------------

/// The envelope display never gets shorter than this to make room for its knobs.
const ENV_DISPLAY_MIN: f32 = 56.0;

/// The width of each envelope column when both share `width` side by side.
fn env_col(width: f32) -> f32 {
	let gap = if width > 500.0 { 16.0 } else { 12.0 };
	(width - gap) * 0.5
}

/// The height of an envelope's A / D / S / R knobs in a column `width` wide (one row,
/// else 2 × 2).
fn env_knobs_h(width: f32) -> f32 {
	devices::small_rows_height(width, 4)
}

#[allow(clippy::too_many_arguments)]
fn env_section(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	env: Env,
	rect: Rect,
	display_h: f32,
	voices: &[VoicePos],
) {
	title(ui, rect, env.title());
	let knobs_h = env_knobs_h(rect.width());
	let display_h = display_h
		.min(rect.height() - TITLE_H - 2.0 * GAP - knobs_h)
		.max(ENV_DISPLAY_MIN);
	let display = Rect::from_min_size(
		pos2(rect.left(), rect.top() + TITLE_H + GAP),
		vec2(rect.width(), display_h),
	);
	envelope(ui, state, cx, env, display, voices);
	let hint = match env {
		Env::Amp => tr("drag nodes \u{b7} double-click resets"),
		Env::Filter => tr("drives cutoff by env amount"),
	};
	let g = ui
		.painter()
		.layout_no_wrap(hint.to_owned(), theme::medium(10.5), theme::TEXT_FAINT);
	if g.size().x < display.width() * 0.6 {
		ui.painter().galley(
			pos2(display.right() - 8.0 - g.size().x, display.top() + 6.0),
			g,
			theme::TEXT_FAINT,
		);
	}
	let knobs = Rect::from_min_size(
		pos2(rect.left(), display.bottom() + GAP),
		vec2(rect.width(), knobs_h),
	);
	env_knobs(ui, state, cx, env, knobs);
}

/// The envelope's A / D / S / R as kit knobs: the control menu (automate, MIDI learn,
/// Ask AI, modulate, reset), the value at the playhead and the modulation ring.
fn env_knobs(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, env: Env, rect: Rect) {
	let color = match env {
		Env::Amp => theme::TEXT,
		Env::Filter => VIOLET_LIGHT,
	};
	let defs =
		ps::stage_knobs(env).map(|(id, label)| KnobDef::new(id, label, KnobSize::S).color(color));
	let cols = devices::small_columns(rect.width(), defs.len());
	devices::knob_grid(ui, state, cx, rect, &defs, cols);
}

/// The kit ADSR bound to `env`'s params: previews while dragging, one step per node
/// gesture (decay + sustain together as one Batch). Returns the values shown.
fn envelope(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	env: Env,
	rect: Rect,
	voices: &[VoicePos],
) {
	let r = cx.r;
	let ranges = env.ranges();
	let values = env.values(|id| value(state, cx, id));
	let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
	let out = device_kit::adsr(
		&mut child,
		Id::new(("poly-synth-env", cx.salt, r.device, env == Env::Amp)),
		values,
		&ranges,
		env_color(env),
		rect.size(),
		voices,
	);
	let mut commits: Vec<(&'static str, f32)> = Vec::new();
	let mut stages = Vec::new();
	for stage in AdsrStage::ALL {
		match out.gesture(stage) {
			Gesture::Preview(x) => state.preview_param(r.device, env.param(stage), x),
			Gesture::Commit(x) => {
				commits.push((env.param(stage), x));
				stages.push(stage);
			}
			Gesture::Idle => {}
		}
	}
	if !commits.is_empty() {
		devices::commit_changes(state, r, cx.info, &commits, |_| env.label(&stages));
	}
}

// --- Output ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn output_section(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	scope_h: f32,
	knob: KnobSize,
	now: f64,
) {
	title(ui, rect, tr("OUTPUT"));
	let scope_rect = Rect::from_min_size(
		pos2(rect.left(), rect.top() + TITLE_H + GAP),
		vec2(rect.width(), scope_h),
	);
	let held: Vec<u8> =
		cx.r.track
			.map(|t| {
				state
					.previewing
					.iter()
					.filter(|(tr, _)| *tr == t)
					.map(|(_, n)| *n)
					.collect()
			})
			.unwrap_or_default();
	scope(ui, v, scope_rect, &ps::scope_label(&held), now);
	let knobs = Rect::from_min_max(pos2(rect.left(), scope_rect.bottom() + GAP), rect.max);
	knob_cells(
		ui,
		state,
		cx,
		knobs.with_max_y(knobs.top() + devices::knob_height(knob) + 4.0),
		&[
			KnobDef::new(VEL_SENS, tr("Velocity"), knob),
			KnobDef::new(GLIDE, tr("Glide"), knob),
			KnobDef::new(GAIN, tr("Gain"), knob).step(0.5),
		],
	);
}

fn scope(ui: &mut Ui, v: &mut SynthView, rect: Rect, label: &str, now: f64) {
	if !ui.is_rect_visible(rect) {
		return;
	}
	let p = ui.painter().with_clip_rect(rect);
	device_kit::paint_display(&p, rect);
	let inner = p.with_clip_rect(rect.shrink(1.0));
	let cy = rect.center().y + 6.0;
	let half = (rect.height() - 28.0) * 0.5;
	inner.hline(rect.x_range(), cy, Stroke::new(1.0, theme::BORDER));
	let live = (v.synthetic || now - v.heard < LIVE_FOR) && v.scope.len() > 16;
	if live {
		let samples = v.scope.make_contiguous();
		let window = ps::scope_window(samples, ps::SCOPE_POINTS);
		let gain = ps::scope_gain(&window);
		let n = window.len().max(2) - 1;
		let pts: Vec<Pos2> = window
			.iter()
			.enumerate()
			.map(|(i, s)| {
				pos2(
					rect.left() + 1.0 + i as f32 / n as f32 * (rect.width() - 2.0),
					cy - s * gain * half,
				)
			})
			.collect();
		inner.add(Shape::line(
			pts.clone(),
			Stroke::new(5.0, SCOPE_GREEN.gamma_multiply(0.2)),
		));
		inner.add(Shape::line(pts, Stroke::new(1.5, SCOPE_LIGHT)));
		if !v.synthetic {
			ui.ctx().request_repaint();
		}
	} else {
		inner.hline(
			(rect.left() + 1.0)..=(rect.right() - 1.0),
			cy,
			Stroke::new(1.25, SCOPE_LIGHT.gamma_multiply(0.5)),
		);
	}
	p.text(
		rect.left_top() + vec2(8.0, 7.0),
		Align2::LEFT_TOP,
		label,
		theme::medium(10.5),
		theme::TEXT_FAINT,
	);
}

// --- Compact (inspector) --------------------------------------------------------------

const COMPACT_ROW_H: f32 = 34.0;
const COMPACT_ENV_H: f32 = 84.0;
const COMPACT_VOICE_H: f32 = 30.0;

fn compact_filter_h(width: f32) -> f32 {
	(width * 0.5).clamp(110.0, 170.0)
}

fn compact_env_col(width: f32) -> f32 {
	(width - 8.0) * 0.5
}

fn compact_knobs() -> [KnobDef; 17] {
	let s = KnobSize::S;
	let [mix, unison, detune, width, phase, drift, variation, noise] = oscillator_knobs();
	let [pitch_env, pitch_decay] = pitch_knobs();
	[
		KnobDef::new(OSC2_SEMI, tr("Semi"), s),
		KnobDef::new(OSC2_CENTS, tr("Cents"), s),
		pitch_env,
		pitch_decay,
		mix,
		unison,
		detune,
		width,
		phase,
		drift,
		variation,
		noise,
		KnobDef::new(ENV_AMOUNT, tr("Env amt"), s).color(VIOLET_LIGHT),
		KnobDef::new(KEY_TRACK, tr("Key track"), s).color(VIOLET_LIGHT),
		KnobDef::new(VEL_SENS, tr("Velocity"), s),
		KnobDef::new(GLIDE, tr("Glide"), s),
		KnobDef::new(GAIN, tr("Gain"), s).step(0.5),
	]
}

/// How tall the compact form is at `width` with `wavetables` oscillators playing a
/// wavetable ([`wavetable_count`]).
pub fn compact_height(width: f32, wavetables: usize) -> f32 {
	2.0 * COMPACT_ROW_H
		+ wavetables as f32 * (WT_H + 6.0)
		+ COMPACT_VOICE_H
		+ 6.0 + TITLE_H
		+ compact_filter_h(width)
		+ 6.0 + TITLE_H
		+ COMPACT_ENV_H
		+ 4.0 + env_knobs_h(compact_env_col(width))
		+ 8.0 + devices::small_rows_height(width, compact_knobs().len())
}

fn compact(ui: &mut Ui, state: &mut AppState, cx: &BodyCx, v: &mut SynthView, rect: Rect) {
	let mut y = rect.top();
	for (osc, param) in WAVE_PARAMS.into_iter().enumerate() {
		let row = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), COMPACT_ROW_H));
		osc_label(ui, row, osc);
		let name_w = 42.0;
		let card_w = (row.width() - name_w) / WAVE_NAMES.len() as f32 - 4.0;
		let selected = ps::wave_index(value(state, cx, param));
		for w in 0..WAVE_NAMES.len() {
			let card = Rect::from_min_size(
				pos2(
					row.left() + name_w + w as f32 * (card_w + 4.0),
					row.top() + 2.0,
				),
				vec2(card_w, COMPACT_ROW_H - 4.0),
			);
			wave_card(ui, state, cx, card, osc, w, w == selected, false);
		}
		y = row.bottom();
	}
	let tables = wavetable_oscs(state, cx);
	for &osc in &tables {
		let r = Rect::from_min_size(pos2(rect.left(), y + 4.0), vec2(rect.width(), WT_H));
		wavetable_panel(ui, state, cx, v, r, osc);
		y = r.bottom() + 2.0;
	}
	let voice = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), COMPACT_VOICE_H));
	voice_switches(ui, state, cx, voice);
	y = voice.bottom() + 6.0;
	let head = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), TITLE_H));
	filter_header(ui, state, cx, head);
	let display = Rect::from_min_size(
		pos2(rect.left(), head.bottom()),
		vec2(rect.width(), compact_filter_h(rect.width())),
	);
	filter_display(ui, state, cx, v, display, false);
	y = display.bottom() + 6.0;
	let col = compact_env_col(rect.width());
	let knobs_h = env_knobs_h(col);
	for (i, env) in Env::ALL.into_iter().enumerate() {
		let x = rect.left() + i as f32 * (col + 8.0);
		let head = Rect::from_min_size(pos2(x, y), vec2(col, TITLE_H));
		title(
			ui,
			head,
			match env {
				Env::Amp => tr("AMP ENV"),
				Env::Filter => tr("FILTER ENV"),
			},
		);
		let r = Rect::from_min_size(pos2(x, head.bottom()), vec2(col, COMPACT_ENV_H));
		envelope(ui, state, cx, env, r, &[]);
		let knobs = Rect::from_min_size(pos2(x, r.bottom() + 4.0), vec2(col, knobs_h));
		env_knobs(ui, state, cx, env, knobs);
	}
	y += TITLE_H + COMPACT_ENV_H + 4.0 + knobs_h + 8.0;
	let knobs = compact_knobs();
	let cols = devices::small_columns(rect.width(), knobs.len());
	let k = Rect::from_min_max(pos2(rect.left(), y), rect.max);
	devices::knob_grid(ui, state, cx, k, &knobs, cols);
}

// --- Wavetable ------------------------------------------------------------------------

/// The wavetable strip in the OSC section (header + picture beside the position knob).
const WT_H: f32 = 106.0;
const WT_HEADER: f32 = 20.0;
const WT_POINTS: usize = 96;
const WT_KNOB_W: f32 = 66.0;

fn wavetable_oscs(state: &AppState, cx: &BodyCx) -> Vec<usize> {
	ps::wavetable_oscs(WAVE_PARAMS.map(|p| value(state, cx, p)))
}

/// How many of `r`'s oscillators play a wavetable (for [`compact_height`]).
pub fn wavetable_count(state: &AppState, r: DeviceRef) -> usize {
	let info = ps::info();
	ps::wavetable_oscs(WAVE_PARAMS.map(|p| devices::shown(state, r, info, p))).len()
}

/// Width of the side column of wavetable panels for a row `width` wide (the dock).
fn wavetable_column_for(width: f32) -> f32 {
	(width * 0.15).clamp(200.0, 320.0)
}

/// The wavetable panels stacked in a column (one per wavetable oscillator).
fn wavetable_column_panels(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	tables: &[usize],
) {
	let n = tables.len().max(1) as f32;
	let h = ((rect.height() - (n - 1.0) * 8.0) / n).min(150.0);
	for (i, &osc) in tables.iter().enumerate() {
		let r = Rect::from_min_size(
			pos2(rect.left(), rect.top() + i as f32 * (h + 8.0)),
			vec2(rect.width(), h),
		);
		wavetable_panel(ui, state, cx, v, r, osc);
	}
}

/// One panel per wavetable oscillator, side by side.
fn wavetable_strip(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	tables: &[usize],
) {
	let n = tables.len().max(1) as f32;
	let w = (rect.width() - (n - 1.0) * 10.0) / n;
	for (i, &osc) in tables.iter().enumerate() {
		let r = Rect::from_min_size(
			pos2(rect.left() + i as f32 * (w + 10.0), rect.top()),
			vec2(w, rect.height()),
		);
		wavetable_panel(ui, state, cx, v, r, osc);
	}
}

/// An oscillator's table picker over the waterfall picture (drag ⇕ / wheel = position,
/// double-click resets) and its position knob (automation, modulation ring).
fn wavetable_panel(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	osc: usize,
) {
	let table = ps::table_index(value(state, cx, ps::TABLE_PARAMS[osc]));
	// The full header spans the position knob too. Two tables side by side
	// can each have as little as 165 px, including the knob.
	let head = rect.with_max_y(rect.top() + WT_HEADER);
	let label = if head.width() < 185.0 {
		trf("Osc {n}", &[("n", &(osc + 1))])
	} else {
		trf("OSC {n} TABLE", &[("n", &(osc + 1))])
	};
	let caption = ui.painter().text(
		head.left_center(),
		Align2::LEFT_CENTER,
		label,
		theme::semibold(10.0),
		theme::TEXT_FAINT,
	);
	let picker = head.with_min_x((head.right() - 112.0).max(caption.right() + 6.0));
	table_picker(ui, state, cx, picker, osc, table);
	let bottom = rect.with_min_y(head.bottom() + 3.0);
	let cell = bottom.with_min_x(bottom.right() - WT_KNOB_W);
	let pic = bottom.with_max_x(cell.left() - 6.0);
	waterfall(ui, state, cx, v, pic, osc, table);
	knob_cells(
		ui,
		state,
		cx,
		cell,
		&[KnobDef::new(ps::POSITION_PARAMS[osc], tr("Position"), KnobSize::S).color(VIOLET_LIGHT)],
	);
}

fn table_picker(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	rect: Rect,
	osc: usize,
	table: usize,
) {
	let param = ps::TABLE_PARAMS[osc];
	let resp = choice_picker(
		ui,
		state,
		cx,
		rect,
		param,
		&trf("Osc {n} table", &[("n", &(osc + 1))]),
		tr(ps::TABLE_NAMES[table]),
	);
	egui::Popup::menu(&resp)
		.id(resp.id.with("tables"))
		.show(|ui| {
			if let Some(action) = table_menu(ui, table) {
				match action {
					TableAction::Import => {
						state.file_dialog(crate::jobs::FileAction::ImportWavetable(cx.r, osc))
					}
					TableAction::Select(i) if i != table => {
						state.commit_param(cx.r.track, cx.r.device, param, i as f32);
					}
					TableAction::Select(_) => {}
				}
				ui.close();
			}
		});
}

enum TableAction {
	Select(usize),
	Import,
}

/// Two columns of built-ins and one row for the shared custom slot.
fn table_menu(ui: &mut Ui, selected: usize) -> Option<TableAction> {
	ui.set_width(264.0);
	let mut picked = None;
	let rows = ps::CUSTOM_TABLE.div_ceil(2);
	egui::ScrollArea::vertical()
		.max_height(ui.ctx().content_rect().height() * 0.8)
		.show(ui, |ui| {
			ui.columns(2, |cols| {
				for (i, name) in ps::TABLE_NAMES[..ps::CUSTOM_TABLE].iter().enumerate() {
					if cols[i / rows]
						.selectable_label(i == selected, tr(name))
						.clicked()
					{
						picked = Some(TableAction::Select(i));
					}
				}
			});
			ui.separator();
			ui.columns(2, |cols| {
				if cols[0]
					.selectable_label(selected == ps::CUSTOM_TABLE, tr("Custom"))
					.clicked()
				{
					picked = Some(TableAction::Select(ps::CUSTOM_TABLE));
				}
				if cols[1].button(tr("Import WAV…")).clicked() {
					picked = Some(TableAction::Import);
				}
			});
		});
	picked
}

/// Where a frame at `pos` (0 front .. 1 back) sits in the waterfall: its left edge,
/// width, centre line and half height.
fn frame_geometry(rect: Rect, pos: f32) -> (f32, f32, f32, f32) {
	let dx = rect.width() * 0.24;
	let dy = rect.height() * 0.34;
	let amp = rect.height() * 0.24;
	let width = rect.width() - dx - 10.0;
	let x = rect.left() + 6.0 + pos * dx;
	let y = rect.bottom() - amp - 8.0 - pos * dy;
	(x, width, y, amp)
}

fn frame_line(rect: Rect, pos: f32, samples: &[f32], stroke: Stroke) -> Shape {
	let (x, w, y, amp) = frame_geometry(rect, pos);
	let n = samples.len().max(2) - 1;
	let pts: Vec<Pos2> = samples
		.iter()
		.enumerate()
		.map(|(i, s)| pos2(x + w * i as f32 / n as f32, y - s.clamp(-1.2, 1.2) * amp))
		.collect();
	Shape::line(pts, stroke)
}

fn waterfall(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	v: &mut SynthView,
	rect: Rect,
	osc: usize,
	table: usize,
) {
	let param = ps::POSITION_PARAMS[osc];
	let Some(info) = cx.info.param(param) else {
		return;
	};
	let r = cx.r;
	let current = value(state, cx, param);
	let resp = ui
		.interact(
			rect,
			Id::new(("poly-synth-waterfall", cx.salt, r.device, osc)),
			Sense::click_and_drag(),
		)
		.on_hover_cursor(CursorIcon::ResizeVertical);
	resp.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::WidgetType::Slider,
			true,
			trf("Osc {n} wavetable position", &[("n", &(osc + 1))]),
		)
	});
	let fine = ui.input(|i| i.modifiers.shift);
	if resp.drag_started() {
		v.position = Some((osc, current, 0.0));
	}
	if resp.dragged()
		&& let Some((_, start, dy)) = v.position.as_mut().filter(|p| p.0 == osc)
	{
		*dy += resp.drag_delta().y;
		let to = ps::drag_position(*start, *dy, fine);
		state.preview_param(r.device, param, to);
		device_kit::floating_value(ui.ctx(), resp.id, rect, &ps::position_tag(table, to));
	}
	if resp.drag_stopped()
		&& let Some((_, start, dy)) = v.position.take().filter(|p| p.0 == osc)
	{
		let name = info.name;
		devices::commit_changes(
			state,
			r,
			cx.info,
			&[(param, ps::drag_position(start, dy, fine))],
			|_| name.to_owned(),
		);
	}
	if resp.double_clicked() {
		state.commit_param(r.track, r.device, param, info.default);
	}
	if resp.hovered() {
		let scroll = ui.input(|i| i.smooth_scroll_delta.y);
		if scroll != 0.0 {
			ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
			let now = ui.input(|i| i.time);
			if v.wheel.is_some_and(|w| w.param != param) {
				finish_wheel_now(state, cx, v);
			}
			let w = v.wheel.get_or_insert(WheelEdit {
				param,
				start: current,
				notches: 0.0,
				value: current,
				last: now,
			});
			w.notches += scroll / device_kit::NOTCH;
			w.last = now;
			w.value = ps::wheel_position(w.start, w.notches);
			state.preview_param(r.device, param, w.value);
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_secs_f64(WHEEL_REST));
		}
	}
	let menu = device_kit::control_menu(
		&resp,
		state,
		cadenza_core::ParamAddress::device(r.track, r.device, param),
		ControlInfo {
			value: current,
			min: info.min,
			max: info.max,
			default: info.default,
			fmt: ValueFmt::unit(info.unit),
			tip: None,
		},
	);
	if let Some(m) = menu {
		state.commit_param(r.track, r.device, param, m);
	}
	let resp = resp.on_hover_text(tr(
		"Drag ⇕ or wheel: position · Shift: fine · double-click: reset",
	));
	// A modulator handle dropped on the picture targets the position too.
	crate::ui::devices::modulation::knob_gestures(state, r, param, &resp, None);
	if !ui.is_rect_visible(rect) {
		return;
	}
	let ring = crate::ui::devices::modulation::knob_ring(ui.ctx(), state, r, info, current, None);
	let p = ui.painter().with_clip_rect(rect.expand(2.0));
	p.rect(
		rect,
		CornerRadius::same(5),
		theme::DISPLAY_BG,
		Stroke::new(1.0, theme::BORDER_SUBTLE),
		StrokeKind::Inside,
	);
	// The depth axis along the left: frames run from the front (0) to the back (1).
	let (x0, _, y0, _) = frame_geometry(rect, 0.0);
	let (x1, _, y1, _) = frame_geometry(rect, 1.0);
	let axis = |t: f32| pos2(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
	p.line_segment([axis(0.0), axis(1.0)], Stroke::new(1.0, theme::BORDER));
	let preview = v
		.custom
		.preview(table, state.device(r).and_then(|d| d.state.as_deref()));
	for (pos, samples) in preview.waterfall(WT_POINTS) {
		let near = (1.0 - (pos - current).abs()).max(0.0);
		let alpha = (36.0 + 84.0 * near.powi(3)) as u8;
		p.add(frame_line(
			rect,
			pos,
			&samples,
			Stroke::new(
				1.0,
				Color32::from_rgba_unmultiplied(0x9a, 0x8c, 0xff, alpha),
			),
		));
	}
	if let Some(ring) = ring {
		p.line_segment(
			[axis(ring.lo), axis(ring.hi)],
			Stroke::new(3.0, theme::MOD.gamma_multiply(0.8)),
		);
		for edge in [ring.lo, ring.hi] {
			p.add(frame_line(
				rect,
				edge,
				&preview.frame(edge, WT_POINTS),
				Stroke::new(1.0, theme::MOD.gamma_multiply(0.55)),
			));
		}
		if let Some(now) = ring.now {
			p.add(frame_line(
				rect,
				now,
				&preview.frame(now, WT_POINTS),
				Stroke::new(1.5, theme::MOD),
			));
			p.circle_filled(axis(now), 3.0, theme::MOD);
		}
	}
	let ai = state.ai_change(r.device, param).is_some();
	let ink = if ai { theme::ACCENT } else { VIOLET_LIGHT };
	p.add(frame_line(
		rect,
		current,
		&preview.frame(current, WT_POINTS),
		Stroke::new(2.0, ink),
	));
	p.circle_filled(axis(current), 3.5, ink);
	let tag = p.layout_no_wrap(
		ps::position_tag(table, current),
		theme::mono(10.0),
		theme::TEXT_DIM,
	);
	let tag = if tag.size().x + 12.0 <= rect.width() {
		tag
	} else {
		p.layout_no_wrap(
			crate::i18n::num(current as f64, 2),
			theme::mono(10.0),
			theme::TEXT_DIM,
		)
	};
	p.galley(
		rect.right_bottom() - vec2(6.0, 4.0) - tag.size(),
		tag,
		theme::TEXT_DIM,
	);
}

/// The wave card picture of the wavetable choice: three stacked frames.
fn paint_wavetable_icon(p: &egui::Painter, rect: Rect, color: Color32) {
	for (i, pos) in [1.0f32, 0.55, 0.0].into_iter().enumerate() {
		let samples = ps::frame(0, pos, 32);
		let dx = rect.width() * 0.22 * pos;
		let dy = rect.height() * 0.3 * pos;
		let w = rect.width() * 0.78;
		let amp = rect.height() * 0.3;
		let base = rect.bottom() - amp - dy;
		let pts: Vec<Pos2> = samples
			.iter()
			.enumerate()
			.map(|(k, s)| pos2(rect.left() + dx + w * k as f32 / 31.0, base - s * amp))
			.collect();
		let front = i == 2;
		let c = if front {
			color
		} else {
			color.gamma_multiply(0.45)
		};
		p.add(Shape::line(
			pts,
			Stroke::new(if front { 1.5 } else { 1.0 }, c),
		));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Command, Device, Track, TrackKind};
	use egui_kittest::{Harness, kittest::Queryable};

	#[test]
	fn dock_and_inspector_share_the_voice_and_pitch_knobs() {
		let compact = compact_knobs();
		for knob in oscillator_knobs().into_iter().chain(pitch_knobs()) {
			let mut matching = compact.iter().filter(|k| k.id == knob.id);
			let other = matching.next().unwrap();
			assert_eq!((knob.label, knob.step), (other.label, other.step));
			assert!(
				matching.next().is_none(),
				"duplicate control for {}",
				knob.id
			);
		}
		for side in [0.0, wavetable_column_for(ROW_MIN) + 14.0] {
			let [osc, _, filter, env, out] = row_widths(ROW_MIN + side, side);
			assert!(osc - side >= OSC_KNOBS_W);
			assert!(filter >= 164.0, "both filter selectors fit");
			assert!(env_col(env) >= 120.0, "two ADSR knobs per row");
			assert!(out >= 3.0 * 56.0);
		}
	}

	#[test]
	fn compact_table_and_mode_menus_keep_their_own_targets() {
		let mut state = AppState::headless();
		let synth = Device::builtin("poly_synth", "Synth");
		let device = synth.id;
		let track = Track::new("Keys", TrackKind::Instrument).with_instrument(synth);
		let r = DeviceRef {
			track: Some(track.id),
			device,
		};
		assert!(state.apply(Command::AddTrack { track, index: None }));
		assert!(state.commit_params(
			r.track,
			r.device,
			&WAVE_PARAMS.map(|id| (id, ps::WAVETABLE as f32)),
			"Waves"
		));
		let mut h = Harness::builder()
			.with_size(vec2(300.0, 530.0))
			.build_ui_state(
				move |ui, state: &mut AppState| {
					if theme::needs_apply(ui.ctx()) {
						theme::apply(ui.ctx());
						ui.ctx().request_discard("fonts");
						return;
					}
					let cx = BodyCx {
						r,
						info: ps::info(),
						rect: ui.available_rect_before_wrap(),
						frames: &[],
						compact: true,
						accent: VIOLET,
						salt: "inspector",
					};
					poly_synth_body(ui, state, &cx, None);
				},
				state,
			);
		h.run_steps(3);
		for (label, param, index) in [
			("Osc 1 table", ps::OSC1_TABLE, 7),
			("Osc 2 table", ps::OSC2_TABLE, ps::CUSTOM_TABLE),
		] {
			h.get_by_label(label).click();
			h.run_steps(3);
			assert!(h.query_by_label("Import WAV…").is_some());
			for name in ps::TABLE_NAMES {
				assert!(h.query_by_label(name).is_some(), "{name}");
			}
			h.get_by_label(ps::TABLE_NAMES[index]).click();
			h.run_steps(3);
			assert_eq!(
				h.state().param_value(r.track, device, param),
				Some(index as f32)
			);
		}
		h.get_by_label("Filter Mode").click();
		h.run_steps(3);
		for mode in FILTER_MODES {
			assert!(h.query_by_label(mode).is_some(), "{mode}");
		}
		h.get_by_label("Comb").click();
		h.run_steps(2);
		assert_eq!(
			h.state().param_value(r.track, device, FILTER_MODE),
			Some(4.0)
		);
		// Right-clicking a choice opens the control menu, leaving the value alone.
		for label in ["Filter Mode", "Osc 2 table"] {
			h.get_by_label(label).click_secondary();
			h.run_steps(3);
			assert!(h.query_by_label("Comb Saw").is_none());
			h.get_by_label("Reset").click();
			h.run_steps(3);
		}
		let shown = |param| devices::shown(h.state(), r, ps::info(), param);
		assert_eq!(shown(FILTER_MODE), 0.0);
		assert_eq!(shown(ps::OSC2_TABLE), 0.0);
		assert_eq!(shown(ps::OSC1_TABLE), 7.0);
	}
}
