//! Sound design editors. The rack reuses the same controls and gestures, addressing
//! each layer through the rack's registered parameter IDs.
mod drums;
mod hybrid;
mod rack;
mod studio_room;
mod vintage;

use std::sync::{Arc, Mutex};

use cadenza_core::ParamAddress;
use cadenza_dsp::ParamInfo;
use egui::{
	Align, Align2, Color32, CursorIcon, Id, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui,
	UiBuilder, pos2, vec2,
};

use super::{self as devices, keyboard};
use crate::i18n::{mark, tr, tr_str};
use crate::jobs::Job;
use crate::state::{
	AppState,
	device::{self, KnobSpec},
	selection::DeviceRef,
};
use crate::theme::{self, BAND_COLORS as COLORS};
use crate::ui::{
	device_editor::{BodyCx, DOCK},
	device_kit::{self as kit, ControlInfo, KnobSize, ParamKnob, ValueFmt},
	instrument_editor::InstrumentEditorUi,
};

const GAP: f32 = 8.0;
const ROW: f32 = 84.0;

#[derive(Clone, Copy)]
struct Patch<'a> {
	cx: &'a BodyCx<'a>,
	prefix: &'static str,
}

impl Patch<'_> {
	fn layer(self, prefix: &'static str) -> Self {
		Self { prefix, ..self }
	}

	fn id(self, tag: &str) -> Id {
		Id::new((self.cx.salt, self.cx.r.device, self.prefix, tag))
	}

	fn param(self, id: &str) -> &'static ParamInfo {
		self.cx
			.info
			.params
			.iter()
			.find(|p| p.id.strip_prefix(self.prefix) == Some(id))
			.unwrap_or_else(|| panic!("missing editor parameter {}{id}", self.prefix))
	}

	fn value(self, state: &AppState, id: &str) -> f32 {
		let p = self.param(id);
		devices::shown(state, self.cx.r, self.cx.info, p.id)
	}

	fn commit(self, state: &mut AppState, id: &str, value: f32) {
		let r = self.cx.r;
		state.commit_param(r.track, r.device, self.param(id).id, value);
	}

	fn toggle(self, ui: &mut Ui, state: &mut AppState, id: &str, label: &str, color: Color32) {
		let p = self.param(id);
		kit::param_toggle(ui, state, self.cx.r, p.id, tr_str(label), color);
	}

	fn menu(self, ui: &Ui, state: &mut AppState, id: &str, response: &Response) {
		let p = self.param(id);
		let r = self.cx.r;
		let address = ParamAddress::device(r.track, r.device, p.id);
		let value = self.value(state, id);
		if state.ai_change(r.device, p.id).is_some() || state.automated(&address).is_some() {
			ui.painter().with_clip_rect(response.rect).circle_filled(
				response.rect.right_top() + vec2(-5.0, 5.0),
				2.5,
				if state.ai_change(r.device, p.id).is_some() {
					theme::ACCENT
				} else {
					theme::AUTOMATION
				},
			);
		}
		let fmt = device::param_choices(self.cx.info.id, p.id)
			.map_or(ValueFmt::unit(p.unit), ValueFmt::choices);
		if let Some(v) = kit::control_menu(
			response,
			state,
			address,
			ControlInfo {
				value,
				min: p.min,
				max: p.max,
				default: p.default,
				fmt,
				tip: Some(p.description),
			},
		) {
			self.commit(state, id, v);
		}
	}

	fn knob(
		self,
		ui: &mut Ui,
		state: &mut AppState,
		rect: Rect,
		id: &str,
		label: &str,
		color: Color32,
	) {
		let p = self.param(id);
		let size = if rect.height() >= 114.0 && rect.width() >= 86.0 {
			KnobSize::L
		} else if rect.height() >= 98.0 && rect.width() >= 67.0 {
			KnobSize::M
		} else {
			KnobSize::S
		};
		let area = Rect::from_center_size(
			rect.center(),
			vec2(rect.width(), devices::knob_height(size)),
		);
		let mut child = ui.new_child(
			UiBuilder::new()
				.max_rect(area)
				.layout(Layout::top_down(Align::Center)),
		);
		let text = crate::ui::mixer::elide(
			ui,
			tr_str(label),
			&egui::FontId::proportional(12.0),
			rect.width() - 3.0,
		);
		let mut k = ParamKnob::new(self.cx.r, p.id)
			.label(&text)
			.color(color)
			.size(size)
			.id_salt(Id::new(self.cx.salt));
		if p.unit == "dB" {
			k = k.wheel_step(0.5);
		}
		if let Some(choices) = device::param_choices(self.cx.info.id, p.id) {
			k = k.choices(choices);
		}
		k.show(&mut child, state);
	}

	fn knobs(
		self,
		ui: &mut Ui,
		state: &mut AppState,
		rect: Rect,
		defs: &[(&str, &str)],
		color: Color32,
	) {
		let columns = columns(rect.width(), defs.len());
		for (i, &(id, label)) in defs.iter().enumerate() {
			self.knob(
				ui,
				state,
				cell(rect, i, columns, defs.len().div_ceil(columns)),
				id,
				label,
				color,
			);
		}
	}

	fn gesture(self, ui: &Ui, state: &mut AppState, id: &str, response: &Response, value: f32) {
		let p = self.param(id);
		let v = value.clamp(p.min, p.max);
		if response.double_clicked() {
			self.commit(state, id, p.default);
		} else if response.drag_stopped_by(egui::PointerButton::Primary) || response.clicked() {
			self.commit(state, id, v);
		} else if response.dragged_by(egui::PointerButton::Primary) {
			state.preview_param(self.cx.r.device, p.id, v);
			kit::floating_value(
				ui.ctx(),
				response.id,
				response.rect,
				&device::format_value(v, p.unit),
			);
		}
	}

	fn adsr(self, ui: &mut Ui, state: &mut AppState, rect: Rect, env: &str, color: Color32) {
		use crate::state::device_display::{AdsrRanges, AdsrStage, AdsrValues};
		use crate::ui::widgets::Gesture;
		let ids = ["attack", "decay", "sustain", "release"].map(|s| format!("{env}{s}"));
		let [attack, decay, sustain, release] = ids.each_ref().map(|id| self.value(state, id));
		let values = AdsrValues {
			attack,
			decay,
			sustain,
			release,
		};
		let params = ids.each_ref().map(|id| self.param(id));
		let [attack, decay, sustain, release] =
			params.map(|p| KnobSpec::for_param(p.min, p.max, p.default, p.unit));
		let ranges = AdsrRanges {
			attack,
			decay,
			sustain,
			release,
			sustain_unit: "%",
		};
		let (plot, knobs) = above_knobs(rect, 4);
		let mut child = child(ui, plot);
		// Voice timestamps work with each envelope's own durations. The rack's
		// timestamps describe its sample layer alone.
		let dots = if self.prefix == "synth_" {
			vec![]
		} else {
			state.live_voices(self.cx.r.device).envelope_dots()
		};
		let response = kit::adsr(
			&mut child,
			self.id(env),
			values,
			&ranges,
			color,
			plot.size(),
			&dots,
		);
		let mut changes = vec![];
		for (stage, p) in AdsrStage::ALL.into_iter().zip(params) {
			match response.gesture(stage) {
				Gesture::Preview(v) => state.preview_param(self.cx.r.device, p.id, v),
				Gesture::Commit(v) => changes.push((p.id, v)),
				Gesture::Idle => (),
			}
			let cols = columns(knobs.width(), 4);
			self.knob(
				ui,
				state,
				cell(knobs, stage.index(), cols, 4_usize.div_ceil(cols)),
				&ids[stage.index()],
				stage.letter(),
				color,
			);
		}
		if !changes.is_empty() {
			devices::commit_changes(state, self.cx.r, self.cx.info, &changes, |_| {
				"Edit envelope".to_owned()
			});
		}
	}

	fn tabs(self, ui: &mut Ui, key: &str, labels: &[&str]) -> usize {
		let id = self.id(key);
		let mut selected = ui
			.data(|d| d.get_temp::<usize>(id))
			.unwrap_or_default()
			.min(labels.len() - 1);
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing.x = 4.0;
			for (i, name) in labels.iter().enumerate() {
				if ui
					.selectable_label(
						i == selected,
						egui::RichText::new(tr_str(name)).font(theme::medium(12.0)),
					)
					.clicked()
				{
					selected = i;
					ui.data_mut(|d| d.insert_temp(id, i));
				}
			}
		});
		selected
	}
}

fn child(ui: &mut Ui, rect: Rect) -> Ui {
	ui.new_child(
		UiBuilder::new()
			.max_rect(rect)
			.layout(Layout::top_down(Align::Min)),
	)
}

fn row(ui: &mut Ui, rect: Rect) -> Ui {
	ui.new_child(
		UiBuilder::new()
			.max_rect(rect)
			.layout(Layout::left_to_right(Align::Center)),
	)
}

fn columns(width: f32, count: usize) -> usize {
	devices::small_columns(width, count)
}

fn cell(area: Rect, index: usize, columns: usize, rows: usize) -> Rect {
	let size = vec2(area.width() / columns as f32, area.height() / rows as f32);
	Rect::from_min_size(
		area.min
			+ vec2(
				(index % columns) as f32 * size.x,
				(index / columns) as f32 * size.y,
			),
		size,
	)
}

fn above_knobs(rect: Rect, n: usize) -> (Rect, Rect) {
	let h = ROW * n.div_ceil(columns(rect.width(), n)) as f32;
	(
		rect.with_max_y(rect.bottom() - h - 4.0),
		rect.with_min_y(rect.bottom() - h),
	)
}

fn strip(ui: &mut Ui, height: f32) -> Rect {
	ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover())
		.0
}

/// Sections share a baseline when they fit and stack in reading order on narrow docks.
fn sections<const N: usize>(ui: &mut Ui, widths: [f32; N], height: f32) -> [Rect; N] {
	let total = widths.iter().sum::<f32>();
	let free = ui.available_width() - GAP * (N - 1) as f32;
	if free < total {
		return widths.map(|_| strip(ui, height));
	}
	let rect = strip(ui, height);
	let mut x = rect.left();
	widths.map(|part| {
		let w = free * part / total;
		let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, height));
		x += w + GAP;
		r
	})
}

fn panel(ui: &Ui, rect: Rect, title: &str, color: Color32) -> Rect {
	let p = ui.painter();
	p.rect(
		rect,
		theme::RADIUS_MD,
		theme::BG_PANEL,
		Stroke::new(1.0, theme::BORDER_SUBTLE),
		StrokeKind::Inside,
	);
	let inner = rect.shrink(7.0);
	p.rect_filled(
		Rect::from_min_size(inner.min + vec2(2.0, 2.0), vec2(3.0, 11.0)),
		1.0,
		color,
	);
	p.text(
		inner.left_top() + vec2(11.0, 7.0),
		Align2::LEFT_CENTER,
		tr_str(title).to_uppercase(),
		theme::semibold(11.0),
		theme::TEXT_DIM,
	);
	inner.with_min_y(inner.top() + 21.0)
}

fn plot(ui: &Ui, rect: Rect) -> egui::Painter {
	let p = ui.painter().with_clip_rect(rect);
	kit::paint_display(&p, rect);
	let grid = Stroke::new(1.0, theme::BORDER_SUBTLE);
	for i in 1..8 {
		p.vline(
			rect.left() + rect.width() * i as f32 / 8.0,
			rect.y_range(),
			grid,
		);
	}
	for i in 1..4 {
		p.hline(
			rect.x_range(),
			rect.top() + rect.height() * i as f32 / 4.0,
			grid,
		);
	}
	p
}

type Peaks = Arc<[(f32, f32)]>;

#[derive(Default)]
struct Wave<K> {
	key: Option<K>,
	job: Option<Job<Peaks>>,
	peaks: Peaks,
}

/// Render an isolated processor away from both the UI and the live audio graph.
/// Key by committed settings. Coalesce edits while one job per view is in flight.
fn waveform<K>(
	ui: &mut Ui,
	id: Id,
	area: Rect,
	key: K,
	render: impl FnOnce(K) -> Peaks + Send + 'static,
) -> Peaks
where
	K: PartialEq + Clone + Default + Send + 'static,
{
	let shared = ui.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Wave<K>>>>(id).clone());
	let mut wave = shared.lock().unwrap_or_else(|e| e.into_inner());
	if let Some(peaks) = wave.job.as_ref().and_then(Job::poll) {
		wave.job = None;
		if wave.key.as_ref() == Some(&key) {
			wave.peaks = peaks.unwrap_or_default();
		}
	}
	if wave.job.is_none() && wave.key.as_ref() != Some(&key) {
		wave.key = Some(key.clone());
		let ctx = ui.ctx().clone();
		wave.job = Some(Job::spawn(
			"device-wave",
			Some(Arc::new(move || ctx.request_repaint())),
			move || render(key),
		));
	}
	let pending = wave.job.is_some();
	let peaks = wave.peaks.clone();
	drop(wave);
	if pending {
		let mut status = child(ui, area.shrink(5.));
		status.add(
			egui::Label::new(
				egui::RichText::new(tr("rendering…"))
					.small()
					.color(theme::TEXT_DIM),
			)
			.selectable(false),
		);
	}
	peaks
}

fn curve(p: &egui::Painter, rect: Rect, color: Color32, f: impl Fn(f32) -> f32) {
	let points = (0..=256)
		.map(|i| {
			let t = i as f32 / 256.0;
			pos2(
				rect.left() + rect.width() * t,
				rect.center().y - rect.height() * 0.46 * f(t).clamp(-1.0, 1.0),
			)
		})
		.collect();
	theme::glow_line(p, points, color);
}

pub(in crate::ui) fn shortcuts(ctx: &egui::Context, state: &mut AppState, r: DeviceRef, id: &str) {
	match id {
		"drum_designer" => drums::shortcuts(ctx, state, r),
		"instrument_rack" => rack::shortcuts(ctx, state, r),
		"vintage" => vintage::shortcuts(ctx, state, r),
		_ => (),
	}
}

pub(in crate::ui) fn body(
	ui: &mut Ui,
	state: &mut AppState,
	cx: &BodyCx,
	keys: Option<&mut keyboard::SynthKeys>,
	instrument: Option<&mut InstrumentEditorUi>,
) {
	let patch = Patch { cx, prefix: "" };
	let mut area = cx.rect;
	if let Some(keys) = keys {
		keys.begin(ui, state, cx.r);
		if area.height() > 152.0 && area.width() > 252.0 {
			let bottom = area.with_min_y(area.bottom() - keyboard::KEYS_H);
			area.max.y = bottom.top();
			keyboard::keyboard_row(ui, state, cx, keys, bottom, ui.input(|i| i.time));
		}
	}
	if !area.is_positive() {
		return;
	}
	let mut inner = child(ui, area);
	inner.set_clip_rect(ui.clip_rect().intersect(area));
	let narrow = area.width() < 290.0;
	egui::ScrollArea::new([narrow, true])
		.id_salt(patch.id("body"))
		.auto_shrink([false, false])
		.show(&mut inner, |ui| {
			ui.spacing_mut().item_spacing.y = 5.0;
			ui.set_width(if narrow {
				280.0
			} else {
				(ui.available_width() - 5.0).max(280.0)
			});
			match cx.info.id {
				"hybrid_synth" => hybrid::synth(ui, state, patch),
				"drum_designer" => drums::kit(ui, state, patch, instrument),
				"instrument_rack" => rack::rack(ui, state, patch, instrument),
				"vintage" => vintage::effect(ui, state, patch),
				"studio_room" => studio_room::effect(ui, state, patch),
				_ => (),
			}
		});
}
