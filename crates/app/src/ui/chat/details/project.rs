//! Project, arrangement, media management and transport tool details.

use super::{Card, num};
use crate::i18n::{decimal, tr, tr_str};
use crate::state::export::human_bytes;
use cadenza_model::validate::{MAX_BPM, MIN_BPM};
use serde_json::Value;

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"new_project" | "open_project" | "get_project" => project(c, name, a, r),
		"save_project" => {
			output_file(c, a, r);
			c.toggle(tr("Capture plugin settings"), &a["capture_plugin_states"]);
			if let Some(n) = r["captured_plugin_states"].as_u64() {
				c.stat(tr("Plugins"), n);
			}
			warnings(c, r);
		}
		"undo" | "redo" => {
			if let Some(label) = r["label"].as_str() {
				c.field(tr("History"), tr_str(label));
			}
		}
		"history" => {
			// Undo is oldest first. Redo starts with the next step.
			for (key, label) in [("undo", tr("Undo")), ("redo", tr("Redo"))] {
				let Some(n) = count(r, key) else { continue };
				let next = r[key].as_array().and_then(|steps| {
					if key == "undo" {
						steps.last()
					} else {
						steps.first()
					}
				});
				if let Some(step) = next.and_then(Value::as_str) {
					c.field(&format!("{label} ({n})"), tr_str(step));
				} else {
					c.field(label, n);
				}
			}
		}
		"set_tempo" => {
			tempo(c, &a["bpm"]);
			c.number(tr("Beat"), &a["at_beat"], "");
		}
		"set_time_signature" => {
			signature(c, a);
			c.number(tr("Bar"), &a["at_bar"], "");
		}
		"remove_time_signature" => {
			if let Some(bar) = a["bar"].as_u64() {
				c.stat(tr("Bar"), bar);
			}
		}
		"add_marker" | "remove_marker" => {
			if name == "add_marker" {
				c.text(tr("Name"), &a["name"]);
			}
			if let Some(beat) = a["beat"].as_f64() {
				c.stat(tr("Beat"), num(beat));
			}
		}
		"collect_files" => collect(c, a, r),
		"list_missing_files" => {
			if let Some(files) = r.as_array() {
				c.stat(tr("Missing"), files.len());
				for file in files.iter().take(4) {
					missing_file(c, file);
				}
			} else if r["truncated"] == true
				&& let Some(n) = r["count"].as_u64()
			{
				c.stat(tr("Missing"), n);
			}
		}
		"relink_files" | "relink_plugins" => {
			preview(c, a, r);
			let files = name == "relink_files";
			if files {
				if let Some(n) = r["files_searched"].as_u64() {
					c.stat(tr("Files"), n);
				}
			} else if let Some(n) = r["already_linked"].as_u64() {
				c.stat(tr("Already linked"), n);
			}
			if let Some(n) = count(r, "relinked") {
				c.stat(tr("Matches"), n);
			}
			if let Some(n) = count(r, if files { "still_missing" } else { "unresolved" }) {
				c.stat(tr("Issues"), n);
			}
			if files {
				c.file(tr("Folder"), &a["search_folder"]);
				if let Some(missing) = r["still_missing"].get(0) {
					c.file(tr("Missing"), &missing["name"]);
				} else {
					c.file(tr("File"), &r["relinked"][0]["found"]);
				}
			} else {
				c.text(tr("Device"), &r["relinked"][0]["name"]);
				c.text(tr("Problems"), &r["unresolved"][0]["name"]);
			}
		}
		"pack_project" => {
			output_file(c, a, r);
			c.toggle(tr("Renders"), &a["include_renders"]);
			if let Some(files) = r["files"].as_u64() {
				c.stat(tr("Files"), files);
			}
			if let Some(bytes) = r["bytes"].as_u64() {
				c.stat(tr("Uncompressed"), decimal(human_bytes(bytes)));
			}
			if let Some(n) = count(r, "outside") {
				c.stat(tr("Missing"), n);
			}
		}
		"freeze_track" => {
			c.file(tr("File"), &r["file"]);
			if let Some(seconds) = r["duration_seconds"].as_f64() {
				c.stat(tr("Duration"), format!("{} s", num(seconds)));
			}
		}
		"play" | "stop" | "transport_status" | "restart_plugins" => {
			c.toggle(tr("Playback"), &r["playing"]);
			if let Some(beat) = r["position_beats"].as_f64() {
				c.stat(tr("Beat"), num(beat));
			}
			if name == "play" && a["from_beat"].as_f64() != r["position_beats"].as_f64() {
				c.number(tr("Start"), &a["from_beat"], tr(" beats"));
			}
			if let Some(n) = count(r, "plugin_crashes") {
				c.stat(tr("Bypass"), n);
				c.text(tr("Device"), &r["plugin_crashes"][0]["device_name"]);
			}
			warnings(c, r);
		}
		_ => return false,
	}
	true
}

/// Large results can carry exact counts in place of the arrays.
fn count(r: &Value, key: &str) -> Option<u64> {
	if let Some(items) = r[key].as_array() {
		return Some(items.len() as u64);
	}
	if r["truncated"] == true {
		return r[format!("{key}_count")].as_u64();
	}
	None
}

fn project(c: &mut Card, name: &str, a: &Value, r: &Value) {
	if name == "new_project" {
		c.text(tr("Project"), r.get("name").unwrap_or(&a["name"]));
		tempo(c, r["tempo"][0].get("bpm").unwrap_or(&a["bpm"]));
		signature(c, r.get("time_signature").unwrap_or(&a["time_signature"]));
		return;
	}
	c.text(tr("Project"), &r["name"]);
	if name == "open_project" {
		c.file(tr("File"), &a["path"]);
	}
	tempo(c, &r["tempo"][0]["bpm"]);
	signature(c, &r["time_signature"]);
	if let Some(bars) = r["length_bars"].as_f64() {
		c.stat(tr("Bars"), num(bars));
	}
	if let Some(n) = count(r, "tracks") {
		c.field(tr("Tracks"), n);
	}
	if let Some(n) = count(r, "markers").filter(|&n| n > 0) {
		c.field(tr("Markers"), n);
		names(c, &r["markers"]);
	} else if let Some(tracks) = r["tracks"].as_array() {
		if !tracks.is_empty()
			&& let Some(n) = tracks
				.iter()
				.try_fold(0, |sum, t| Some(sum + t["clips"].as_array()?.len()))
		{
			c.field(tr("Clips"), n);
		}
		names(c, &r["tracks"]);
	}
	if let Some(points) = tempo_curve(r) {
		c.curve(&points);
	}
}

fn names(c: &mut Card, items: &Value) {
	if let Some(items) = items.as_array() {
		let names: Vec<_> = items
			.iter()
			.take(5)
			.filter_map(|item| item["name"].as_str().map(str::to_owned))
			.collect();
		c.chips(&names);
	}
}

fn tempo(c: &mut Card, bpm: &Value) {
	if let Some(bpm) = bpm.as_f64().filter(|x| (MIN_BPM..=MAX_BPM).contains(x)) {
		c.stat(tr("Tempo"), format!("{} BPM", num(bpm)));
	}
}

/// A tempo change holds until the next beat in the map. Draw the vertical
/// edge at that beat, so an abrupt change never reads as a gradual ramp.
fn tempo_curve(r: &Value) -> Option<Vec<(f32, f32)>> {
	let map = r["tempo"].as_array()?;
	if !(2..=128).contains(&map.len()) {
		return None;
	}
	let mut points = Vec::with_capacity(map.len() * 2);
	for point in map {
		let beat = point["beat"].as_f64()? as f32;
		let bpm = point["bpm"].as_f64()?;
		if !beat.is_finite() || !(MIN_BPM..=MAX_BPM).contains(&bpm) {
			return None;
		}
		if let Some(&(last, previous)) = points.last() {
			if beat <= last {
				return None;
			}
			points.push((beat, previous));
		}
		points.push((beat, bpm as f32));
	}
	let &(beat, bpm) = points.last()?;
	if let Some(end) = r["length_beats"].as_f64().map(|n| n as f32)
		&& end.is_finite()
		&& end > beat
	{
		points.push((end, bpm));
	}
	Some(points)
}

/// Project summaries use "7/8", while the edit arguments supply two integers.
fn signature(c: &mut Card, value: &Value) {
	let parts = if let Some((top, bottom)) = value.as_str().and_then(|s| s.split_once('/')) {
		top.parse::<u64>().ok().zip(bottom.parse::<u64>().ok())
	} else {
		value["numerator"]
			.as_u64()
			.zip(value["denominator"].as_u64())
	};
	if let Some((top @ 1..=32, bottom @ 1..=32)) = parts
		&& bottom.is_power_of_two()
	{
		c.stat(tr("Signature"), format!("{top}/{bottom}"));
	}
}

fn output_file(c: &mut Card, a: &Value, r: &Value) {
	c.file(tr("File"), r.get("path").unwrap_or(&a["path"]));
}

fn warnings(c: &mut Card, r: &Value) {
	if let Some(n) = count(r, "warnings").filter(|&n| n > 0) {
		c.stat(tr("Warnings"), n);
	}
}

fn preview(c: &mut Card, a: &Value, r: &Value) -> bool {
	let dry = r.get("dry_run").unwrap_or(&a["dry_run"]);
	c.toggle(tr("Preview"), dry);
	dry.as_bool() == Some(true)
}

fn collect(c: &mut Card, a: &Value, r: &Value) {
	let dry = preview(c, a, r);
	c.file(tr("Folder"), &r["project_folder"]);
	c.toggle(tr("Factory samples"), &a["include_factory"]);
	if let Some(n) = count(r, "copied") {
		c.stat(tr("Files"), n);
	}
	// In preview the copy plan is real, but bytes_copied is always zero.
	let bytes = if dry {
		r["copied"].as_array().and_then(|files| {
			files
				.iter()
				.try_fold(0_u64, |sum, f| sum.checked_add(f["bytes"].as_u64()?))
		})
	} else {
		r["bytes_copied"].as_u64()
	};
	if let Some(bytes) = bytes {
		c.stat(tr("Size"), decimal(human_bytes(bytes)));
	}
	if let Some(n) = count(r, "missing") {
		c.stat(tr("Missing"), n);
	}
}

fn missing_file(c: &mut Card, file: &Value) {
	let label = match file["used_by"].as_str() {
		Some("audio_clip") => tr("Clip"),
		Some("sample_zone") => tr("sample"),
		_ => tr("File"),
	};
	c.file(label, file.get("name").unwrap_or(&file["path"]));
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn details(name: &str, a: Value, r: Value) -> String {
		let mut c = Card::default();
		assert!(fill(&mut c, name, &a, &r));
		format!("{c:?}")
	}

	#[test]
	fn nested_and_flat_meter_arguments_and_project_summary() {
		let meter = json!({"numerator":7, "denominator":8});
		let new = details(
			"new_project",
			json!({"name":"Glass", "time_signature":meter}),
			Value::Null,
		);
		assert!(new.contains("Glass") && new.contains("7/8"));
		assert!(!new.contains("BPM"));
		let edit = details(
			"set_time_signature",
			json!({"numerator":3, "denominator":4, "at_bar":21}),
			Value::Null,
		);
		assert!(edit.contains("3/4") && edit.contains("21"));
		let r = json!({
			"tempo":[{"beat":0, "bpm":92}, {"beat":8, "bpm":120}],
			"time_signature":"5/4", "length_beats":32,
			"markers":[{"beat":8, "name":"Chorus"}]
		});
		assert_eq!(
			tempo_curve(&r).unwrap(),
			[(0., 92.), (8., 92.), (8., 120.), (32., 120.)]
		);
		let summary = details("get_project", Value::Null, r);
		assert!(
			summary.contains("5/4") && summary.contains("92 BPM") && summary.contains("Chorus")
		);
	}

	#[test]
	fn history_shows_the_next_edit_in_each_direction() {
		let r = json!({"undo":["Older", "Latest"], "redo":["Next", "Later"]});
		let history = details("history", Value::Null, r);
		assert!(history.contains("Latest") && history.contains("Next"));
		assert!(!history.contains("Older") && !history.contains("Later"));
	}

	#[test]
	fn collection_preview_uses_planned_bytes_and_keeps_paths_private() {
		let r = json!({
			"project_folder":"/private/Studio", "dry_run":true, "bytes_copied":0,
			"copied":[{"from":"/private/song.wav", "bytes":2048}, {"bytes":5120}]
		});
		let preview = details("collect_files", Value::Null, r);
		assert!(preview.contains("7 KB") && preview.contains("Studio"));
		assert!(!preview.contains("private") && !preview.contains("song.wav"));
		let files = details(
			"list_missing_files",
			Value::Null,
			json!([{"path":"/private/sound.wav", "name":"sound.wav", "used_by":"sample_zone"}]),
		);
		assert!(files.contains("sound.wav") && !files.contains("private"));
	}

	#[test]
	fn compact_results_keep_counts_without_inventing_missing_data() {
		let r = json!({"truncated":true, "tracks_count":43, "markers_count":17});
		let summary = details("get_project", Value::Null, r);
		assert!(summary.contains("43") && summary.contains("17"));
		assert!(!summary.contains("BPM"));
		let r = json!({"truncated":true, "count":196});
		assert!(details("list_missing_files", Value::Null, r).contains("196"));
		assert_eq!(count(&json!({"truncated":true}), "tracks"), None);
	}

	#[test]
	fn playback_shows_beat_and_device_without_crash_internals() {
		let r = json!({
			"playing":false, "position_beats":48,
			"plugin_crashes":[{"device_name":"Glass", "plugin_id":"private-id", "message":"private reason"}],
			"warnings":["/private/file"]
		});
		let status = details("transport_status", Value::Null, r);
		assert!(status.contains("48") && status.contains("Glass") && !status.contains("private"));
	}

	#[test]
	fn freeze_reports_the_recorded_duration_and_file() {
		let a = json!({"track_id":"e810bd04-e5e2-4878-8336-d4cfac2bf7f0"});
		let r = json!({"file":r"C:\private\Keys freeze 1.wav", "duration_seconds":27});
		let freeze = details("freeze_track", a, r);
		assert!(freeze.contains("Keys freeze 1.wav") && freeze.contains("27 s"));
		assert!(!freeze.contains("private") && !freeze.contains("e810bd04"));
	}

	#[test]
	fn relink_keeps_search_context_and_prioritizes_unresolved_names() {
		let a = json!({"search_folder":"/private/Bounces"});
		let r = json!({"files_searched":721, "relinked":[{"found":"/private/hit.wav"}],
			"still_missing":[{"name":"voice.wav"}]});
		let files = details("relink_files", a, r);
		assert!(files.contains("721") && files.contains("Bounces") && files.contains("voice.wav"));
		assert!(!files.contains("private"));
		let r = json!({"already_linked":13, "dry_run":true,
			"relinked":[{"name":"Prism","plugin_id":"private-id"}],
			"unresolved":[{"name":"Opal","path":"/private/plugin"}]});
		let plugins = details("relink_plugins", Value::Null, r);
		assert!(plugins.contains("13") && plugins.contains("Prism") && plugins.contains("Opal"));
		assert!(!plugins.contains("private"));
	}
}
