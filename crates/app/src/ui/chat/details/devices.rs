//! Device browser, channel strip, routing and parameter details for the producer chat.

use cadenza_core::{ParamAddress, ParamTarget};
use cadenza_mcp::tools::tracks::AutomationPointArg;
use cadenza_model::{LfoShape, PointShape};
use serde::Deserialize;
use serde_json::Value;

use super::{Card, num};
use crate::i18n::{tr, tr_str, trf};
use crate::state::device;
use crate::ui::widgets::format_pan;

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"list_devices" => {
			if r["total"].is_u64() {
				count(c, tr("Devices"), &r["total"]);
			} else {
				list_count(c, tr("Devices"), r, "devices");
			}
			search(c, &a["query"]);
			kind(c, &a["role"]);
			match a["source"].as_str() {
				Some("builtin") => c.field(tr("Source"), tr("Built-in")),
				Some("plugin") => c.field(tr("Source"), tr("Plugins")),
				Some("all") => c.field(tr("Source"), tr("All")),
				_ => {}
			}
			names(c, &r["devices"]);
		}
		"get_device_info" => {
			if r["name"].as_str().is_some_and(|s| !s.trim().is_empty()) {
				c.text(tr("Device"), &r["name"]);
			} else {
				device_name(c, tr("Device"), &a["device"]);
			}
			kind(c, &r["role"]);
			c.text(tr("Provider"), &r["vendor"]);
			c.text(tr("Format"), &r["format"]);
			c.toggle(tr("Sidechain"), &r["sidechain_input"]);
			search(c, &a["param_query"]);
			if r["param_count"].is_u64() {
				count(c, tr("Parameters"), &r["param_count"]);
			} else {
				list_count(c, tr("Parameters"), r, "params");
			}
			if a["param_query"].is_string() {
				count(c, tr("Matches"), &r["matched"]);
			}
			names(c, &r["params"]);
			if let Some([p]) = r["params"].as_array().map(Vec::as_slice)
				&& let (Some(lo), Some(hi)) = (p["min"].as_f64(), p["max"].as_f64())
			{
				let unit = p["unit"]
					.as_str()
					.filter(|s| {
						s.len() <= 12 && s.chars().all(|ch| ch.is_alphabetic() || ch == '%')
					})
					.unwrap_or_default();
				c.field(tr("Range"), format!("{} – {} {unit}", num(lo), num(hi)));
			}
		}
		"scan_plugins" => {
			count(c, tr("Plugins"), &r["total_plugins"]);
			count(c, tr("Instruments"), &r["instruments"]);
			count(c, tr("Effects"), &r["effects"]);
			c.number(tr("Files"), &r["files_scanned"], "");
			for (key, label) in [
				("added", tr("New")),
				("updated", tr("Updated")),
				("removed", tr("Removed")),
				("blocked_total", tr("Blocked")),
			] {
				if let Some(n) = r[key].as_u64().filter(|&n| n > 0) {
					c.field(label, n);
				}
			}
			if let Some([path]) = a["paths"].as_array().map(Vec::as_slice) {
				c.file(tr("Source"), path);
			}
		}
		"create_track" => {
			c.text(tr("Name"), &a["name"]);
			kind(c, &a["kind"]);
			spec(c, tr("Instrument"), &a["instrument"]);
			c.text(tr("Colour"), &a["color"]);
			if a["output"].is_string() {
				c.field(tr("Output"), tr("Bus"));
			}
		}
		"update_track" => {
			c.text(tr("Name"), &a["name"]);
			spec(c, tr("Instrument"), &a["instrument"]);
			if a.get("color") == Some(&Value::Null) {
				c.field(tr("Colour"), tr("None"));
			} else {
				c.text(tr("Colour"), &a["color"]);
			}
			if let Some(input) = a.get("input") {
				track_input(c, input);
			}
		}
		"set_track_folder" => {
			if a["folder_id"].is_null() && a["track_id"].is_string() {
				c.field(tr("Parent folder"), tr("None"));
			}
		}
		// The target names are resolved by the common card. These calls only carry IDs.
		"delete_track" | "remove_send" | "remove_device" => {}
		"set_channel" => {
			if let Some(db) = a["volume_db"].as_f64() {
				c.stat(tr("Volume"), format!("{} dB", num(db)));
			}
			if let Some(pan) = a["pan"].as_f64().filter(|v| (-1.0..=1.0).contains(v)) {
				c.stat(tr("Pan"), format_pan(pan as f32));
			}
			c.toggle(tr("Mute"), &a["mute"]);
			c.toggle(tr("Solo"), &a["solo"]);
			if a["output"] == "master" {
				c.field(tr("Output"), tr("Master"));
			} else if a["output"]["bus"].is_string() {
				c.field(tr("Output"), tr("Bus"));
			}
		}
		"add_send" => {
			c.number(tr("Level"), &a["level_db"], " dB");
			fader(c, a);
		}
		"list_presets" => {
			c.device(tr("Device"), &r["device"]);
			c.text(tr("Kind"), &a["category"]);
			search(c, &a["query"]);
			list_count(c, tr("Presets"), r, "presets");
			names(c, &r["presets"]);
		}
		"load_preset" => {
			c.text(tr("Preset"), r.get("name").unwrap_or(&a["name"]));
			match r.get("source").unwrap_or(&a["source"]).as_str() {
				Some("user") => c.field(tr("Source"), tr("User")),
				Some("factory") => c.field(tr("Source"), tr("Factory")),
				_ => {}
			}
			count(c, tr("Zones"), &r["zones"]);
			list_count(c, tr("Modulators"), r, "modulators");
			params(c, r);
		}
		"save_preset" => {
			c.text(tr("Preset"), &a["name"]);
			c.toggle(tr("Replace"), &a["overwrite"]);
			c.file(tr("File"), &r["path"]);
		}
		"capture_plugin_state" => {
			list_count(c, tr("Plugins"), r, "captured");
			if let Some(captured) = r["captured"].as_array()
				&& !captured.is_empty()
				&& captured.iter().all(|p| p["changed"].is_boolean())
			{
				c.stat(
					tr("Updated"),
					captured.iter().filter(|p| p["changed"] == true).count(),
				);
			}
			list_count(c, tr("Warnings"), r, "warnings");
			names(c, &r["captured"]);
		}
		"set_sidechain" | "set_midi_input" => {
			let sidechain = name == "set_sidechain";
			let input = if sidechain {
				tr("Sidechain")
			} else {
				tr("MIDI input")
			};
			if a["source_track_id"].is_string() {
				c.field(input, tr("On"));
				if sidechain {
					fader(c, a);
				}
			} else if a["source_track_id"].is_null() && a["device_id"].is_string() {
				c.field(input, tr("Off"));
			}
		}
		"set_modulators" => modulators(c, a, r),
		"set_arpeggiator" => {
			let s = &a["settings"];
			c.toggle(tr("Arpeggiator"), &s["enabled"]);
			count(c, tr("Rate"), &s["rate"]);
			count(c, tr("Octaves"), &s["octaves"]);
			list_count(c, tr("Steps"), s, "steps");
		}
		"set_output_routes" => {
			if let Some(routes) = a["routes"].as_array() {
				if routes.is_empty() {
					c.field(tr("Output"), tr("Main output"));
				}
				for route in routes.iter().take(6) {
					if let Some(port) = route["port"].as_u64().filter(|&n| n > 0) {
						let label = trf("Extra out {output}", &[("output", &port)]);
						match &route["bus_track_id"] {
							Value::String(_) => c.field(&label, tr("Bus")),
							Value::Null => c.field(&label, tr("This track")),
							_ => {}
						}
					}
				}
			}
		}
		"insert_device" => {
			spec(c, tr("Insert"), a);
			if let Some(slot) = a["index"].as_u64().and_then(|i| i.checked_add(1)) {
				c.field(tr("Position"), slot);
			}
		}
		"set_device_params" => params(c, a),
		"set_bypass" => c.toggle(tr("Bypass"), &a["bypass"]),
		"set_param" | "set_automation" => parameter(c, a, name == "set_automation"),
		_ => return false,
	}
	// Channel and device calls address the master by omitting the track ID.
	if a["track_id"].is_null()
		&& (a["device_id"].is_string()
			|| (name == "insert_device" && a["device"].is_string())
			|| (name == "set_channel" && a.as_object().is_some_and(|m| !m.is_empty())))
	{
		c.field(tr("Channel"), tr("Master"));
	}
	true
}

fn search(c: &mut Card, value: &Value) {
	if let Some(query) = value.as_str()
		&& !query.contains("clap:")
		&& !query.contains("vst3:")
	{
		c.text(tr("Search"), value);
	}
}

fn count(c: &mut Card, label: &str, value: &Value) {
	if let Some(n) = value.as_u64() {
		c.stat(label, n);
	}
}

fn list_count(c: &mut Card, label: &str, r: &Value, key: &str) {
	if let Some(items) = r[key].as_array() {
		c.stat(label, items.len());
	} else if r["truncated"] == true {
		count(c, label, &r[format!("{key}_count")]);
	}
}

fn names(c: &mut Card, items: &Value) {
	if let Some(items) = items.as_array() {
		let names = items
			.iter()
			.filter_map(|item| item["name"].as_str())
			.take(5)
			.map(str::to_owned)
			.collect::<Vec<_>>();
		c.chips(&names);
	}
}

fn kind(c: &mut Card, value: &Value) {
	let title = match value.as_str() {
		Some("audio") => tr("Audio"),
		Some("instrument") => tr("Instrument"),
		Some("bus") => tr("Bus"),
		Some("folder") => tr("Folder"),
		Some("effect") => tr("FX"),
		_ => return,
	};
	c.field(tr("Kind"), title);
}

fn track_input(c: &mut Card, input: &Value) {
	if input.is_null() {
		c.field(tr("Audio input"), tr("None"));
	}
	if let Some(n) = input["channel"].as_u64().filter(|&n| n <= u16::MAX as u64) {
		let channels = if input["stereo"] == true {
			format!("{} + {}", n + 1, n + 2)
		} else {
			(n + 1).to_string()
		};
		c.field(tr("Audio input"), channels);
	}
	let monitor = match input["monitor"].as_str() {
		Some("off") => tr("Off"),
		Some("on") => tr("On"),
		Some("auto") => tr("Auto"),
		_ => return,
	};
	c.field(tr("Input monitoring"), monitor);
}

fn fader(c: &mut Card, a: &Value) {
	if let Some(pre) = a["pre_fader"].as_bool() {
		c.field(
			tr("Routing"),
			if pre {
				tr("Pre-fader")
			} else {
				tr("Post-fader")
			},
		);
	}
}

fn device_name(c: &mut Card, label: &str, id: &Value) {
	match id.as_str().and_then(|id| id.split_once(':')) {
		Some(("clap", _)) => c.field(tr("Format"), "CLAP"),
		Some(("vst3", _)) => c.field(tr("Format"), "VST3"),
		_ => c.device(label, id),
	}
}

fn spec(c: &mut Card, label: &str, spec: &Value) {
	device_name(c, label, &spec["device"]);
	c.text(tr("Preset"), &spec["preset"]);
	params(c, spec);
}

/// Plugin parameter IDs are numbers. Only use human names as labels, never an
/// arbitrary key from the parameter map, a module path or an address.
fn control(key: &str) -> Option<String> {
	let key = key.trim();
	if key.len() > 64 || !key.contains(char::is_alphabetic) || key.contains(['/', ':', '[', ']']) {
		return None;
	}
	// Field values go through this check in Card. Dynamic labels need it too.
	let label = super::readable(key)?
		.split('_')
		.filter(|w| !w.is_empty())
		.map(|word| {
			let mut word = word.to_owned();
			if let Some(letter) = word.get_mut(..1) {
				letter.make_ascii_uppercase();
			}
			word
		})
		.collect::<Vec<_>>()
		.join(" ");
	Some(tr_str(&label).to_owned())
}

fn params(c: &mut Card, spec: &Value) {
	let Some(map) = spec["params"].as_object() else {
		if spec["truncated"] == true {
			count(c, tr("Parameters"), &spec["params_count"]);
		}
		return;
	};
	let info = spec["device"].as_str().and_then(cadenza_dsp::device_info);
	let mut shown = 0;
	for (key, value) in map {
		let Some(raw) = value.as_f64() else { continue };
		let v = raw as f32;
		if let Some((d, p)) = info.and_then(|d| d.param(key).map(|p| (d, p)))
			&& (p.min..=p.max).contains(&v)
		{
			let value = if let Some(choices) = device::param_choices(d.id, p.id) {
				device::format_choice(v, p.min, choices)
			} else if device::is_switch(p.min, p.max, p.unit) {
				if v >= 0.5 { tr("On") } else { tr("Off") }.to_owned()
			} else {
				device::format_value(v, p.unit)
			};
			c.field(tr_str(p.name), value);
		} else if let Some(label) = control(key) {
			c.field(&label, num(raw));
		} else {
			continue;
		}
		shown += 1;
		if shown == 3 {
			break;
		}
	}
	if map.len() > shown {
		let total = map.values().filter(|v| v.is_number()).count();
		if total > shown {
			c.stat(tr("Parameters"), total);
		}
	}
}

fn lfo_shape(c: &mut Card, m: &Value, preview: bool) -> Option<&'static str> {
	let shape = LfoShape::deserialize(&m["shape"]).ok()?;
	// Random sample-and-hold depends on a seed we don't have here.
	if preview && shape != LfoShape::Random {
		let phase = m["phase"].as_f64().unwrap_or_default();
		let wave: Vec<_> = (0..=96)
			.map(|i| {
				let x = f64::from(i) / 48.0;
				(
					x as f32,
					cadenza_engine::modulation::lfo_value(shape, x + phase, 0),
				)
			})
			.collect();
		c.curve(&wave);
	}
	Some(match shape {
		LfoShape::Sine => tr("Sine"),
		LfoShape::Triangle => tr("Triangle"),
		LfoShape::Saw => tr("Saw"),
		LfoShape::Square => tr("Square"),
		LfoShape::Random => tr("Random"),
		LfoShape::Drawn(_) => tr("Custom"),
	})
}

fn modulators(c: &mut Card, a: &Value, r: &Value) {
	let Some(mods) = a["modulators"].as_array() else {
		list_count(c, tr("Modulators"), r, "modulators");
		return;
	};
	c.stat(tr("Modulators"), mods.len());
	let (mut lfo, mut env) = (0, 0);
	for m in mods.iter().take(4) {
		let mut parts = Vec::new();
		let label = match m["type"].as_str() {
			Some("lfo") => {
				lfo += 1;
				if let Some(shape) = lfo_shape(c, m, mods.len() == 1) {
					parts.push(shape.to_owned());
				}
				if let Some(beats) = m["sync_beats"].as_f64() {
					let note = cadenza_model::modulation::sync_name(beats as f32);
					parts.push(if note.contains('/') {
						note
					} else {
						format!("{}{}", num(beats), tr(" beats"))
					});
				} else if let Some(hz) = m["rate_hz"].as_f64() {
					parts.push(format!("{} Hz", num(hz)));
				}
				trf("LFO {n}", &[("n", &lfo)])
			}
			Some("envelope") => {
				env += 1;
				match m["source"].as_str() {
					Some("own_input") => parts.push(tr("Own input").to_owned()),
					Some("sidechain") => parts.push(tr("Sidechain").to_owned()),
					_ => {}
				}
				for (key, title, unit) in [
					("attack_ms", tr("Attack"), "ms"),
					("release_ms", tr("Release"), "ms"),
					("gain_db", tr("Gain"), "dB"),
				] {
					if let Some(value) = m[key].as_f64() {
						parts.push(format!("{title} {} {unit}", num(value)));
					}
				}
				trf("Env {n}", &[("n", &env)])
			}
			_ => continue,
		};
		let targets = m["targets"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|t| {
				let name = control(t["param"].as_str()?)?;
				let depth = t["depth"].as_f64().filter(|v| (-1.0..=1.0).contains(v))?;
				let sign = if depth > 0.0 { "+" } else { "" };
				Some(format!("{name} {sign}{}%", num(depth * 100.0)))
			})
			.take(2)
			.collect::<Vec<_>>();
		if !targets.is_empty() {
			let prefix = if parts.is_empty() { "" } else { "→ " };
			parts.push(format!("{prefix}{}", targets.join(", ")));
		}
		c.parts(&label, parts);
	}
}

fn parameter(c: &mut Card, a: &Value, automation: bool) {
	let address = a["address"]
		.as_str()
		.and_then(|s| s.parse::<ParamAddress>().ok());
	if address.as_ref().is_some_and(|p| p.track.is_none()) {
		c.field(tr("Channel"), tr("Master"));
	}
	let target = address.as_ref().map(|p| &p.target);
	let label = match target {
		Some(ParamTarget::Volume) => Some(tr("Volume").to_owned()),
		Some(ParamTarget::Pan) => Some(tr("Pan").to_owned()),
		Some(ParamTarget::Send { .. }) => Some(tr("Send level").to_owned()),
		Some(ParamTarget::Device { param, .. }) => control(param),
		None => None,
	};
	let display = |v: f64| match target {
		Some(ParamTarget::Volume | ParamTarget::Send { .. }) => format!("{} dB", num(v)),
		Some(ParamTarget::Pan) if (-1.0..=1.0).contains(&v) => format_pan(v as f32),
		_ => num(v),
	};
	if !automation {
		if let Some(value) = a["value"].as_f64() {
			c.stat(label.as_deref().unwrap_or(tr("Control")), display(value));
		}
		return;
	}
	if let Some(label) = &label
		&& a["points"].as_array().is_none_or(|p| p.len() != 1)
	{
		c.field(tr("Target"), label);
	}
	let Some(raw) = a["points"].as_array() else {
		return;
	};
	c.stat(tr("Points"), raw.len());
	if raw.is_empty() {
		c.field(tr("Automation"), tr("Off"));
		return;
	}
	let Ok(mut points) = raw
		.iter()
		.map(AutomationPointArg::deserialize)
		.collect::<Result<Vec<_>, _>>()
	else {
		return;
	};
	if points
		.iter()
		.any(|p| !(p.beat as f32).is_finite() || !p.value.is_finite())
	{
		return;
	}
	points.sort_unstable_by(|a, b| a.beat.total_cmp(&b.beat));
	let first = &points[0];
	let last = &points[points.len() - 1];
	if points.len() == 1 {
		c.stat(tr("Beat"), num(first.beat));
		c.stat(
			label.as_deref().unwrap_or(tr("Control")),
			display(first.value.into()),
		);
	} else {
		c.stat(tr("Start"), display(first.value.into()));
		c.stat(tr("End"), display(last.value.into()));
		c.field(
			tr("Beat"),
			format!("{} – {}", num(first.beat), num(last.beat)),
		);
		c.curve(&automation_curve(&points));
	}
}

/// Keep dense lanes bounded. For sparse automation use the engine's exact
/// interpolation and draw both sides of each vertical step.
fn automation_curve(points: &[AutomationPointArg]) -> Vec<(f32, f32)> {
	const LIMIT: usize = 512;
	let mut curve = Vec::new();
	let stride = points.len().div_ceil(LIMIT).max(1);
	for pair in points.windows(2).step_by(stride) {
		let (a, b) = (&pair[0], &pair[1]);
		curve.push((a.beat as f32, a.value));
		if stride > 1 {
			continue;
		}
		let shape = a.shape.unwrap_or_default();
		let tension = a.tension.unwrap_or_default();
		let at = |t| (a.beat + t * (b.beat - a.beat)) as f32;
		match shape {
			PointShape::Linear if tension == 0.0 => {}
			PointShape::Hold => curve.push((b.beat as f32, a.value)),
			PointShape::Stairs => {
				let steps = cadenza_model::stairs_steps(tension);
				let mut previous = a.value;
				for i in 1..=steps {
					let t = f64::from(i) / f64::from(steps);
					curve.push((at(t), previous));
					previous = shape.interpolate(tension, a.value, b.value, t);
					if i < steps {
						curve.push((at(t), previous));
					}
				}
			}
			_ => {
				for i in 1..12 {
					let t = f64::from(i) / 12.0;
					curve.push((at(t), shape.interpolate(tension, a.value, b.value, t)));
				}
			}
		}
	}
	// Leave room for the end of the lane even when interpolation added points.
	if curve.len() >= LIMIT {
		let stride = curve.len().div_ceil(LIMIT - 1);
		curve = curve.into_iter().step_by(stride).collect();
	}
	if let Some(last) = points.last() {
		curve.push((last.beat as f32, last.value));
	}
	curve
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn details(tool: &str, a: Value, r: Value) -> String {
		let mut c = Card::default();
		assert!(fill(&mut c, tool, &a, &r));
		format!("{c:?}")
	}

	#[test]
	fn browser_uses_names_and_actual_totals() {
		let browser = details(
			"list_devices",
			json!({"role": "effect", "query": "echo"}),
			json!({"total": 42, "devices": [{"name": "Dub Echo", "id": "clap:org.fx.echo"}]}),
		);
		assert!(browser.contains("Dub Echo") && browser.contains("42"));
		assert!(!browser.contains("org.fx"));
		let compact = details(
			"list_presets",
			Value::Null,
			json!({"truncated": true, "presets_count": 675}),
		);
		assert!(compact.contains("675"));
	}

	#[test]
	fn instrument_settings_use_the_editor_units_and_choices() {
		let s = details(
			"create_track",
			json!({"name": "Glass", "kind": "instrument", "instrument": {
				"device": "poly_synth", "preset": "Vowel Pad",
				"params": {"filter_cutoff": 800, "osc1_wave": 3}
			}}),
			Value::Null,
		);
		assert!(
			s.contains("Vowel Pad") && s.contains("800 Hz") && s.contains(tr("Triangle")),
			"{s}"
		);
		assert!(!s.contains("osc1_wave"));
	}

	#[test]
	fn mixer_and_addresses_use_the_same_pan_and_level_readouts() {
		let id = cadenza_core::TrackId::new().to_string();
		let channel = details(
			"set_channel",
			json!({"pan": -0.25, "volume_db": -6}),
			Value::Null,
		);
		assert!(channel.contains("L25") && channel.contains("6 dB"));
		let pan = details(
			"set_param",
			json!({"address": format!("track/{id}/pan"), "value": -0.25}),
			Value::Null,
		);
		assert!(pan.contains("L25") && !pan.contains(&id));
		let volume = details(
			"set_automation",
			json!({"address": "master/volume", "points": [
				{"beat": 8, "value": -3}, {"beat": 4, "value": -12, "shape": "hold"}
			]}),
			Value::Null,
		);
		assert!(volume.contains("12 dB") && volume.contains("3 dB"));
	}

	#[test]
	fn no_plugin_ids_or_paths_in_parameter_labels() {
		let id = cadenza_core::DeviceId::new().to_string();
		let s = details(
			"set_device_params",
			json!({"params": {"1234567": 1, (id.clone()): 2, "/private/studio": 3, "filter_cutoff": 880}}),
			Value::Null,
		);
		assert!(
			s.contains("880")
				&& !s.contains("1234567")
				&& !s.contains(&id)
				&& !s.contains("private")
		);
	}

	#[test]
	fn step_preview_has_vertical_edges_at_the_requested_beats() {
		let points: Vec<AutomationPointArg> = serde_json::from_value(json!([
			{"beat": 1, "value": 2, "shape": "hold"},
			{"beat": 3, "value": 8, "shape": "stairs", "tension": -1},
			{"beat": 7, "value": 0}
		]))
		.unwrap();
		assert_eq!(
			automation_curve(&points),
			[
				(1., 2.),
				(3., 2.),
				(3., 8.),
				(5., 8.),
				(5., 4.),
				(7., 4.),
				(7., 0.)
			]
		);
	}

	#[test]
	fn dense_curved_lanes_keep_their_final_value() {
		let points: Vec<_> = (0..100)
			.map(|i| AutomationPointArg {
				beat: i as f64,
				value: i as f32,
				shape: Some(PointShape::Smooth),
				tension: None,
			})
			.collect();
		let curve = automation_curve(&points);
		assert!(curve.len() <= 512);
		assert_eq!(curve.first(), Some(&(0., 0.)));
		assert_eq!(curve.last(), Some(&(99., 99.)));
	}

	#[test]
	fn synced_lfo_reports_the_active_rate_and_depth() {
		let text = details(
			"set_modulators",
			json!({"modulators": [{
				"type": "lfo", "shape": "triangle", "rate_hz": 7, "sync_beats": 0.5,
				"targets": [{"param": "filter_cutoff", "depth": 0.3}]
			}]}),
			Value::Null,
		);
		assert!(text.contains("1/8") && text.contains("+30%") && !text.contains("7 Hz"));
	}
}
