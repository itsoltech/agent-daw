//! Per-track arp. A stroke can edit all 16 steps, but only its final state is
//! committed so moving the mouse never triggers a series of engine reloads.
use crate::{i18n::tr, state::AppState, theme};
use cadenza_core::TrackId;
use cadenza_model::arpeggiator::{MAX_STEPS, RATES};
use cadenza_model::{ArpMode, ArpStep, Arpeggiator, Command, TrackKind};
use egui::{
	Align2, ComboBox, Context, DragValue, Id, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};

fn key() -> Id {
	Id::new("arp-editor")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
	Velocity,
	Gate,
	Transpose,
}

impl Lane {
	fn label(self) -> &'static str {
		match self {
			Self::Velocity => tr("Velocity"),
			Self::Gate => tr("Gate"),
			Self::Transpose => tr("Transpose"),
		}
	}

	fn bounds(self) -> (i16, i16) {
		match self {
			Self::Velocity => (0, 150),
			Self::Gate => (1, 100),
			Self::Transpose => (-24, 24),
		}
	}

	fn value(self, s: &ArpStep) -> i16 {
		match self {
			Self::Velocity => s.velocity.into(),
			Self::Gate => s.gate.into(),
			Self::Transpose => s.transpose.into(),
		}
	}

	fn set(self, s: &mut ArpStep, value: i16) {
		let (lo, hi) = self.bounds();
		let value = value.clamp(lo, hi);
		match self {
			Self::Velocity => s.velocity = value as u8,
			Self::Gate => s.gate = value as u8,
			Self::Transpose => s.transpose = value as i8,
		}
	}
}

#[derive(Clone)]
struct Editor {
	track: TrackId,
	source: Option<Arpeggiator>,
	draft: Arpeggiator,
	lane: Lane,
	last: Option<(usize, i16)>,
}

fn initial(a: Option<&Arpeggiator>) -> Arpeggiator {
	a.cloned().unwrap_or_else(|| Arpeggiator {
		enabled: false,
		..Default::default()
	})
}

pub(super) fn open(ctx: &Context, state: &AppState, track: TrackId) {
	if let Some(t) = state.project().track(track)
		&& t.kind == TrackKind::Instrument
		&& t.freeze.is_none()
	{
		let view = Editor {
			track,
			source: t.arpeggiator.as_deref().cloned(),
			draft: initial(t.arpeggiator.as_deref()),
			lane: Lane::Velocity,
			last: None,
		};
		ctx.data_mut(|d| d.insert_temp(key(), view));
	}
}

pub(super) fn menu(ui: &mut Ui, state: &AppState, track: Option<TrackId>) {
	let target = track.filter(|id| {
		state
			.project()
			.track(*id)
			.is_some_and(|t| t.kind == TrackKind::Instrument && t.freeze.is_none())
	});
	if ui
		.add_enabled(target.is_some(), egui::Button::new(tr("Arpeggiator…")))
		.on_hover_text(tr("Play held notes in a repeating pattern"))
		.clicked()
		&& let Some(id) = target
	{
		open(ui.ctx(), state, id);
		ui.close();
	}
}

fn mode_name(mode: ArpMode) -> &'static str {
	match mode {
		ArpMode::Up => tr("Up"),
		ArpMode::Down => tr("Down"),
		ArpMode::UpDown => tr("Up / down"),
		ArpMode::AsPlayed => tr("As played"),
		ArpMode::Random => tr("Random"),
	}
}

fn preset(i: usize) -> Arpeggiator {
	let mut a = Arpeggiator::default();
	match i {
		1 => {
			a.rate = 2;
			a.swing = 9;
			for (i, s) in a.steps.iter_mut().enumerate() {
				s.velocity = if i % 2 == 0 { 0 } else { 108 };
				s.gate = 78;
			}
		}
		2 => {
			a.mode = ArpMode::UpDown;
			a.octaves = 2;
			for (i, s) in a.steps.iter_mut().enumerate() {
				s.velocity = [110, 85, 96, 74][i % 4];
				s.gate = 85;
			}
		}
		3 => {
			a.mode = ArpMode::AsPlayed;
			for (i, s) in a.steps.iter_mut().enumerate() {
				s.velocity = [115, 0, 85, 108, 0, 84, 108, 72][i];
				s.gate = 46;
				if i == 7 {
					s.transpose = 12;
				}
			}
		}
		_ => {}
	}
	a
}

fn controls(ui: &mut Ui, a: &mut Arpeggiator, source: Option<&Arpeggiator>) {
	ui.horizontal_wrapped(|ui| {
		ui.toggle_value(&mut a.enabled, tr("Enable"));
		ui.separator();
		for (i, label) in [tr("Straight"), tr("Offbeat"), tr("Cascade"), tr("Pulse")]
			.into_iter()
			.enumerate()
		{
			if ui.button(label).clicked() {
				*a = preset(i);
			}
		}
	});
	ui.separator();
	ui.horizontal_wrapped(|ui| {
		ui.label(tr("Direction"));
		ComboBox::from_id_salt("arp-direction")
			.selected_text(mode_name(a.mode))
			.width(102.)
			.show_ui(ui, |ui| {
				for mode in [
					ArpMode::Up,
					ArpMode::Down,
					ArpMode::UpDown,
					ArpMode::AsPlayed,
					ArpMode::Random,
				] {
					ui.selectable_value(&mut a.mode, mode, mode_name(mode));
				}
			});
		ui.label(tr("Rate"));
		ComboBox::from_id_salt("arp-rate")
			.width(66.)
			.selected_text(RATES.iter().find(|r| r.0 == a.rate).map_or("", |r| r.1))
			.show_ui(ui, |ui| {
				for (rate, label) in RATES {
					ui.selectable_value(&mut a.rate, rate, label);
				}
			});
		ui.label(tr("Octaves"));
		ui.add(DragValue::new(&mut a.octaves).range(1..=4).speed(0.06));
	});
	ui.horizontal_wrapped(|ui| {
		ui.label(tr("Steps"));
		let mut len = a.steps.len();
		if ui
			.add(DragValue::new(&mut len).range(1..=MAX_STEPS).speed(0.15))
			.changed()
		{
			// Dragging back to the original length within one gesture must not
			// erase steps that were out of view for a few frames.
			let old_len = a.steps.len();
			a.steps.resize(len, ArpStep::default());
			if let Some(saved) = source {
				let end = len.min(saved.steps.len());
				if end > old_len {
					a.steps[old_len..end].copy_from_slice(&saved.steps[old_len..end]);
				}
			}
		}
		ui.label(tr("Swing"));
		ui.add(egui::Slider::new(&mut a.swing, 0..=75).suffix("%"));
	});
}

impl Editor {
	fn stroke(&mut self, step: usize, value: i16) {
		let (from, v) = self.last.unwrap_or((step, value));
		let distance = from.abs_diff(step).max(1) as i32;
		for i in from.min(step)..=from.max(step) {
			let k = i.abs_diff(from) as i32;
			let y = if i == step {
				value
			} else {
				(i32::from(v) + (i32::from(value - v) * k) / distance) as i16
			};
			self.lane.set(&mut self.draft.steps[i], y);
		}
		self.last = Some((step, value));
	}

	fn grid(&mut self, ui: &mut Ui, beat: Option<f64>) {
		ui.horizontal_wrapped(|ui| {
			for lane in [Lane::Velocity, Lane::Gate, Lane::Transpose] {
				ui.selectable_value(&mut self.lane, lane, lane.label());
			}
			if ui.button(tr("Reset")).clicked() {
				for step in &mut self.draft.steps {
					self.lane.set(step, self.lane.value(&ArpStep::default()));
				}
			}
		});
		let (area, r) =
			ui.allocate_exact_size(vec2(ui.available_width(), 152.), Sense::click_and_drag());
		r.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::WidgetType::Slider,
				ui.is_enabled(),
				format!("{} · {}", tr("Arpeggiator"), self.lane.label()),
			)
		});
		let plot = Rect::from_min_max(area.min + vec2(0., 19.), area.max - vec2(0., 21.));
		let n = self.draft.steps.len();
		let width = plot.width() / n as f32;
		let (lo, hi) = self.lane.bounds();
		let scale = |v: i16| plot.bottom() - (v - lo) as f32 / (hi - lo) as f32 * plot.height();
		if (r.clicked() || r.dragged() || r.drag_stopped())
			&& let Some(p) = r.interact_pointer_pos()
		{
			let i = (((p.x - plot.left()) / width) as usize).min(n - 1);
			let f = ((plot.bottom() - p.y) / plot.height()).clamp(0., 1.);
			self.stroke(i, lo + (f * (hi - lo) as f32).round() as i16);
		}
		if !r.dragged() {
			self.last = None;
		}
		let active = beat
			.filter(|_| self.draft.enabled)
			.map(|b| (self.draft.position(b).0 % n as u64) as usize);
		let painter = ui.painter();
		painter.rect_filled(area, 5., theme::BG_DEEP);
		let base = scale(lo.max(0));
		for (i, step) in self.draft.steps.iter().enumerate() {
			let left = plot.left() + i as f32 * width;
			let x = left + width / 2.;
			let color = if active == Some(i) {
				theme::PLAYING
			} else if step.velocity == 0 {
				theme::TEXT_FAINT
			} else {
				match self.lane {
					Lane::Velocity => theme::ACCENT,
					Lane::Gate => theme::LOOP,
					Lane::Transpose => theme::PATTERN,
				}
			};
			let slot = Rect::from_min_max(
				pos2(left + 2., plot.top()),
				pos2(left + width - 2., plot.bottom()),
			);
			painter.rect_filled(
				slot,
				3.,
				if active == Some(i) {
					theme::PLAYING_SOFT
				} else if i / 4 % 2 == 0 {
					theme::BG_WIDGET
				} else {
					theme::BG_RAISED
				},
			);
			let value = self.lane.value(step);
			let y = scale(value);
			let bar = Rect::from_min_max(
				pos2(slot.left(), y.min(base)),
				pos2(slot.right(), y.max(base)),
			);
			if bar.height() > 0. {
				painter.rect_filled(bar, 2., color);
			}
			if lo < 0 {
				painter.line_segment(
					[pos2(slot.left(), base), pos2(slot.right(), base)],
					Stroke::new(1., theme::TEXT_DIM),
				);
			}
			painter.text(
				pos2(x, area.top() + 9.),
				Align2::CENTER_CENTER,
				i + 1,
				theme::mono(10.),
				if active == Some(i) {
					color
				} else {
					theme::TEXT_DIM
				},
			);
			painter.text(
				pos2(x, area.bottom() - 10.),
				Align2::CENTER_CENTER,
				value,
				theme::mono_medium(11.),
				color,
			);
		}
		ui.small(tr("Drag across steps to draw. Zero velocity makes a rest."));
	}
}

pub(super) fn show(ctx: &Context, state: &mut AppState, locked: bool) {
	let Some(mut view) = ctx.data_mut(|d| {
		let v = d.get_temp::<Editor>(key());
		d.remove::<Editor>(key());
		v
	}) else {
		return;
	};
	let Some(t) = state.project().track(view.track) else {
		return;
	};
	if t.kind != TrackKind::Instrument || t.freeze.is_some() {
		return;
	}
	if view.source.as_ref() != t.arpeggiator.as_deref() {
		view.source = t.arpeggiator.as_deref().cloned();
		view.draft = initial(view.source.as_ref());
		view.last = None;
	}
	let mut visible = true;
	let title = format!("{} · {}", tr("Arpeggiator"), t.name);
	let beat = state.is_playing().then(|| state.position().beats());
	let width = (ctx.content_rect().width() - 60.).clamp(320., 560.);
	egui::Window::new(title)
		.id(Id::new("arp-panel"))
		.open(&mut visible)
		.frame(theme::dialog_frame())
		.resizable(false)
		.collapsible(false)
		.default_pos(ctx.content_rect().center() - vec2(width / 2., 200.))
		.show(ctx, |ui| {
			ui.set_width(width);
			ui.add_enabled_ui(!locked && !state.ai.busy(), |ui| {
				controls(ui, &mut view.draft, view.source.as_ref());
				ui.add_space(5.);
				view.grid(ui, beat);
				ui.horizontal(|ui| {
					if ui
						.button(if state.is_playing() {
							tr("Stop")
						} else {
							tr("Play")
						})
						.clicked()
					{
						state.toggle_play();
					}
					ui.label(
						RichText::new(if view.draft.enabled {
							tr("On")
						} else {
							tr("Bypass")
						})
						.color(if view.draft.enabled {
							theme::PLAYING
						} else {
							theme::TEXT_DIM
						}),
					);
				});
			});
		});
	if !locked
		&& !state.ai.busy()
		&& !ctx.input(|i| i.pointer.primary_down())
		&& view.draft != initial(view.source.as_ref())
	{
		if state.apply(Command::SetArpeggiator {
			track: view.track,
			settings: Some(view.draft.clone()),
		}) {
			view.source = Some(view.draft.clone());
		} else {
			view.draft = initial(view.source.as_ref());
		}
	}
	if visible {
		ctx.data_mut(|d| d.insert_temp(key(), view));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn fast_reverse_drags_draw_the_skipped_steps() {
		let mut e = Editor {
			track: TrackId::new(),
			source: None,
			draft: Arpeggiator::default(),
			lane: Lane::Velocity,
			last: None,
		};
		e.stroke(7, 140);
		e.stroke(0, 0);
		assert_eq!(
			e.draft.steps.iter().map(|s| s.velocity).collect::<Vec<_>>(),
			[0, 20, 40, 60, 80, 100, 120, 140]
		);
		e.last = None;
		e.lane = Lane::Transpose;
		e.stroke(3, -12);
		assert_eq!(e.draft.steps[3].transpose, -12);
		assert_eq!(e.draft.steps[3].velocity, 60);
	}
}
