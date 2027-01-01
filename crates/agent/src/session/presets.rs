//! A single confirmed write from the isolated editor. The provider cannot enumerate
//! the user library, choose a path, read an existing patch or overwrite it.

use std::sync::{Arc, Mutex};

use cadenza_mcp::tools::presets::{SavePresetArgs, save_preset};
use cadenza_mcp::{Session, SharedSession};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::CancelToken;

#[derive(Clone, Debug)]
pub struct PresetRequest {
	pub id: u64,
	pub project: String,
	pub track: Option<String>,
	pub device: String,
	pub name: String,
	pub zones: usize,
}

#[derive(Default)]
struct Pending {
	next: u64,
	request: Option<(PresetRequest, oneshot::Sender<bool>)>,
}

/// Shared by the F10 window and its worker. Each decision covers one device at
/// one document revision. Audio sharing permissions have no effect on saves.
#[derive(Default, Clone)]
pub struct PresetAccess(Arc<Mutex<Pending>>);

impl PresetAccess {
	fn state(&self) -> std::sync::MutexGuard<'_, Pending> {
		let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
		// Dropping the host future (e.g. on provider disconnect) also
		// withdraws its permission prompt.
		state.request.take_if(|(_, sender)| sender.is_closed());
		state
	}

	pub fn pending(&self) -> Option<PresetRequest> {
		self.state().request.as_ref().map(|(r, _)| r.clone())
	}

	pub fn answer(&self, id: u64, allow: bool) -> bool {
		self.state()
			.request
			.take_if(|(r, _)| r.id == id)
			.is_some_and(|(_, sender)| sender.send(allow).is_ok())
	}

	pub(super) async fn save(
		&self,
		session: &SharedSession,
		arguments: &str,
		cancel: &CancelToken,
	) -> Result<Value, String> {
		let args: SavePresetArgs = serde_json::from_str(arguments)
			.map_err(|_| "Supply the device_id, track_id for track devices and a preset name.")?;
		let name = args.name.trim();
		if args.overwrite
			|| name.is_empty()
			|| name.chars().count() > 100
			|| name.starts_with('.')
			|| !name
				.chars()
				.all(|c| c.is_alphanumeric() || " -_.()+".contains(c))
		{
			return Err("Use a new name (1–100 letters, digits, spaces or -_.()+). Overwriting is disabled.".into());
		}
		let (key, folder, mut request) = {
			let s = session.lock().map_err(|_| "Project unavailable.")?;
			let project = s.document().project();
			let device = project
				.device(args.track_id, args.device_id)
				.ok_or("Check the track and device IDs in get_project.")?;
			let id = device
				.builtin_id()
				.filter(|id| id.trim() == *id && !cadenza_mcp::convert::needs_catalog(id))
				.ok_or("Only built-in devices can be saved here.")?;
			(
				s.change_key(),
				s.preset_dir().to_owned(),
				PresetRequest {
					id: 0,
					project: project.name.clone(),
					track: args
						.track_id
						.and_then(|id| project.track(id))
						.map(|t| t.name.clone()),
					device: id.to_owned(),
					name: name.to_owned(),
					zones: device.zones.len(),
				},
			)
		};
		let (send, reply) = oneshot::channel();
		let id = {
			let mut state = self.state();
			if state.request.is_some() {
				return Err("Another preset decision is pending.".to_owned());
			}
			state.next += 1;
			request.id = state.next;
			state.request = Some((request, send));
			state.next
		};
		let approved = tokio::select! {
			biased;
			_ = cancel.cancelled() => false,
			decision = reply => matches!(decision, Ok(true)),
		};
		self.state().request.take_if(|(r, _)| r.id == id);
		if !approved {
			return Err("Preset save declined. Do not retry.".into());
		}
		// Check and capture the approved revision together. File sync can be slow
		// and must never hold the editor's session lock.
		let project = {
			let s = session.lock().map_err(|_| "Project unavailable.")?;
			if cancel.is_cancelled() || s.change_key() != key || s.preset_dir() != folder {
				return Err("The request or project changed. Preset not saved.".into());
			}
			s.document().project().clone()
		};
		let mut snapshot = Session::new();
		snapshot.reset(cadenza_model::Document::new(project), None);
		snapshot.set_preset_dir(folder);
		let result = json!({"saved":true,"name":name});
		// Avoid disclosing absolute local paths, even in errors.
		save_preset(&mut snapshot, args)
			.map_err(|_| "Could not save this preset. Check the name and library in the editor.")?;
		Ok(result)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{Command, Device, DeviceKind, Document, Project};

	#[tokio::test]
	async fn only_a_current_explicit_confirmation_can_write_a_new_builtin_preset() {
		let dir = tempfile::tempdir().unwrap();
		let folder = dir.path().join("presets");
		let mut project = Project::new("Verse");
		let tape = Device::builtin("vintage", "Vintage");
		let mut plugin = tape.clone();
		plugin.kind = DeviceKind::Clap {
			plugin_id: "fixture".into(),
			path: dir.path().join("fixture.clap"),
		};
		let patch = json!({"device_id":tape.id,"name":"Verse Tape"});
		let args = patch.to_string();
		project.master.inserts.push(tape);
		let mut studio = Session::new();
		studio.reset(Document::new(project.clone()), None);
		studio.set_preset_dir(&folder);
		let session = studio.into_shared();
		let gate = PresetAccess::default();
		let cancel = CancelToken::new();
		for (field, value) in [("overwrite", json!(true)), ("name", json!("../bad"))] {
			let mut invalid = patch.clone();
			invalid[field] = value;
			assert!(
				gate.save(&session, &invalid.to_string(), &cancel)
					.await
					.is_err()
			);
			assert!(gate.pending().is_none());
		}
		for action in ["decline", "edit", "stop"] {
			let cancel = CancelToken::new();
			let decide = async {
				tokio::task::yield_now().await;
				let request = gate.pending().unwrap();
				assert!(request.track.is_none());
				assert!(!gate.answer(request.id + 1, true));
				match action {
					"decline" => assert!(gate.answer(request.id, false)),
					"edit" => {
						session
							.lock()
							.unwrap()
							.document_mut()
							.execute(Command::SetTempo {
								tick: Tick::ZERO,
								bpm: 73.,
							})
							.unwrap();
						assert!(gate.answer(request.id, true));
					}
					_ => cancel.cancel(),
				}
			};
			let (saved, ()) = tokio::join!(gate.save(&session, &args, &cancel), decide);
			assert!(saved.is_err());
			assert!(gate.pending().is_none());
			assert!(!folder.exists());
		}
		// Simulate abandoning a prompt without an explicit cancellation.
		assert!(
			futures_util::FutureExt::now_or_never(gate.save(&session, &args, &cancel)).is_none()
		);
		assert!(gate.pending().is_none());
		project.master.inserts[0] = plugin;
		session.lock().unwrap().reset(Document::new(project), None);
		assert!(
			gate.save(&session, &args, &cancel)
				.await
				.unwrap_err()
				.contains("built-in")
		);
		assert!(!folder.exists());
	}
}
