//! Share only the selected instrument. All sample and manifest I/O runs on
//! background workers, outside the session lock and the audio callback.

use super::{AppState, ChangeKey, DeviceRef, Job, McpError, Path, PathBuf, tr, trf};
use cadenza_mcp::tools::presets::rack;

pub(super) enum Transfer {
	Export(Job<Result<PathBuf, McpError>>),
	Import(DeviceRef, ChangeKey, Job<Result<rack::Imported, McpError>>),
}

impl AppState {
	pub fn export_rack(&mut self, r: DeviceRef, parent: &Path) -> bool {
		if self.jobs.rack.is_some() || self.ai_locked() {
			return false;
		}
		let Some(device) = self.device(r).cloned() else {
			return false;
		};
		let parent = parent.to_owned();
		let job = Job::spawn("Export Rack", self.waker.clone(), move || {
			rack::export(&device, &parent)
		});
		self.jobs.rack = Some(Transfer::Export(job));
		true
	}

	pub fn import_rack(&mut self, r: DeviceRef, folder: &Path) -> bool {
		if self.jobs.rack.is_some() || self.ai_locked() {
			return false;
		}
		let folder = folder.to_owned();
		let store = self.session().preset_dir().to_owned();
		let job = Job::spawn("Import Rack", self.waker.clone(), move || {
			rack::read(&folder, &store)
		});
		self.jobs.rack = Some(Transfer::Import(r, self.session_key, job));
		true
	}

	pub(super) fn poll_rack(&mut self) {
		let Some(job) = &self.jobs.rack else { return };
		let stopped = || McpError::Invalid(tr("Rack worker stopped").to_owned());
		let result = match job {
			Transfer::Export(job) => {
				let Some(ready) = job.poll() else { return };
				ready.unwrap_or_else(|| Err(stopped())).map(|dir| {
					self.notices
						.info(trf("Exported Rack to {path}", &[("path", &dir.display())]));
				})
			}
			Transfer::Import(r, key, job) => {
				if self.ai.busy() {
					return;
				}
				let (r, key) = (*r, *key);
				let Some(ready) = job.poll() else { return };
				ready.unwrap_or_else(|| Err(stopped())).map(|patch| {
					if self
						.edit_session(|s| {
							if s.change_key() != key {
								return Err(McpError::Invalid(
									tr("Project changed during Rack import. Import again.")
										.to_owned(),
								));
							}
							patch.apply(s, r.track, r.device)
						})
						.is_some()
					{
						self.loaded_presets.remove(&r.device);
						self.notices.info(tr("Imported Rack"));
					}
				})
			}
		};
		self.jobs.rack = None;
		if let Err(error) = result {
			self.notices.error(error.to_string());
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Device, Document, Project, Track, TrackKind};
	use std::time::{Duration, Instant};

	fn finish(state: &mut AppState) {
		let start = Instant::now();
		while state.jobs.rack.is_some() {
			assert!(start.elapsed() < Duration::from_secs(5));
			state.poll_rack();
			std::thread::sleep(Duration::from_millis(1));
		}
	}

	#[test]
	fn reopening_the_same_file_invalidates_a_pending_import() {
		let root = tempfile::tempdir().unwrap();
		let device = Device::builtin("instrument_rack", "Rack");
		let track = Track::new("One", TrackKind::Instrument).with_instrument(device.clone());
		let r = DeviceRef {
			track: Some(track.id),
			device: device.id,
		};
		let mut project = Project::new("Original");
		project.tracks.push(track);
		let bundle = rack::export(&device.with_param("macro1", 53.), root.path()).unwrap();
		let mut state = AppState::headless();
		state.session().set_preset_dir(root.path().join("presets"));
		state.session().reset(Document::new(project.clone()), None);
		state.sync_session(true);
		assert!(state.import_rack(r, &bundle));
		assert!(!state.import_rack(r, &bundle));
		// An unrelated session owner reopened the same IDs and revision.
		state.session().reset(Document::new(project.clone()), None);
		finish(&mut state);
		assert_eq!(state.project(), &project);
		assert!(state.document().history_labels().is_empty());
		assert!(state.import_rack(r, &bundle));
		finish(&mut state);
		assert_eq!(state.device(r).unwrap().params["macro1"], 53.);
		assert_eq!(state.document().history_labels().len(), 1);
		state.undo();
		assert_eq!(state.project(), &project);
		state.redo();
		assert_eq!(state.device(r).unwrap().params["macro1"], 53.);
	}
}
