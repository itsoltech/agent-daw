//! Stereo stage, reflection paths and the wet response of a fresh Studio Room.

use super::*;
use cadenza_dsp::Transport;

const WALL: Color32 = COLORS[5];
const SOURCE: Color32 = COLORS[2];
const TAIL: Color32 = COLORS[6];
const STEREO: [Color32; 2] = [theme::STEREO_L, theme::STEREO_R];

pub(super) fn effect(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let mix = p.value(state, "mix");
	ui.horizontal_wrapped(|ui| {
		if !p.cx.compact {
			ui.label(egui::RichText::new(tr("Mix")).color(theme::TEXT_DIM));
		}
		for (label, value) in [(tr("Insert"), p.param("mix").default), (tr("Return"), 100.)] {
			let selected = (value - mix).abs() < 0.01;
			if ui
				.selectable_label(selected, format!("{label} · {value:.0}%"))
				.on_hover_text(format!(
					"{}\n{} › {} · Studio Room",
					tr(
						"Only Mix changes. For a shared room, add the effect to a return and send tracks to it."
					),
					tr("+ Send"),
					tr("New"),
				))
				.clicked() && !selected
			{
				p.commit(state, "mix", value);
			}
		}
	});

	let widths = [310., 354.];
	let h = if ui.available_width() < widths[0] + GAP + widths[1] {
		((ui.available_height() - GAP) * 0.5).clamp(224., 292.)
	} else {
		ui.available_height().clamp(270., 376.)
	};
	let [room, tail] = sections(ui, widths, h);
	let controls = [
		("size", mark("Length")),
		("distance", mark("Distance")),
		("width", mark("Width")),
		("mix", mark("Mix")),
	];
	let controls = &controls[..if p.cx.compact { 4 } else { 3 }];
	let (display, knobs) = above_knobs(panel(ui, room, mark("Room"), WALL), controls.len());
	stage(ui, state, p, display);
	p.knobs(ui, state, knobs, controls, WALL);
	let (display, knobs) = above_knobs(panel(ui, tail, mark("Impulse response"), TAIL), 4);
	response(ui, state, p, display);
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("early", mark("Early")),
			("decay", mark("Decay")),
			("damping", mark("Damping")),
			("low_cut", mark("Low cut")),
		],
		TAIL,
	);
}

fn handle(ui: &Ui, state: &mut AppState, p: Patch, rect: Rect, id: &str, label: &str) -> Response {
	let resp = ui
		.interact(rect, p.id(id), Sense::click_and_drag())
		.on_hover_cursor(CursorIcon::ResizeHorizontal)
		.on_hover_text(label);
	let value = p.value(state, id);
	resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(value), label));
	p.menu(ui, state, id, &resp);
	resp
}

fn stage(ui: &mut Ui, state: &mut AppState, p: Patch, rect: Rect) {
	let painter = plot(ui, rect);
	let bounds = rect.shrink2(vec2(12., 26.));
	let length = p.value(state, "size");
	let range = p.param("size");
	let wall = (bounds.left() + bounds.width() * 0.54)..=bounds.right();
	let right = egui::remap(length, range.min..=range.max, wall.clone());
	let room = bounds.with_max_x(right);
	let center = room.center().y;
	let edge = bounds
		.with_min_x(right - 10.)
		.with_max_x(bounds.right() + 10.);
	let size = handle(ui, state, p, edge, "size", tr("Room length"));
	if let Some(pos) = size.interact_pointer_pos() {
		p.gesture(
			ui,
			state,
			"size",
			&size,
			egui::remap(pos.x, wall.clone(), range.min..=range.max),
		);
	}
	let wall_color = if size.hovered() || size.dragged() {
		theme::TEXT
	} else {
		WALL
	};
	painter.rect(
		room,
		2.,
		WALL.gamma_multiply(0.065),
		Stroke::new(1.25, WALL),
		StrokeKind::Inside,
	);
	painter.rect_filled(
		Rect::from_center_size(room.right_center(), vec2(6., 24.)),
		3.,
		wall_color,
	);
	if bounds.right() - right > 32. {
		let ruler = Stroke::new(1., wall_color.gamma_multiply(0.65));
		painter.hline((right + 7.)..=bounds.right(), center, ruler);
		for i in 2..=16 {
			let tick = egui::remap(i as f32, range.min..=range.max, wall.clone());
			if tick > right + 8. {
				let d = if i % 4 == 0 { 5. } else { 2. };
				painter.vline(tick, (center - d)..=(center + d), ruler);
			}
		}
	}
	painter.text(
		room.right_top() - vec2(0., 4.),
		Align2::RIGHT_BOTTOM,
		device::format_value(length, "m"),
		theme::mono(11.),
		wall_color,
	);

	// Match the normalized listener and two source positions in StudioRoom's
	// image-source model. Show the plan view, omitting floor and ceiling paths.
	let listener = pos2(
		room.left() + 0.225 * room.width(),
		room.top() + 0.46 * room.height(),
	);
	let start = room.left() + 0.36 * room.width();
	let span = 0.43 * room.width();
	let distance = p.value(state, "distance") * 0.01;
	let x = start + span * distance;
	let pos = handle(
		ui,
		state,
		p,
		room.with_max_x(edge.left()),
		"distance",
		tr("Move source"),
	);
	if let Some(pt) = pos.interact_pointer_pos() {
		p.gesture(ui, state, "distance", &pos, 100. * (pt.x - start) / span);
	}
	let source_color = if pos.hovered() || pos.dragged() {
		theme::TEXT
	} else {
		SOURCE
	};
	let early = (p.value(state, "early") * 0.01).sqrt();
	let mut peaks = [0f32; 2];
	for frame in p.cx.frames.iter().rev().take(512) {
		for (peak, sample) in peaks.iter_mut().zip(frame.input) {
			*peak = peak.max(sample.abs());
		}
	}
	let offset = room.height() * 0.145;
	painter.vline(
		x,
		(center - offset)..=(center + offset),
		Stroke::new(1., source_color),
	);
	for (i, sign) in [-1., 1.].into_iter().enumerate() {
		let source = pos2(x, center + sign * offset);
		let side = center + sign * room.height() * 0.5;
		let bounce = |wall: f32, a: f32, b: f32| (wall - a) / (2. * wall - a - b);
		let path = |point| {
			painter.add(egui::Shape::line(
				vec![source, point, listener],
				Stroke::new(1.25, STEREO[i].gamma_multiply(early * 0.78)),
			));
			painter.circle_filled(point, 2.5, STEREO[i].gamma_multiply(early));
		};
		let t = bounce(side, source.y, listener.y);
		path(pos2(source.x + t * (listener.x - source.x), side));
		let t = bounce(right, source.x, listener.x);
		path(pos2(right, source.y + t * (listener.y - source.y)));
		painter.circle_filled(
			source,
			9. + 24. * peaks[i].sqrt().min(1.),
			source_color.gamma_multiply(0.16),
		);
		painter.circle_filled(source, 4., source_color);
	}
	painter.circle_filled(listener, 5., WALL);
	painter.circle_stroke(listener, 8., Stroke::new(1., WALL));
	devices::legend(
		&painter,
		rect.left_bottom() + vec2(10., -13.),
		&[(tr("Listener"), WALL), (tr("Source"), SOURCE)],
	);
}

const SECONDS: f32 = 2.5;
const BINS: usize = 512;

fn response(ui: &mut Ui, state: &mut AppState, p: Patch, rect: Rect) {
	let values: Vec<_> =
		p.cx.info
			.params
			.iter()
			.map(|param| {
				if param.id == "mix" {
					100.
				} else {
					devices::stored(state, p.cx.r, p.cx.info, param.id)
				}
			})
			.collect();
	let painter = ui.painter().with_clip_rect(rect);
	kit::paint_display(&painter, rect);
	let chart = rect.shrink2(vec2(10., 23.)).with_min_x(rect.left() + 29.);
	let peaks = waveform(
		ui,
		p.id("wet-response"),
		chart.with_min_x(chart.center().x),
		values,
		impulse,
	);
	// A square-root time axis separates the first wall returns from one another.
	let x = |time: f32| chart.left() + (time / SECONDS).sqrt() * chart.width();
	let y = |db: f32| chart.bottom() - chart.height() * (db / 96. + 1.).clamp(0., 1.);
	let grid = Stroke::new(1., theme::BORDER_SUBTLE);
	painter.text(
		pos2(chart.left() - 4., rect.top() + 11.),
		Align2::RIGHT_CENTER,
		"dB",
		theme::mono(10.),
		theme::TEXT_DIM,
	);
	for db in [0., -24., -48., -72., -96.] {
		painter.hline(chart.x_range(), y(db), grid);
		painter.text(
			pos2(chart.left() - 4., y(db)),
			Align2::RIGHT_CENTER,
			format!("{db:.0}"),
			theme::mono(10.),
			theme::TEXT_FAINT,
		);
	}
	for time in [0.1, 0.5, 1., 2.] {
		painter.vline(x(time), chart.y_range(), grid);
		painter.text(
			pos2(x(time), chart.bottom() + 5.),
			Align2::CENTER_TOP,
			device::format_value(time, "s"),
			theme::mono(10.),
			theme::TEXT_DIM,
		);
	}
	for (i, &(l, r)) in peaks.iter().enumerate() {
		let x = chart.left() + chart.width() * i as f32 / BINS as f32;
		let floor = y(20. * l.max(r).log10());
		if floor >= chart.bottom() {
			continue;
		}
		painter.vline(
			x,
			floor..=chart.bottom(),
			Stroke::new(
				(chart.width() / BINS as f32).max(1.),
				TAIL.gamma_multiply(0.3),
			),
		);
		for (level, color) in [l, r].into_iter().zip(STEREO) {
			let tip = y(20. * level.log10());
			if tip < chart.bottom() {
				painter.circle_filled(pos2(x, tip), 0.85, color);
			}
		}
	}
	devices::legend(
		&painter,
		pos2(chart.left(), rect.top() + 11.),
		&[("L", STEREO[0]), ("R", STEREO[1])],
	);
	let decay = p.value(state, "decay");
	let resp = handle(ui, state, p, rect, "decay", tr("Decay time"));
	if let Some(pos) = resp.interact_pointer_pos() {
		let t = ((pos.x - chart.left()) / chart.width()).clamp(0., 1.);
		p.gesture(ui, state, "decay", &resp, t * t * SECONDS);
	}
	let color = if resp.hovered() || resp.dragged() {
		theme::TEXT
	} else {
		TAIL
	};
	painter.vline(x(decay), chart.y_range(), Stroke::new(1.5, color));
	painter.circle_filled(pos2(x(decay), chart.top()), 4., color);
	painter.text(
		rect.right_top() + vec2(-9., 11.),
		Align2::RIGHT_CENTER,
		format!("RT60  {}", device::format_value(decay, "s")),
		theme::mono(11.),
		color,
	);
}

fn impulse(values: Vec<f32>) -> Peaks {
	const BLOCK: usize = 240;
	const SAMPLES: usize = (48_000. * SECONDS) as usize;
	let mut dsp = cadenza_dsp::create("studio_room").unwrap();
	dsp.prepare(48_000., BLOCK);
	for (i, value) in values.into_iter().enumerate() {
		dsp.set_param(i, value);
	}
	dsp.reset();
	let mut peaks = vec![(0f32, 0f32); BINS];
	for start in (0..SAMPLES).step_by(BLOCK) {
		let mut left = [0.; BLOCK];
		let mut right = [0.; BLOCK];
		if start == 0 {
			left[0] = 1.;
			right[0] = 1.;
		}
		dsp.process(&mut left, &mut right, &[], &Transport::default());
		for i in 0..BLOCK {
			let t = (start + i) as f32 / SAMPLES as f32;
			let bin = (t.sqrt() * BINS as f32) as usize;
			peaks[bin].0 = peaks[bin].0.max(left[i].abs());
			peaks[bin].1 = peaks[bin].1.max(right[i].abs());
		}
	}
	peaks.into()
}
