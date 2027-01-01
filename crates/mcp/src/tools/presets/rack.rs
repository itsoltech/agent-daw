//! Portable instrument patches. Only the explicit Export action renders sample
//! copies. Normal user presets and plugin state retain their existing formats.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use cadenza_core::{DeviceId, ModulatorId, TrackId};
use cadenza_model::{Device, SampleRef, sample::MAX_ZONES};
use serde::{Deserialize, Serialize};

use super::{LoadPresetArgs, LoadPresetOutput, PresetSource, UserPreset, io_err};
use crate::tools::portable::{check_directory, hash_file};
use crate::{McpError, Session};

const MANIFEST: &str = "rack.json";
const ID: &str = "instrument_rack";
const MAX_SAMPLE_BYTES: u64 = 128 << 20;
const MAX_TOTAL_BYTES: u64 = 512 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
	version: u32,
	patch: UserPreset,
}

fn invalid(message: &str) -> McpError {
	McpError::Invalid(format!("Rack preset: {message}"))
}

fn file_size(path: &Path, limit: u64) -> Result<u64, McpError> {
	let meta = path.symlink_metadata().map_err(|e| io_err(path, e))?;
	if !meta.is_file() || meta.len() > limit {
		return Err(invalid("expected a regular file within the size limit"));
	}
	Ok(meta.len())
}

fn audio_size(path: &Path, bundled: bool) -> Result<u64, McpError> {
	let info = cadenza_audio_io::probe(path).map_err(|e| io_err(path, e))?;
	if bundled && (info.format != cadenza_audio_io::AudioFormat::Wav || info.codec != "pcm_f32le") {
		return Err(invalid("expected a 32-bit floating-point WAV"));
	}
	let bytes = info.frames.saturating_mul(4 * u64::from(info.channels));
	if !(1..=8).contains(&info.channels)
		|| !(8000..=384000).contains(&info.sample_rate)
		|| !(1..=MAX_SAMPLE_BYTES - 128).contains(&bytes)
	{
		return Err(invalid("unsupported sample format or length"));
	}
	Ok(bytes)
}

fn content_name(path: &Path) -> Result<String, McpError> {
	use std::fmt::Write;
	let mut name = String::with_capacity(68);
	for b in hash_file(path)? {
		write!(name, "{b:02x}").unwrap();
	}
	name.push_str(".wav");
	Ok(name)
}

/// Export only the current Rack. No track labels, inserts, other presets,
/// original file names, tags or absolute paths are included. Keep every zone,
/// including alternate takes and velocity layers that did not play recently.
pub fn export(device: &Device, parent: &Path) -> Result<PathBuf, McpError> {
	if device.builtin_id() != Some(ID) {
		return Err(invalid("select an Instrument Rack"));
	}
	let folder = tempfile::Builder::new()
		.prefix("Rack-")
		.tempdir_in(parent)
		.map_err(|e| io_err(parent, e))?;
	let root = folder.path();
	let mut patch = UserPreset {
		format_version: super::PRESET_FORMAT_VERSION,
		device: ID.into(),
		name: "Imported Rack".into(),
		params: device.params.clone(),
		zones: device.zones.clone(),
		modulators: device.modulators.clone(),
		state: None,
	};
	for m in &mut patch.modulators {
		m.id = ModulatorId::new();
	}
	let mut sources = HashMap::<PathBuf, String>::new();
	let mut bytes = 0;
	for zone in &mut patch.zones {
		let from = &zone.sample.path;
		if !sources.contains_key(from) {
			bytes += audio_size(from, false)? + 128;
			if bytes > MAX_TOTAL_BYTES {
				return Err(invalid("sample data exceeds 512 MiB"));
			}
			let data = cadenza_audio_io::decode_file(from).map_err(|e| io_err(from, e))?;
			let pending = root.join("audio.part");
			let format =
				cadenza_audio_io::ExportOptions::wav(cadenza_audio_io::WavSampleFormat::Float32);
			cadenza_audio_io::export(&data, &pending, &format).map_err(|e| io_err(from, e))?;
			let name = content_name(&pending)?;
			let target = root.join(&name);
			if target.exists() {
				fs::remove_file(&pending).map_err(|e| io_err(&pending, e))?;
			} else {
				fs::rename(&pending, &target).map_err(|e| io_err(&target, e))?;
			}
			sources.insert(from.clone(), name);
		}
		zone.sample = SampleRef::new(&sources[from]);
	}
	let manifest = root.join(MANIFEST);
	let json = serde_json::to_vec_pretty(&Bundle { version: 1, patch })
		.map_err(|e| io_err(&manifest, e))?;
	fs::write(&manifest, json).map_err(|e| io_err(&manifest, e))?;
	Ok(folder.keep())
}

/// Prepared off the UI thread, applied only if the destination document is
/// still the same revision. Sample copies live independently of the sender.
pub struct Imported {
	patch: UserPreset,
	manifest: PathBuf,
}

pub fn read(folder: &Path, preset_dir: &Path) -> Result<Imported, McpError> {
	check_directory(folder)?;
	let manifest = folder.join(MANIFEST);
	file_size(&manifest, 2 << 20)?;
	let data = fs::read(&manifest).map_err(|e| io_err(&manifest, e))?;
	let Bundle { version, mut patch } =
		serde_json::from_slice(&data).map_err(|e| io_err(&manifest, e))?;
	if version != 1
		|| patch.format_version != super::PRESET_FORMAT_VERSION
		|| patch.device != ID
		|| patch.state.is_some()
		|| patch.zones.len() > MAX_ZONES
	{
		return Err(invalid("unsupported manifest"));
	}
	patch.name = "Imported Rack".into();
	for (id, value) in &patch.params {
		super::check_param_range(cadenza_dsp::device_info(ID), id, *value)?;
	}
	let base = std::path::absolute(preset_dir)
		.map_err(|e| io_err(preset_dir, e))?
		.join(ID);
	let store = base.join("Samples");
	let mut bytes = 0;
	let mut copies = HashMap::<String, PathBuf>::new();
	let mut staged = Vec::new();
	for zone in &mut patch.zones {
		let name = zone
			.sample
			.path
			.to_str()
			.ok_or_else(|| invalid("invalid sample name"))?;
		if !name
			.strip_suffix(".wav")
			.is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
		{
			return Err(invalid("expected a local sample digest"));
		}
		if let Some(path) = copies.get(name) {
			zone.sample = SampleRef::new(path);
			continue;
		}
		let source = folder.join(name);
		let size = file_size(&source, MAX_SAMPLE_BYTES)?;
		bytes += size;
		if bytes > MAX_TOTAL_BYTES {
			return Err(invalid("sample data exceeds 512 MiB"));
		}
		check_directory(&base)?;
		check_directory(&store)?;
		fs::create_dir_all(&store).map_err(|e| io_err(&store, e))?;
		let pending = tempfile::NamedTempFile::new_in(&store).map_err(|e| io_err(&store, e))?;
		// Copy data only. Do not copy permissions from the sender's file or
		// accept a file that has grown beyond the size charged to the budget.
		use std::io::Read;
		let file = fs::File::open(&source).map_err(|e| io_err(&source, e))?;
		let written = std::io::copy(&mut file.take(size + 1), &mut pending.as_file())
			.map_err(|e| io_err(&source, e))?;
		if written != size
			|| content_name(pending.path())? != name
			|| audio_size(pending.path(), true)? > size
		{
			return Err(invalid("sample integrity check failed"));
		}
		let path = store.join(name);
		staged.push((pending, path.clone(), name.to_owned()));
		copies.insert(name.to_owned(), path.clone());
		zone.sample = SampleRef::new(path);
	}
	// No final sample files are created until every dependency has been checked.
	for (pending, path, name) in staged {
		if let Err(error) = pending.persist_noclobber(&path) {
			if error.error.kind() != std::io::ErrorKind::AlreadyExists {
				return Err(io_err(&path, error.error));
			}
			file_size(&path, MAX_SAMPLE_BYTES)?;
			if content_name(&path)? != name {
				return Err(invalid("a local copy has changed"));
			}
		}
	}
	Ok(Imported { patch, manifest })
}

impl Imported {
	/// Apply the same parameter, modulation and zone checks and single undo
	/// step as a local preset. Never create a new instrument implicitly.
	pub fn apply(
		self,
		session: &mut Session,
		track_id: Option<TrackId>,
		device_id: DeviceId,
	) -> Result<LoadPresetOutput, McpError> {
		let device = super::find_device(session, track_id, device_id)?;
		let source = PresetSource::User;
		let args = LoadPresetArgs {
			track_id,
			device_id,
			source: Some(source),
			name: self.patch.name.clone(),
		};
		super::apply_selected(
			session,
			args,
			device,
			source,
			None,
			Some((self.patch, self.manifest)),
		)
	}
}
