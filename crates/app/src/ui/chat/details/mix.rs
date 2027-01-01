//! Musical details for the style library, offline export and mix assistant tools.

use cadenza_analysis::match_eq::{MatchBand, response_db};
use cadenza_analysis::spectrum::{OCTAVE_HZ, THIRD_OCTAVE_HZ};
use cadenza_library::lanes::{Step, drum_note, parse_steps};
use serde::Deserialize;
use serde_json::Value;

use super::{Card, num};
use crate::i18n::{decimal, tr, tr_str};
use crate::state::export::human_bytes;
use crate::ui::widgets::format_pan;

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"library_search" => library_search(c, a, r),
		"library_get" => library_get(c, a, r),
		"apply_pattern" => pattern(c, a, r),
		"apply_form" => {
			metric(c, tr("Tempo"), &a["tempo"], " BPM");
			let start = r["sections"][0].get("start_bar").unwrap_or(&a["start_bar"]);
			c.number(tr("from bar"), start, "");
			sections(c, r);
		}
		// The track name is supplied by the common header. This tool returns ().
		"unfreeze_track" => {}
		"render" => render(c, a, r),
		"export_stems" => stems(c, a, r),
		"analyze_mix" => {
			analysis(c, a, r, &r["master"]);
			series(c, &r["master"]["octaves_db"], OCTAVE_HZ.len());
			if let Some(n) = count(r, "tracks") {
				c.field(tr("Tracks"), n);
			}
			c.number(tr("Duration"), &r["duration_seconds"], " s");
		}
		"analyze_track" => {
			if !a["track_id"].is_string() {
				c.text(tr("Track"), &r["name"]);
			}
			analysis(c, a, r, r);
			series(c, &r["third_octave_db"], THIRD_OCTAVE_HZ.len());
			role(c, &r["role"]);
			c.number(tr("Volume"), &r["fader_db"], " dB");
			c.number(tr("High-pass"), &r["high_pass_hz"], " Hz");
		}
		"compare_to_reference" => compare(c, a, r),
		"match_eq" => match_eq(c, a, r),
		"mix_targets" => {
			targets(c, a, r, true);
			if let Some(n) = count(r, "tracks") {
				c.stat(tr("Tracks"), n);
			}
			if let Some(notes) = description(&r["notes"]) {
				c.field(tr("Notes"), notes);
			}
		}
		"apply_mix_moves" => mix_moves(c, a, r),
		_ => return false,
	}
	if let Some(n) = count(r, "warnings").filter(|&n| n > 0) {
		c.field(tr("Warnings"), n);
	}
	true
}

fn array(v: &Value) -> &[Value] {
	v.as_array().map_or(&[], Vec::as_slice)
}

/// Large reports retain the exact counts even when the arrays are omitted.
fn count(r: &Value, key: &str) -> Option<u64> {
	if r["truncated"] == true {
		r[format!("{key}_count")].as_u64()
	} else {
		r[key].as_array().map(|v| v.len() as u64)
	}
}

fn metric(c: &mut Card, label: &str, v: &Value, unit: &str) {
	if let Some(n) = v.as_f64() {
		c.stat(label, format!("{}{unit}", num(n)));
	}
}

fn signed(n: f64) -> String {
	let sign = if n > 0.0 { "+" } else { "" };
	format!("{sign}{}", num(n))
}

fn range(c: &mut Card, a: &Value) {
	for (label, start, end) in [
		(tr("Bars"), &a["start_bar"], &a["end_bar"]),
		(tr("Beat"), &a["start_beat"], &a["end_beat"]),
	] {
		let value = match (start.as_f64(), end.as_f64()) {
			(Some(first), Some(last)) => format!("{}–{}", num(first), num(last)),
			(Some(first), None) => format!("{}–…", num(first)),
			(None, Some(last)) => format!("…–{}", num(last)),
			_ => continue,
		};
		c.field(label, value);
	}
}

fn role(c: &mut Card, v: &Value) {
	if let Some(role) = v.as_str() {
		c.field(tr("Role"), tr_str(role));
	}
}

fn kind(v: &Value) -> Option<&'static str> {
	Some(match v.as_str()? {
		"style" => tr("Style"),
		"form" => tr("song form"),
		"pattern" => tr("Pattern"),
		"progression" => tr("Chords"),
		"groove" => tr("Groove"),
		_ => return None,
	})
}

/// Pack authors may embed paths or item references in otherwise readable prose.
fn description(v: &Value) -> Option<&str> {
	let text = v.as_str()?;
	// Keep musical fractions (4/4, 1/16) in descriptions and facts.
	let readable = |s: &str| {
		s.split_whitespace().all(|word| {
			!word.contains('/')
				|| word.split_once('/').is_some_and(|(a, b)| {
					!b.contains('/')
						&& a.ends_with(|c: char| c.is_ascii_digit())
						&& b.starts_with(|c: char| c.is_ascii_digit())
				})
		})
	};
	if readable(text) {
		Some(text)
	} else {
		text.split_once(": ")
			.map(|(title, _)| title)
			.filter(|title| readable(title))
	}
}

fn library_search(c: &mut Card, a: &Value, r: &Value) {
	if let Some(total) = r["total"].as_u64().or_else(|| count(r, "cards")) {
		c.stat(tr("Matches"), total);
	}
	metric(c, tr("Energy"), &a["energy"], "");
	if let Some(query) = description(&a["query"]) {
		c.field(tr("Search"), query.replace('_', " "));
	}
	if let Some(label) = kind(&a["kind"]) {
		c.field(tr("Kind"), label);
	}
	c.text(tr("Genre"), &a["genre"]);
	role(c, &a["role"]);
	c.text(tr("Section"), &a["section"]);
	c.text(tr("Family"), &a["family"]);
	// Search cards contain a short description but no display name.
	for card in array(&r["cards"]).iter().take(2) {
		if let Some(summary) = description(&card["summary"]).or_else(|| description(&card["facts"]))
		{
			c.field(kind(&card["kind"]).unwrap_or(tr("Library")), summary);
		}
	}
}

fn library_get(c: &mut Card, a: &Value, r: &Value) {
	let items = array(&r["items"]);
	if items.len() != 1
		&& let Some(n) = count(r, "items").or_else(|| count(a, "ids"))
	{
		c.stat(tr("Entries"), n);
	}
	for item in items.iter().take(5) {
		c.text(kind(&item["kind"]).unwrap_or(tr("Library")), &item["name"]);
	}
	if let [item] = items {
		match item["kind"].as_str() {
			Some("form") => sections(c, item),
			Some("pattern") => {
				role(c, &item["role"]);
				metric(c, tr("Bars"), &item["bars"], "");
				metric(c, tr("Energy"), &item["energy"], "");
				drum_grid(c, &item["lanes"]);
			}
			Some("progression") => {
				c.text(tr("Mode"), &item["mode"]);
				c.number(tr("Beats per chord"), &item["beats_per_chord"], "");
				chords(c, &item["numerals"]);
			}
			Some("groove") => {
				c.number(tr("Steps per beat"), &item["steps_per_beat"], "");
				series(c, &item["timing"], 64);
			}
			Some("style") => {
				metric(c, tr("Tempo"), &item["tempo"]["typical"], " BPM");
				c.text(tr("Feel"), &item["feel"]);
			}
			_ => {}
		}
	}
}

/// Show the stored step grid for drum patterns. Relative pitches in other
/// patterns need a key or chords that the library entry does not supply.
fn drum_grid(c: &mut Card, lanes: &Value) {
	let Some(lanes) = lanes.as_object().filter(|lanes| lanes.len() <= 24) else {
		return;
	};
	let mut notes = Vec::new();
	'grid: for (lane, line) in lanes {
		let Some(pitch) = drum_note(lane) else { return };
		let Some(steps) = line.as_str().and_then(|s| parse_steps(s).ok()) else {
			return;
		};
		for (start, step) in steps.iter().enumerate() {
			if let Step::Hit(velocity) = step {
				let ties = steps[start + 1..]
					.iter()
					.take_while(|&&s| s == Step::Tie)
					.count();
				notes.push(serde_json::json!({
					"pitch": pitch, "start": start, "length": 1 + ties, "velocity": velocity
				}));
				if notes.len() == 512 {
					break 'grid;
				}
			}
		}
	}
	c.notes(&Value::Array(notes));
}

fn chords(c: &mut Card, v: &Value) {
	let Some(text) = v.as_str() else { return };
	if cadenza_library::validate::is_item_id(text.trim()) {
		return;
	}
	// A progression may also be a library ID. Accept only chord symbols or numerals.
	let tokens: Vec<_> = text
		.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '-' | '|'))
		.filter(|s| !s.is_empty())
		.take(12)
		.collect();
	if tokens.iter().all(|s| {
		s.len() <= 24 && (cadenza_library::is_roman(s) || cadenza_theory::Chord::parse(s).is_ok())
	}) {
		let tokens: Vec<_> = tokens.into_iter().map(str::to_owned).collect();
		c.chips(&tokens);
	}
}

fn pattern(c: &mut Card, a: &Value, r: &Value) {
	// The server prefixes its summary with "pattern name [library id]: …".
	if let Some((name, _)) = r["summary"].as_str().and_then(|s| s.split_once(" [")) {
		c.field(tr("Pattern"), name);
	}
	metric(c, tr("Beat"), &a["start_beat"], "");
	if a["bars"].is_number() {
		metric(c, tr("Bars"), &a["bars"], "");
	} else {
		metric(c, tr("Length"), &r["length_beats"], tr(" beats"));
	}
	c.text(tr("Key"), &a["key"]);
	chords(c, &a["chords"]);
	c.number(tr("Beats per chord"), &a["beats_per_chord"], "");
	c.number(tr("Octave"), &a["octave"], "");
	c.number(tr("Velocity"), &a["velocity"], "×");
}

/// Form sections carry energy and duration. Place each change at its real bar.
fn sections(c: &mut Card, r: &Value) {
	if let Some(n) = count(r, "sections") {
		c.stat(tr("Sections"), n);
	}
	let sections = array(&r["sections"]);
	if sections.is_empty() || sections.len() > 32 {
		c.number(tr("End"), &r["end_beat"], tr(" beats"));
		return;
	}
	let mut bars = 0_u64;
	let mut energy = Vec::new();
	let mut names = Vec::new();
	for section in sections {
		let Some(length) = section["bars"].as_u64().filter(|n| (1..=64).contains(n)) else {
			return;
		};
		if let Some(level) = section["energy"].as_u64().filter(|n| (1..=5).contains(n)) {
			energy.push((bars as f32, level as f32));
			energy.push(((bars + length) as f32, level as f32));
		}
		bars += length;
		if names.len() < 12
			&& let Some(name) = section["name"].as_str()
		{
			names.push(name.to_owned());
		}
	}
	c.stat(tr("Bars"), bars);
	c.chips(&names);
	if energy.len() == 2 * sections.len() {
		c.curve(&energy);
	}
}

fn render(c: &mut Card, a: &Value, r: &Value) {
	// The master is measured before normalization. Show the written file's levels.
	levels(c, &r["file"]);
	metric(c, tr("Duration"), &r["duration_seconds"], " s");
	let path = if r["path"].is_string() {
		&r["path"]
	} else {
		&a["path"]
	};
	c.file(tr("File"), path);
	export_settings(c, a, r, path);
	if r["gain_db"].as_f64().is_some_and(|db| db != 0.0) {
		c.number(tr("Gain"), &r["gain_db"], " dB");
	}
}

fn stems(c: &mut Card, a: &Value, r: &Value) {
	let files = array(&r["files"]);
	if let Some(n) = count(r, "files") {
		c.stat(tr("Files"), n);
	} else if a["stems"] == "selected"
		&& let Some(n) = count(a, "track_ids")
	{
		c.stat(tr("Tracks"), n);
	}
	let first = &r["files"][0];
	metric(c, tr("Duration"), &first["duration_seconds"], " s");
	if let Some(bytes) = r["total_bytes"].as_u64() {
		c.stat(tr("Size"), decimal(human_bytes(bytes)));
	}
	if a["name"].is_string() {
		c.text(tr("Name"), &a["name"]);
	} else {
		c.file(tr("Folder"), &a["folder"]);
	}
	match a["stems"].as_str() {
		Some("tracks") => c.field(tr("Stems"), tr("Every track")),
		Some("buses") => c.field(tr("Stems"), tr("Buses + direct tracks")),
		Some("selected") => c.field(tr("Stems"), tr("Chosen tracks")),
		_ => {}
	}
	export_settings(c, a, first, &first["path"]);
	c.toggle(tr("Mixdown"), &a["include_mixdown"]);
	c.toggle(tr("Pre-fader"), &a["pre_fader"]);
	c.toggle(tr("Master"), &a["through_master"]);
	let names: Vec<_> = files
		.iter()
		.take(6)
		.filter_map(|file| file["name"].as_str().map(str::to_owned))
		.collect();
	c.chips(&names);
}

fn export_settings(c: &mut Card, a: &Value, report: &Value, path: &Value) {
	let ext = path
		.as_str()
		.and_then(|s| s.rsplit_once('.'))
		.map(|(_, ext)| ext)
		.or_else(|| a["format"].as_str());
	let mut format = Vec::new();
	if let Some(ext) = ext
		.filter(|ext| ext.len() <= 4)
		.map(str::to_ascii_uppercase)
		&& matches!(ext.as_str(), "WAV" | "FLAC" | "MP3")
	{
		let (key, unit) = if ext == "MP3" {
			("mp3_bitrate_kbps", "kbps")
		} else {
			("bit_depth", "bit")
		};
		format.push(ext);
		if let Some(n) = a[key].as_u64() {
			format.push(format!("{n} {unit}"));
		}
	}
	if let Some(rate) = a["output_sample_rate"]
		.as_f64()
		.or_else(|| report["sample_rate"].as_f64())
		.or_else(|| a["sample_rate"].as_f64())
	{
		format.push(format!("{} kHz", num(rate / 1000.0)));
	}
	c.parts(tr("Format"), format);
	range(c, a);
	let normalize = &a["normalize"];
	let (mode, target, unit) = match normalize["mode"].as_str() {
		Some("off") => (tr("Off"), &Value::Null, ""),
		Some("loudness") => (tr("Loudness"), &normalize["lufs"], " LUFS"),
		Some("peak") => (tr("Peak"), &normalize["peak_db"], " dBFS"),
		_ => return,
	};
	if let Some(target) = target.as_f64() {
		c.parts(
			tr("Normalize"),
			[mode.to_owned(), format!("{}{unit}", num(target))],
		);
	} else {
		c.field(tr("Normalize"), mode);
	}
}

fn levels(c: &mut Card, v: &Value) {
	metric(c, tr("Loudness"), &v["lufs_integrated"], " LUFS");
	metric(c, tr("True peak"), &v["true_peak_db"], " dBTP");
}

fn targets(c: &mut Card, a: &Value, r: &Value, prominent: bool) {
	for (label, resolved, requested, unit) in [
		(tr("Target"), &r["lufs"], &a["target_lufs"], " LUFS"),
		(
			if prominent {
				tr("Ceiling")
			} else {
				tr("True-peak ceiling")
			},
			&r["true_peak_db"],
			&a["true_peak_db"],
			" dBTP",
		),
	] {
		let v = if resolved.is_number() {
			resolved
		} else {
			requested
		};
		if prominent {
			metric(c, label, v, unit);
		} else {
			c.number(label, v, unit);
		}
	}
	if let Some(profile) = r["profile"]
		.as_str()
		.or_else(|| a["genre_profile"].as_str())
	{
		c.field(tr("Profile"), tr_str(profile));
	}
}

fn analysis(c: &mut Card, a: &Value, r: &Value, measured: &Value) {
	levels(c, measured);
	metric(c, tr("Width"), &measured["width_pct"], "%");
	if let Some(n) = count(r, "issues") {
		c.field(
			tr("Issues"),
			n.saturating_add(r["more_issues"].as_u64().unwrap_or(0)),
		);
	}
	targets(c, a, &r["targets"], false);
	range(c, a);
}

fn compare(c: &mut Card, a: &Value, r: &Value) {
	let comparison = &r["comparison"];
	metric(c, tr("Mix"), &r["mix"]["lufs_integrated"], " LUFS");
	metric(
		c,
		tr("Reference"),
		&r["reference"]["lufs_integrated"],
		" LUFS",
	);
	if let Some(delta) = comparison["lufs_delta"].as_f64() {
		c.stat("Δ", format!("{} LU", signed(delta)));
	}
	c.file(tr("File"), &a["file"]);
	c.number(tr("Start"), &a["reference_start_seconds"], " s");
	c.number(tr("Duration"), &a["reference_seconds"], " s");
	for (label, key) in [
		(tr("True peak"), "true_peak_delta_db"),
		(tr("Crest factor"), "crest_delta_db"),
	] {
		if let Some(db) = comparison[key].as_f64() {
			c.field(&format!("Δ {label}"), format!("{} dB", signed(db)));
		}
	}
	range(c, a);
	series(c, &comparison["octave_delta_db"], OCTAVE_HZ.len());
}

/// ISO bands are evenly spaced on the log-frequency axis. Groove offsets use steps.
fn series(c: &mut Card, v: &Value, limit: usize) {
	let points: Vec<_> = array(v)
		.iter()
		.take(limit)
		.enumerate()
		.filter_map(|(i, v)| Some((i as f32, v.as_f64()? as f32)))
		.filter(|(_, y)| y.is_finite())
		.collect();
	if points.len() >= 2 {
		c.curve(&points);
	}
}

fn match_eq(c: &mut Card, a: &Value, r: &Value) {
	metric(c, tr("Before"), &r["difference_db"], " dB");
	metric(c, tr("After"), &r["residual_db"], " dB");
	metric(c, tr("Amount"), &a["amount"], "%");
	c.file(tr("Reference"), &a["reference_file"]);
	c.toggle(tr("Preview"), &a["dry_run"]);
	range(c, a);
	let bands = array(&r["bands"]);
	if let Some(n) = count(r, "bands") {
		c.field(tr("Bands"), n);
	} else {
		c.number(tr("Max"), &a["max_gain_db"], " dB");
		c.number(tr("Bands"), &a["max_bands"], "");
	}
	if bands.is_empty() || bands.len() > 5 {
		return;
	}
	// Draw the actual combined response, including Q and shelf shapes.
	let Ok(mut bands) = bands
		.iter()
		.map(MatchBand::deserialize)
		.collect::<Result<Vec<_>, _>>()
	else {
		return;
	};
	if bands
		.iter()
		.any(|b| !b.freq_hz.is_finite() || !b.gain_db.is_finite() || !b.q.is_finite())
	{
		return;
	}
	bands.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
	let points: Vec<_> = THIRD_OCTAVE_HZ
		.iter()
		.enumerate()
		.map(|(i, &hz)| (i as f32, response_db(&bands, hz)))
		.filter(|(_, db)| db.is_finite())
		.collect();
	if points.len() >= 2 {
		c.curve(&points);
	}
	let labels: Vec<_> = bands
		.iter()
		.map(|band| {
			format!(
				"{} Hz ({} dB)",
				num(band.freq_hz.into()),
				signed(band.gain_db.into())
			)
		})
		.collect();
	c.chips(&labels);
}

fn mix_moves(c: &mut Card, a: &Value, r: &Value) {
	if let Some(n) = count(r, "applied").or_else(|| count(a, "moves")) {
		c.stat(tr("Changes"), n);
	}
	let label = if r["undo_label"].is_string() {
		&r["undo_label"]
	} else {
		&a["label"]
	};
	if label == "AI mix pass" {
		c.field(tr("Undo"), tr("AI mix pass"));
	} else {
		c.text(tr("Undo"), label);
	}
	let applied = array(&r["applied"]);
	if !applied.is_empty() {
		for (i, change) in applied.iter().take(4).filter_map(description).enumerate() {
			c.field(&(i + 1).to_string(), decimal(change.to_owned()));
		}
		return;
	}
	for change in array(&a["moves"]).iter().take(4) {
		match change["move"].as_str() {
			Some("gain") => {
				if let Some(db) = change["delta_db"].as_f64() {
					c.field(tr("Gain"), format!("{} dB", signed(db)));
				} else {
					c.number(tr("Volume"), &change["db"], " dB");
				}
			}
			Some("pan") => {
				if let Some(pan) = change["pan"].as_f64().filter(|p| (-1.0..=1.0).contains(p)) {
					c.field(tr("Pan"), format_pan(pan as f32));
				}
			}
			Some("eq") => {
				if let Some(hz) = change["freq_hz"].as_f64() {
					let mut values = vec![format!("{} Hz", num(hz))];
					if !matches!(change["kind"].as_str(), Some("high_pass" | "low_pass"))
						&& let Some(gain) = change["gain_db"].as_f64()
					{
						values.push(format!("{} dB", signed(gain)));
					}
					c.parts("EQ", values);
				}
			}
			Some("compressor") => {
				c.number(tr("Compressor threshold"), &change["threshold_db"], " dB");
				c.number(tr("Compressor ratio"), &change["ratio"], ":1");
			}
			Some("limiter") => {
				c.number(tr("Limiter ceiling"), &change["ceiling_db"], " dB");
				c.number(tr("Limiter input gain"), &change["input_gain_db"], " dB");
			}
			Some("send") => c.number(tr("Send level"), &change["level_db"], " dB"),
			_ => {}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn display(tool: &str, a: Value, r: Value) -> String {
		let mut c = Card::default();
		assert!(fill(&mut c, tool, &a, &r));
		format!("{c:?}")
	}

	#[test]
	fn library_shows_musical_content_without_internal_keys() {
		let search = display(
			"library_search",
			json!({"query":"dembow"}),
			json!({
				"total": 23, "cards": [
					{"kind":"pattern", "id":"core/dembow_basic", "summary":"Dembow: kick and clap"},
					{"kind":"pattern", "summary":"Pairs with core/dembow_basic", "facts":"4/4 · bass"}
				]
			}),
		);
		assert!(search.contains("23") && search.contains("kick and clap"));
		assert!(search.contains("4/4") && !search.contains("core/"));
		let entries = display(
			"library_get",
			json!({"ids":["core/pop"]}),
			json!({
				"items":[{"kind":"style","name":"Pop","tempo":{"typical":112}}]
			}),
		);
		assert!(entries.contains("Pop") && entries.contains("112 BPM"));
		let pattern = display(
			"apply_pattern",
			json!({
				"pattern":"core/bass_pop", "chords":"Am7 F C G", "start_beat":4
			}),
			json!({"summary":"Pop bass [bass_pop]: 2 bars", "length_beats":8}),
		);
		assert!(pattern.contains("Pop bass") && pattern.contains("Am7"));
		assert!(!pattern.contains("bass_pop"));
	}

	#[test]
	fn form_energy_holds_through_each_section_and_eq_uses_the_filter_shape() {
		let mut form = Card::default();
		fill(
			&mut form,
			"apply_form",
			&json!({"tempo":97}),
			&json!({
				"sections":[{"name":"Intro","energy":1,"bars":4},{"name":"Hook","energy":5,"bars":8}]
			}),
		);
		assert_eq!(form.line, [(0., 1.), (4., 1.), (4., 5.), (12., 5.)]);
		assert_eq!(form.tags, ["Intro", "Hook"]);
		let mut eq = Card::default();
		fill(
			&mut eq,
			"match_eq",
			&json!({"dry_run":true,"amount":65}),
			&json!({
				"difference_db":4,"residual_db":1,
				"bands":[{"kind":"bell","gain_db":2,"freq_hz":250,"q":1.4}]
			}),
		);
		assert_eq!(eq.line.len(), THIRD_OCTAVE_HZ.len());
		let peak = eq.line.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
		assert_eq!(THIRD_OCTAVE_HZ[peak.0 as usize], 250.);
		assert!((peak.1 - 2.).abs() < 0.01);
		assert!(eq.tags[0].contains("250 Hz") && eq.tags[0].contains("+2 dB"));
	}

	#[test]
	fn library_grid_preserves_drum_accents_and_ties_without_guessing_pitched_lanes() {
		let mut c = Card::default();
		drum_grid(&mut c, &json!({"kick":"X=.. | ..o."}));
		assert_eq!(c.roll.len(), 2);
		assert_eq!((c.roll[0].pitch, c.roll[0].end), (36, 2.0));
		assert_eq!(c.roll[1].start, 6.0);
		assert!(c.roll[0].velocity > c.roll[1].velocity);
		let mut c = Card::default();
		drum_grid(&mut c, &json!({"R":"x==="}));
		assert!(c.roll.is_empty());
	}

	#[test]
	fn render_shows_the_normalized_file_and_output_rate() {
		let file = display(
			"render",
			json!({"output_sample_rate":96000,"bit_depth":24}),
			json!({
				"path":"/private/studio/test.flac","sample_rate":48000,
				"master":{"lufs_integrated":-21},"file":{"lufs_integrated":-14,"true_peak_db":-1}
			}),
		);
		assert!(file.contains("test.flac") && !file.contains("private"));
		assert!(file.contains("96 kHz") && file.contains("24 bit"));
		assert!(file.contains("14 LUFS") && !file.contains("21 LUFS"));
		let stems = display(
			"export_stems",
			json!({"stems":"selected","track_ids":["a"]}),
			json!({"truncated":true,"files_count":75}),
		);
		assert!(stems.contains("75"));
	}

	#[test]
	fn mix_reports_use_resolved_targets_and_count_unlisted_issues() {
		let targets = display(
			"mix_targets",
			json!({"target_lufs":-51}),
			json!({"lufs":-40,"true_peak_db":-2,"truncated":true,"tracks_count":105}),
		);
		assert!(targets.contains("40 LUFS") && !targets.contains("51 LUFS"));
		assert!(targets.contains("2 dBTP") && targets.contains("105"));
		let report = display(
			"analyze_mix",
			Value::Null,
			json!({
				"master":{"lufs_integrated":-13,"width_pct":29}, "issues_count":8,
				"truncated":true,"more_issues":17
			}),
		);
		assert!(report.contains("25") && report.contains("13 LUFS") && report.contains("29%"));
		let track = display(
			"analyze_track",
			Value::Null,
			json!({"name":"Soprano","high_pass_hz":135,"true_peak_db":-3}),
		);
		assert!(track.contains("Soprano") && track.contains("135 Hz") && track.contains("3 dBTP"));
	}

	#[test]
	fn reference_and_mix_changes_keep_the_direction_of_the_adjustment() {
		let comparison = display(
			"compare_to_reference",
			json!({"file":"/private/ref.wav"}),
			json!({"comparison":{"lufs_delta":3,"octave_delta_db":[1,2,-3]}}),
		);
		assert!(comparison.contains("ref.wav") && comparison.contains("+3 LU"));
		let moves = display(
			"apply_mix_moves",
			Value::Null,
			json!({"undo_label":"Low end","applied":["Bass: fader +2.0 dB"]}),
		);
		assert!(moves.contains("Low end") && moves.contains("Bass") && moves.contains("+2"));
	}

	#[test]
	fn incomplete_calls_do_not_leak_ids_or_manufacture_levels() {
		let bad = json!({"track_id":"d8a550e9-388c-42d2-8d70-9851cd704201", "bands":[null],
			"chords":"core/prog_i_VI", "sections":[{"bars":18446744073709551615u64}]});
		for name in [
			"apply_pattern",
			"apply_form",
			"match_eq",
			"unfreeze_track",
			"mix_targets",
		] {
			let card = display(name, bad.clone(), bad.clone());
			assert!(
				!card.contains("d8a550e9") && !card.contains("core/") && !card.contains(" LUFS")
			);
		}
		assert!(!fill(&mut Card::default(), "other", &bad, &bad));
	}
}
