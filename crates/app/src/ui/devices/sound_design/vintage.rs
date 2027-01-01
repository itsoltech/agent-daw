use std::f32::consts::TAU;

use super::*;

pub(super) fn shortcuts(ctx: &egui::Context, state: &mut AppState, r: DeviceRef) {
	for (i, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3]
		.into_iter()
		.enumerate()
	{
		if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key))
			&& state
				.param_value(r.track, r.device, "mode")
				.unwrap_or(0.)
				.round() != i as f32
		{
			state.commit_param(r.track, r.device, "mode", i as f32);
		}
	}
}

pub(super) fn effect(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let mode = (p.value(state, "mode").round() as usize).min(2);
	let color = [COLORS[1], COLORS[7], COLORS[4]][mode];
	let h = ui.available_height().clamp(286., 350.);
	let [modes, motion, signal] = sections(ui, [166., 310., 350.], h);
	let a = panel(ui, modes, mark("Mode"), color);
	let mut cards = child(ui, a);
	cards.spacing_mut().item_spacing.y = 5.;
	for (i, &label) in device::param_choices("vintage", "mode")
		.unwrap()
		.iter()
		.enumerate()
	{
		let resp = kit::mode_card(
			&mut cards,
			i == mode,
			label,
			color,
			kit::CardShape::Wide,
			|p, r, c| {
				let stroke = Stroke::new(1.4, c);
				match i {
					0 => {
						for x in [-5., 5.] {
							let pt = r.center() + vec2(x, -2.);
							p.circle_stroke(pt, 4., stroke);
							p.circle_filled(pt, 1.3, c);
						}
						p.hline(r.x_range(), r.center().y + 6., stroke);
					}
					1 => {
						p.circle_stroke(r.center(), 9., stroke);
						p.circle_stroke(r.center(), 6., stroke);
						p.circle_filled(r.center(), 2., c);
					}
					_ => {
						for (k, v) in [0.35, 0.7, 1., 0.48, 0.25, 0.46].iter().enumerate() {
							let x = r.left() + k as f32 * 3.5;
							p.vline(
								x,
								r.bottom() - r.height() * v..=r.bottom(),
								Stroke::new(2., c),
							);
						}
					}
				}
			},
		);
		if resp.clicked() && mode != i {
			p.commit(state, "mode", i as f32);
		}
		p.menu(ui, state, "mode", &resp);
	}
	let mut rates = child(ui, a.with_min_y(a.top() + 150.));
	rates
		.add_enabled_ui(mode == 2, |ui| {
			p.knobs(
				ui,
				state,
				a.with_min_y(a.top() + 150.),
				&[("rate", mark("Rate")), ("bits", mark("Bit depth"))],
				color,
			);
		})
		.response
		.on_disabled_hover_text(tr("Sampler"));
	let (display, knobs) = above_knobs(panel(ui, motion, mark("Drift"), color), 4);
	let painter = plot(ui, display);
	let wow = p.value(state, "wow");
	let flutter = p.value(state, "flutter");
	let slow = p.value(state, "wow_rate");
	let fast = p.value(state, "flutter_rate");
	let cycle = |t: f32, f: f32| (TAU * t * 2. * f).sin();
	let band = |i| cell(display, i, 1, 2).shrink(6.);
	for (i, id, label, c, depth, hz, weight, ratio) in [
		(0, "wow", mark("Wow"), color, wow, slow, 0.84, 1.63),
		(
			1,
			"flutter",
			mark("Flutter"),
			COLORS[5],
			flutter,
			fast,
			0.75,
			0.71,
		),
	] {
		let area = band(i);
		let r = area.with_min_y(area.top() + 14.);
		painter.text(
			area.min,
			Align2::LEFT_TOP,
			format!("{}  ·  {}", tr_str(label), device::format_value(hz, "Hz")),
			theme::mono(10.5),
			c,
		);
		curve(&painter, r, c, |t| {
			depth * 0.01 * (weight * cycle(t, hz) + (1. - weight) * cycle(t, hz * ratio))
		});
		let resp = ui
			.interact(area, p.id(id), Sense::click_and_drag())
			.on_hover_cursor(CursorIcon::ResizeVertical);
		if let Some(pos) = resp.interact_pointer_pos() {
			p.gesture(
				ui,
				state,
				id,
				&resp,
				100. * (r.bottom() - pos.y) / r.height(),
			);
		}
		p.menu(ui, state, id, &resp);
	}
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("wow", mark("Wow")),
			("wow_rate", mark("Rate")),
			("flutter", mark("Flutter")),
			("flutter_rate", mark("Rate")),
		],
		color,
	);
	let mut controls = vec![
		("drive", mark("Drive")),
		("cutoff", mark("Cutoff")),
		("noise", mark("Noise")),
		("crackle", mark("Crackle")),
		("output", mark("Output")),
	];
	if p.cx.compact {
		controls.push(("mix", mark("Mix")));
	}
	let (display, knobs) = above_knobs(panel(ui, signal, mark("Output"), color), controls.len());
	let painter = plot(ui, display);
	devices::legend(
		&painter,
		display.min + vec2(8., 12.),
		&[(tr("Input"), theme::TEXT_FAINT), (tr("Output"), color)],
	);
	let area = display.with_min_y(display.top() + 21.).shrink(4.);
	let frames = p.cx.frames;
	if !frames.is_empty() {
		let newest = &frames[frames.len().saturating_sub(512)..];
		for (input, c) in [(true, theme::TEXT_FAINT), (false, color)] {
			curve(&painter, area, c, |t| {
				let frame = newest[(t * (newest.len() - 1) as f32) as usize];
				let pair = if input { frame.input } else { frame.output };
				(pair[0] + pair[1]) * 0.5
			});
		}
	}
	p.knobs(ui, state, knobs, &controls, color);
}
