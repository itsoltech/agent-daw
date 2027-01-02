//! `set_modulators`: LFOs and envelope followers on device parameters.

use std::collections::BTreeMap;

use cadenza_core::{DeviceId, ModulatorId, ParamAddress, TrackId};
use cadenza_model::{Command, Device, ModTarget, Modulator, ModulatorKind, SidechainSource};
use cadenza_plugin_host::{PluginCatalog, PluginDescriptor, PluginParam};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpError;
use crate::session::Session;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModulatorArg {
	/// Keep the id of an existing modulator (from a previous call); omitted = the id of
	/// the modulator at the same position, or a new one.
	#[serde(default)]
	pub id: Option<ModulatorId>,
	/// `type: "lfo"` accepts shape sine|triangle|saw|square|random or
	/// `{"drawn":[-100,-75,-50,-25,0,25,50,75,100,75,50,25,0,-25,-50,-75,-100]}`.
	/// Drawn curves linearly connect 17 integer levels (-100..100) over one cycle.
	/// Use rate_hz or sync_beats, phase 0..1 and retrigger free|note|transport.
	/// `type: "envelope"` accepts source own_input|sidechain, attack_ms, release_ms, gain_db.
	#[serde(flatten)]
	pub kind: ModulatorKind,
	/// Moves each parameter by a depth of -1..1 times its plain value range.
	/// Use a built-in id or an exposed continuous automatable plugin control
	/// (decimal id, unique name or module/name). For a restored plugin state
	/// set the target base explicitly with set_param before assigning it.
	#[serde(default)]
	pub targets: Vec<ModTarget>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetModulatorsArgs {
	/// Track holding the device; omit for a master insert.
	#[serde(default)]
	pub track_id: Option<TrackId>,
	/// Instrument or insert, either built-in or a scanned plugin.
	pub device_id: DeviceId,
	/// Every modulator of the device (replaces the previous ones); [] removes them.
	pub modulators: Vec<ModulatorArg>,
	/// Connects this track as the device's sidechain key in the same step (for an
	/// envelope with source "sidechain").
	#[serde(default)]
	pub sidechain_track_id: Option<TrackId>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SetModulatorsOutput {
	/// The device's modulators now, one line each.
	pub modulators: Vec<String>,
}

fn verified_plugin<'a>(
	device: &Device,
	catalog: Option<&'a PluginCatalog>,
) -> Result<&'a PluginDescriptor, McpError> {
	catalog
		.and_then(|catalog| crate::convert::plugin_ref_of(device, catalog))
		.ok_or_else(|| {
			McpError::Invalid(format!(
				"cannot verify plugin '{}', scan or relink it before assigning modulation",
				device.name
			))
		})
}

fn plugin_target<'a>(desc: &'a PluginDescriptor, key: &str) -> Result<&'a PluginParam, McpError> {
	let key = key.trim();
	let p = crate::convert::resolve_plugin_param(desc, key)?;
	// A stale saved id must never silently become another control's display name.
	if key.bytes().all(|c| c.is_ascii_digit()) && key != p.id {
		return Err(McpError::Invalid(format!(
			"plugin parameter id '{key}' is unavailable"
		)));
	}
	if key.contains('/') {
		let path = key.to_lowercase();
		let matches: Vec<_> = desc
			.params
			.iter()
			.filter(|other| {
				format!("{}/{}", crate::convert::module_path(other), other.name).to_lowercase()
					== path
			})
			.take(8)
			.map(|p| p.id.as_str())
			.collect();
		if matches.len() > 1 {
			return Err(McpError::AmbiguousParam {
				device: crate::convert::plugin_device_id(desc),
				param: key.to_owned(),
				candidates: matches.join(", "),
			});
		}
	}
	Ok(p)
}

/// Reset one canonical parameter. Preserve a modulated plugin's explicit base
/// even after a state capture, where removing it would expose an unknown value.
pub fn reset_param_command(
	device: &Device,
	track: Option<TrackId>,
	param: &str,
	catalog: Option<&PluginCatalog>,
) -> Result<Command, McpError> {
	let address = ParamAddress::device(track, device.id, param);
	if device.is_plugin()
		&& device
			.modulators
			.iter()
			.flat_map(|m| &m.targets)
			.any(|t| t.param == param)
	{
		let value = verified_plugin(device, catalog)?
			.modulation_base(param, None, false)
			.map_err(|reason| {
				McpError::Invalid(format!(
					"cannot reset '{param}' on '{}': {reason}",
					device.name
				))
			})?;
		Ok(Command::SetParam { address, value })
	} else {
		Ok(Command::ResetParam { address })
	}
}

/// Resolve target names and validate the whole assignment before mutating
/// anything. Shared with the parameter inspector and preset recall. Pin the
/// initial base of a fresh plugin in the same undo step so subsequent opaque
/// state captures cannot change it to a transient modulated value.
pub fn modulation_command(
	device: &Device,
	track: Option<TrackId>,
	mut modulators: Vec<Modulator>,
	catalog: Option<&PluginCatalog>,
) -> Result<Command, McpError> {
	let mut defaults = BTreeMap::new();
	if let Some(builtin) = device.builtin_id() {
		let info = cadenza_dsp::device_info(builtin).ok_or_else(|| McpError::UnknownDevice {
			id: builtin.to_string(),
			role: "device",
			available: cadenza_dsp::registry()
				.iter()
				.map(|d| d.id)
				.collect::<Vec<_>>()
				.join(", "),
		})?;
		for (i, m) in modulators.iter().enumerate() {
			for t in &m.targets {
				if !info.can_automate(&t.param) {
					return Err(McpError::Invalid(format!(
						"{} changes processing latency and cannot be modulated",
						t.param
					)));
				}
				if info.param_index(&t.param).is_none() {
					return Err(McpError::UnknownParam {
						device: format!("{} (modulator {i})", device.name),
						param: t.param.clone(),
						available: info
							.params
							.iter()
							.map(|p| p.id)
							.collect::<Vec<_>>()
							.join(", "),
					});
				}
			}
		}
	} else if !modulators.is_empty() {
		// A missing plugin may still have its assignments cleared.
		let desc = verified_plugin(device, catalog)?;
		for t in modulators.iter_mut().flat_map(|m| &mut m.targets) {
			let p = plugin_target(desc, &t.param)?;
			let explicit = device.params.get(&p.id).copied();
			let base = desc
				.modulation_base(&p.id, explicit, device.state.is_some())
				.map_err(|reason| {
					McpError::Invalid(format!(
						"cannot modulate '{}' (id {}) on '{}': {reason}",
						p.name, p.id, device.name
					))
				})?;
			t.param.clone_from(&p.id);
			if explicit.is_none() {
				defaults.insert(p.id.clone(), base);
			}
		}
	}
	let set = Command::SetModulators {
		track,
		device: device.id,
		modulators,
	};
	if defaults.is_empty() {
		return Ok(set);
	}
	let mut commands: Vec<_> = defaults
		.into_iter()
		.map(|(id, value)| Command::SetParam {
			address: ParamAddress::device(track, device.id, id),
			value,
		})
		.collect();
	commands.push(set);
	Ok(Command::Batch {
		label: "Edit modulation".into(),
		commands,
	})
}

pub fn set_modulators(
	session: &mut Session,
	args: SetModulatorsArgs,
) -> Result<SetModulatorsOutput, McpError> {
	let device = session
		.document()
		.project()
		.device(args.track_id, args.device_id)
		.cloned()
		.ok_or_else(|| {
			McpError::Invalid(format!(
				"device {} is not on {}; use an instrument or insert id from get_project",
				args.device_id,
				args.track_id
					.map_or_else(|| "the master".to_string(), |t| format!("track {t}"))
			))
		})?;
	let catalog = (device.is_plugin() && !args.modulators.is_empty()).then(|| session.plugins());
	let modulators = args
		.modulators
		.into_iter()
		.enumerate()
		.map(|(i, m)| Modulator {
			id: m
				.id
				.or_else(|| device.modulators.get(i).map(|old| old.id))
				.unwrap_or_default(),
			kind: m.kind,
			targets: m.targets,
		})
		.collect();
	let set = modulation_command(&device, args.track_id, modulators, catalog.as_deref())?;
	let command = match args.sidechain_track_id {
		Some(track) => Command::Batch {
			label: "Edit modulation".into(),
			commands: vec![
				Command::SetSidechain {
					track: args.track_id,
					device: args.device_id,
					source: Some(SidechainSource {
						track,
						pre_fader: false,
					}),
				},
				set,
			],
		},
		None => set,
	};
	session.document_mut().execute(command)?;
	let modulators = session
		.document()
		.project()
		.device(args.track_id, args.device_id)
		.map(|d| d.modulators.iter().map(Modulator::describe).collect())
		.unwrap_or_default();
	Ok(SetModulatorsOutput { modulators })
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Device, Track, TrackKind};

	#[test]
	fn modulation_does_not_retarget_stale_ids_or_ambiguous_paths() {
		let mut desc: PluginDescriptor = serde_json::from_value(serde_json::json!({
			"format":"clap", "id":"fixture", "name":"Gain", "vendor":"", "version":"1",
			"path":"gain.clap", "role":"effect", "description":"", "features":[],
			"audio_inputs":2, "audio_outputs":2, "note_input":false, "latency_samples":0,
			"params":[{"id":"7", "name":"Gain", "module":"Mix", "min":0, "max":1,
				"default":0.5, "stepped":false, "automatable":true}]
		}))
		.unwrap();
		assert_eq!(plugin_target(&desc, "mix/gain").unwrap().id, "7");
		let mut second = desc.params[0].clone();
		second.id = "8".into();
		desc.params.push(second);
		assert!(matches!(
			plugin_target(&desc, "Mix/Gain"),
			Err(McpError::AmbiguousParam { .. })
		));
		desc.params[1].name = "9".into();
		assert!(plugin_target(&desc, "9").is_err());
		assert_eq!(plugin_target(&desc, "8").unwrap().name, "9");
	}

	#[test]
	fn set_modulators_validates_params_and_reports_compactly() {
		let mut session = Session::new();
		let synth = Device::builtin("poly_synth", "Synth");
		let synth_id = synth.id;
		let kick = Track::new("Kick", TrackKind::Audio);
		let kick_id = kick.id;
		let mut pad = Track::new("Pad", TrackKind::Instrument).with_instrument(synth);
		let eq = Device::builtin("eq", "EQ");
		let eq_id = eq.id;
		pad.channel.inserts.push(eq);
		let pad_id = pad.id;
		for track in [pad, kick] {
			session
				.document_mut()
				.execute(Command::AddTrack { track, index: None })
				.unwrap();
		}
		let args: SetModulatorsArgs = serde_json::from_value(serde_json::json!({
			"track_id": pad_id, "device_id": synth_id,
			"modulators": [{"type": "lfo", "shape": "triangle", "sync_beats": 0.5,
				"targets": [{"param": "filter_cutoff", "depth": 0.3}]}]
		}))
		.unwrap();
		let out = set_modulators(&mut session, args).unwrap();
		assert_eq!(out.modulators, ["LFO triangle 1/8 -> filter_cutoff +0.30"]);
		let json = serde_json::to_string(&out).unwrap();
		assert!(json.len() < 200, "{json}");
		let first = session
			.document()
			.project()
			.device(Some(pad_id), synth_id)
			.unwrap()
			.modulators[0]
			.id;
		// Unknown params list the valid ones.
		let bad: SetModulatorsArgs = serde_json::from_value(serde_json::json!({
			"track_id": pad_id, "device_id": synth_id,
			"modulators": [{"type": "lfo", "targets": [{"param": "filter_cutof", "depth": 0.3}]}]
		}))
		.unwrap();
		let err = set_modulators(&mut session, bad).unwrap_err().to_string();
		assert!(
			err.contains("filter_cutof") && err.contains("filter_resonance"),
			"{err}"
		);
		// Keeps the id by position; an envelope keyed by the kick connects the sidechain
		// in the same undo step.
		let keyed: SetModulatorsArgs = serde_json::from_value(serde_json::json!({
			"track_id": pad_id, "device_id": eq_id, "sidechain_track_id": kick_id,
			"modulators": [{"type": "envelope", "source": "sidechain", "release_ms": 80,
				"targets": [{"param": "peak2_gain", "depth": -0.2}]}]
		}))
		.unwrap();
		let out = set_modulators(&mut session, keyed).unwrap();
		assert!(
			out.modulators[0].starts_with("Envelope sidechain"),
			"{:?}",
			out.modulators
		);
		let project = session.document().project();
		assert_eq!(
			project
				.device(Some(pad_id), eq_id)
				.unwrap()
				.sidechain
				.unwrap()
				.track,
			kick_id
		);
		let summary = serde_json::to_string(&project.summary()).unwrap();
		assert!(summary.contains("LFO triangle 1/8 -> filter_cutoff +0.30"));
		assert_eq!(
			session.document().history_labels().last(),
			Some(&"Edit modulation")
		);
		let again: SetModulatorsArgs = serde_json::from_value(serde_json::json!({
			"track_id": pad_id, "device_id": synth_id,
			"modulators": [{"type": "lfo", "rate_hz": 2.0}]
		}))
		.unwrap();
		set_modulators(&mut session, again).unwrap();
		let project = session.document().project();
		assert_eq!(
			project.device(Some(pad_id), synth_id).unwrap().modulators[0].id,
			first
		);
		let drawn = |end: i8| {
			let mut levels = [0; cadenza_model::modulation::LFO_POINTS];
			levels[0] = -100;
			levels[16] = end;
			serde_json::from_value(serde_json::json!({
				"track_id": pad_id, "device_id": synth_id,
				"modulators": [{"type":"lfo", "shape":{"drawn":levels}, "retrigger":"note",
					"sync_beats":1.0, "targets":[{"param":"gain", "depth":0.1}]}]
			}))
			.unwrap()
		};
		let out = set_modulators(&mut session, drawn(100)).unwrap();
		assert_eq!(out.modulators, ["LFO drawn 1/4 retrig note -> gain +0.10"]);
		assert!(set_modulators(&mut session, drawn(101)).is_err());
		let project = session.document().project();
		let current = &project.device(Some(pad_id), synth_id).unwrap().modulators[0];
		assert_eq!(current.id, first);
		assert_eq!(current.describe(), out.modulators[0]);
	}
}
