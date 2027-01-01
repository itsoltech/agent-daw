//! A paint pass over the existing widgets. Never creates a hit target, scrolls,
//! changes the selection or raises a window to follow the producer.

pub(super) mod cursor;

use cadenza_core::{ClipId, DeviceId, NoteId, ParamAddress, TrackId};
use cadenza_model::{Project, Track};
use cursor::Priority;
use egui::{Color32, Id, Painter, Rect, Stroke, StrokeKind, pos2, vec2};

use crate::state::AppState;
use crate::state::activity::Activity;
pub(super) use crate::state::activity::Target;
use crate::theme;

pub(super) fn color(id: usize) -> Color32 {
	const COLORS: [Color32; cadenza_agent::session::MAX_SUBAGENTS] = [
		theme::MOD,
		theme::MARKER,
		theme::AUTOMATION,
		theme::GAIN_REDUCTION_TEXT,
		theme::METER_LOW,
		theme::TEMPO,
	];
	match id {
		0 => theme::ACCENT,
		n => COLORS[(n - 1) % COLORS.len()],
	}
}

pub(super) fn edits(state: &AppState) -> impl Iterator<Item = &Activity> {
	state.activity.iter().chain(
		state
			.ai
			.team
			.edits
			.values()
			.filter(|_| state.ai.team.active),
	)
}

/// Only presentation reads the displaced view. Commands and cursor geometry
/// always use the current document.
pub(super) fn prior(state: &AppState) -> Option<&Project> {
	state.activity.as_ref()?.prior()
}

pub(super) fn displayed(state: &AppState) -> &Project {
	prior(state).unwrap_or_else(|| state.project())
}

pub(super) fn displayed_track<'a>(state: &'a AppState, track: &'a Track) -> &'a Track {
	prior(state)
		.and_then(|p| p.track(track.id))
		.unwrap_or(track)
}

pub(super) fn param_value(
	state: &AppState,
	track: Option<TrackId>,
	device: DeviceId,
	key: &str,
) -> Option<f32> {
	if let Some(d) = prior(state).and_then(|p| p.device(track, device))
		&& !state.is_automated(&ParamAddress::device(track, device, key))
	{
		return d.params.get(key).copied();
	}
	state.param_value(track, device, key)
}

pub(super) fn volume(state: &AppState, id: Option<TrackId>) -> f32 {
	prior(state)
		.and_then(|p| p.channel(id))
		.filter(|_| !state.is_automated(&crate::state::volume_address(id)))
		.map_or_else(|| state.volume_db(id), |c| c.volume_db)
}

pub(super) fn pan(state: &AppState, id: Option<TrackId>) -> f32 {
	prior(state)
		.and_then(|p| p.channel(id))
		.filter(|_| !state.is_automated(&crate::state::pan_address(id)))
		.map_or_else(|| state.pan(id), |c| c.pan)
}

/// Aim at the future row while the stack and + Insert button stay in place.
pub(super) fn insert_targets(
	ui: &egui::Ui,
	state: &AppState,
	track: Option<TrackId>,
	size: egui::Vec2,
) {
	if prior(state).is_none() {
		return;
	}
	let Some(channel) = state.project().channel(track) else {
		return;
	};
	let step = size.y + ui.spacing().item_spacing.y;
	for (i, d) in channel.inserts.iter().enumerate() {
		let row = Rect::from_min_size(ui.next_widget_position() + vec2(0., step * i as f32), size);
		destination(ui.painter(), state, Target::Device(d.id), row);
	}
}

fn priority(target: Target) -> Priority {
	match target {
		Target::Track(_) => Priority::Track,
		Target::Note(clip, _) => Priority::Detail(Id::new(Target::Clip(clip))),
		_ => Priority::Control,
	}
}

/// During a move the old item is still painted, but only the new rectangle
/// can receive the click.
pub(super) fn destination(p: &Painter, state: &AppState, target: Target, rect: Rect) {
	for edit in edits(state) {
		cursor::register(
			edit.id(),
			p,
			rect,
			Id::new(target),
			priority(target),
			edit.targets.contains(&target),
		);
	}
}

pub(super) fn item(p: &Painter, state: &AppState, target: Target, rect: Rect) {
	if prior(state).is_none() {
		destination(p, state, target, rect);
	}
	highlight(p, state, target, rect);
}

pub(super) fn paint(p: &Painter, state: &AppState, target: Target, rect: Rect) {
	destination(p, state, target, rect);
	highlight(p, state, target, rect);
}

/// Keep the outline around the whole widget, but point at its moving part.
pub(super) fn control(p: &Painter, state: &AppState, target: Target, rect: Rect, handle: Rect) {
	for edit in edits(state) {
		cursor::register(
			edit.id(),
			p,
			handle,
			Id::new(target),
			Priority::Handle,
			edit.targets.contains(&target),
		);
	}
	highlight(p, state, target, rect);
}

fn highlight(p: &Painter, state: &AppState, target: Target, rect: Rect) {
	for shown in edits(state).filter_map(Activity::visible) {
		if shown.targets.contains(&target) {
			outline(p, rect, shown, matches!(target, Target::Track(_)));
		}
	}
}

pub(super) fn note(p: &Painter, state: &AppState, clip: ClipId, note: NoteId, rect: Rect) {
	item(p, state, Target::Note(clip, note), rect);
}

pub(super) fn automation(p: &Painter, state: &AppState, address: &ParamAddress, rect: Rect) {
	for edit in edits(state) {
		let changed = edit.lanes.contains(address);
		cursor::register(
			edit.id(),
			p,
			rect,
			Id::new(("lane", address)),
			Priority::Control,
			changed,
		);
		if let Some(shown) = edit.visible()
			&& shown.lanes.contains(address)
		{
			outline(p, rect, shown, false);
		}
	}
}

pub(super) fn param(p: &Painter, state: &AppState, id: DeviceId, name: &str, rect: Rect) {
	for edit in edits(state) {
		let changed = edit
			.params
			.get(&id)
			.is_some_and(|params| params.contains(name));
		cursor::register(
			edit.id(),
			p,
			rect,
			Id::new(("param", id, name)),
			Priority::Detail(Id::new(Target::Device(id))),
			changed,
		);
		if let Some(shown) = edit.visible()
			&& shown
				.params
				.get(&id)
				.is_some_and(|params| params.contains(name))
		{
			outline(p, rect, shown, false);
		}
	}
}

fn opacity(age: f32) -> f32 {
	let remaining = crate::state::activity::LIFETIME.as_secs_f32() - age;
	let t = 1. - (remaining / 0.75).clamp(0., 1.);
	1. - t * t * (3. - 2. * t)
}

fn outline(p: &Painter, rect: Rect, edit: &crate::state::activity::Activity, secondary: bool) {
	let r = rect.intersect(p.clip_rect());
	if !r.is_positive() || !r.is_finite() {
		return;
	}
	let alpha = opacity(edit.age);
	let age = edit.age - edit.revealed.unwrap_or_default();
	let tint = color(edit.id());
	let accent = tint.gamma_multiply(alpha);
	if r.width().min(r.height()) < 6. {
		p.rect_filled(
			r,
			1,
			theme::mix(tint, theme::TEXT, 0.3).gamma_multiply(0.75 * alpha),
		);
		return;
	}
	// Track names anchor the eye while the brighter outline identifies the
	// particular insert, clip or control. Keep the track colour visible.
	let radius = theme::RADIUS_MD;
	if secondary {
		p.rect_filled(r, radius, accent.gamma_multiply(0.08));
		p.rect_stroke(
			r,
			radius,
			Stroke::new(1., accent.gamma_multiply(0.68)),
			StrokeKind::Inside,
		);
		return;
	}
	p.rect_filled(r, radius, accent.gamma_multiply(0.13));
	p.rect_stroke(
		r,
		radius,
		Stroke::new(4., accent.gamma_multiply(0.18)),
		StrokeKind::Middle,
	);
	p.rect_stroke(
		r,
		radius,
		Stroke::new(
			1.5,
			theme::mix(tint, theme::TEXT, 0.2).gamma_multiply(alpha),
		),
		StrokeKind::Inside,
	);
	// One pass of light along the edge, followed by a steady outline.
	if age < 1.1 && r.width().max(r.height()) > 32. && p.ctx().global_style().animation_time > 0. {
		glint(p, r, age / 1.1, tint);
	}
}

fn glint(p: &Painter, r: Rect, progress: f32, tint: Color32) {
	let (along, inward) = if r.height() > r.width() {
		(egui::Vec2::Y, egui::Vec2::X)
	} else {
		(egui::Vec2::X, egui::Vec2::Y)
	};
	let reach = (r.size().max_elem() * 0.4).min(76.);
	let depth = r.size().min_elem().min(14.);
	let center = egui::lerp(-reach..=r.size().max_elem() + reach, progress);
	let mut mesh = egui::Mesh::default();
	for offset in [-1., 0., 1.] {
		let origin = r.min + along * (center + reach * offset);
		let strength = if offset == 0. { 1. } else { 0. };
		for (y, c) in [
			(0., theme::TEXT),
			(1.5, theme::TEXT),
			(2., tint.gamma_multiply(0.55)),
			(depth, Color32::TRANSPARENT),
		] {
			mesh.colored_vertex(origin + inward * y, c.gamma_multiply(strength));
		}
	}
	for i in [0, 1, 2, 4, 5, 6] {
		mesh.add_triangle(i, i + 1, i + 4);
		mesh.add_triangle(i + 1, i + 5, i + 4);
	}
	p.with_clip_rect(r.shrink2(along * 3.)).add(mesh);
}

/// Name the added device near its track, including when the mixer is closed.
/// Leave the rest of the lane and every other track unobscured.
pub(super) fn track_detail(p: &Painter, state: &AppState, track: &Track, rect: Rect) {
	let Some(edit) = edits(state)
		.filter(|e| e.added.contains_key(&track.id))
		.max_by_key(|e| e.start)
	else {
		return;
	};
	let Some(&device) = edit.added.get(&track.id) else {
		return;
	};
	let Some(d) = state.project().device(Some(track.id), device) else {
		return;
	};
	let lane = rect.intersect(p.clip_rect());
	if lane.width() < 96. || lane.height() < 26. {
		return;
	}
	let mut job = egui::text::LayoutJob::simple_singleline(
		format!("+ {}", d.name),
		theme::semibold(12.),
		theme::TEXT,
	);
	job.wrap = egui::text::TextWrapping::truncate_at_width((lane.width() - 54.).min(196.));
	let text = p.layout_job(job);
	let size = vec2(text.rect.width() + 33., 23.);
	// Prefer a blank gap. On a continuous recording keep the clip name on the
	// left readable by placing the temporary label at the far end of the lane.
	let x = |tick| rect.left() + state.view.timeline.tick_to_x(tick);
	let mut left = lane.left() + 10.;
	let limit = lane.right() - size.x - 10.;
	for clip in &track.clips {
		if x(clip.start) >= left + size.x + 8. {
			break;
		}
		left = left.max(x(clip.end()) + 8.);
		if left >= limit {
			left = limit;
			break;
		}
	}
	let label = Rect::from_min_size(pos2(left, lane.center().y - size.y / 2.), size);
	cursor::register(
		edit.id(),
		p,
		label,
		Id::new(Target::Device(device)),
		Priority::Label,
		true,
	);
	if edit.revealed.is_none() {
		return;
	}
	let tint = color(edit.id());
	let mut p = p.with_clip_rect(lane);
	p.multiply_opacity(opacity(edit.age));
	p.rect_filled(
		label.expand(2.),
		theme::RADIUS_XL,
		tint.gamma_multiply(0.12),
	);
	p.rect(
		label,
		theme::RADIUS_LG,
		theme::mix(theme::BG_PANEL, tint, 0.18),
		Stroke::new(1., tint),
		StrokeKind::Inside,
	);
	let center = label.left_center() + vec2(12., 0.);
	for x in [-1., 1.] {
		for y in [-1., 1.] {
			p.add(egui::Shape::convex_polygon(
				vec![
					center,
					center + vec2(5.5 * x, 0.),
					center + vec2(1.7 * x, 1.7 * y),
					center + vec2(0., 6. * y),
				],
				theme::mix(tint, theme::TEXT, 0.3),
				Stroke::NONE,
			));
		}
	}
	p.galley(
		label.left_center() + vec2(23., -text.rect.height() / 2.),
		text,
		Color32::WHITE,
	);
}
