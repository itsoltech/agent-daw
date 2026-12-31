//! Opt-in relocation of existing CLAP/VST3 devices. Never scan, load or save a plugin here.

use cadenza_core::{ParamTarget, TrackId};
use cadenza_model::{AutomationLane, Command, Device, DeviceKind, Document, Project};
use cadenza_plugin_host::catalog::PluginResolutionError;
use cadenza_plugin_host::{PluginCatalog, PluginDescriptor, PluginRole};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::convert::{plugin_identity, plugin_param_in_range, qualified_plugin_id};
use crate::{McpError, Session};

pub const RELINK_PLUGINS_LABEL: &str = "Relink plugins";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RelinkPluginsArgs {
	/// Preview changes by default. Set false to apply verified replacements in one undo step.
	#[serde(default)]
	pub dry_run: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PluginRelink {
	pub device_id: String,
	pub name: String,
	/// Exact format and ID, e.g. "clap:org.example.synth".
	pub plugin_id: String,
	pub from: String,
	pub to: String,
	/// Version reported by the local scan. Projects do not record the original version.
	pub installed_version: String,
	/// The encoded state is carried over unchanged. Only the plugin can verify its contents.
	pub has_state: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct UnresolvedPlugin {
	pub device_id: String,
	pub name: String,
	pub plugin_id: String,
	pub path: String,
	pub reason: String,
	pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RelinkPluginsOutput {
	pub dry_run: bool,
	pub already_linked: usize,
	/// Proposed changes when dry_run is true, otherwise the applied changes.
	pub relinked: Vec<PluginRelink>,
	/// These devices retain the original plugin reference and all settings.
	pub unresolved: Vec<UnresolvedPlugin>,
}

impl RelinkPluginsOutput {
	pub fn summary(&self) -> String {
		let action = if self.dry_run {
			"can be relinked"
		} else {
			"relinked"
		};
		let mut text = format!(
			"{} plugin devices {action}, {} already linked, {} unresolved.",
			self.relinked.len(),
			self.already_linked,
			self.unresolved.len()
		);
		if let Some(first) = self.unresolved.first() {
			text.push_str(&format!(
				" {} ({}) — {}",
				first.name, first.plugin_id, first.reason
			));
		}
		text
	}
}

/// Inspect every instrument, insert and master effect without mutating the project.
pub fn plan_plugin_relinks(project: &Project, catalog: &PluginCatalog) -> RelinkPluginsOutput {
	plan(project, catalog, true).0
}

/// Recompute the plan on each invocation so a preview cannot authorize a stale path.
pub fn relink_document_plugins(
	document: &mut Document,
	catalog: &PluginCatalog,
	dry_run: bool,
) -> Result<RelinkPluginsOutput, McpError> {
	let (report, commands) = plan(document.project(), catalog, dry_run);
	if !commands.is_empty() {
		document.execute(Command::Batch {
			label: RELINK_PLUGINS_LABEL.into(),
			commands,
		})?;
	}
	Ok(report)
}

pub fn relink_plugins(
	session: &mut Session,
	args: RelinkPluginsArgs,
) -> Result<RelinkPluginsOutput, McpError> {
	let catalog = session.plugins();
	relink_document_plugins(
		session.document_mut(),
		&catalog,
		args.dry_run.unwrap_or(true),
	)
}

#[derive(Clone, Copy)]
enum Slot {
	Instrument(TrackId),
	Insert(Option<TrackId>, usize),
}

fn plan(
	project: &Project,
	catalog: &PluginCatalog,
	dry_run: bool,
) -> (RelinkPluginsOutput, Vec<Command>) {
	let mut report = RelinkPluginsOutput {
		dry_run,
		already_linked: 0,
		relinked: Vec::new(),
		unresolved: Vec::new(),
	};
	let mut commands = Vec::new();
	let mut visit = |device: &Device, slot| {
		let Some((format, id, path)) = plugin_identity(device) else {
			return;
		};
		let unresolved = |reason, candidates| UnresolvedPlugin {
			device_id: device.id.to_string(),
			name: device.name.clone(),
			plugin_id: qualified_plugin_id(format, id),
			path: path.display().to_string(),
			reason,
			candidates,
		};
		let desc = match catalog.resolve_project_plugin(format, id, path) {
			Ok(desc) => desc,
			Err(err) => {
				let candidates = match &err {
					PluginResolutionError::Ambiguous(paths) => {
						paths.iter().map(|p| p.display().to_string()).collect()
					}
					PluginResolutionError::Unverified(p) => vec![p.display().to_string()],
					_ => Vec::new(),
				};
				report
					.unresolved
					.push(unresolved(err.to_string(), candidates));
				return;
			}
		};
		if let Err(reason) = check_settings(project, device, slot, desc) {
			report
				.unresolved
				.push(unresolved(reason, vec![desc.path.display().to_string()]));
			return;
		}
		if desc.path == path {
			report.already_linked += 1;
			return;
		}
		report.relinked.push(PluginRelink {
			device_id: device.id.to_string(),
			name: device.name.clone(),
			plugin_id: qualified_plugin_id(format, id),
			from: path.display().to_string(),
			to: desc.path.display().to_string(),
			installed_version: desc.version.clone(),
			has_state: device.state.is_some(),
		});
		if dry_run {
			return;
		}
		let mut updated = device.clone();
		match &mut updated.kind {
			DeviceKind::Clap { path, .. } | DeviceKind::Vst3 { path, .. } => {
				path.clone_from(&desc.path);
			}
			DeviceKind::Builtin { .. } => unreachable!(),
		}
		match slot {
			Slot::Instrument(track) => commands.push(Command::SetInstrument {
				track,
				device: Some(updated),
			}),
			Slot::Insert(track, index) => {
				commands.push(Command::RemoveDevice {
					track,
					device: device.id,
				});
				commands.push(Command::InsertDevice {
					track,
					device: updated,
					index: Some(index),
				});
				// RemoveDevice also removes the insert's automation lanes. The model
				// disallows MIDI learn mappings on third-party plugin parameters.
				commands.extend(
					lanes(project, device).map(|(lane, _)| Command::SetAutomation {
						address: lane.address.clone(),
						points: lane.points.clone(),
					}),
				);
			}
		}
	};
	for track in &project.tracks {
		if let Some(device) = &track.instrument {
			visit(device, Slot::Instrument(track.id));
		}
		for (index, device) in track.channel.inserts.iter().enumerate() {
			visit(device, Slot::Insert(Some(track.id), index));
		}
	}
	for (index, device) in project.master.inserts.iter().enumerate() {
		visit(device, Slot::Insert(None, index));
	}
	(report, commands)
}

fn lanes<'a>(
	project: &'a Project,
	device: &Device,
) -> impl Iterator<Item = (&'a AutomationLane, &'a str)> {
	let id = device.id;
	project
		.automation
		.iter()
		.filter_map(move |lane| match &lane.address.target {
			ParamTarget::Device { device, param } if *device == id => Some((lane, param.as_str())),
			_ => None,
		})
}

/// Match stable parameter IDs only. Name aliases and clamping would change the sound.
fn check_settings(
	project: &Project,
	device: &Device,
	slot: Slot,
	desc: &PluginDescriptor,
) -> Result<(), String> {
	let incompatible = |what: &str| {
		format!(
			"{what} is incompatible with the local plugin. Install the original version and rescan."
		)
	};
	let role = match slot {
		Slot::Instrument(_) => PluginRole::Instrument,
		Slot::Insert(..) => PluginRole::Effect,
	};
	if desc.role != role {
		return Err(incompatible("The device role"));
	}
	if device.sidechain.is_some() && desc.sidechain_channels == 0 {
		return Err(incompatible("The sidechain input"));
	}
	if device.midi_input.is_some() && !desc.note_input {
		return Err(incompatible("The MIDI input"));
	}
	if device
		.aux_outputs
		.iter()
		.any(|r| r.port as usize > desc.aux_outputs.len())
	{
		return Err(incompatible("An extra output route"));
	}
	let param = |id: &str| {
		let mut matches = desc.params.iter().filter(|p| p.id == id);
		match (matches.next(), matches.next()) {
			(Some(p), None) => Ok(p),
			_ => Err(incompatible(&format!("Saved parameter '{id}'"))),
		}
	};
	for (id, value) in &device.params {
		if !plugin_param_in_range(param(id)?, *value) {
			return Err(incompatible(&format!(
				"Saved value {value} for parameter '{id}'"
			)));
		}
	}
	for (lane, id) in lanes(project, device) {
		let p = param(id)?;
		if !p.automatable
			|| lane.points.is_empty()
			|| lane
				.points
				.iter()
				.any(|v| !plugin_param_in_range(p, v.value))
		{
			return Err(incompatible(&format!("Automation for parameter '{id}'")));
		}
	}
	if let Some(state) = device.state.as_deref() {
		desc.validate_project_state(state)
			.map_err(|e| format!("Invalid saved plugin state ({e}). Restore it from a backup."))?;
	}
	Ok(())
}
