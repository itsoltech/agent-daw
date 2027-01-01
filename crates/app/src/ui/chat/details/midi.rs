//! Musical details of clip edits, controller lanes, composition and MIDI files.

use super::{Card, num};
use crate::i18n::{tr, tr_str};
use crate::state::piano::{controller_text, prefers_flats};
use cadenza_core::Tick;
use cadenza_model::{Controller, note_name};
use cadenza_theory::{Chord, Scale, format_pitch, parse_pitch, parse_roman};
use serde_json::Value;

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"get_clip_notes" => notes(c, r, r["count"].as_u64()),
		"add_midi_clip" => {
			c.text(tr("Name"), &a["name"]);
			beat(c, &a["start_beat"]);
			length(c, &a["length_beats"]);
			notes(c, &a["notes"], None);
		}
		"add_notes" => notes(c, &a["notes"], count(r, "note_ids")),
		"get_controller_events" | "set_controller_events" | "draw_controller_curve" => {
			controller(c, name, a, r);
		}
		"set_note_bend" | "set_note_expression" => {
			let (key, curve) = match (name, a["kind"].as_str()) {
				("set_note_bend", _) => ("bend", Curve::Bend),
				(_, Some("pressure")) => ("points", Curve::Expression(tr("Pressure"))),
				(_, Some("timbre")) => ("points", Curve::Expression(tr("Timbre"))),
				_ => ("points", Curve::Expression(tr("Range"))),
			};
			// Prefer the stored shape. A flat request at the resting value clears it.
			if let Some(n) = count(r, key).or_else(|| count(a, "points")) {
				c.stat(tr("Points"), n);
				if n == 0 {
					c.field(curve.label(), tr("None"));
				}
			}
			let points = if r[key].is_array() {
				&r[key]
			} else {
				&a["points"]
			};
			events(c, points, curve);
		}
		"remove_notes" | "transpose_notes" => {
			let transpose = name == "transpose_notes";
			if transpose && let Some(n) = a["semitones"].as_i64() {
				c.stat(tr("Transpose"), format!("{n:+} st"));
			}
			let selected = count(a, "note_ids");
			let all = if transpose {
				a["clip_id"].is_string() && (a.get("note_ids").is_none() || selected == Some(0))
			} else {
				a["all"] == true
			};
			if all {
				c.field(tr("Selection"), tr("Whole clip"));
			} else if let Some(n) = selected {
				c.stat(tr("Notes"), n);
			}
		}
		"quantize_notes" => {
			if let Some(grid) = a["grid_beats"].as_f64().filter(|&v| v > 0.0) {
				let denominator = 4.0 / grid;
				let step = if (1.0..=128.0).contains(&denominator) && denominator.fract() == 0.0 {
					format!("1/{denominator}")
				} else {
					beats(grid)
				};
				c.stat(tr("Grid"), step);
			}
			if let Some(v) = a["strength"].as_f64() {
				c.stat(tr("Strength"), percent(v.clamp(0.0, 1.0)));
			}
		}
		"humanize_notes" => {
			if let Some(v) = a["timing_beats"].as_f64() {
				c.stat(tr("Timing"), format!("±{}", beats(v.abs())));
			}
			if let Some(v) = a["velocity"].as_f64().filter(|v| (0.0..=1.0).contains(v)) {
				c.stat(tr("Velocity"), format!("±{}", percent(v)));
			}
			if let Some(seed) = a["seed"].as_u64() {
				c.field(tr("Seed"), seed);
			}
		}
		"move_clip" => beat(c, &a["start_beat"]),
		"resize_clip" => length(c, &a["length_beats"]),
		"delete_clip" => {} // Only the clip target, shown by the shared card.
		"duplicate_clip" => {
			beat(c, &a["to_beat"]);
			c.toggle(tr("Linked"), &a["linked"]);
		}
		"import_midi" => import(c, a, r),
		"export_midi" => {
			c.file(tr("File"), r.get("path").unwrap_or(&a["path"]));
			c.toggle("MPE", &a["mpe"]);
			if let Some(tracks) = r["tracks"].as_u64() {
				c.stat(tr("Tracks"), tracks);
			}
			if let Some(notes) = r["notes"].as_u64() {
				c.stat(tr("Notes"), notes);
			}
			warnings(c, r);
		}
		"write_chord_progression" => progression(c, a, r),
		"write_drum_pattern" => drums(c, a, r),
		"scale_info" | "snap_to_scale" => scale(c, a, r),
		_ => return false,
	}
	true
}

/// Large results can carry just the length of each array.
fn count(v: &Value, key: &str) -> Option<u64> {
	match v[key].as_array() {
		Some(items) => Some(items.len() as u64),
		None if v["truncated"] == true => v[format!("{key}_count")].as_u64(),
		None => None,
	}
}

fn beat(c: &mut Card, start: &Value) {
	if let Some(v) = start.as_f64() {
		c.stat(tr("Beat"), num(v));
	}
}

fn beats(v: f64) -> String {
	format!("{}{}", num(v), tr(" beats"))
}

fn length(c: &mut Card, duration: &Value) {
	if let Some(v) = duration.as_f64() {
		c.stat(tr("Length"), beats(v));
	}
}

fn percent(v: f64) -> String {
	format!("{}%", num(100.0 * v))
}

fn pitch(value: &Value) -> Option<u8> {
	if let Some(n) = value.as_u64().filter(|&n| n <= 127) {
		return Some(n as u8);
	}
	let name = value.as_str()?.trim();
	// Bound the octave before calling the theory parser on a malformed name.
	if name.len() > 8 {
		return None;
	}
	parse_pitch(name).ok()
}

fn notes(c: &mut Card, list: &Value, compact_count: Option<u64>) {
	if let Some(n) = list
		.as_array()
		.map(|items| items.len() as u64)
		.or(compact_count)
	{
		c.stat(tr("Notes"), n);
	}
	let Some(items) = list.as_array() else { return };
	let mut pitches = items.iter().filter_map(|n| pitch(&n["pitch"]));
	if let Some(first) = pitches.next() {
		let (lo, hi) = pitches.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
		if lo == hi {
			c.field(tr("Pitch"), note_name(lo));
		} else {
			c.field(
				tr("Range"),
				format!("{} – {}", note_name(lo), note_name(hi)),
			);
		}
	}
	c.notes(list);
}

fn controller(c: &mut Card, name: &str, a: &Value, r: &Value) {
	let lane = [&r["controller"], &a["controller"]]
		.into_iter()
		.find_map(|v| v.as_str()?.parse::<Controller>().ok());
	if let Some(lane) = lane {
		c.field(tr("Control"), tr_str(&lane.label()));
	}
	if let Some(n) = r["event_count"]
		.as_u64()
		.or_else(|| count(r, "events"))
		.or_else(|| count(a, "events"))
	{
		c.stat(tr("Events"), n);
	}
	if name == "draw_controller_curve" {
		draw_curve(c, a, lane);
	} else {
		let source = if name == "get_controller_events" {
			r
		} else {
			a
		};
		events(c, &source["events"], Curve::Controller(lane));
		if name == "set_controller_events" {
			c.toggle(tr("Replace"), &a["replace"]);
		}
	}
}

fn span(lo: f64, hi: f64, unit: &str) -> String {
	if lo == hi {
		format!("{}{unit}", num(lo))
	} else {
		format!("{} – {}{unit}", num(lo), num(hi))
	}
}

enum Curve {
	Controller(Option<Controller>),
	Bend,
	Expression(&'static str),
}

impl Curve {
	fn label(&self) -> &'static str {
		match self {
			Self::Controller(_) => tr("Range"),
			Self::Bend => tr("Pitch bend"),
			Self::Expression(label) => label,
		}
	}

	fn range(&self, lo: f32, hi: f32) -> String {
		match self {
			Self::Controller(Some(lane)) => {
				let lo = controller_text(*lane, lo);
				let hi = controller_text(*lane, hi);
				if lo == hi {
					lo
				} else {
					format!("{lo} – {hi}")
				}
			}
			Self::Bend => span(lo.into(), hi.into(), " st"),
			_ => span(f64::from(lo) * 100.0, f64::from(hi) * 100.0, "%"),
		}
	}
}

fn events(c: &mut Card, list: &Value, curve: Curve) {
	let Some(list) = list.as_array() else { return };
	let (x, y) = match curve {
		Curve::Bend => ("at_beats", "semitones"),
		Curve::Expression(_) => ("at_beats", "value"),
		Curve::Controller(_) => ("beat", "value"),
	};
	let mut points: Vec<_> = list
		.iter()
		.filter_map(|event| {
			let t = event[x].as_f64()? as f32;
			let v = event[y].as_f64()? as f32;
			(t.is_finite() && t >= 0.0 && v.is_finite()).then_some((t, v))
		})
		.collect();
	points.sort_by(|a, b| a.0.total_cmp(&b.0));
	let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
		return;
	};
	let (lo, hi) = points.iter().fold((first.1, first.1), |(lo, hi), &(_, v)| {
		(lo.min(v), hi.max(v))
	});
	c.stat(curve.label(), curve.range(lo, hi));
	c.field(
		tr("Time"),
		span(first.0.into(), last.0.into(), tr(" beats")),
	);
	// Controllers hold each value until the next event. Per-note bends and
	// expression curves instead interpolate straight lines between points.
	let mut line = Vec::new();
	let stride = points.len().div_ceil(96);
	let mut previous = first;
	line.push(first);
	for &next in points[1..].chunks(stride).filter_map(|chunk| chunk.last()) {
		if matches!(curve, Curve::Controller(_)) {
			line.push((next.0, previous.1));
		}
		line.push(next);
		previous = next;
	}
	c.curve(&line);
}

fn draw_curve(c: &mut Card, a: &Value, lane: Option<Controller>) {
	let shape = a["shape"].as_str();
	let (kind, tension) = match shape {
		None if a["shape"].is_null() => ("", 0.0),
		Some("linear") => (tr("Linear"), 0.0),
		Some("exponential") => (tr("Exponential"), 1.0),
		Some("logarithmic") => (tr("Logarithmic"), -1.0),
		Some("sine") => (tr("Sine"), 0.0),
		_ => return,
	};
	c.field(tr("Kind"), kind);
	if shape == Some("sine") {
		c.number(tr("Cycles"), &a["cycles"], "");
	}
	c.number(tr("Grid"), &a["resolution_beats"], tr(" beats"));
	let (Some(start), Some(end)) = (a["start_beat"].as_f64(), a["end_beat"].as_f64()) else {
		return;
	};
	if start < 0.0 || end <= start || !(end as f32).is_finite() {
		return;
	}
	c.field(tr("Time"), span(start, end, tr(" beats")));
	let (Some(from), Some(to)) = (a["from"].as_f64(), a["to"].as_f64()) else {
		return;
	};
	let (lo, hi) = lane.map_or((-1.0, 1.0), Controller::range);
	if !(lo..=hi).contains(&(from as f32)) || !(lo..=hi).contains(&(to as f32)) {
		return;
	}
	let direction = if shape == Some("sine") { "↔" } else { "→" };
	let value = |v| lane.map_or_else(|| percent(v), |lane| controller_text(lane, v as f32));
	c.field(
		tr("Range"),
		format!("{} {direction} {}", value(from), value(to)),
	);
	let Some(lane) = lane else { return };
	// Match draw_controller_curve's tick grid. Keep both ends and thin dense
	// ranges before generating points so preview cost is bounded.
	let origin = Tick::from_beats(start);
	let span = (Tick::from_beats(end) - origin).0;
	if !(1..=i64::MAX / 2).contains(&span) {
		return;
	}
	let resolution = a["resolution_beats"].as_f64().unwrap_or(1.0 / 16.0);
	let step = Tick::from_beats(resolution.max(1.0 / 64.0)).0.min(span);
	let stride = ((span - 1) / step / 96 + 1) * step;
	let time = |tick| (origin + Tick(tick)).beats() as f32;
	let points: Vec<_> = if shape == Some("sine") {
		let cycles = a["cycles"].as_f64().unwrap_or(1.0).clamp(0.25, 256.0);
		if stride > step && cycles * 2.0 * stride as f64 > span as f64 {
			return; // A coarser preview would show the wrong frequency.
		}
		(0..=((span - 1) / stride + 1))
			.map(|i| {
				let tick = (i * stride).min(span);
				let phase = std::f64::consts::TAU * cycles * tick as f64 / span as f64;
				(
					time(tick),
					((from + to - (to - from) * phase.cos()) * 0.5) as f32,
				)
			})
			.collect()
	} else {
		cadenza_model::controller::ramp(
			lane,
			Tick::ZERO,
			from as f32,
			Tick(span),
			to as f32,
			Tick(stride),
			tension,
		)
		.into_iter()
		.map(|p| (time(p.tick.0), p.value))
		.collect()
	};
	c.curve(&points);
}

fn warnings(c: &mut Card, r: &Value) {
	if let Some(n) = count(r, "warnings").filter(|&n| n > 0) {
		c.field(tr("Issues"), n);
	}
}

fn import(c: &mut Card, a: &Value, r: &Value) {
	c.file(tr("File"), &a["path"]);
	if a["track_id"].is_string() || r["clip"].is_object() {
		let clip = &r["clip"];
		c.text(tr("Clip"), &clip["name"]);
		beat(c, &a["at_beats"]);
		length(c, &clip["length_beats"]);
		if let Some(n) = clip["note_count"].as_u64() {
			c.stat(tr("Notes"), n);
		}
	} else {
		c.toggle(tr("Split by channel"), &a["split_by_channel"]);
		if let Some(n) = count(r, "created_tracks") {
			c.stat(tr("Tracks"), n);
		}
		if let Some(tracks) = r["created_tracks"].as_array() {
			if let Some(n) = tracks
				.iter()
				.try_fold(0_u64, |sum, t| sum.checked_add(t["note_count"].as_u64()?))
			{
				c.stat(tr("Notes"), n);
			}
			let names: Vec<_> = tracks
				.iter()
				.take(6)
				.filter_map(|t| t["name"].as_str())
				.map(str::to_owned)
				.collect();
			c.chips(&names);
		}
		if let Some(n) = r["markers"].as_u64().filter(|&n| n > 0) {
			c.stat(tr("Markers"), n);
		}
	}
	warnings(c, r);
}

fn progression(c: &mut Card, a: &Value, r: &Value) {
	let key = a["key"].as_str().and_then(|s| Scale::parse(s).ok());
	let symbols: Vec<_> = match r["chords"].as_array() {
		Some(chords) => chords
			.iter()
			.take(12)
			.filter_map(|ch| ch["symbol"].as_str())
			.collect(),
		None => a["progression"]
			.as_str()
			.unwrap_or_default()
			.split(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '|' | ','))
			.filter(|s| !s.is_empty())
			.take(12)
			.collect(),
	};
	let chips: Vec<_> = symbols
		.into_iter()
		.filter(|s| {
			s.len() <= 24
				&& (Chord::parse(s).is_ok() || key.is_some_and(|k| parse_roman(s, &k).is_ok()))
		})
		.map(str::to_owned)
		.collect();
	c.chips(&chips);
	beat(c, &a["start_beat"]);
	if let Some(n) = count(r, "chords") {
		c.stat(tr("Chords"), n);
	}
	if let Some(n) = a["repeat"].as_u64().filter(|&n| n > 1) {
		c.stat(tr("Loop"), format!("×{n}"));
	}
	c.text(tr("Key"), &a["key"]);
	let pattern = match a["pattern"].as_str() {
		Some("arpeggio_up") => format!("{} ↑", tr("Arp")),
		Some("arpeggio_down") => format!("{} ↓", tr("Arp")),
		Some("arpeggio_updown") => format!("{} ↕", tr("Arp")),
		Some("strum") => tr("Strum").to_owned(),
		Some("sustain") => tr("Sustain").to_owned(),
		Some("pulse") => tr("Pulse").to_owned(),
		_ => String::new(),
	};
	c.field(tr("Pattern"), pattern);
	c.text(tr("Style"), &a["voicing"]);
	if matches!(
		a["pattern"].as_str(),
		Some("arpeggio_up" | "arpeggio_down" | "arpeggio_updown" | "pulse")
	) {
		c.number(tr("Rate"), &a["rate_beats"], tr(" beats"));
	}
	if let Some(durations) = a["durations"].as_array() {
		let mut lengths: Vec<_> = durations
			.iter()
			.take(12)
			.filter_map(Value::as_f64)
			.map(num)
			.collect();
		if let Some(last) = lengths.last_mut() {
			last.push_str(tr(" beats"));
			c.parts(tr("Timing"), lengths);
		}
	} else {
		c.number(tr("Beats per chord"), &a["beats_per_chord"], "");
	}
	c.toggle(tr("Bass"), &a["include_bass"]);
}

fn drums(c: &mut Card, a: &Value, r: &Value) {
	if let Some(n) = a["bars"].as_u64() {
		c.stat(tr("Bars"), n);
	}
	beat(c, &a["start_beat"]);
	if let Some(v) = a["swing"].as_f64() {
		c.stat(tr("Swing"), percent(v.clamp(0.0, 1.0)));
	}
	c.number(tr("Length"), &r["length_beats"], tr(" beats"));
	c.number(tr("Steps per beat"), &a["steps_per_beat"], "");
	warnings(c, r);
	let Some(lanes) = a["lanes"].as_object() else {
		return;
	};
	if lanes.len() > 4 {
		c.field(tr("Lanes"), lanes.len());
	}
	// Match the drum writer's beat grouping, including its sixteenth-note grid
	// when there is no explicit resolution.
	let group = a["steps_per_beat"].as_u64().unwrap_or(4).clamp(1, 16) as usize;
	for (lane, pattern) in lanes.iter().take(4) {
		let Some(pattern) = pattern.as_str() else {
			continue;
		};
		if lane.len() > 32 || lane.bytes().filter(u8::is_ascii_digit).count() > 3 {
			continue;
		}
		let Ok(note) = cadenza_mcp::tools::samples::pad_note(lane) else {
			continue;
		};
		let name = crate::state::samples::pad_label(note);
		let mut steps = String::new();
		for (i, ch) in pattern
			.chars()
			.filter(|ch| !matches!(ch, ' ' | '|'))
			.enumerate()
		{
			if i == 16 {
				steps.push('…');
				break;
			}
			if i > 0 && i % group == 0 {
				steps.push(' ');
			}
			// Block elements all use the same fixed-width fallback face. Heights
			// distinguish accents, ordinary hits, ghost notes and rests.
			steps.push(match ch {
				'X' => '▇',
				'x' => '▅',
				'o' => '▂',
				'.' | '-' => '▁',
				_ => {
					steps.clear();
					break;
				}
			});
		}
		c.field(tr_str(&name), steps);
	}
}

fn scale(c: &mut Card, a: &Value, r: &Value) {
	if a["scale"].is_string() {
		c.text(tr("Scale"), &a["scale"]);
	} else {
		c.text(tr("Root"), &r["root"]);
		c.text(tr("Scale"), &r["kind"]);
	}
	let raw = a["scale"].as_str().unwrap_or_default();
	let scale = Scale::parse(raw).ok();
	let flats = !raw.contains(['#', '\u{266f}']) && prefers_flats(scale);
	let mut names = Vec::new();
	if let Some(list) = r["notes"].as_array().or_else(|| r["pitches"].as_array()) {
		names.extend(
			list.iter()
				.take(12)
				.filter_map(pitch)
				.map(|p| format_pitch(p, flats)),
		);
	} else if let Some(scale) = scale {
		// Snap is an edit without a result payload. Show the valid pitch classes.
		for &interval in scale.kind.intervals() {
			let pc = cadenza_theory::PitchClass::from_semitone(i32::from(scale.root.0 + interval));
			names.push(pc.name(flats).to_owned());
		}
	}
	c.chips(&names);
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn card(name: &str, a: Value, r: Value) -> String {
		let mut c = Card::default();
		assert!(fill(&mut c, name, &a, &r));
		format!("{c:?}")
	}

	#[test]
	fn pitches_from_both_note_formats() {
		let add = card(
			"add_midi_clip",
			json!({
				"start_beat": 8, "length_beats": 4, "name": "Hook",
				"notes": [{"pitch":"C3","start":0,"length":1}, {"pitch":67,"start":1,"length":2}]
			}),
			Value::Null,
		);
		assert!(add.contains("Hook") && add.contains("C3 – G4"));
		let read = card(
			"get_clip_notes",
			Value::Null,
			json!([
				{"pitch":61,"start_beats":1,"length_beats":0.5,"id":"hidden"}
			]),
		);
		assert!(read.contains("C#4") && !read.contains("hidden"));
		assert!(pitch(&json!("C2147483647")).is_none());
	}

	#[test]
	fn compacted_results_keep_counts() {
		for (tool, key) in [
			("get_clip_notes", "count"),
			("get_controller_events", "events_count"),
			("import_midi", "created_tracks_count"),
			("add_notes", "note_ids_count"),
			("write_chord_progression", "chords_count"),
		] {
			let result = json!({"truncated": true, (key): 1357});
			assert!(card(tool, Value::Null, result).contains("1357"), "{tool}");
		}
	}

	#[test]
	fn controller_values_and_per_note_units() {
		let sustain = card(
			"set_controller_events",
			json!({
				"events":[{"beat":0, "value":1}, {"beat":3, "value":0}], "replace":false
			}),
			json!({"controller":"cc64","event_count":17}),
		);
		assert!(sustain.contains(tr("Sustain")) && sustain.contains("17"));
		let curve = card(
			"draw_controller_curve",
			json!({
				"controller":"mod_wheel", "start_beat":0, "end_beat":8,
				"from":0.25, "to":0.9, "shape":"sine", "cycles":2
			}),
			Value::Null,
		);
		assert!(curve.contains(tr("Sine")) && curve.contains("32 ↔ 114"));
		let bend = card(
			"set_note_bend",
			Value::Null,
			json!({"bend":[{"at_beats":0,"semitones":2}]}),
		);
		assert!(bend.contains("2 st"));
		let expression = card(
			"set_note_expression",
			json!({
				"kind":"timbre", "points":[{"at_beats":0,"value":0.85}]
			}),
			Value::Null,
		);
		assert!(expression.contains(tr("Timbre")) && expression.contains("85%"));
	}

	#[test]
	fn previews_follow_held_events_and_the_requested_curve_grid() {
		let mut c = Card::default();
		fill(
			&mut c,
			"get_controller_events",
			&Value::Null,
			&json!({
				"controller":"cc1", "events":[{"beat":0,"value":0.2},{"beat":4,"value":0.9}]
			}),
		);
		assert_eq!(c.line, [(0.0, 0.2), (4.0, 0.2), (4.0, 0.9)]);
		let mut c = Card::default();
		fill(
			&mut c,
			"draw_controller_curve",
			&json!({
				"controller":"pitch_bend", "start_beat":2, "end_beat":4, "from":-1, "to":1,
				"shape":"sine", "cycles":1, "resolution_beats":1
			}),
			&Value::Null,
		);
		assert_eq!(c.line, [(2.0, -1.0), (3.0, 1.0), (4.0, -1.0)]);
	}

	#[test]
	fn selection_and_timing_edits_use_musical_units() {
		let transposed = card(
			"transpose_notes",
			json!({"clip_id":"hidden","semitones":7}),
			Value::Null,
		);
		assert!(transposed.contains("+7 st") && transposed.contains(tr("Whole clip")));
		assert!(!transposed.contains("hidden"));
		let quantized = card(
			"quantize_notes",
			json!({"grid_beats":0.25,"strength":0.8}),
			Value::Null,
		);
		assert!(quantized.contains("1/16") && quantized.contains("80%"));
		let humanized = card(
			"humanize_notes",
			json!({"velocity":0.13,"seed":987}),
			Value::Null,
		);
		assert!(humanized.contains("±13%") && humanized.contains("987"));
	}

	#[test]
	fn chord_symbols_scale_tones_and_drum_steps() {
		let chords = card(
			"write_chord_progression",
			json!({
				"key":"C major", "progression":"ii7 | V7 - Imaj7", "pattern":"arpeggio_down"
			}),
			Value::Null,
		);
		assert!(chords.contains("ii7") && chords.contains("Imaj7") && chords.contains('↓'));
		let drums = card(
			"write_drum_pattern",
			json!({
				"steps_per_beat":3, "lanes":{"kick":"X-- | x.o", "/private/untrusted":"X-"}
			}),
			Value::Null,
		);
		assert!(drums.contains("▇▁▁ ▅▁▂") && !drums.contains("private"));
		let scale = card(
			"scale_info",
			Value::Null,
			json!({"notes":["D4","E4","F#4"]}),
		);
		assert!(scale.contains("F#4"));
		let snap = card("snap_to_scale", json!({"scale":"F major"}), Value::Null);
		assert!(snap.contains("F major") && snap.contains("Bb"));
		let sharp = card(
			"snap_to_scale",
			json!({"scale":"C\u{266f} major"}),
			Value::Null,
		);
		assert!(sharp.contains("C# major") && !sharp.contains('\u{266f}'));
	}

	#[test]
	fn imported_tracks_and_exported_notes() {
		let imported = card(
			"import_midi",
			json!({"path":"/private/piano.mid"}),
			json!({
				"created_tracks":[{"note_count":123},{"note_count":456}]
			}),
		);
		assert!(
			imported.contains("579")
				&& imported.contains("piano.mid")
				&& !imported.contains("private")
		);
		let exported = card(
			"export_midi",
			json!({"mpe":true}),
			json!({
				"path":"/private/solo.mid","tracks":1,"notes":312
			}),
		);
		assert!(
			exported.contains("MPE") && exported.contains("312") && !exported.contains("private")
		);
	}
}
