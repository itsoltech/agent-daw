//! Production reports from the call snapshot. Keep paths, identifiers,
//! transcripts and free-form diagnostic text in the technical disclosure.
use super::{Card, listen, num};
use crate::i18n::{tr, trf, trn};
use cadenza_theory::{Chord, Scale, parse_roman};
use serde_json::Value;

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"analyze_alignment" => alignment(c, a, r),
		"analyze_distortion" => distortion(c, a, r),
		"locate_peaks" => peaks(c, a, r),
		"review_production" => review(c, a, r),
		"locate_words" => words(c, a, r),
		"edit_breaths" => breaths(c, a, r),
		"map_stress" => stress(c, a, r),
		"analyze_harmony" => harmony(c, a, r),
		"print_mix" => print_mix(c, a, r),
		"analyze_album" => album(c, a, r),
		"preview_codec" => codec(c, a, r),
		_ => return false,
	}
	if let Some(n) = count(r, "warnings").filter(|&n| n > 0) {
		c.field(tr("Warnings"), n);
	}
	true
}

fn rows(v: &Value) -> &[Value] {
	v.as_array().map_or(&[], Vec::as_slice)
}

// Oversized chat results retain exact array lengths, but omit the items.
fn count(v: &Value, key: &str) -> Option<u64> {
	if v["truncated"] == true
		&& let Some(n) = v[format!("{key}_count")].as_u64()
	{
		return Some(n);
	}
	v[key].as_array().map(|items| items.len() as u64)
}

fn metric(c: &mut Card, label: &str, v: &Value, unit: &str) {
	if let Some(n) = v.as_f64() {
		c.stat(label, format!("{}{unit}", num(n)));
	}
}

fn range(c: &mut Card, a: &Value, r: &Value) {
	if let Some(span) = listen::range(r).or_else(|| listen::range(a)) {
		c.field(tr("Range"), span);
	} else if let (Some(first), Some(last)) = (a["start_bar"].as_u64(), a["end_bar"].as_u64()) {
		c.field(tr("Bars"), format!("{first}–{last}"));
	}
}

fn signed(n: f64) -> String {
	let sign = if n > 0.0 { "+" } else { "" };
	format!("{sign}{}", num(n))
}

fn alignment(c: &mut Card, a: &Value, r: &Value) {
	match r["status"].as_str() {
		Some("matched") => {
			// Positive offsets mean the target arrives after the reference.
			if let Some(ms) = r["lag_ms"].as_f64() {
				c.stat(tr("Offset"), format!("{} ms", signed(ms)));
			}
			if let Some(inverted) = r["inverted"].as_bool() {
				c.stat(tr("Phase"), if inverted { "Ø" } else { tr("Normal") });
			}
			metric(c, "ρ", &r["correlation"], "");
			if let Some(b) = r["lag_samples"].as_i64() {
				c.field(tr("Offset"), trf("{b} samples", &[("b", &b)]));
			}
		}
		Some("abstained") => c.stat(tr("Result"), tr("No matches")),
		_ => {}
	}
	match r["basis"].as_str() {
		Some("mid") => c.field(tr("Channel"), tr("Mid")),
		Some("side") => c.field(tr("Channel"), tr("Side")),
		_ => {}
	}
	c.number(tr("Max"), &a["max_lag_ms"], " ms");
	range(c, a, r);
}

fn distortion(c: &mut Card, a: &Value, r: &Value) {
	let tones = r.get("tones_hz").unwrap_or(&a["tones_hz"]);
	c.parts(
		tr("Input"),
		rows(tones)
			.iter()
			.take(2)
			.filter_map(|v| Some(format!("{} Hz", num(v.as_f64()?)))),
	);
	if let Some(n) = count(r, "products") {
		c.stat(tr("Detected"), n);
	}
	if let Some(n) = r["unresolved"].as_u64().filter(|&n| n > 0) {
		c.stat(tr("Issues"), n);
	}
	// These are measured lines at predicted frequencies, including possible aliases.
	for p in rows(&r["products"]).iter().take(4) {
		let (Some(hz), Some(db)) = (p["frequency_hz"].as_f64(), p["level_dbfs"].as_f64()) else {
			continue;
		};
		let mut line = vec![format!("{} dBFS", num(db))];
		if let Some(delta) = p["delta_db"].as_f64() {
			line.push(format!("Δ {} dB", signed(delta)));
		}
		if p["ambiguous"] == true || p["alias"] == true {
			line.push("?".into());
		} else if let Some(order) = p["order"].as_u64() {
			match p["kind"].as_str() {
				Some("harmonic") => line.push(format!("H{order}")),
				Some("intermodulation") => line.push(format!("IM{order}")),
				_ => {}
			}
		}
		c.parts(&format!("{} Hz", num(hz)), line);
	}
	c.number(tr("Threshold"), &a["min_dbfs"], " dBFS");
	range(c, a, r);
}

fn peaks(c: &mut Card, a: &Value, r: &Value) {
	if let Some(n) = count(r, "events") {
		c.stat(tr("Events"), n);
	}
	// Sample events arrive in time order. The strongest interpolated reading
	// is independent of the event threshold and may be at a different time.
	let mut events: Vec<_> = rows(&r["events"])
		.iter()
		.filter_map(|e| Some((e["peak_dbfs"].as_f64()?, e["time_seconds"].as_f64()?)))
		.collect();
	events.sort_by(|a, b| b.0.total_cmp(&a.0));
	if let Some(&(db, _)) = events.first() {
		c.stat(tr("Peak"), format!("{} dBFS", num(db)));
	}
	c.parts(
		tr("Position"),
		events
			.iter()
			.take(4)
			.map(|&(db, t)| format!("{} s · {} dBFS", num(t), num(db))),
	);
	let estimate = &r["strongest_intersample"];
	if let Some(db) = estimate["dbtp"].as_f64() {
		let label = format!("{}{}", tr("True peak"), tr(" est."));
		c.stat(&label, format!("{} dBTP", num(db)));
		c.number(&label, &estimate["time_seconds"], " s");
	}
	c.number(tr("Threshold"), &a["threshold_dbfs"], " dBFS");
	range(c, a, r);
}

fn review(c: &mut Card, a: &Value, r: &Value) {
	metric(c, tr("Loudness"), &r["master"]["lufs_integrated"], " LUFS");
	metric(c, tr("True peak"), &r["master"]["true_peak_db"], " dBTP");
	if let Some(n) = count(r, "sections") {
		c.stat(tr("Sections"), n);
	}
	range(c, a, r);
	if let Some(rate) = r["sample_rate"].as_f64().filter(|&hz| hz > 0.)
		&& let Some(frames) = r["frames"].as_u64()
	{
		c.field(tr("Duration"), format!("{} s", num(frames as f64 / rate)));
	}
	let sections = rows(&r["sections"]);
	if sections.len() > 1 {
		let mut levels = sections.iter().filter_map(|s| {
			let span = listen::range(s)?;
			Some(format!("{span} · {} LUFS", num(s["lufs"].as_f64()?)))
		});
		let mut preview: Vec<_> = levels.by_ref().take(4).collect();
		if levels.next().is_some() {
			preview.push("…".into());
		}
		c.parts(tr("Section loudness"), preview);
	}
	if let Some(n) = count(r, "checks") {
		c.field(tr("Checks"), n);
	}

	// A loss that stands out in one passage may be small across the whole mix.
	let t = &r["translation"];
	for (label, overall, kind) in [
		(tr("Mono loss"), "broadband_mono_loss_db", "mono_loss_db"),
		(
			tr("Bass loss in mono"),
			"bass_mono_loss_db",
			"bass_mono_loss_db",
		),
		(
			tr("Phone simulation loss"),
			"phone_loss_db",
			"phone_loss_db",
		),
	] {
		let passage = rows(&r["checks"])
			.iter()
			.filter(|check| check["kind"] == kind)
			.find_map(|check| Some((listen::range(check)?, check["value"].as_f64()?)));
		if let Some((span, db)) = passage {
			let mut values = Vec::new();
			if let Some(master) = t[overall].as_f64() {
				values.push(format!("{} · {} dB", tr("Master"), num(master)));
			}
			values.push(format!("{span} · {} dB", num(db)));
			c.parts(label, values);
		} else {
			c.number(label, &t[overall], " dB");
		}
	}
	c.number(tr("Bass correlation"), &t["bass_correlation"], "");

	// A limited MIDI scan can still include its full list of returned findings.
	let midi = &r["arrangement"];
	let mut analyzed = Vec::new();
	if let Some(n) = midi["tracks_analyzed"].as_u64() {
		analyzed.push(trn("{n} track", "{n} tracks", n));
	}
	if let Some(n) = midi["notes_analyzed"].as_u64() {
		analyzed.push(trn("{n} note", "{n} notes", n));
	}
	if midi["truncated"] == true {
		analyzed.push(tr("Partial results").into());
	}
	c.parts(tr("MIDI analyzed"), analyzed);
	if let Some(n) = count(midi, "findings") {
		c.field(tr("MIDI findings"), n);
	}
}

fn words(c: &mut Card, a: &Value, r: &Value) {
	if let Some(word) = r.get("word").unwrap_or(&a["word"]).as_str().filter(|s| {
		s.chars()
			.all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
	}) {
		let occurrence = r["occurrence"]
			.as_u64()
			.or_else(|| a["occurrence"].as_u64());
		if let Some(n) = occurrence {
			c.field(tr("Search"), format!("{word} · #{n}"));
		} else {
			c.field(tr("Search"), word);
		}
	}
	// There is one result per clip, including clips without a match.
	if let Some(n) = count(r, "matches").or_else(|| count(a, "clip_ids")) {
		c.field(tr("Clips"), n);
	}
	let Some(matches) = r["matches"].as_array() else {
		return;
	};
	for (status, label) in [
		("located", tr("Matches")),
		("uncertain", tr("Issues")),
		("missing", tr("Missing")),
	] {
		let n = matches.iter().filter(|v| v["status"] == status).count();
		if n > 0 || status == "located" {
			c.stat(label, n);
		}
	}
	c.parts(
		tr("Position"),
		matches
			.iter()
			.enumerate()
			.filter_map(|(i, m)| {
				let span = listen::range(m)?;
				let take = i + 1;
				match m["status"].as_str()? {
					"located" => Some(format!("#{take} · {span}")),
					"uncertain" => Some(format!("#{take} · {span} ?")),
					_ => None,
				}
			})
			.take(5),
	);
}

fn breaths(c: &mut Card, a: &Value, r: &Value) {
	metric(
		c,
		tr("Gain reduction"),
		r.get("reduction_db").unwrap_or(&a["reduction_db"]),
		" dB",
	);
	if let Some(n) = count(r, "regions") {
		c.stat(tr("Detected"), n);
	}
	if r["applied"] == true {
		metric(c, tr("AI changed"), &r["applied_count"], "");
	} else if a["apply"] == true {
		metric(c, tr("Changes"), &r["applied_count"], "");
	} else if let Some(n) = count(r, "selected") {
		c.stat(tr("Preview"), n);
	}
	if let Some(n) = count(a, "clip_ids") {
		c.field(tr("Clips"), n);
	}
	let regions = rows(&r["regions"]);
	c.parts(
		tr("Selection"),
		rows(&r["selected"]).iter().take(5).filter_map(|v| {
			let n = usize::try_from(v.as_u64()?).ok()?;
			let span = listen::range(regions.get(n.checked_sub(1)?)?)?;
			Some(format!("#{n} · {span}"))
		}),
	);
}

fn stress(c: &mut Card, a: &Value, r: &Value) {
	metric(c, tr("Notes"), &r["note_count"], "");
	if let Some(items) = r["syllables"].as_array() {
		let accents = items.iter().filter(|s| s["stressed"] == true).count();
		c.stat(tr("Accents"), format!("{accents} / {}", items.len()));
	}
	if r["applied"] == true {
		metric(c, tr("AI changed"), &r["changed"], "");
	} else if a["apply"] == true {
		metric(c, tr("Changes"), &r["changed"], "");
	} else {
		metric(c, tr("Preview"), &r["proposed_changes"], "");
	}
	if let Some(n) = count(r, "linked_clip_ids").filter(|&n| n > 0) {
		c.field(tr("Linked"), n);
	}
	if let Some(strength) = a["strength"].as_f64() {
		c.field(tr("Strength"), format!("{}%", num(100.0 * strength)));
	}
	c.parts(
		tr("Velocity"),
		rows(&r["syllables"])
			.iter()
			.filter_map(|s| {
				let beat = num(s["beat"].as_f64()?);
				let before = num(100.0 * s["velocity_before"].as_f64()?);
				let after = num(100.0 * s["velocity_after"].as_f64()?);
				let emphasis = if s["focus"] == true { " · ★" } else { "" };
				Some(format!(
					"{} {beat} · {before}% → {after}%{emphasis}",
					tr("Beat")
				))
			})
			.take(4),
	);
}

fn harmony(c: &mut Card, a: &Value, r: &Value) {
	let key = r
		.get("key")
		.unwrap_or(&a["key"])
		.as_str()
		.filter(|s| s.len() <= 32)
		.and_then(|s| Scale::parse(s).ok().map(|key| (s, key)));
	if let Some((name, _)) = key {
		let suffix = if r["key_source"] == "inferred" {
			tr(" est.")
		} else {
			""
		};
		c.stat(tr("Key"), format!("{name}{suffix}"));
	}
	metric(c, tr("Notes"), &r["note_count"], "");
	if let Some(n) = count(r, "segments") {
		c.stat(tr("Sections"), n);
	}
	range(c, a, r);
	c.number(
		tr("Grid"),
		r.get("window_beats").unwrap_or(&a["window_beats"]),
		tr(" beats"),
	);
	let mut chords = Vec::new();
	for s in rows(&r["segments"]).iter().take(10) {
		let Some(beat) = s["start_beat"].as_f64() else {
			continue;
		};
		let mut label = format!("{} · ", num(beat));
		if let Some(chord) = s["chord"]
			.as_str()
			.filter(|v| v.len() <= 20 && Chord::parse(v).is_ok())
		{
			label.push_str(chord);
			if let Some((_, scale)) = &key
				&& let Some(roman) = s["roman"].as_str().filter(|v| v.len() <= 20)
				&& parse_roman(roman, scale).is_ok()
			{
				label.push_str(&format!(" ({roman})"));
			}
			if s["ambiguous"] == true {
				label.push_str(" ?");
			}
		} else {
			label.push('?');
		}
		chords.push(label);
	}
	c.chips(&chords);
}

fn print_mix(c: &mut Card, a: &Value, r: &Value) {
	metric(c, tr("Length"), &r["length_beats"], tr(" beats"));
	let rate = r.get("sample_rate").unwrap_or(&a["sample_rate"]);
	if let Some(hz) = rate.as_f64().filter(|&n| n > 0.0) {
		if let Some(frames) = r["frames"].as_u64() {
			c.stat(tr("Duration"), format!("{} s", num(frames as f64 / hz)));
		}
		c.stat(tr("Sample rate"), format!("{} kHz", num(hz / 1000.0)));
	}
	range(c, a, r);
	c.number(tr("Start"), &r["start_beat"], tr(" beats"));
	c.toggle(tr("Mute"), &r["muted"]);
}

fn album(c: &mut Card, a: &Value, r: &Value) {
	if let Some(n) = count(r, "tracks").or_else(|| count(a, "paths")) {
		c.stat(tr("Tracks"), n);
	}
	// Compact results may omit the nested gain plan but retain the meter floor.
	if r["shared"]["below_gate"] == true
		|| r["album_lufs"]
			.as_f64()
			.is_some_and(|n| n <= f64::from(cadenza_analysis::FLOOR_DB))
	{
		c.stat(tr("Loudness"), format!("< {}", tr("Gate")));
	} else {
		metric(c, tr("Loudness"), &r["album_lufs"], " LUFS");
	}
	metric(c, tr("True peak"), &r["max_track_true_peak_db"], " dBTP");
	c.number(
		tr("Target"),
		r.get("target_lufs").unwrap_or(&a["target_lufs"]),
		" LUFS",
	);
	c.number(
		tr("True-peak ceiling"),
		r.get("true_peak_db").unwrap_or(&a["true_peak_db"]),
		" dBTP",
	);
	let album_gain = format!("{} · {}", tr("Album"), tr("Gain"));
	c.number(&album_gain, &r["shared"]["gain_db"], " dB");
	let track_gain = format!("{} · {}", tr("Tracks"), tr("Gain"));
	c.parts(
		&track_gain,
		rows(&r["tracks"]).iter().take(5).filter_map(|t| {
			let gain = t["independent"]["gain_db"].as_f64()?;
			Some(format!("#{} · {} dB", t["number"].as_u64()?, num(gain)))
		}),
	);
	if let Some(n) = count(r, "outputs").filter(|&n| n > 0) {
		c.field(tr("Files"), n);
		match r["output_mode"].as_str() {
			Some("shared") => c.field(tr("Normalize"), tr("Album")),
			Some("independent") => c.field(tr("Normalize"), tr("Tracks")),
			_ => {}
		}
	}
}

fn codec(c: &mut Card, a: &Value, r: &Value) {
	metric(
		c,
		tr("Rate"),
		r.get("bitrate_kbps").unwrap_or(&a["bitrate_kbps"]),
		" kbps",
	);
	c.number(tr("Reference"), &r["reference"]["true_peak_db"], " dBTP");
	for preview in rows(&r["previews"]).iter().take(2) {
		let codec = match preview["codec"].as_str() {
			Some("aac") => "AAC",
			Some("vorbis") => "Vorbis",
			_ => continue,
		};
		let decoded = &preview["decoded"];
		metric(c, codec, &decoded["true_peak_db"], " dBTP");
		let mut changes = Vec::new();
		for (key, unit) in [("true_peak_db", "dB"), ("lufs_integrated", "LU")] {
			if let Some(n) = preview["delta"][key].as_f64() {
				changes.push(format!("Δ {} {unit}", signed(n)));
			}
		}
		if let Some(n) = decoded["clipped_samples"].as_u64().filter(|&n| n > 0) {
			let samples = trf("{b} samples", &[("b", &n)]);
			changes.push(format!("{samples} ≥ 0 dBFS"));
		}
		c.parts(codec, changes);
	}
	if let Some(n) = count(r, "outputs").filter(|&n| n > 0) {
		c.field(tr("Files"), n);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ui::chat::{ChatDisplay, details::Call};
	use egui::cache::ComputerMut;
	use serde_json::json;

	fn report(name: &str, a: Value, r: Value) -> Card {
		let mut c = Card::default();
		assert!(c.fill(name, &a, &r), "{name}");
		assert!(!format!("{c:?}").contains("private"), "{c:?}");
		c
	}

	fn field<'a>(c: &'a Card, label: &str) -> &'a [String] {
		c.fields
			.iter()
			.find(|(k, _)| k == label)
			.map_or(&[], |(_, v)| v.as_slice())
	}

	#[test]
	fn missing_results_never_claim_measurements_or_edits() {
		let a = json!({
			"apply":true, "clip_id":"private", "track_id":"private", "path":"/private/track.wav",
			"word":"/private", "text":"private", "key":"private", "preview_id":"private"
		});
		for tool in [
			"analyze_alignment",
			"analyze_distortion",
			"locate_peaks",
			"review_production",
			"locate_words",
			"edit_breaths",
			"map_stress",
			"analyze_harmony",
			"print_mix",
			"analyze_album",
			"preview_codec",
		] {
			let c = report(tool, a.clone(), Value::Null);
			assert!(
				c.stats.is_empty() && c.fields.is_empty() && c.tags.is_empty(),
				"{tool} {c:?}"
			);
		}
	}

	#[test]
	fn alignment_keeps_offset_sign_and_abstains_without_a_phase_claim() {
		let args = json!({"track_id":"private", "start_beat":4, "end_beat":8});
		let c = report(
			"analyze_alignment",
			args.clone(),
			json!({
				"status":"matched", "basis":"side", "lag_ms":1.5, "lag_samples":72,
				"inverted":true, "correlation":-0.91, "warnings":["private"]
			}),
		);
		assert_eq!(
			c.stats,
			[
				("Offset".into(), "+1.5 ms".into()),
				("Phase".into(), "Ø".into()),
				("ρ".into(), "-0.91".into()),
			]
		);
		assert_eq!(field(&c, "Offset"), ["72 samples"]);
		assert_eq!(field(&c, "Channel"), ["Side"]);
		assert_eq!(field(&c, "Range"), ["4–8 beats"]);
		assert_eq!(field(&c, "Warnings"), ["1"]);
		let c = report(
			"analyze_alignment",
			args,
			json!({
				"status":"abstained", "reason":"private", "correlation":0, "lag_samples":null
			}),
		);
		assert_eq!(c.stats, [("Result".into(), "No matches".into())]);
		assert!(field(&c, "Offset").is_empty());
	}

	#[test]
	fn distortion_separates_inputs_from_measured_lines_and_baseline_changes() {
		let c = report(
			"analyze_distortion",
			json!({"baseline_track_id":"private"}),
			json!({
				"tones_hz":[400,650], "unresolved":1, "products":[
					{"kind":"intermodulation", "frequency_hz":250, "order":2, "level_dbfs":-35, "delta_db":8},
					{"kind":"harmonic", "frequency_hz":800, "order":2, "level_dbfs":-48, "ambiguous":true}
				]
			}),
		);
		assert_eq!(field(&c, "Input"), ["400 Hz", "650 Hz"]);
		assert_eq!(field(&c, "250 Hz"), ["-35 dBFS", "Δ +8 dB", "IM2"]);
		assert_eq!(field(&c, "800 Hz"), ["-48 dBFS", "?"]);
		assert_eq!(
			c.stats,
			[
				("Detected".into(), "2".into()),
				("Issues".into(), "1".into())
			]
		);
	}

	#[test]
	fn strongest_sample_is_not_necessarily_first_or_the_interpolated_maximum() {
		let c = report(
			"locate_peaks",
			Value::Null,
			json!({
				"events":[
					{"time_seconds":1.25, "peak_dbfs":-4, "contributions":[{"name":"private"}]},
					{"time_seconds":5, "peak_dbfs":-0.2}
				],
				"strongest_intersample":{"time_seconds":3.55, "dbtp":0.3}
			}),
		);
		assert_eq!(
			c.stats,
			[
				("Events".into(), "2".into()),
				("Peak".into(), "-0.2 dBFS".into()),
				("True peak est.".into(), "0.3 dBTP".into())
			]
		);
		assert_eq!(
			field(&c, "Position"),
			["5 s · -0.2 dBFS", "1.25 s · -4 dBFS"]
		);
		assert_eq!(field(&c, "True peak est."), ["3.55 s"]);
		let compact = report(
			"locate_peaks",
			Value::Null,
			json!({"truncated":true,"events_count":23}),
		);
		assert_eq!(compact.stats, [("Events".into(), "23".into())]);
		assert!(compact.fields.is_empty());
	}

	#[test]
	fn production_review_distinguishes_the_master_from_flagged_passages() {
		let c = report(
			"review_production",
			json!({"start_beat":0, "end_beat":32}),
			json!({
				"start_beat":4, "end_beat":20, "frames":384000, "sample_rate":48000,
				"master":{"lufs_integrated":-15.5, "true_peak_db":-1.1},
				"sections":[
					{"name":"private", "start_beat":4, "end_beat":12, "lufs":-18},
					{"name":"private", "start_beat":12, "end_beat":20, "lufs":-14.2}
				],
				"translation":{"broadband_mono_loss_db":0.1, "bass_mono_loss_db":2,
					"bass_correlation":-0.25, "phone_loss_db":4.5},
				"checks":[
					{"kind":"bass_mono_loss_db", "start_beat":12, "end_beat":20, "value":4.2,
						"suggestion":"private"},
					{"kind":"private", "value":123}
				],
				"arrangement":{"truncated":true, "tracks_analyzed":1, "notes_analyzed":22,
					"findings":[{"kind":"exact_phrase_repeat", "track_id":"private"}]},
				"warnings":["private"]
			}),
		);
		assert_eq!(
			c.stats,
			[
				("Loudness".into(), "-15.5 LUFS".into()),
				("True peak".into(), "-1.1 dBTP".into()),
				("Sections".into(), "2".into())
			]
		);
		assert_eq!(field(&c, "Range"), ["4–20 beats"]);
		assert_eq!(field(&c, "Duration"), ["8 s"]);
		assert_eq!(
			field(&c, "Section loudness"),
			["4–12 beats · -18 LUFS", "12–20 beats · -14.2 LUFS"]
		);
		assert_eq!(field(&c, "Checks"), ["2"]);
		assert_eq!(field(&c, "Mono loss"), ["0.1 dB"]);
		assert_eq!(
			field(&c, "Bass loss in mono"),
			["Master · 2 dB", "12–20 beats · 4.2 dB"]
		);
		assert_eq!(field(&c, "Bass correlation"), ["-0.25"]);
		assert_eq!(field(&c, "Phone simulation loss"), ["4.5 dB"]);
		assert_eq!(
			field(&c, "MIDI analyzed"),
			["1 track", "22 notes", "Partial results"]
		);
		assert_eq!(field(&c, "MIDI findings"), ["1"]);
		assert_eq!(field(&c, "Warnings"), ["1"]);
	}

	#[test]
	fn production_review_omits_unavailable_measurements_and_keeps_compact_counts() {
		let silent = report(
			"review_production",
			Value::Null,
			json!({
				"master":{"lufs_integrated":null, "true_peak_db":null},
				"sample_rate":0, "frames":0, "sections":[{"lufs":null},{"lufs":null}],
				"translation":{"broadband_mono_loss_db":null,"bass_correlation":null},
				"checks":[],
			}),
		);
		assert_eq!(silent.stats, [("Sections".into(), "2".into())]);
		assert_eq!(silent.fields, [("Checks".into(), vec!["0".into()])]);

		let compact = report(
			"review_production",
			Value::Null,
			json!({
				"truncated":true, "checks_count":3, "sections_count":16,
				"translation":{"bass_mono_loss_db":0},
				"arrangement":{"truncated":true, "tracks_analyzed":12,
					"notes_analyzed":128, "findings_count":5}
			}),
		);
		assert_eq!(compact.stats, [("Sections".into(), "16".into())]);
		assert_eq!(field(&compact, "Checks"), ["3"]);
		assert!(field(&compact, "Section loudness").is_empty());
		assert_eq!(field(&compact, "Bass loss in mono"), ["0 dB"]);
		assert_eq!(field(&compact, "MIDI findings"), ["5"]);
	}

	#[test]
	fn production_review_fits_the_drawer_and_keeps_raw_details_collapsed() {
		use egui_kittest::{Harness, kittest::Queryable};
		let result = json!({
			"start_beat":0, "end_beat":24,
			"master":{"lufs_integrated":-14.2, "true_peak_db":-0.8},
			"sections":(0..6).map(|i|json!({
				"start_beat":i*4, "end_beat":(i+1)*4, "lufs":-20+i
			})).collect::<Vec<_>>(),
			"checks":[], "arrangement":{"notes_analyzed":1, "tracks_analyzed":1,
				"findings":[], "truncated":false}, "interpretation":"private"
		})
		.to_string();
		let mut h = Harness::builder()
			.with_size(egui::vec2(320., 600.))
			.build_ui(|ui| {
				if crate::theme::needs_apply(ui.ctx()) {
					crate::theme::apply(ui.ctx());
					ui.ctx().request_discard("fonts");
					return;
				}
				Call {
					name: "review_production",
					args: "{}",
					targets: &[],
					ok: Some(true),
					summary: "",
					result: Some(&result),
				}
				.show(ui, None);
			});
		h.run_steps(3);
		for text in [
			"0–24 beats",
			"-14.2 LUFS",
			"0–4 beats · -20 LUFS",
			"…",
			"1 note",
			"Technical details",
		] {
			let rect = h.get_by_label(text).rect();
			assert!(
				rect.right() <= 320. && rect.bottom() <= 600.,
				"{text}: {rect:?}"
			);
		}
		assert!(h.query_by_label_contains("private").is_none());
		assert!(h.query_by_label("Partial results").is_none());
	}

	#[test]
	fn word_locations_preserve_take_order_without_transcripts() {
		let c = report(
			"locate_words",
			json!({"transcripts":[{"words":[{"word":"private"}]}]}),
			json!({"word":"sky", "occurrence":2, "matches":[
				{"status":"missing", "clip_id":"private"},
				{"status":"located", "start_beat":4, "end_beat":4.5},
				{"status":"uncertain", "start_beat":5, "end_beat":6}
			]}),
		);
		assert_eq!(field(&c, "Search"), ["sky · #2"]);
		assert_eq!(
			field(&c, "Position"),
			["#2 · 4–4.5 beats", "#3 · 5–6 beats ?"]
		);
		assert_eq!(
			c.stats,
			[
				("Matches".into(), "1".into()),
				("Issues".into(), "1".into()),
				("Missing".into(), "1".into())
			]
		);
		let compact = report(
			"locate_words",
			json!({"word":"/private/path"}),
			json!({"truncated":true,"matches_count":7}),
		);
		assert_eq!(field(&compact, "Clips"), ["7"]);
		assert!(compact.stats.is_empty());
	}

	#[test]
	fn breaths_preview_selected_regions_and_report_only_confirmed_edits() {
		let mut r = json!({
			"preview_id":"private","applied":false,"applied_count":0,"selected":[2],"reduction_db":7,
			"regions":[{"start_beat":0,"end_beat":1},{"start_beat":8.5,"end_beat":9}]
		});
		let c = report("edit_breaths", json!({}), r.clone());
		assert_eq!(field(&c, "Selection"), ["#2 · 8.5–9 beats"]);
		assert_eq!(
			c.stats,
			[
				("Gain reduction".into(), "7 dB".into()),
				("Detected".into(), "2".into()),
				("Preview".into(), "1".into())
			]
		);
		r["applied"] = json!(true);
		r["applied_count"] = json!(1);
		let c = report("edit_breaths", json!({"apply":true}), r);
		assert_eq!(c.stats[2], ("AI changed".into(), "1".into()));
		let c = report(
			"edit_breaths",
			json!({"apply":true}),
			json!({"applied":false,"applied_count":0}),
		);
		assert_eq!(c.stats, [("Changes".into(), "0".into())]);
	}

	#[test]
	fn stress_shows_velocity_proposal_and_linked_copies_without_lyrics() {
		let mut r = json!({
			"applied":false,"changed":0,"proposed_changes":2,"note_count":2,"linked_clip_ids":["private"],
			"syllables":[
				{"beat":0,"velocity_before":0.5,"velocity_after":0.6,"stressed":true,"text":"private"},
				{"beat":1,"velocity_before":0.8,"velocity_after":0.72,"stressed":false}
			]
		});
		let c = report(
			"map_stress",
			json!({"strength":0.2,"text":"private"}),
			r.clone(),
		);
		assert_eq!(
			c.stats,
			[
				("Notes".into(), "2".into()),
				("Accents".into(), "1 / 2".into()),
				("Preview".into(), "2".into())
			]
		);
		assert_eq!(field(&c, "Linked"), ["1"]);
		assert_eq!(field(&c, "Strength"), ["20%"]);
		assert_eq!(
			field(&c, "Velocity"),
			["Beat 0 · 50% → 60%", "Beat 1 · 80% → 72%"]
		);
		r["applied"] = json!(true);
		r["changed"] = json!(2);
		let c = report("map_stress", json!({"apply":true}), r);
		assert_eq!(c.stats[2], ("AI changed".into(), "2".into()));
	}

	#[test]
	fn harmony_marks_estimates_ambiguous_chords_and_gaps() {
		let c = report(
			"analyze_harmony",
			json!({"key":"auto"}),
			json!({
				"key":"C major","key_source":"inferred","note_count":9,"window_beats":2,
				"segments":[{"start_beat":2,"chord":"Dm","roman":"ii"},
					{"start_beat":4,"chord":"G7","roman":"V7","ambiguous":true},
					{"start_beat":6}, {"start_beat":8,"chord":"/private"}]
			}),
		);
		assert_eq!(c.stats[0], ("Key".into(), "C major est.".into()));
		assert_eq!(field(&c, "Grid"), ["2 beats"]);
		assert_eq!(c.tags, ["2 · Dm (ii)", "4 · G7 (V7) ?", "6 · ?", "8 · ?"]);
	}

	#[test]
	fn print_uses_captured_rate_and_duration_and_ignores_failed_results() {
		let args = json!({"start_bar":2,"end_bar":3,"output_dir":"/private"}).to_string();
		let result = json!({"sample_rate":48000,"frames":180000,"start_beat":4,"length_beats":8,
			"track_id":"private","path":"/private/mix.wav","muted":true})
		.to_string();
		let call = Call {
			name: "print_mix",
			args: &args,
			summary: "",
			targets: &[],
			ok: Some(true),
			result: Some(&result),
		};
		let card = |call: Call<'_>| ChatDisplay.compute((call, crate::i18n::current(), None));
		let c = card(call);
		assert_eq!(
			c.stats,
			[
				("Length".into(), "8 beats".into()),
				("Duration".into(), "3.75 s".into()),
				("Sample rate".into(), "48 kHz".into())
			]
		);
		assert_eq!(field(&c, "Bars"), ["2–3"]);
		assert_eq!(field(&c, "Mute"), ["On"]);
		assert!(!format!("{c:?}").contains("private"));
		for ok in [None, Some(false)] {
			let c = card(Call { ok, ..call });
			assert!(c.stats.is_empty());
			assert_eq!(c.fields, [("Bars".into(), vec!["2–3".into()])]);
		}
	}

	#[test]
	fn album_distinguishes_gain_plans_from_exported_files() {
		let mut r = json!({"album_lufs":-18,"max_track_true_peak_db":-2,
			"shared":{"gain_db":1},"output_mode":"independent","outputs":[],
			"tracks":[{"number":1,"path":"/private/a","independent":{"gain_db":0.5}},
				{"number":2,"path":"/private/b","independent":{"gain_db":-1}}]});
		let c = report("analyze_album", Value::Null, r.clone());
		assert_eq!(field(&c, "Album · Gain"), ["1 dB"]);
		assert_eq!(field(&c, "Tracks · Gain"), ["#1 · 0.5 dB", "#2 · -1 dB"]);
		assert!(field(&c, "Normalize").is_empty());
		r["outputs"] = json!(["/private/a", "/private/b"]);
		for (mode, label) in [("independent", "Tracks"), ("shared", "Album")] {
			r["output_mode"] = json!(mode);
			let c = report("analyze_album", Value::Null, r.clone());
			assert_eq!(field(&c, "Normalize"), [label]);
			assert_eq!(field(&c, "Files"), ["2"]);
		}
		let quiet = report(
			"analyze_album",
			Value::Null,
			json!({
				"truncated":true,"tracks_count":30,"album_lufs":-144
			}),
		);
		assert_eq!(
			quiet.stats,
			[
				("Tracks".into(), "30".into()),
				("Loudness".into(), "< Gate".into())
			]
		);
	}

	#[test]
	fn codec_shows_decoded_peaks_and_signed_changes_relative_to_reference() {
		let c = report(
			"preview_codec",
			json!({"path":"/private"}),
			json!({
				"bitrate_kbps":160,"source":{"true_peak_db":-2},"reference":{"true_peak_db":-1},
				"previews":[
					{"codec":"aac","decoded":{"true_peak_db":0.1,"clipped_samples":3},
						"delta":{"true_peak_db":1.1,"lufs_integrated":-0.2},"decoded_file":"private"},
					{"codec":"vorbis","decoded":{"true_peak_db":-0.8},"delta":{"true_peak_db":0.2,"lufs_integrated":null}}
				]
			}),
		);
		assert_eq!(
			c.stats,
			[
				("Rate".into(), "160 kbps".into()),
				("AAC".into(), "0.1 dBTP".into()),
				("Vorbis".into(), "-0.8 dBTP".into())
			]
		);
		assert_eq!(field(&c, "Reference"), ["-1 dBTP"]);
		assert_eq!(
			field(&c, "AAC"),
			["Δ +1.1 dB", "Δ -0.2 LU", "3 samples ≥ 0 dBFS"]
		);
		assert_eq!(field(&c, "Vorbis"), ["Δ +0.2 dB"]);
	}
}
