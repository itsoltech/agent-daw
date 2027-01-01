//! Musical details for sampler, audio clip and vocal editing tools.

use super::{Card, num};
use crate::i18n::{tr, tr_str, trf};
use crate::state::{audio_edit, gain_editor};
use cadenza_model::note_name;
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"list_factory_samples" => {
			list_total(c, tr("Matches"), r, "samples");
			c.text(tr("Filter"), &a["query"]);
			pad(c, tr("Pad"), &a["pad"]);
			c.number(tr("Max"), &a["limit"], "");
			sample_names(c, rows(&r["samples"]).iter().map(|s| &s["name"]));
		}
		"load_sample" => {
			metric(c, tr("Duration"), &r["duration_seconds"], " s");
			c.file(tr("File"), &a["path"]);
			if !a["pad"].is_null() {
				pad(c, tr("Pad"), &a["pad"]);
				c.toggle(tr("Add layer"), &a["layer"]);
			}
			zone(c, a, r);
		}
		"set_zone" => {
			zone(c, a, r);
			if a["remove"] != true {
				match a["loop_mode"].as_str() {
					Some("off") => c.field(tr("Loop"), tr("Off")),
					Some("forward") => c.field(tr("Loop"), tr("Forward")),
					Some("ping_pong") => c.field(tr("Loop"), tr("Ping-pong")),
					_ => {}
				}
				region(c, tr("Loop region"), &a["loop_start"], &a["loop_end"]);
				c.number(tr("Loop crossfade"), &a["loop_crossfade"], " s");
				patch(c, a);
			}
		}
		"set_pad" => {
			if a["clear"] == true {
				pad(c, tr("Clear pad"), &a["pad"]);
			} else {
				if let Some(n) = pad(c, tr("Pad"), &a["pad"]) {
					// ZoneSummary.keys includes the MIDI number for single-key zones.
					let keys = format!("{} ({n})", note_name(n));
					let layers = rows(&r["zones"])
						.iter()
						.filter(|z| z["keys"] == keys)
						.map(|z| &z["sample"]);
					sample_names(c, layers);
				}
				patch(c, a);
			}
		}
		"import_audio" => {
			metric(c, tr("Length"), &r["length_beats"], tr(" beats"));
			metric(c, tr("Duration"), &r["file"]["duration_seconds"], " s");
			metric(c, tr("Gain"), &a["gain_db"], " dB");
			c.file(tr("File"), prefer(&r["file"]["path"], &a["path"]));
			c.text(tr("Name"), &a["name"]);
			c.number(
				tr("Start"),
				prefer(&r["start_beat"], &a["at_beats"]),
				tr(" beats"),
			);
			if r["created_track"] == true {
				c.field(tr("Track"), tr("New"));
			}
		}
		"get_audio_info" => audio_info(c, a, &r["file"], &r["clip"]),
		"set_clip_fades" => {
			metric(c, tr("Duration"), &r["clip_length_seconds"], " s");
			fades(c, a, r, &r["clip_length_seconds"]);
		}
		"audio_to_midi" => to_midi(c, a, r),
		"set_vocal_tune" => {
			c.text(tr("Style"), &a["style"]);
			c.text(tr("Key"), &a["key"]);
			c.text(tr("Scale"), &a["scale"]);
			if let Some(live) = a["live"].as_bool() {
				c.field(tr("Mode"), if live { tr("Live") } else { tr("Studio") });
			}
			for (input, param, label, unit) in [
				("retune_ms", "retune", tr("Retune"), " ms"),
				("amount_pct", "amount", tr("Amount"), "%"),
				("humanize_pct", "humanize", tr("Humanize"), "%"),
				("tolerance_cents", "tolerance", tr("Tolerance"), " c"),
				("formant_semitones", "formant", tr("Formant"), " st"),
			] {
				c.number(label, prefer(&r["params"][param], &a[input]), unit);
			}
			c.toggle(tr("Bypass"), &r["bypass"]);
		}
		"detect_audio_notes" => {
			metric(c, tr("Notes"), &r["notes"], "");
			metric(c, tr("Issues"), &r["flagged"], "");
			c.number(tr("Sensitivity"), &a["sensitivity"], "×");
			if r["again"] == true
				&& let Some(n) = r["edited_kept"].as_u64()
			{
				c.field(tr("Keep"), trf("{n} edited", &[("n", &n)]));
			}
		}
		"analyze_vocal" => {
			metric(c, tr("Notes"), &r["notes"], "");
			c.text(tr("Range"), &r["range"]);
			targets(c, a, r);
			metric(c, tr("Sung"), &r["sung_error_cents"], " c");
			metric(c, tr("Corrected"), &r["now_error_cents"], " c");
			c.number(tr("Target"), &r["on_target"], " (±10 c)");
		}
		"get_audio_notes" => {
			list_total(c, tr("Notes"), r, "notes");
			targets(c, a, r);
			range(
				c,
				tr("Beat"),
				decimal(&a["start_beat"]),
				decimal(&a["end_beat"]),
			);
			c.number(tr("Max"), &a["limit"], "");
			preview(c, &r["notes"], &a["start_beat"], vocal_note);
		}
		"tune_audio_notes" => {
			if let (Some(n), Some(total)) = (r["changed"].as_u64(), r["notes_considered"].as_u64())
			{
				c.stat(tr("Corrected"), format!("{n} / {total}"));
			} else if let Some(changed) = r["changed"].as_u64() {
				c.stat(tr("Corrected"), changed);
			} else if let Some(selected) = a["notes"].as_array().filter(|v| !v.is_empty()) {
				c.stat(tr("Selection"), selected.len());
			}
			metric(c, tr("Before"), &r["error_before_cents"], " c");
			metric(c, tr("After"), &r["error_after_cents"], " c");
			targets(c, a, r);
			c.number(tr("center"), &a["center_pct"], "%");
			c.number(tr("Drift"), &a["drift_pct"], "%");
			c.number(tr("Vibrato"), &a["vibrato_pct"], "%");
			c.number(tr("Threshold"), &a["threshold_cents"], " c");
			let overrides: Vec<_> = rows(&a["overrides"])
				.iter()
				.take(5)
				.filter_map(|o| {
					Some(format!(
						"#{} → {}",
						o["note"].as_u64()?,
						pitch(&o["pitch"])?
					))
				})
				.collect();
			c.chips(&overrides);
		}
		"move_audio_notes" => {
			metric(c, tr("AI changed"), &r["changed"], "");
			if r["splits"].as_u64().unwrap_or(0) > 0 {
				metric(c, tr("Split"), &r["splits"], "");
			}
			if let Some(p) = pitch(&a["pitch"]) {
				c.stat(tr("Target"), p);
			}
			if a["from_pct"].is_number() || a["to_pct"].is_number() {
				let from = num(a["from_pct"].as_f64().unwrap_or(0.0));
				let to = num(a["to_pct"].as_f64().unwrap_or(100.0));
				c.field(tr("Range"), format!("{from}–{to}%"));
			}
			c.number(tr("Pitch"), &a["semitones"], " st");
			c.number(tr("Steps"), &a["steps"], "");
			c.text(tr("Scale"), prefer(&r["scale"], &a["key"]));
			c.number(tr("Timing"), &a["time_ms"], " ms");
			c.number(tr("blend"), &a["blend_ms"], " ms");
			for row in rows(&r["changes"]).iter().take(6) {
				if let (Some(n), Some(before), Some(now)) = (
					row["note"].as_u64(),
					row["before"].as_str(),
					row["now"].as_str(),
				) {
					let mut parts = vec![format!("{before} → {now}")];
					if row["previous_beat"] != row["beat"]
						&& let (Some(a), Some(b)) =
							(decimal(&row["previous_beat"]), decimal(&row["beat"]))
					{
						parts.push(format!("{a} → {b}{}", tr(" beats")));
					}
					c.parts(&format!("#{n}"), parts);
				}
			}
		}
		"edit_audio_notes" => {
			metric(c, tr("AI changed"), &r["changed"], "");
			for edit in rows(&a["edits"]).iter().take(5) {
				note_edit(c, edit);
			}
		}
		"split_audio_note" | "merge_audio_notes" => {
			if name == "split_audio_note" {
				metric(c, tr("Note"), &a["note"], "");
				metric(c, tr("Beat"), &a["at_beat"], "");
			} else if let Some(n) = a["note"].as_u64()
				&& let Some(next) = n.checked_add(1)
			{
				c.stat(tr("Note"), format!("{n} + {next}"));
			}
			metric(c, tr("Notes"), &r["notes"], "");
			// ReshapeOutput.around contains "note 7 (beat 6.20): E4 +12 c".
			let around: Vec<_> = rows(&r["around"])
				.iter()
				.take(6)
				.filter_map(|row| {
					let (n, sung) = row.as_str()?.strip_prefix("note ")?.split_once(" (beat ")?;
					let tone = sung.split_once("): ")?.1.split_whitespace().next()?;
					Some(format!(
						"#{} {}",
						n.parse::<u64>().ok()?,
						note_name(parse_note(tone)?)
					))
				})
				.collect();
			c.chips(&around);
		}
		_ => return false,
	}
	true
}

fn rows(v: &Value) -> &[Value] {
	v.as_array().map_or(&[], Vec::as_slice)
}

fn sample_names<'a>(c: &mut Card, names: impl Iterator<Item = &'a Value>) {
	let names: Vec<_> = names
		.take(5)
		.filter_map(|v| v.as_str()?.rsplit(['/', '\\']).next())
		.map(str::to_owned)
		.collect();
	c.chips(&names);
}

fn prefer<'a>(reported: &'a Value, requested: &'a Value) -> &'a Value {
	if reported.is_number() || reported.as_str().is_some_and(|s| !s.trim().is_empty()) {
		reported
	} else {
		requested
	}
}

fn decimal(v: &Value) -> Option<String> {
	v.as_f64().map(num)
}

fn metric(c: &mut Card, label: &str, v: &Value, unit: &str) {
	if let Some(n) = decimal(v) {
		c.stat(label, format!("{n}{unit}"));
	}
}

fn list_total(c: &mut Card, label: &str, r: &Value, key: &str) {
	// Total matches can exceed the requested page, even before result compaction.
	if let Some(n) = r["total"].as_u64().or_else(|| {
		if r["truncated"] == true {
			r[format!("{key}_count")].as_u64()
		} else {
			r[key].as_array().map(|v| v.len() as u64)
		}
	}) {
		c.stat(label, n);
	}
}

fn range(c: &mut Card, label: &str, low: Option<String>, high: Option<String>) {
	if low.is_some() || high.is_some() {
		let low = low.as_deref().unwrap_or("…");
		let high = high.as_deref().unwrap_or("…");
		c.field(label, format!("{low} – {high}"));
	}
}

// Keep malformed octaves out of the theory parser's integer arithmetic.
fn parse_note(s: &str) -> Option<u8> {
	if s.len() > 8 {
		return None;
	}
	cadenza_theory::parse_pitch(s).ok()
}

fn midi_number(value: &Value) -> Option<u8> {
	value.as_u64().filter(|&p| p <= 127).map(|p| p as u8)
}

fn pitch(value: &Value) -> Option<String> {
	if let Some(n) = midi_number(value) {
		return Some(note_name(n));
	}
	let name = value.as_str()?.trim();
	let n = parse_note(name)?;
	// Preserve the spelling the musician chose, including flats.
	Some(if name.parse::<u8>().is_ok() {
		note_name(n)
	} else {
		name.to_owned()
	})
}

fn pad(c: &mut Card, label: &str, value: &Value) -> Option<u8> {
	let n = midi_number(value).or_else(|| {
		let s = value.as_str()?.trim();
		if s.len() > 32 || s.bytes().filter(u8::is_ascii_digit).count() > 3 {
			return None;
		}
		cadenza_mcp::tools::samples::pad_note(s).ok()
	})?;
	let name = crate::state::samples::pad_label(n);
	c.field(label, format!("{} ({n})", tr_str(&name)));
	Some(n)
}

fn zone(c: &mut Card, a: &Value, r: &Value) {
	let mut result = &Value::Null;
	if let Some(i) = a["zone"].as_u64()
		&& let Some(n) = i.checked_add(1)
	{
		// Sampler UI numbers its zones from 1, MCP indexes them from 0.
		let title = trf("Zone {n}", &[("n", &n)]);
		if a["remove"] == true {
			c.field(tr("Delete zone"), title);
			return;
		}
		result = rows(&r["zones"])
			.iter()
			.find(|z| z["index"] == i)
			.unwrap_or(&Value::Null);
		if !a["path"].is_string() && result["sample"].is_string() {
			c.file(&title, &result["sample"]);
		} else {
			c.field(tr("Target"), title);
		}
	}
	if a["pad"].is_null()
		&& a["zone"].is_null()
		&& let [only] = rows(&r["zones"])
	{
		result = only;
	}
	if let Some(root) = pitch(&a["root"]) {
		c.field(tr("Root key"), root);
	} else {
		c.text(tr("Root key"), prefer(&r["root"], &result["root"]));
	}
	if result["keys"].is_string() || a["keys"].is_string() {
		c.text(tr("Zone keys"), prefer(&result["keys"], &a["keys"]));
	} else {
		range(
			c,
			tr("Zone keys"),
			pitch(&a["key_low"]),
			pitch(&a["key_high"]),
		);
	}
}

fn region(c: &mut Card, label: &str, start: &Value, end: &Value) {
	let low = start.as_f64().map(|s| format!("{} s", num(s)));
	let high = end.as_f64().map(|s| {
		if s == 0.0 {
			tr("Reset").into()
		} else {
			format!("{} s", num(s))
		}
	});
	range(c, label, low, high);
}

/// ZonePatch is flattened into both the pad and zone requests.
fn patch(c: &mut Card, a: &Value) {
	metric(c, tr("Gain"), &a["gain_db"], " dB");
	metric(c, tr("Tune"), &a["tune"], " st");
	if let Some(p) = a["pan"].as_f64().filter(|v| (-1.0..=1.0).contains(v)) {
		c.stat(tr("Pan"), gain_editor::pan_text((100.0 * p) as f32));
	}
	c.toggle(tr("Reverse"), &a["reverse"]);
	range(
		c,
		tr("Velocity"),
		decimal(&a["vel_low"]),
		decimal(&a["vel_high"]),
	);
	c.number(tr("Attack"), &a["attack_ms"], " ms");
	if a["decay_ms"].as_f64() == Some(0.0) {
		c.field(tr("Decay"), tr("Off"));
	} else {
		c.number(tr("Decay"), &a["decay_ms"], " ms");
	}
	region(c, tr("Trim"), &a["start"], &a["end"]);
	for (key, label, zero) in [
		("choke", tr("Choke group"), tr("Off")),
		("round_robin", tr("Round-robin"), tr("Off")),
		("output", tr("Output"), tr("Main")),
	] {
		if a[key] == 0 {
			c.field(label, zero);
		} else {
			c.number(label, &a[key], "");
		}
	}
}

fn audio_info(c: &mut Card, a: &Value, file: &Value, clip: &Value) {
	metric(c, tr("Duration"), &file["duration_seconds"], " s");
	if let Some(rate) = file["sample_rate"].as_f64() {
		c.stat(tr("Sample rate"), format!("{} kHz", num(rate / 1000.0)));
	}
	metric(c, tr("Channels"), &file["channels"], "");
	c.file(tr("File"), prefer(&file["path"], &a["path"]));
	if let Some(format) = file["format"].as_str() {
		let mut format = vec![format.replace('_', " ").to_ascii_uppercase()];
		if let Some(bits) = file["bits_per_sample"].as_u64() {
			format.push(format!("{bits} bit"));
		}
		c.parts(tr("Format"), format);
	}
	if clip.is_object() {
		c.number(tr("Length"), &clip["length_beats"], tr(" beats"));
		c.number(tr("Offset"), &clip["offset_seconds"], " s");
		c.number(tr("Gain"), &clip["gain_db"], " dB");
		fades(c, &Value::Null, clip, &clip["length_seconds"]);
	} else {
		c.number(tr("Length"), &file["duration_beats"], tr(" beats"));
	}
}

fn fade(
	c: &mut Card,
	label: &str,
	a: &Value,
	r: &Value,
) -> Option<(f64, cadenza_audio_io::FadeCurve)> {
	let seconds = prefer(&r["seconds"], &a["seconds"]).as_f64();
	let beats = a["beats"].as_f64();
	if seconds == Some(0.0) || beats == Some(0.0) {
		c.field(label, tr("No fade"));
		return None;
	}
	let shape = cadenza_model::FadeCurve::deserialize(prefer(&r["curve"], &a["curve"])).ok();
	let mut parts = Vec::new();
	if let Some(b) = beats {
		parts.push(format!("{}{}", num(b), tr(" beats")));
	}
	if let Some(s) = seconds {
		parts.push(format!("{} s", num(s)));
	}
	if let Some((_, name)) = audio_edit::FADE_CURVES
		.iter()
		.find(|(k, _)| Some(*k) == shape)
	{
		parts.push(tr(name).to_owned());
	}
	c.parts(label, parts);
	Some((
		seconds.filter(|s| *s > 0.0)?,
		audio_edit::fade_curve(shape?),
	))
}

fn fades(c: &mut Card, a: &Value, r: &Value, length: &Value) {
	let left = fade(c, tr("Fade in"), &a["fade_in"], &r["fade_in"]);
	let right = fade(c, tr("Fade out"), &a["fade_out"], &r["fade_out"]);
	let Some(seconds) = length.as_f64().filter(|v| *v > 0.0) else {
		return;
	};
	if left.is_none() && right.is_none() {
		return;
	}
	// Match playback's proportional shortening of fades that outgrow the clip.
	// Sample each edge separately so even very short fades keep their shape.
	let span = seconds.max(left.map_or(0.0, |f| f.0) + right.map_or(0.0, |f| f.0));
	let mut points = Vec::new();
	if let Some((s, shape)) = left {
		for i in 0..=16 {
			let t = i as f32 / 16.0;
			points.push((t * (s / span) as f32, shape.fade_in(t)));
		}
	} else {
		points.push((0.0, 1.0));
	}
	if let Some((s, shape)) = right {
		for i in 0..=16 {
			let t = i as f32 / 16.0;
			points.push((1.0 - (1.0 - t) * (s / span) as f32, shape.fade_out(t)));
		}
	} else {
		points.push((1.0, 1.0));
	}
	c.curve(&points);
}

fn key(c: &mut Card, value: &Value) {
	match value
		.as_str()
		.map(|s| s.trim().to_ascii_lowercase())
		.as_deref()
	{
		Some("auto" | "detect" | "detected") => c.field(tr("Key"), tr("Auto")),
		Some("nearest" | "chromatic" | "none" | "off") => {
			c.field(tr("Key"), tr("Off (nearest semitone)"))
		}
		_ => c.text(tr("Key"), value),
	}
}

fn targets(c: &mut Card, a: &Value, r: &Value) {
	// The MCP source may start with a free-form description of a reference
	// track and clip. Those names are resolved separately by the chat.
	let source = r["targets_from"]
		.as_str()
		.and_then(|s| s.rsplit(", else ").next())
		.filter(|s| !s.contains(['/', '\\']))
		.unwrap_or("");
	if r["scale"].is_string() {
		c.text(tr("Scale"), &r["scale"]);
	} else if let Some(scale) = source.strip_suffix(" (fitted)") {
		c.field(tr("Detected"), scale);
	} else if let Some(scale) = source.strip_suffix(" (given)") {
		c.field(tr("Scale"), scale);
	} else if source.starts_with("nearest semitone") {
		c.field(tr("Key"), tr("Chromatic"));
	} else {
		key(c, &a["key"]);
	}
	c.number(
		tr("Offset"),
		prefer(&r["offset_cents"], &a["offset_cents"]),
		" c",
	);
}

fn to_midi(c: &mut Card, a: &Value, r: &Value) {
	metric(c, tr("Notes"), &r["note_count"], "");
	metric(c, tr("Length"), &r["length_beats"], tr(" beats"));
	if r["range"].is_string() {
		c.text(tr("Range"), &r["range"]);
	} else {
		range(c, tr("Range"), pitch(&a["lowest"]), pitch(&a["highest"]));
	}
	match prefer(&r["algorithm"], &a["algorithm"]).as_str() {
		Some("auto") => c.field(tr("Detection"), tr("Auto")),
		Some("mono") => c.field(tr("Detection"), tr("Melody (one note)")),
		Some("poly") => c.field(tr("Detection"), tr("Chords (polyphonic)")),
		Some("percussive") => c.field(tr("Detection"), tr("Drums")),
		Some("pitched_percussive") => c.field(tr("Detection"), tr("Pitched hits")),
		_ => {}
	}
	match a["mode"].as_str() {
		Some("hum") => c.field(tr("Material"), tr("Humming (quantized, in key)")),
		Some("audio") => c.field(tr("Material"), tr("Recording (as played)")),
		_ => {}
	}
	if let Some(note) = pitch(&a["drum_note"]) {
		c.field(tr("Pad"), note);
	}
	key(c, prefer(&r["key"], &a["key"]));
	if a["quantize_beats"].as_f64() == Some(0.0) {
		c.field(tr("Quantize"), tr("Off"));
	} else {
		c.number(tr("Quantize"), &a["quantize_beats"], tr(" beats"));
		if let Some(strength) = a["quantize_strength"].as_f64() {
			c.field(tr("Strength"), format!("{}%", num(100.0 * strength)));
		}
	}
	c.toggle(tr("Pitch bend"), &a["bends"]);
	c.number(tr("Octave"), &a["octave_shift"], "");
	c.number(tr("Sensitivity"), &a["sensitivity"], "×");
	if r["created_track"] == true {
		c.field(tr("Write to"), tr("New track below"));
	}
	c.file("MPE", prefer(&r["mpe_file"], &a["mpe_path"]));
	preview(c, &r["notes"], &r["start_beat"], midi_note);
}

/// Adapt both MCP preview formats to the shared piano roll. Skip incomplete
/// rows, including notes rounded down to zero length by the server.
fn preview(c: &mut Card, v: &Value, from: &Value, read: fn(&Value) -> Option<(u8, f64, f64)>) {
	let notes: Vec<_> = rows(v)
		.iter()
		.take(200)
		.filter_map(read)
		.filter(|&(_, start, length)| {
			start >= 0.0 && length > 0.0 && ((start + length) as f32).is_finite()
		})
		.collect();
	// Both MCP formats use song beats. A late phrase should fill the piano
	// roll without showing the entire song before it. Keep leading rests
	// when the start beat of the clip or selection is known.
	let Some(origin) = notes
		.iter()
		.map(|n| n.1)
		.chain(from.as_f64().filter(|b| *b >= 0.0))
		.reduce(f64::min)
	else {
		return;
	};
	let notes = notes
		.into_iter()
		.map(
			|(pitch, start, length)| json!({ "pitch": pitch, "start": start - origin, "length": length }),
		)
		.collect();
	c.notes(&Value::Array(notes));
}

// AudioToMidiOutput.notes is a short preview, e.g. "Eb4 @2.00 x0.50 (-12 c)".
fn midi_note(v: &Value) -> Option<(u8, f64, f64)> {
	let mut parts = v.as_str()?.split_whitespace();
	let pitch = parse_note(parts.next()?)?;
	let start = parts.next()?.strip_prefix('@')?.parse().ok()?;
	let duration = parts.next()?.strip_prefix('x')?.parse().ok()?;
	Some((pitch, start, duration))
}

fn vocal_note(v: &Value) -> Option<(u8, f64, f64)> {
	let heard = prefer(&v["now"], &v["sung"]).as_str()?;
	let pitch = parse_note(heard.split_whitespace().next()?)?;
	Some((pitch, v["beat"].as_f64()?, v["beats"].as_f64()?))
}

fn note_edit(c: &mut Card, edit: &Value) {
	let Some(n) = edit["note"].as_u64() else {
		return;
	};
	let mut parts = Vec::new();
	if edit["as_sung"] == true {
		parts.push(tr("Reset to as sung").to_owned());
	}
	if let Some(tone) = pitch(&edit["pitch"]) {
		parts.push(tone);
	}
	if let Some(cents) = edit["cents"].as_f64() {
		let sign = if cents > 0.0 { "+" } else { "" };
		parts.push(format!("{sign}{} c", num(cents)));
	}
	for (key, label, unit) in [
		("drift_pct", tr("Drift"), "%"),
		("vibrato_pct", tr("Vibrato"), "%"),
		("formant_cents", tr("Formant"), " c"),
		("gain_db", tr("Gain"), " dB"),
		("blend_ms", tr("blend"), " ms"),
	] {
		if let Some(v) = decimal(&edit[key]) {
			parts.push(format!("{label} {v}{unit}"));
		}
	}
	c.parts(&format!("{} {n}", tr("Note")), parts);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn card(name: &str, a: Value, r: Value) -> Card {
		let mut c = Card::default();
		assert!(fill(&mut c, name, &a, &r));
		c
	}

	fn details(name: &str, a: Value, r: Value) -> String {
		format!("{:?}", card(name, a, r))
	}

	#[test]
	fn sample_results_use_the_total_and_only_show_the_selected_pad() {
		let samples = details(
			"list_factory_samples",
			json!({"query":"808"}),
			json!({"total":28, "samples":[{"name":"Deep.wav","path":"/private/Deep.wav"}]}),
		);
		assert!(
			samples.contains("28") && samples.contains("Deep.wav") && !samples.contains("private")
		);
		let compact = json!({"truncated":true,"samples_count":19});
		assert!(details("list_factory_samples", Value::Null, compact).contains("19"));
		let pad = details(
			"set_pad",
			json!({"pad":38,"gain_db":-6,"pan":0.2}),
			json!({"zones":[
				{"keys":"C2 (36)","sample":"Kick.wav"}, {"keys":"D2 (38)","sample":"Snap.wav"}
			]}),
		);
		assert!(pad.contains("Snap.wav") && !pad.contains("Kick.wav"));
		assert!(pad.contains("-6 dB") && pad.contains("R 20"));
	}

	#[test]
	fn sampler_uses_display_numbers_and_never_resolves_a_deleted_zone() {
		let load = details(
			"load_sample",
			json!({"path":"/private/bell.flac","zone":0}),
			json!({"root":"F#4 (66)","duration_seconds":3,"loaded":"/private/bell.flac replaces zone 0"}),
		);
		assert!(load.contains("Zone 1") && load.contains("F#4") && !load.contains("private"));
		let edit = details(
			"set_zone",
			json!({"zone":2,"loop_mode":"ping_pong","key_low":60,"key_high":"D5"}),
			Value::Null,
		);
		assert!(edit.contains("Ping-pong") && edit.contains("C4") && edit.contains("D5"));
		let delete = details(
			"set_zone",
			json!({"zone":0,"remove":true,"gain_db":-9}),
			json!({"zones":[{"index":0,"sample":"Next.wav"}]}),
		);
		assert!(
			delete.contains("Delete zone")
				&& !delete.contains("Next.wav")
				&& !delete.contains("dB")
		);
	}

	#[test]
	fn file_information_and_fades_come_from_the_nested_audio_result() {
		let file = json!({"path":"/private/Intro.wav","duration_seconds":8,"format":"wav","sample_rate":48000,"bits_per_sample":24});
		let info = details(
			"get_audio_info",
			Value::Null,
			json!({"file": file,"clip":{"gain_db":-2}}),
		);
		assert!(info.contains("48 kHz") && info.contains("WAV") && info.contains("-2 dB"));
		let import = details(
			"import_audio",
			json!({"at_beats":12}),
			json!({"file":file,"length_beats":16}),
		);
		assert!(
			import.contains("Intro.wav")
				&& !import.contains("private")
				&& import.contains("16 beats")
		);
		let fade = card(
			"set_clip_fades",
			json!({"fade_in":{"beats":2},"fade_out":{"seconds":0}}),
			json!({"fade_in":{"seconds":1,"curve":"equal_power"},"clip_length_seconds":5}),
		);
		assert_eq!(fade.line.first(), Some(&(0.0, 0.0)));
		assert_eq!(fade.line.last(), Some(&(1.0, 1.0)));
		assert!(
			fade.line.iter().any(|&(x, y)| (x - 0.1).abs() < 1e-6
				&& (y - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6)
		);
		let fades = format!("{fade:?}");
		assert!(
			fades.contains("Equal power") && fades.contains("2 beats") && fades.contains("No fade")
		);
	}

	#[test]
	fn piano_roll_uses_converted_and_current_pitches_with_their_actual_timing() {
		let row = json!({"sung":"D4 +26 c","target":"F4","now":"E4 -12 c","beat":328,"beats":0.25});
		let vocal = card(
			"get_audio_notes",
			Value::Null,
			json!({"notes":[row, {"target":"F4"}]}),
		);
		assert_eq!(vocal.roll.len(), 1);
		let note = &vocal.roll[0];
		assert_eq!((note.pitch, note.start, note.end), (64, 0.0, 0.25));
		let midi = card(
			"audio_to_midi",
			json!({"algorithm":"auto"}),
			json!({"algorithm":"pitched_percussive","note_count":38,"start_beat":320,
				"notes":["Eb4 @322.00 x0.50 (-12 c)", "C2147483647 @0 x1", "C4 @NaN x1"]}),
		);
		assert_eq!(midi.roll.len(), 1);
		let note = &midi.roll[0];
		assert_eq!((note.pitch, note.start, note.end), (63, 2.0, 2.5));
		let midi = format!("{midi:?}");
		assert!(midi.contains("Pitched hits") && midi.contains("38"));
		let compact = json!({"truncated":true,"total":133,"notes_count":40});
		assert!(details("get_audio_notes", Value::Null, compact).contains("133"));
	}

	#[test]
	fn vocal_results_distinguish_error_from_the_applied_edits() {
		let detect = details(
			"detect_audio_notes",
			Value::Null,
			json!({"notes":45,"flagged":3,"again":true,"edited_kept":17}),
		);
		assert!(detect.contains("45") && detect.contains("17 edited"));
		let analysis = details(
			"analyze_vocal",
			json!({"key":"auto"}),
			json!({"scale":"D dorian","offset_cents":-11,"range":"E3-G4"}),
		);
		assert!(
			analysis.contains("D dorian")
				&& analysis.contains("E3-G4")
				&& analysis.contains("-11 c")
		);
		let tune = details(
			"tune_audio_notes",
			json!({"center_pct":75}),
			json!({"error_before_cents":28,"error_after_cents":7,
				"targets_from":"reference '/private/guide.wav' on 'Voice' (3 of 10 notes), else Eb major (fitted)"}),
		);
		assert!(tune.contains("28 c") && tune.contains("7 c") && tune.contains("75%"));
		assert!(tune.contains("Eb major") && !tune.contains("private"));
		let edit = details(
			"edit_audio_notes",
			json!({"edits":[{"note":7,"pitch":66,"cents":12},{"note":8,"blend_ms":40}]}),
			Value::Null,
		);
		assert!(edit.contains("F#4") && edit.contains("+12 c") && edit.contains("40 ms"));
	}

	#[test]
	fn vocal_moves_and_track_settings_show_the_actual_changes() {
		let moved = details(
			"move_audio_notes",
			json!({"from_pct":50,"pitch":"C4","notes_version":"not-for-display"}),
			json!({"changed":1,"splits":1,"changes":[{"note":9,"before":"A3 +9 c","now":"C4 +0 c","previous_beat":3,"beat":3.2}]}),
		);
		assert!(moved.contains("50–100%") && moved.contains("A3 +9 c → C4 +0 c"));
		assert!(
			moved.contains("#9")
				&& moved.contains("3 → 3.2 beats")
				&& !moved.contains("not-for-display")
		);
		let fx = details(
			"set_vocal_tune",
			json!({"style":"Modern Pop","key":"A","scale":"Minor","live":true}),
			json!({"params":{"retune":15,"humanize":20},"bypass":true}),
		);
		for s in ["Modern Pop", "Minor", "Live", "15 ms", "20%", "Bypass"] {
			assert!(fx.contains(s), "{s} missing in {fx}");
		}
	}

	#[test]
	fn split_and_merge_show_the_correct_note_numbers() {
		let r = json!({"notes":17,"around":["note 7 (beat 6.20): E4 +12 c"]});
		let split = details(
			"split_audio_note",
			json!({"note":7,"at_beat":6.25}),
			r.clone(),
		);
		assert!(split.contains("6.25") && split.contains("E4"));
		let merge = details("merge_audio_notes", json!({"note":7}), r);
		assert!(merge.contains("7 + 8") && merge.contains("17"));
		assert!(!fill(
			&mut Card::default(),
			"other",
			&Value::Null,
			&Value::Null
		));
	}

	#[test]
	fn malformed_calls_do_not_invent_defaults_or_leak_internal_names() {
		let empty = format!("{:?}", Card::default());
		for (tool, args) in [
			("set_pad", json!({"pad":"C2147483647","pan":"bad"})),
			("set_zone", json!({"zone":u64::MAX,"loop_mode":"unknown"})),
			("set_clip_fades", json!({"fade_out":{"curve":"bad"}})),
			("merge_audio_notes", json!({"note":u64::MAX})),
			(
				"audio_to_midi",
				json!({"clip_id":"d8a550e9-388c-42d2-8d70-9851cd704201"}),
			),
		] {
			assert_eq!(details(tool, args, Value::Null), empty);
		}
	}
}
