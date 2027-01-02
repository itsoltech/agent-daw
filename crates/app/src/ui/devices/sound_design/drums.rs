use cadenza_dsp::instruments::{
	drum_designer as dsp,
	drum_sampler::{PADS, pad_name},
};
use cadenza_dsp::{MidiEvent, Processor, Transport};
use egui::{Key, Modifiers};

use super::*;

const GHOST: f32 = 0.24;
const KIT: &[(&str, &str)] = &[
	("tune", mark("Tune")),
	("tone", mark("Tone")),
	("room", mark("Room")),
	("hands", mark("Hands")),
	("position", mark("Position")),
	("rebound", mark("Rebound")),
	("variation", mark("Variation")),
	("seed", mark("Seed")),
	("gain", mark("Gain")),
];

#[derive(Clone, Copy, PartialEq)]
struct Hit {
	note: u8,
	velocity: f32,
}

impl Default for Hit {
	fn default() -> Self {
		Self {
			note: 38,
			velocity: 0.86,
		}
	}
}

fn name(note: u8) -> &'static str {
	match note {
		40 => tr("Rimshot"),
		_ => tr_str(pad_name(note).unwrap_or_default()),
	}
}

fn selected(ctx: &egui::Context, id: Id) -> Hit {
	ctx.data(|d| d.get_temp(id)).unwrap_or_default()
}

fn trigger(
	ctx: &egui::Context,
	state: &mut AppState,
	r: DeviceRef,
	id: Id,
	hit: Hit,
	editor: Option<&mut InstrumentEditorUi>,
) {
	let time = ctx.input(|i| i.time);
	ctx.data_mut(|d| {
		d.insert_temp(id, hit);
		d.insert_temp(id.with(hit.note), time);
	});
	if let Some(track) = r.track
		&& !ctx.input(|i| i.modifiers.command)
	{
		// Hold a mouse strike until release. Menu and key activations are one-shots.
		if !state.previewing.contains(&(track, hit.note)) {
			state.preview_note_on(track, hit.note, hit.velocity);
			if let Some(editor) = editor {
				editor.designer_hit = Some((r, hit.note));
			} else {
				state.preview_note_off(track, hit.note);
			}
		}
	}
}

pub(super) fn shortcuts(ctx: &egui::Context, state: &mut AppState, r: DeviceRef) {
	let prefix = if state.device(r).and_then(|d| d.builtin_id()) == Some("instrument_rack") {
		"drum_"
	} else {
		""
	};
	let id = Id::new((DOCK, r.device, prefix, "hit"));
	for (i, key) in [
		Key::Num1,
		Key::Num2,
		Key::Num3,
		Key::Num4,
		Key::Num5,
		Key::Num6,
		Key::Num7,
		Key::Num8,
	]
	.into_iter()
	.enumerate()
	{
		let shift = ctx.input(|i| i.modifiers.shift);
		if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
			let note = PADS[i + if shift { 8 } else { 0 }].0;
			let velocity = if ctx.input(|i| i.modifiers.alt) {
				GHOST
			} else {
				0.86
			};
			trigger(ctx, state, r, id, Hit { note, velocity }, None);
		}
	}
	let keys = crate::ui::device_editor::arrows(ctx);
	if keys.h != 0 {
		let mut hit = selected(ctx, id);
		hit.note = (i32::from(hit.note) + keys.h).clamp(35, 81) as u8;
		ctx.data_mut(|d| d.insert_temp(id, hit));
	}
	if keys.v != 0 {
		let hit = selected(ctx, id);
		let group = dsp::GROUPS[dsp::group(hit.note).unwrap_or(0)];
		crate::ui::device_editor::nudge_param(
			state,
			r,
			&format!("{prefix}{group}_level"),
			keys.v as f32,
			keys.shift,
		);
	}
}

pub(super) fn kit(
	ui: &mut Ui,
	state: &mut AppState,
	p: Patch,
	instrument: Option<&mut InstrumentEditorUi>,
) {
	let id = p.id("hit");
	let h = ui.available_height().clamp(
		if ui.available_width() < 314. {
			360.
		} else {
			292.
		},
		380.,
	);
	let [pads, voice, kit] = if ui.available_width() >= 886. {
		sections(ui, [302., 356., 200.], h)
	} else {
		let [a, b] = sections(ui, [296., 336.], h);
		let width = ui.available_width() - 14.;
		let rows = KIT.len().div_ceil(columns(width, KIT.len()));
		[a, b, strip(ui, 36. + ROW * rows as f32)]
	};
	grid(ui, state, p, pads, instrument);
	let hit = selected(ui.ctx(), id);
	let i = dsp::group(hit.note).unwrap_or(0);
	let group = dsp::GROUPS[i];
	let color = COLORS[i];
	let title = format!(
		"{}   ·   GM {}   ·   {} {}",
		name(hit.note),
		hit.note,
		tr("Velocity"),
		(hit.velocity * 127.).round()
	);
	let voice = panel(ui, voice, &title, color);
	let controls: Vec<_> = dsp::INFO
		.params
		.iter()
		.filter_map(|param| {
			let (key, part) = param.id.split_once('_')?;
			if key != group {
				return None;
			}
			let label = match part {
				"tune" => mark("Tune"),
				"decay" => mark("Decay"),
				"level" => mark("Level"),
				"sweep" => mark("Sweep"),
				"body" => mark("Body"),
				"shell" => mark("Shell"),
				"damping" => mark("Damping"),
				"beater" => mark("Beater"),
				"stick" => mark("Stick"),
				"wires" => mark("Wires"),
				"wire_decay" => mark("Wire decay"),
				"brightness" => mark("Brightness"),
				"open_decay" => mark("Open decay"),
				"metal" => mark("Metal"),
				"spread" => mark("Spread"),
				"bell" => mark("Bell"),
				_ => param.name,
			};
			Some((param.id, label))
		})
		.collect();
	let (display, knobs) = above_knobs(voice, controls.len());
	show_hits(ui, state, p, hit, display, color);
	p.knobs(ui, state, knobs, &controls, color);
	let a = panel(ui, kit, mark("Kit"), theme::TEXT);
	p.knobs(ui, state, a, KIT, theme::TEXT);
}

fn grid(
	ui: &mut Ui,
	state: &mut AppState,
	p: Patch,
	area: Rect,
	mut instrument: Option<&mut InstrumentEditorUi>,
) {
	let id = p.id("hit");
	let r = p.cx.r;
	let hit = selected(ui.ctx(), id);
	let now = ui.input(|i| i.time);
	let mut bar = row(ui, area.with_max_y(area.top() + 26.));
	if bar
		.button(tr("Ghost note"))
		.on_hover_text(tr("Soft snare · Shift-click any pad for a ghost note"))
		.clicked()
	{
		trigger(
			ui.ctx(),
			state,
			r,
			id,
			Hit {
				note: 38,
				velocity: GHOST,
			},
			None,
		);
	}
	egui::ComboBox::from_id_salt(id.with("gm"))
		.width(bar.available_width().clamp(92., 180.))
		.selected_text(format!("{} · {}", hit.note, name(hit.note)))
		.show_ui(&mut bar, |ui| {
			for note in 35..=81 {
				if ui
					.selectable_label(note == hit.note, format!("{note} · {}", name(note)))
					.clicked()
				{
					trigger(
						ui.ctx(),
						state,
						r,
						id,
						Hit {
							note,
							..Hit::default()
						},
						None,
					);
				}
			}
		});
	let area = area.with_min_y(area.top() + 30.);
	let counters = state
		.probe_for(r.device)
		.filter(|b| b.is_active() && p.prefix.is_empty())
		.map(|b| b.readings());
	for (i, &(note, _)) in PADS.iter().enumerate() {
		let slot = 12 - (i / 4) * 4 + i % 4;
		let rect = cell(area, slot, 4, 4).shrink(2.);
		let index = dsp::group(note).unwrap_or(0);
		let color = COLORS[index];
		let key = id.with(note);
		if let Some((values, len)) = &counters {
			let at = dsp::NOTE_TRIGGERS_START + usize::from(note - 35);
			if at < *len {
				let count = values[at];
				ui.data_mut(|d| {
					let k = key.with("counter");
					if count > 0. && d.get_temp::<f32>(k).unwrap_or_default() != count {
						d.insert_temp(key, now);
					}
					d.insert_temp(k, count);
				});
			}
		}
		let last = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(-1.);
		let flash = (1. - ((now - last) * 6.) as f32).clamp(0., 1.);
		if flash > 0. {
			ui.ctx().request_repaint();
		}
		let selected = note == hit.note;
		let resp = ui
			.interact(rect, key, Sense::click())
			.on_hover_cursor(CursorIcon::PointingHand);
		let label = name(note);
		resp.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::WidgetType::Button,
				ui.is_enabled(),
				selected,
				format!("{label} · GM {note}"),
			)
		});
		let base = if resp.hovered() {
			theme::BG_HOVER
		} else {
			theme::BG_RAISED
		};
		let fill = theme::mix(
			base,
			color,
			if selected { 0.18 } else { 0.035 } + flash * 0.4,
		);
		let painter = ui.painter();
		painter.rect(
			rect,
			theme::RADIUS_MD,
			fill,
			Stroke::new(1.0, if selected { color } else { theme::BORDER }),
			StrokeKind::Inside,
		);
		let font = theme::medium(11.5);
		let text = crate::ui::mixer::elide(ui, label, &font, rect.width() - 4.);
		painter.text(
			rect.center() + vec2(0., -7.),
			Align2::CENTER_CENTER,
			text,
			font,
			theme::TEXT,
		);
		painter.text(
			rect.center() + vec2(0., 9.),
			Align2::CENTER_CENTER,
			format!("{} · {}", cadenza_model::note_name(note), note),
			theme::mono(10.),
			color,
		);
		let level = p.value(state, &format!("{}_level", dsp::GROUPS[index]));
		let w = (rect.width() - 12.) * ((level + 60.) / 66.).clamp(0., 1.);
		painter.hline(
			(rect.left() + 6.)..=(rect.left() + 6. + w),
			rect.bottom() - 5.,
			Stroke::new(2., color),
		);
		// Strike on press. Keep keyboard activation and short clicks that begin
		// and end in the same frame, without doubling an ordinary mouse release.
		let (pressed, released) =
			ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
		let held = pressed && resp.is_pointer_button_down_on();
		if held || resp.clicked() && (!released || pressed) {
			let y = resp.interact_pointer_pos().map_or(0.75, |pos| {
				((rect.bottom() - pos.y) / rect.height()).clamp(0., 1.)
			});
			let velocity = if ui.input(|i| i.modifiers.shift) {
				GHOST
			} else {
				0.4 + 0.6 * y
			};
			let editor = if held && !released {
				instrument.as_deref_mut()
			} else {
				None
			};
			trigger(ui.ctx(), state, r, id, Hit { note, velocity }, editor);
		}
		resp.on_hover_text(format!(
			"{label} · GM {note}\n{}",
			tr("Higher hits harder · Shift for a ghost note · Ctrl to select")
		));
	}
}

// A close pair and a pause expose alternation and recovery at a constant velocity.
const HITS: [usize; 4] = [0, 80, 120, 240];

fn show_hits(ui: &mut Ui, state: &AppState, p: Patch, hit: Hit, rect: Rect, color: Color32) {
	let painter = plot(ui, rect);
	let id = p.id("four-hits");
	let mut repeat = ui.data(|d| d.get_temp(id)).unwrap_or(false);
	let mut overlay = ui.new_child(
		UiBuilder::new()
			.max_rect(rect.shrink(4.))
			.layout(Layout::right_to_left(Align::Min)),
	);
	if overlay
		.add(egui::Button::selectable(repeat, tr("4 hits")).small())
		.on_hover_text(tr(
			"Compare four strikes at the same velocity before layer and track effects.",
		))
		.clicked()
	{
		repeat = !repeat;
		ui.data_mut(|d| d.insert_temp(id, repeat));
	}
	let params = dsp::INFO
		.params
		.iter()
		.map(|param| devices::stored(state, p.cx.r, p.cx.info, p.param(param.id).id))
		.collect::<Vec<_>>();
	let peaks = waveform(
		ui,
		p.id("drum-preview"),
		rect,
		(hit, repeat, params),
		|(hit, repeat, values)| peaks(hit, repeat, &values),
	);
	if repeat {
		for i in HITS[1..].iter().copied() {
			painter.vline(
				rect.left() + i as f32 * rect.width() / 400.,
				rect.y_range(),
				Stroke::new(1., color.gamma_multiply(0.45)),
			);
		}
	}
	let width = rect.width() / peaks.len().max(1) as f32;
	for (i, &(low, high)) in peaks.iter().enumerate() {
		let y = |v: f32| rect.center().y - v * rect.height() * 0.48;
		painter.vline(
			rect.left() + i as f32 * width,
			y(high)..=y(low) + 0.4,
			Stroke::new(width.max(1.), color),
		);
	}
	painter.text(
		rect.right_bottom() - vec2(6., 4.),
		Align2::RIGHT_BOTTOM,
		"1.0 s",
		theme::mono(10.),
		theme::TEXT_DIM,
	);
}

fn peaks(hit: Hit, repeat: bool, values: &[f32]) -> Peaks {
	let mut dsp = dsp::DrumDesigner::new();
	dsp.prepare(48000., 120);
	for (i, &v) in values.iter().enumerate() {
		dsp.set_param(i, v);
	}
	dsp.reset();
	let event = [MidiEvent::NoteOn {
		offset: 0,
		pitch: hit.note,
		velocity: hit.velocity,
	}];
	(0..400)
		.map(|i| {
			let mut left = [0.; 120];
			dsp.process(
				&mut left,
				&mut [0.; 120],
				if i == 0 || repeat && HITS.contains(&i) {
					&event
				} else {
					&[]
				},
				&Transport::default(),
			);
			left.into_iter()
				.fold((0f32, 0f32), |(l, h), x| (l.min(x), h.max(x)))
		})
		.collect()
}
