use std::f32::consts::TAU;

use super::*;

const OSC: Color32 = COLORS[6];
const AMP: Color32 = COLORS[3];
const FM: Color32 = COLORS[4];
const BODY: Color32 = COLORS[1];

pub(super) fn synth(ui: &mut Ui, state: &mut AppState, p: Patch) {
	let page = p.tabs(
		ui,
		"hybrid-page",
		&[
			mark("Mixer"),
			mark("Oscillators"),
			"FM",
			mark("Additive"),
			mark("Acoustic"),
			mark("Modulation"),
		],
	);
	let h = ui.available_height().clamp(222.0, 320.0);
	match page {
		0 => mixer(ui, state, p, h),
		1 => oscillators(ui, state, p, h),
		2 => fm(ui, state, p, h),
		3 => additive(ui, state, p, h),
		4 => acoustic(ui, state, p, h),
		_ => modulation(ui, state, p, h),
	}
}

fn mixer(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let [mix, amp, out] = sections(ui, [270., 266., 260.], h.max(234.));
	let rect = panel(ui, mix, mark("Sources"), OSC);
	for (i, (id, name, color)) in [
		("osc1_level", "OSC 1", OSC),
		("osc2_level", "OSC 2", OSC),
		("osc3_level", "OSC 3", OSC),
		("sub", mark("Sub"), OSC),
		("fm_level", "FM", FM),
		("additive", mark("Additive"), FM),
		("string", mark("String"), BODY),
		("resonator", mark("Resonator"), BODY),
	]
	.into_iter()
	.enumerate()
	{
		p.knob(ui, state, cell(rect, i, 4, 2), id, name, color);
	}
	p.adsr(ui, state, panel(ui, amp, mark("Amp"), AMP), "", AMP);
	let rect = panel(ui, out, mark("Output"), COLORS[5]);
	let mut bar = row(ui, rect.with_max_y(rect.top() + 24.));
	p.toggle(&mut bar, state, "mono", "Mono", COLORS[5]);
	p.toggle(&mut bar, state, "legato", mark("Legato"), COLORS[5]);
	let bottom = rect.with_min_y(rect.top() + 27.);
	p.knobs(
		ui,
		state,
		bottom,
		&[
			("cutoff", mark("Cutoff")),
			("resonance", mark("Reso")),
			("key_track", mark("Key track")),
			("velocity_sensitivity", mark("Velocity")),
			("glide", mark("Glide")),
			("width", mark("Width")),
			("gain", mark("Gain")),
		],
		COLORS[5],
	);
}

fn oscillators(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let parts = sections(ui, [270., 270., 270.], h);
	let wave_labels = &crate::state::poly_synth_editor::WAVE_NAMES;
	for (i, area) in parts.into_iter().enumerate() {
		let n = i + 1;
		let color = [OSC, COLORS[5], FM][i];
		let rect = panel(ui, area, &format!("OSC {n}"), color);
		let id = format!("osc{n}_wave");
		let selected = p.value(state, &id).round() as usize;
		let upper = rect.with_max_y(rect.bottom() - ROW - 4.);
		let mut cards = row(ui, upper.with_max_y(upper.top() + 54.));
		cards.spacing_mut().item_spacing.x = ((upper.width() - 256.) / 3.).clamp(0., 6.);
		for (j, wave) in [
			kit::Wave::Sine,
			kit::Wave::Saw,
			kit::Wave::Square,
			kit::Wave::Triangle,
		]
		.into_iter()
		.enumerate()
		{
			let resp = kit::mode_card(
				&mut cards,
				j == selected,
				wave_labels[j],
				color,
				kit::CardShape::Tall,
				|p, r, c| kit::paint_wave(p, r, wave, c),
			);
			if resp.clicked() && j != selected {
				p.commit(state, &id, j as f32);
			}
			p.menu(ui, state, &id, &resp);
		}
		let level = format!("osc{n}_level");
		if i == 0 {
			let mut bar = row(ui, upper.with_min_y(upper.top() + 56.));
			p.toggle(&mut bar, state, "phase_reset", mark("Phase Reset"), color);
			p.knobs(
				ui,
				state,
				rect.with_min_y(rect.bottom() - ROW),
				&[
					(&level, mark("Level")),
					("sub", mark("Sub")),
					("sub_phase", mark("Phase")),
					("drift", mark("Drift")),
				],
				color,
			);
		} else {
			let tune = format!("osc{n}_semitones");
			let detune = format!("osc{n}_cents");
			p.knobs(
				ui,
				state,
				rect.with_min_y(rect.top() + 64.),
				&[
					(&level, mark("Level")),
					(&tune, mark("Tune")),
					(&detune, mark("Detune")),
				],
				color,
			);
		}
	}
}

fn fm(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let [a, b] = sections(ui, [312., 274.], h);
	let (display, knobs) = above_knobs(panel(ui, a, mark("FM Index"), FM), 4);
	let ratio = p.value(state, "fm_ratio");
	let index = p.value(state, "fm_index");
	let painter = plot(ui, display);
	curve(&painter, display, theme::BORDER_STRONG, |t| {
		(TAU * t * 2.).sin()
	});
	curve(&painter, display, FM, |t| {
		let phase = TAU * t * 2.;
		(phase + index * (phase * ratio).sin()).sin()
	});
	vertical(ui, state, p, display, "fm_index");
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("fm_level", mark("Level")),
			("fm_ratio", mark("FM Ratio")),
			("fm_index", mark("Index")),
			("fm_env", mark("Amount")),
		],
		FM,
	);
	p.adsr(
		ui,
		state,
		panel(ui, b, mark("Index Envelope"), OSC),
		"fm_",
		OSC,
	);
}

fn additive(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let stretch = p.value(state, "stretch") * 0.00003;
	let weights: [f32; 8] =
		std::array::from_fn(|i| p.value(state, &format!("partial{}", i + 1)) * 0.01);
	let h = if ui.available_width() < 494. {
		h.max(282.)
	} else {
		h
	};
	let [a, b] = sections(ui, [510., 220.], h);
	let (bars, knobs) = above_knobs(panel(ui, a, mark("Harmonics"), FM), 8);
	let painter = plot(ui, bars);
	for (i, &w) in weights.iter().enumerate() {
		let id = format!("partial{}", i + 1);
		let rect = cell(bars, i, 8, 1).shrink2(vec2(2., 5.));
		let bar = rect.shrink2(vec2(rect.width() * 0.22, 0.));
		let top = bar.bottom() - bar.height() * w;
		painter.rect_filled(bar.with_min_y(top), 2., FM.gamma_multiply(0.3));
		painter.hline(bar.x_range(), top, Stroke::new(3., FM));
		vertical(ui, state, p, rect, &id);
		let cols = columns(knobs.width(), 8);
		p.knob(
			ui,
			state,
			cell(knobs, i, cols, 8_usize.div_ceil(cols)),
			&id,
			&(i + 1).to_string(),
			FM,
		);
	}
	let (display, knobs) = above_knobs(panel(ui, b, mark("Additive"), OSC), 2);
	let norm = weights.iter().sum::<f32>().max(1.);
	let painter = plot(ui, display);
	curve(&painter, display, OSC, |t| {
		weights
			.iter()
			.enumerate()
			.map(|(i, w)| {
				let n = (i + 1) as f32;
				let ratio = n * (1. + stretch * (n * n - 1.)).sqrt();
				w * (TAU * t * 2. * ratio).sin()
			})
			.sum::<f32>()
			/ norm
	});
	vertical(ui, state, p, display, "stretch");
	p.knobs(
		ui,
		state,
		knobs,
		&[("additive", mark("Level")), ("stretch", mark("Stretch"))],
		OSC,
	);
}

fn acoustic(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let [a, b, touch] = sections(ui, [276., 276., 250.], h.max(250.));
	let (display, knobs) = above_knobs(panel(ui, a, mark("String"), FM), 4);
	let painter = plot(ui, display);
	let r = display.shrink(8.);
	let x = r.left() + r.width() * p.value(state, "pluck_position") * 0.01;
	let decay = p.value(state, "string_decay");
	let damping = p.value(state, "damping") * 0.01;
	for i in (0..5).rev() {
		let t = i as f32;
		let y = r.center().y - r.height() * 0.44 * (-t * (450. / decay + damping * 0.75)).exp();
		theme::glow_line(
			&painter,
			vec![r.left_center(), pos2(x, y), r.right_center()],
			FM.gamma_multiply(1. / (1. + t)),
		);
	}
	let at = pos2(x, r.top() + r.height() * 0.06);
	painter.circle_filled(at, 4., FM);
	let resp = ui
		.interact(display, p.id("pluck_position"), Sense::click_and_drag())
		.on_hover_cursor(CursorIcon::ResizeHorizontal);
	if let Some(pos) = resp.interact_pointer_pos() {
		p.gesture(
			ui,
			state,
			"pluck_position",
			&resp,
			(pos.x - r.left()) * 100. / r.width(),
		);
	}
	p.menu(ui, state, "pluck_position", &resp);
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("string", mark("Level")),
			("string_decay", mark("Decay")),
			("damping", mark("Damping")),
			("pluck_position", mark("Position")),
		],
		FM,
	);

	let (display, knobs) = above_knobs(panel(ui, b, mark("Resonator"), BODY), 4);
	let painter = plot(ui, display);
	let material = p.value(state, "material") * 0.01;
	let hardness = p.value(state, "hammer") * 0.01;
	let decay = p.value(state, "resonator_decay");
	let r = display.shrink(8.);
	for (i, metal) in [1., 2.71, 5.19, 8.37, 12.27, 16.9].into_iter().enumerate() {
		let n = i as f32;
		let hz = n + 1. + material * (metal - (n + 1.));
		let x = r.left() + r.width() * hz / 18.;
		let y = r.bottom() - r.height() / (1. + n * (5. - 4.3 * hardness)).sqrt();
		let w = r.width() * 0.038 / (1. + decay / 2400.);
		theme::glow_line(
			&painter,
			vec![pos2(x - w, r.bottom()), pos2(x, y), pos2(x + w, r.bottom())],
			BODY,
		);
		painter.circle_filled(pos2(x, y), 2.5, BODY);
	}
	vertical(ui, state, p, display, "material");
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("resonator", mark("Level")),
			("resonator_decay", mark("Decay")),
			("material", mark("Material")),
			("hammer", mark("Hammer")),
		],
		BODY,
	);
	let keys = touch.with_max_y(touch.center().y - GAP * 0.5);
	let bass = touch.with_min_y(touch.center().y + GAP * 0.5);
	p.knobs(
		ui,
		state,
		panel(ui, keys, mark("Keys"), OSC),
		&[
			("sympathy", mark("Sympathy")),
			("action", mark("Action")),
			("key_off", mark("Key Off")),
		],
		OSC,
	);
	p.knobs(
		ui,
		state,
		panel(ui, bass, mark("Bass"), AMP),
		&[
			("pluck", mark("Pluck")),
			("palm_mute", mark("Palm Mute")),
			("slide", mark("Slide")),
		],
		AMP,
	);
}

fn modulation(ui: &mut Ui, state: &mut AppState, p: Patch, h: f32) {
	let [a, b, c] = sections(ui, [242., 280., 222.], h);
	let (display, knobs) = above_knobs(panel(ui, a, mark("Pitch Envelope"), BODY), 3);
	let painter = plot(ui, display);
	let at = p.value(state, "pitch_attack").cbrt();
	let dt = p.value(state, "pitch_decay").cbrt();
	let peak = p.value(state, "pitch_env") / 48.;
	let r = display.shrink(8.);
	let y = r.center().y;
	let a = pos2(r.left() + r.width() * at / 45., y - r.height() * peak * 0.5);
	let btm = pos2(a.x + r.width() * dt / 45., y);
	theme::glow_line(
		&painter,
		vec![r.left_center(), a, btm, r.right_center()],
		BODY,
	);
	painter.circle_filled(a, 4., BODY);
	vertical(ui, state, p, display, "pitch_env");
	p.knobs(
		ui,
		state,
		knobs,
		&[
			("pitch_env", mark("Amount")),
			("pitch_attack", mark("Attack")),
			("pitch_decay", mark("Decay")),
		],
		BODY,
	);
	p.adsr(
		ui,
		state,
		panel(ui, b, mark("Modulation"), OSC),
		"mod_",
		OSC,
	);
	p.knobs(
		ui,
		state,
		panel(ui, c, mark("Target"), FM),
		&[
			("mod_cutoff", mark("Cutoff")),
			("mod_osc2", "OSC 2"),
			("mod_partials", mark("Harmonics")),
		],
		FM,
	);
}

fn vertical(ui: &mut Ui, state: &mut AppState, p: Patch, rect: Rect, id: &str) {
	let param = p.param(id);
	let resp = ui
		.interact(rect, p.id(&format!("graph-{id}")), Sense::click_and_drag())
		.on_hover_cursor(CursorIcon::ResizeVertical);
	resp.widget_info(|| {
		egui::WidgetInfo::slider(
			ui.is_enabled(),
			p.value(state, id).into(),
			tr_str(param.name),
		)
	});
	if let Some(pos) = resp.interact_pointer_pos() {
		let v = KnobSpec::registered(param).from_pos((rect.bottom() - pos.y) / rect.height());
		p.gesture(ui, state, id, &resp, v);
	}
	p.menu(ui, state, id, &resp);
}
