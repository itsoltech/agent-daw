//! Paint-only pointers, one independent route per producer. Keep the route in the UI,
//! never in the worker. Delaying a click must not delay an edit or playback.

use std::collections::VecDeque;
use std::time::Instant;

use egui::emath::easing;
use egui::{Color32, Context, Id, LayerId, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::state::AppState;
use crate::theme;

// Seconds. A short hold separates consecutive clicks even in a burst.
const PRESS: f32 = 0.080;
const RELEASE: f32 = 0.150;
const RIPPLE: f32 = 0.350;
const MAX_WAITING: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Priority {
	Track,
	Label,
	Control,
	Handle,
	Detail(Id),
}

#[derive(Clone, Copy)]
struct Spot {
	id: Id,
	layer: LayerId,
	point: Pos2,
	priority: Priority,
	changed: bool,
}

impl Spot {
	// Group duplicate representations of the same edit, including a note
	// and its clip, or a knob and its insert. Keep unrelated changes.
	fn group(&self) -> Id {
		match self.priority {
			Priority::Detail(parent) => parent,
			_ => self.id,
		}
	}

	fn rank(&self) -> u8 {
		match self.priority {
			Priority::Track => 0,
			Priority::Label => 1,
			Priority::Control => 2,
			Priority::Handle => 3,
			Priority::Detail(_) => 4,
		}
	}
}

#[derive(Clone, Copy)]
struct Move {
	id: Id,
	batch: Instant,
	from: Pos2,
	start: f64,
	travel: f32,
}

impl Move {
	fn new(id: Id, batch: Instant, from: Pos2, to: Pos2, start: f64) -> Self {
		let travel = (0.24 + from.distance(to) * 0.00062).min(0.56);
		Self {
			id,
			batch,
			from,
			start,
			travel,
		}
	}

	fn since_arrival(self, now: f64) -> f32 {
		(now - self.start) as f32 - self.travel
	}

	fn position(self, to: Pos2, now: f64) -> Pos2 {
		let t = ((now - self.start) as f32 / self.travel).clamp(0., 1.);
		// A short acceleration and a longer glide into the exact hot spot.
		let u = 1. - (1. - t).powi(4) * (1. + 4. * t);
		let delta = to - self.from;
		let bend = delta.rot90() * (54. / delta.length().max(380.));
		self.from.lerp(to, u) + bend * (4. * u * (1. - u))
	}
}

#[derive(Clone, Default)]
struct Cursor {
	batch: Option<Instant>,
	appeared: f64,
	moving: Option<Move>,
	waiting: VecDeque<(Id, Instant)>,
	last: Option<Pos2>,
	// Rebuilt on every paint pass. The queue retains only stable IDs, so a
	// scrolled, covered or removed insert can never receive a stale click.
	spots: Vec<Spot>,
}

fn key(actor: usize) -> Id {
	Id::new(("producer-cursor", actor))
}

pub(super) fn register(
	actor: usize,
	p: &Painter,
	rect: Rect,
	id: Id,
	priority: Priority,
	changed: bool,
) {
	let r = rect.intersect(p.clip_rect());
	if !r.is_positive() || !r.is_finite() || p.opacity() <= 0. || !p.is_visible() {
		return;
	}
	// Leave the name of a clip or effect readable to the left of the tip.
	let point = r.center()
		+ vec2(
			(r.width() - 34.).max(0.) * 0.28,
			if r.width() > 50. {
				(r.height() * 0.16).min(3.)
			} else {
				0.
			},
		);
	let layer = p.layer_id();
	p.ctx().data_mut(|data| {
		let cursor = data.get_temp_mut_or_default::<Cursor>(key(actor));
		if changed
			|| cursor.moving.is_some_and(|m| m.id == id)
			|| cursor.waiting.iter().any(|&(target, _)| target == id)
		{
			cursor.spots.push(Spot {
				id,
				layer,
				point,
				priority,
				changed,
			});
		}
	});
}

/// Check the same clock as the cursor before painting any of the panels.
/// Never defer user input, or wait for an off-screen destination.
pub(in crate::ui) fn begin(ctx: &Context, state: &mut AppState) {
	let Some(edit) = state.activity.as_mut() else {
		return;
	};
	if edit.before.is_none() {
		return;
	}
	let (now, input) = ctx.input(|i| {
		(
			i.time,
			i.pointer.any_pressed() || i.key_pressed(egui::Key::Tab),
		)
	});
	if ctx.global_style().animation_time <= 0. || input && !state.ai.busy() {
		edit.reveal();
		return;
	}
	let (batch, moving, waiting) = ctx.data_mut(|d| {
		let cursor = d.get_temp_mut_or_default::<Cursor>(key(0));
		(cursor.batch, cursor.moving, !cursor.waiting.is_empty())
	});
	if let Some(m) = moving
		&& m.since_arrival(now) >= 0.
	{
		if m.batch == edit.start || batch == Some(edit.start) && !waiting {
			edit.reveal();
		} else if let Some(i) = edit.earlier.iter().position(|e| e.start == m.batch) {
			// A destination can disappear or be skipped during a burst.
			edit.earlier.drain(..i);
			edit.earlier[0].reveal();
		}
	} else if batch == Some(edit.start) && moving.is_none() {
		edit.reveal();
	}
}

/// Resolve only after the floating editors and dialogs have been placed.
pub(in crate::ui) fn finish(ctx: &Context, state: &AppState, chat_left: Option<f32>) {
	let mut badges = Vec::new();
	for actor in 0..=cadenza_agent::session::MAX_SUBAGENTS {
		let k = key(actor);
		let Some(mut cursor) = ctx.data_mut(|d| d.remove_temp::<Cursor>(k)) else {
			continue;
		};
		if !ctx.will_discard() {
			if let Some(edit) = super::edits(state).find(|edit| edit.id() == actor) {
				cursor.show(ctx, edit, chat_left, &mut badges);
			} else if state.ai.busy()
				&& cursor.last.is_some()
				&& (actor == 0 || state.ai.team.active)
			{
				// Return from a long model call at the previous tip.
				cursor = Cursor {
					last: cursor.last,
					..Default::default()
				};
			} else {
				continue;
			}
		}
		cursor.spots.clear();
		ctx.data_mut(|d| d.insert_temp(k, cursor));
	}
}

impl Cursor {
	fn show(
		&mut self,
		ctx: &Context,
		edit: &crate::state::activity::Activity,
		chat_left: Option<f32>,
		badges: &mut Vec<Rect>,
	) {
		let mut bounds = ctx.content_rect();
		if let Some(x) = chat_left {
			bounds.max.x = x;
		}
		let blocked =
			egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some());
		if blocked || ctx.global_style().animation_time <= 0. || bounds.width() < 60. {
			*self = Cursor {
				batch: Some(edit.start),
				..Default::default()
			};
			return;
		}
		self.spots.retain_mut(|s| {
			if let Some(transform) = ctx.layer_transform_to_global(s.layer) {
				s.point = transform * s.point;
			}
			bounds.contains(s.point) && ctx.layer_id_at(s.point) == Some(s.layer)
		});
		let now = ctx.input(|i| i.time);
		let offset = match edit.id() {
			0 => 0.,
			n if n % 2 == 1 => -(n.div_ceil(2) as f32),
			n => (n / 2) as f32,
		};
		let entry = chat_left.map(|x| pos2(x - 48., bounds.center().y + offset * 40.));
		if let Some((spot, tip, click)) = self.advance(edit.start, now, entry, bounds) {
			let local = ctx
				.layer_transform_from_global(spot.layer)
				.unwrap_or_default();
			let mut p = ctx.layer_painter(spot.layer).with_clip_rect(local * bounds);
			let alpha = ((now - self.appeared) as f32 / RELEASE).clamp(0., 1.);
			p.multiply_opacity(alpha * super::opacity(edit.age));
			draw(&p, local * tip, click, edit.agent.as_ref(), badges);
		}
	}

	fn find(&self, id: Id) -> Option<Spot> {
		self.spots
			.iter()
			.filter(|s| s.id == id)
			.max_by_key(|s| s.rank())
			.copied()
	}

	fn enqueue(&mut self, batch: Instant) {
		// Prefer a specific control over a track title. One paint pass can
		// contain several edits, e.g. a fader and a clip, at different ranks.
		let mut groups = Vec::new();
		self.spots.sort_by_key(|s| std::cmp::Reverse(s.rank()));
		for spot in self.spots.iter().filter(|s| s.changed) {
			if spot.priority == Priority::Track && !groups.is_empty() {
				break;
			}
			if groups.contains(&spot.group()) {
				continue;
			}
			groups.push(spot.group());
			// Collapse repeat edits to a pending control into its latest value
			// without reordering that value ahead of intervening edits.
			self.waiting.retain(|&(id, _)| id != spot.id);
			if self.waiting.len() == MAX_WAITING {
				self.waiting.pop_front();
			}
			self.waiting.push_back((spot.id, batch));
			if groups.len() == MAX_WAITING {
				break;
			}
		}
		if groups.is_empty() && self.waiting.is_empty() {
			self.moving = None;
		}
	}

	fn advance(
		&mut self,
		batch: Instant,
		now: f64,
		entry: Option<Pos2>,
		bounds: Rect,
	) -> Option<(Spot, Pos2, f32)> {
		if self.batch != Some(batch) {
			self.batch = Some(batch);
			self.enqueue(batch);
		}
		if self.moving.is_some_and(|m| self.find(m.id).is_none()) {
			self.moving = None;
		}
		if self
			.moving
			.is_none_or(|m| m.since_arrival(now) >= PRESS + RELEASE)
		{
			while let Some((id, edit)) = self.waiting.pop_front() {
				let Some(spot) = self.find(id) else { continue };
				if self.moving.is_none() {
					self.appeared = now;
				}
				let from = self.last.or(entry).unwrap_or(spot.point + vec2(78., 40.));
				self.moving = Some(Move::new(id, edit, bounds.clamp(from), spot.point, now));
				break;
			}
		}
		let m = self.moving?;
		let spot = self.find(m.id)?;
		let tip = bounds.clamp(m.position(spot.point, now));
		self.last = Some(tip);
		Some((spot, tip, m.since_arrival(now)))
	}
}

fn draw(
	p: &Painter,
	tip: Pos2,
	click: f32,
	agent: Option<&cadenza_agent::observer::Subagent>,
	badges: &mut Vec<Rect>,
) {
	let tint = super::color(agent.map_or(0, |a| a.id));
	let light = theme::mix(tint, theme::TEXT, 0.2);
	if (0.0..RIPPLE).contains(&click) {
		let progress = click / RIPPLE;
		let radius = 4. + 21. * easing::cubic_out(progress);
		let c = light.gamma_multiply(1. - progress);
		p.circle(tip, radius, c.gamma_multiply(0.18), Stroke::new(2., c));
	}
	let press = if click < PRESS {
		easing::quadratic_out((click / PRESS).clamp(0., 1.))
	} else {
		1. - easing::cubic_out(((click - PRESS) / RELEASE).clamp(0., 1.))
	};
	// Scale about the hot spot so the tip stays exactly on the control.
	let scale = 1. - 0.05 * press;
	let bounds = p.clip_rect();
	if bounds.width() < 26. || bounds.height() < 18. {
		return;
	}
	let name = agent.map_or("AI", |a| a.name.as_str());
	let mut job = egui::text::LayoutJob::simple_singleline(
		name.into(),
		theme::semibold(11.),
		theme::TEXT_ON_ACCENT,
	);
	job.wrap = egui::text::TextWrapping::truncate_at_width((bounds.width() - 12.).min(94.));
	let text = p.layout_job(job);
	let size = vec2((text.size().x + 12.).max(25.), 17.);
	// If multiple agents touch one control, fan their flags out while keeping
	// every pointer tip on the actual control. Stay clear of the chat drawer.
	let mut direction = vec2(1., 1.);
	let mut badge = Rect::NOTHING;
	let mut best = f32::INFINITY;
	for dy in [0., 20., 40., 60.] {
		for dir in [vec2(1., 1.), vec2(-1., 1.), vec2(1., -1.), vec2(-1., -1.)] {
			let center = tip + vec2(15. + size.x / 2., 25. + dy) * dir;
			let r = Rect::from_center_size(bounds.shrink2(size / 2.).clamp(center), size);
			let overlaps = badges.iter().filter(|b| b.expand(1.).intersects(r)).count();
			let score = center.distance(r.center()) + dy + 120. * overlaps as f32;
			if score < best {
				best = score;
				badge = r;
				direction = dir;
			}
		}
	}
	badges.push(badge);
	let points = [
		tip,
		tip + vec2(6., 23.) * direction * scale,
		tip + vec2(11., 13.) * direction * scale,
		tip + vec2(22., 10.) * direction * scale,
	];
	let shadow = Color32::from_black_alpha(170);
	p.add(Shape::closed_line(
		points.map(|v| v + vec2(0., 1.5)).to_vec(),
		Stroke::new(4., shadow),
	));
	// One mesh avoids an antialiased seam across the concave pointer.
	let mut mesh = egui::Mesh::default();
	for v in points {
		mesh.colored_vertex(v, tint);
	}
	mesh.add_triangle(0, 1, 2);
	mesh.add_triangle(0, 2, 3);
	p.add(mesh);
	p.add(Shape::closed_line(
		points.to_vec(),
		Stroke::new(1.6, Color32::WHITE),
	));

	p.rect_filled(badge.translate(vec2(0., 1.5)).expand(1.), 5, shadow);
	p.rect_filled(badge, 5, light);
	p.galley(
		badge.center() - text.size() / 2.,
		text,
		theme::TEXT_ON_ACCENT,
	);
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;

	fn spot(name: &str, x: f32, priority: Priority) -> Spot {
		Spot {
			id: Id::new(name),
			layer: LayerId::background(),
			point: pos2(x, 100.),
			priority,
			changed: true,
		}
	}

	#[test]
	fn cursor_accelerates_then_glides_to_the_exact_target() {
		let to = pos2(400., 0.);
		let m = Move::new(Id::new("Pan"), Instant::now(), Pos2::ZERO, to, 0.);
		let at = |t: f64| m.position(to, t * f64::from(m.travel));
		assert_eq!(at(0.), Pos2::ZERO);
		assert!(at(0.1).x < 40.);
		assert!((300.0..350.0).contains(&at(0.5).x));
		assert!(at(0.5).y.abs() > 10.);
		assert!(at(0.9).distance(to) < 1.);
		assert_eq!(at(1.), to);
	}

	#[test]
	fn repeated_edits_to_a_queued_control_keep_the_latest_value_in_order() {
		let mut c = Cursor::default();
		let knob = spot("Keys", 350., Priority::Handle);
		let other = spot("Pad", 600., Priority::Handle);
		let first = Instant::now();
		let second = first + Duration::from_millis(40);
		let last = first + Duration::from_millis(80);
		for (target, batch) in [(knob, first), (other, second), (knob, last)] {
			c.spots = vec![target];
			c.enqueue(batch);
		}
		assert_eq!(c.waiting, [(other.id, second), (knob.id, last)]);
	}

	#[test]
	fn quick_edits_finish_the_first_click_and_resolve_the_next_control_again() {
		let mut c = Cursor::default();
		let bounds = Rect::from_min_size(Pos2::ZERO, vec2(1000., 500.));
		let first = spot("Keys", 350., Priority::Handle);
		let mut second = spot("Pad", 600., Priority::Handle);
		let batch = Instant::now();
		c.spots.push(first);
		let start = pos2(20., 100.);
		let (_, tip, click) = c.advance(batch, 0., Some(start), bounds).unwrap();
		assert_eq!(tip, start);
		assert!(click < 0.);
		c.spots[0].changed = false;
		c.spots.push(second);
		let batch = batch + Duration::from_millis(150);
		let (target, tip, click) = c.advance(batch, 0.15, None, bounds).unwrap();
		assert_eq!(target.id, first.id);
		assert!((start.x..first.point.x).contains(&tip.x) && click < 0.);
		let (_, tip, click) = c.advance(batch, 0.50, None, bounds).unwrap();
		assert_eq!(tip, first.point);
		assert!((0.0..PRESS).contains(&click));
		let (target, tip, click) = c.advance(batch, 0.75, None, bounds).unwrap();
		assert_eq!(target.id, second.id);
		assert_eq!(tip, first.point);
		assert!(click < 0.);
		second.point.x += 50.;
		c.spots[1] = second;
		let (_, tip, click) = c.advance(batch, 1.25, None, bounds).unwrap();
		assert_eq!(tip, second.point);
		assert!(click > 0.);
		assert!(c.waiting.is_empty());
		c.spots.clear();
		assert!(c.advance(batch, 1.3, None, bounds).is_none());
	}

	#[test]
	fn one_frame_can_point_to_a_knob_and_a_clip_without_replaying_their_parents() {
		let mut c = Cursor::default();
		let knob = spot("cutoff", 400., Priority::Detail(Id::new("Filter")));
		let clip = spot("Hook", 200., Priority::Control);
		c.spots = vec![
			spot("Lead", 30., Priority::Track),
			spot("Filter", 100., Priority::Label),
			spot("Filter", 150., Priority::Control),
			clip,
			knob,
			knob,
		];
		c.enqueue(Instant::now());
		assert_eq!(
			c.waiting.iter().map(|w| w.0).collect::<Vec<_>>(),
			[knob.id, clip.id]
		);
		let next = spot("Mute", 50., Priority::Control);
		c.spots = vec![next];
		c.enqueue(Instant::now());
		assert_eq!(
			c.waiting.iter().map(|w| w.0).collect::<Vec<_>>(),
			[clip.id, next.id]
		);
		let bounds = Rect::from_min_size(Pos2::ZERO, vec2(800., 400.));
		let (target, ..) = c.advance(Instant::now(), 0., None, bounds).unwrap();
		assert_eq!(target.id, next.id, "the hidden clip is skipped");
	}

	#[test]
	fn only_the_visible_slot_is_targeted_and_input_is_untouched() {
		use crate::CadenzaApp;
		use crate::state::activity::{Activity, Target};
		use cadenza_model::{Command, Device, Track, TrackKind};
		use egui_kittest::{Harness, kittest::Queryable};
		let mut state = AppState::headless();
		// Fill the mixer so the master is pinned to the right edge.
		for i in 1..=6 {
			assert!(state.apply(Command::AddTrack {
				track: Track::new(format!("Take {i}"), TrackKind::Audio),
				index: None,
			}));
		}
		let before = state.project().clone();
		let eq = Device::builtin("eq", "Equalizer");
		let id = eq.id;
		assert!(state.apply(Command::InsertDevice {
			track: None,
			device: eq,
			index: None
		}));
		let mut h = Harness::builder()
			.with_size(vec2(1100., 800.))
			.with_step_dt(0.05)
			.build_ui_state(
				|ui, app: &mut CadenzaApp| app.ui(ui),
				CadenzaApp::with_state(state),
			);
		h.remove_cursor();
		h.run_steps(3);
		let selection = h.state().state.selection.clone();
		let edit = || Activity {
			agent: None,
			start: Instant::now(),
			age: 0.,
			before: Some(Box::new(before.clone())),
			revealed: None,
			earlier: vec![],
			targets: [Target::Track(None), Target::Device(id)].into(),
			params: Default::default(),
			lanes: Default::default(),
			added: Default::default(),
		};
		let cursor = |ctx: &Context| {
			ctx.data(|d| d.get_temp::<Cursor>(key(0)))
				.unwrap_or_default()
		};
		h.state_mut().state.activity = Some(edit());
		h.run_steps(3);
		assert!(
			cursor(&h.ctx).moving.is_none(),
			"kittest disables animation by default"
		);
		assert!(h.query_by_label("Insert Equalizer").is_some());

		h.ctx
			.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
		h.state_mut().state.activity = Some(edit());
		h.run_steps(3);
		assert!(h.state().state.project().device(None, id).is_some());
		assert!(h.query_by_label("Insert Equalizer").is_none());
		assert!(
			h.state()
				.state
				.activity
				.as_ref()
				.unwrap()
				.visible()
				.is_none()
		);
		h.run_steps(9);
		assert!(
			h.state()
				.state
				.activity
				.as_ref()
				.unwrap()
				.visible()
				.is_some()
		);
		let c = cursor(&h.ctx);
		assert_eq!(c.moving.unwrap().id, Id::new(Target::Device(id)));
		assert!(
			h.get_by_label("Insert Equalizer")
				.rect()
				.contains(c.last.unwrap())
		);
		assert!(
			h.ctx
				.input(|i| i.pointer.latest_pos().is_none() && !i.pointer.any_click())
		);
		assert_eq!(h.state().state.selection, selection);
		// In the narrow overlay layout F10 sits over the master. Neither the
		// slot nor the track can serve as a destination behind the drawer.
		h.set_size(vec2(800., 800.));
		h.state_mut()
			.state
			.view
			.panels
			.set(crate::state::layout::PanelKind::Chat, true);
		h.run_steps(3);
		assert!(h.state().state.view.responsive.chat_overlay);
		h.state_mut().state.activity = Some(edit());
		h.run_steps(3);
		assert!(cursor(&h.ctx).moving.is_none());
		h.set_size(vec2(1440., 800.));
		h.run_steps(3);
		h.state_mut().state.activity = Some(edit());
		h.run_steps(3);
		assert!(cursor(&h.ctx).moving.is_some());
		h.state_mut().state.undo();
		h.step();
		assert!(cursor(&h.ctx).moving.is_none());
	}
}
