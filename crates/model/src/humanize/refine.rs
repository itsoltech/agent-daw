//! Independent, optional controls shared by every performance profile.
//! Keep the original note order and selection through the last gate check.
use super::{Clock, Edit, Meter, PPQ, Plan, Settings, Stats, Tick, draw, finish_gates, mix};
use crate::{Clip, Note, NotePatch, Project, humanize::expression};

/// A gradual velocity contour between breaths, at most two bars long. Scan
/// whole phrases so a partial selection has the same musical context.
fn shape(notes: &[Note], edits: &mut [Edit], strength: f64, seed: u64) {
	let first = notes[0].start.0;
	let last = notes.last().unwrap().start.0;
	if first == last {
		return;
	}
	let peak = 0.58 + 0.15 * draw(mix(seed ^ first as u64), 0x7065_616b);
	for (n, e) in notes.iter().zip(edits) {
		if !e.selected || n.velocity == 0.0 {
			continue;
		}
		let x = (n.start.0 - first) as f64 / (last - first) as f64;
		let t = if x < peak {
			x / peak
		} else {
			(1.0 - x) / (1.0 - peak)
		};
		let swell = t * t * (3.0 - 2.0 * t);
		// Keep the relative balance of chord tones and ghost notes.
		let v = f64::from(e.velocity) * (1.0 + strength * (0.17 * swell - 0.05 - 0.04 * x));
		let bounded = v.clamp(f64::from(n.velocity).min(1.0 / 127.0), 1.0);
		e.constrained |= v != bounded;
		e.velocity = bounded as f32;
	}
}

/// Blend the proposed change with the written timing *before* clamping the
/// onset. This keeps the planner's shared chord window and ordering guarantees.
/// Straight 32nds and 16th triplets are treated as deliberate subdivisions.
pub(super) fn protected_start(
	s: &Settings,
	bar: super::BarInfo,
	phase: i64,
	original: i64,
	proposed: i64,
) -> i64 {
	let strength = protection(s, bar, phase);
	if strength == 0.0 {
		return proposed;
	}
	original
		.saturating_add((proposed.saturating_sub(original) as f64 * (1. - strength)).round() as i64)
}

pub(super) fn protection(s: &Settings, bar: super::BarInfo, phase: i64) -> f64 {
	if phase % super::electronic::beat(bar) == 0 {
		s.anchor
	} else if phase % (PPQ / 8) != 0 && phase % (PPQ / 6) != 0 {
		s.preserve
	} else {
		0.0
	}
}

fn phrase_dynamics(
	project: &Project,
	clip: &Clip,
	notes: &[Note],
	edits: &mut [Edit],
	s: &Settings,
) {
	if s.phrase == 0.0 || notes.is_empty() {
		return;
	}
	let meter = project.meter();
	let mut changes = meter.change_ticks().peekable();
	let mut section = Tick::ZERO;
	let mut signature = meter.first();
	let mut phrase = 0;
	let mut boundary = 0;
	let mut release = 0;
	for (i, n) in notes.iter().enumerate() {
		let at = clip.start + n.start;
		let mut changed_meter = false;
		while let Some((_, tick, ts)) = changes.next_if(|(_, tick, _)| *tick <= at) {
			section = tick;
			signature = ts;
			changed_meter = true;
		}
		let bar = Meter::new(signature, &[]).bar_at(at - section);
		let beat = super::electronic::beat(bar);
		if i == 0 || changed_meter || n.start.0 >= boundary || n.start.0 - release >= beat / 2 {
			if i > phrase {
				shape(
					&notes[phrase..i],
					&mut edits[phrase..i],
					s.phrase * s.amount,
					s.seed,
				);
			}
			phrase = i;
			release = 0;
			boundary = n.start.0.saturating_add(2 * bar.length.0);
		}
		release = release.max(n.start.0.saturating_add(n.length.0));
	}

	shape(
		&notes[phrase..],
		&mut edits[phrase..],
		s.phrase * s.amount,
		s.seed,
	);
}

// Expression is stored once per linked pattern but played per pitch on a
// whole track. End the gesture before the shortest audible copy releases,
// and exclude keys shared with another sounding note on any destination.
fn expression_windows(
	project: &Project,
	clip: &Clip,
	edits: &[Edit],
	clock: &Clock,
) -> Vec<Option<(Tick, f64)>> {
	let ends = super::visibility_boundaries(project, clip);
	let mut windows: Vec<_> = edits
		.iter()
		.map(|e| {
			let end = ends[ends.partition_point(|&end| end <= e.start)];
			(e.selected && !e.overlap && !e.fixed_length)
				.then_some((Tick(e.length.min(end - e.start)), f64::INFINITY))
		})
		.collect();
	let linked = |c: &Clip| c.id == clip.id || (clip.link.is_some() && c.link == clip.link);
	for track in &project.tracks {
		let mut copies = track.clips.iter().filter(|c| linked(c));
		let Some(first) = copies.next() else { continue };
		let (lo, hi) = copies.fold((first.start, first.end()), |(lo, hi), c| {
			(lo.min(c.start), hi.max(c.end()))
		});
		let mut spans = Vec::new();
		for c in &track.clips {
			let shared = linked(c);
			if !shared && (!c.sounds() || c.start >= hi || c.end() <= lo) {
				continue;
			}
			for (i, n) in c
				.notes()
				.iter()
				.enumerate()
				.take_while(|(_, n)| n.start < c.length)
			{
				// Linked copies have identical content. Later, hidden notes
				// of a longer copy still participate in the overlap check.
				let edit = shared.then(|| edits.get(i)).flatten();
				let (start, length) = edit.map_or((n.start.0, n.length.0), |e| (e.start, e.length));
				let on = c.start + Tick(start);
				let off = on + Tick(length.min(c.length.0 - start));
				let index = edit.map(|_| i);
				if let Some(i) = index
					&& let Some((gate, duration)) = &mut windows[i]
				{
					*duration = duration.min(clock.ms(on + *gate) - clock.ms(on));
				}
				spans.push((n.pitch, on, off, index));
			}
		}

		// Track the furthest release so nested notes cannot hide a collision.
		spans.sort_unstable_by_key(|&(key, on, ..)| (key, on));
		let mut last = None;
		for (key, on, off, index) in spans {
			if let Some((pitch, release, prev)) = last
				&& key == pitch
				&& release > on
			{
				for i in [prev, index].into_iter().flatten() {
					windows[i] = None;
				}
				if release >= off {
					continue;
				}
			}
			last = Some((key, off, index));
		}
	}
	windows
}

pub(super) fn finish(
	project: &Project,
	clip: &Clip,
	notes: &[Note],
	mut edits: Vec<Edit>,
	settings: &Settings,
	mut stats: Stats,
	clock: &Clock,
) -> Plan {
	phrase_dynamics(project, clip, notes, &mut edits, settings);
	finish_gates(notes, &mut edits, clip.length.0);
	let windows = (settings.expression > 0.0
		&& crate::humanize::can_add_expression(project, clip, settings.profile))
	.then(|| expression_windows(project, clip, &edits, clock));
	let mut patches = Vec::with_capacity(stats.selected);
	for (i, (n, e)) in notes.iter().zip(edits).enumerate() {
		if !e.selected {
			continue;
		}
		stats.constrained += usize::from(e.constrained);
		let start = (e.start != n.start.0).then_some(Tick(e.start));
		let length = (e.length != n.length.0).then_some(Tick(e.length));
		let velocity = (e.velocity != n.velocity).then_some(e.velocity);
		let mut patch = NotePatch {
			id: n.id,
			start,
			length,
			velocity,
			pitch: None,
			bend: None,
			pressure: None,
			timbre: None,
		};
		let inflected = if let Some((gate, duration)) = windows.as_ref().and_then(|w| w[i]) {
			// Pocket motion is repeatable even when note IDs are regenerated.
			let at = (clip.start + n.start).0 as u64;
			expression::inflect(
				n,
				gate,
				duration,
				settings,
				mix(mix(settings.seed ^ at) ^ u64::from(n.pitch)),
				&mut patch,
			)
		} else {
			false
		};
		if !inflected && start.is_none() && length.is_none() && velocity.is_none() {
			continue;
		}
		if let Some(new) = start {
			let delta = clock.ms(clip.start + new) - clock.ms(clip.start + n.start);
			stats.max_shift_ms = stats.max_shift_ms.max(delta.abs());
			stats.rms_shift_ms += delta * delta;
		}
		let delta = (f64::from(e.velocity) - f64::from(n.velocity)) * 127.0;
		stats.max_velocity = stats.max_velocity.max(delta.abs());
		stats.rms_velocity += delta * delta;
		stats.lengths_changed += usize::from(length.is_some());
		stats.expression_changed += usize::from(inflected);
		patches.push(patch);
	}
	stats.changed = patches.len();
	stats.rms_shift_ms = (stats.rms_shift_ms / stats.selected as f64).sqrt();
	stats.rms_velocity = (stats.rms_velocity / stats.selected as f64).sqrt();
	Plan { patches, stats }
}
