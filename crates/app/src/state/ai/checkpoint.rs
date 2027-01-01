//! Project-local AI checkpoints. A short JSON header and the full project share one
//! atomic file, so listing and pruning need only read the headers. The project keeps
//! its in-memory asset paths, independent of where the checkpoint is stored.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use cadenza_model::{FORMAT_VERSION, Project};
use serde::{Deserialize, Serialize};

use crate::i18n::{tr, trf};
use crate::state::AppState;

const KEEP: usize = 32;
const MAX_HEADER: u64 = 64 * 1024;
const SUFFIX: &str = ".jsonl";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
	pub id: String,
	pub label: String,
	/// Unix seconds.
	pub timestamp: u64,
	pub fingerprint: String,
}

#[derive(Serialize, Deserialize)]
struct Header {
	checkpoint: Checkpoint,
	bytes: u64,
}

/// FNV-1a, as for the model's freeze fingerprints. Project uses ordered maps,
/// so serialization is deterministic.
fn digest(bytes: &[u8]) -> String {
	let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
		(h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
	});
	format!("{hash:016x}")
}

/// A failed serialization must still differ from the ledger's initial empty string,
/// so the worker attempts a save and reports the error before editing.
pub fn fingerprint(project: &Project) -> String {
	digest(&serde_json::to_vec(project).unwrap_or_default())
}

fn invalid() -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, tr("Invalid checkpoint"))
}

fn checked_metadata(path: &Path) -> io::Result<fs::Metadata> {
	let meta = path.symlink_metadata()?;
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt;
		// FILE_ATTRIBUTE_REPARSE_POINT also rejects directory junctions.
		if meta.file_attributes() & 0x400 != 0 {
			return Err(invalid());
		}
	}
	if meta.is_symlink() {
		return Err(invalid());
	}
	Ok(meta)
}

fn directory(root: &Path, create: bool) -> io::Result<PathBuf> {
	let dir = root.join("checkpoints");
	let mut builder = fs::DirBuilder::new();
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		builder.mode(0o700);
	}
	// Check the project root before creating anything below it.
	for path in [root, &dir] {
		if create {
			builder.recursive(true).create(path)?;
		}
		if !checked_metadata(path)?.is_dir() {
			return Err(invalid());
		}
	}
	Ok(dir)
}

fn open(dir: &Path, id: &str) -> io::Result<(Checkpoint, BufReader<File>)> {
	// Never treat an ID supplied by chat history or a file header as a path.
	if id.len() != 48
		|| !id
			.bytes()
			.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
	{
		return Err(invalid());
	}
	let path = dir.join(format!("{id}{SUFFIX}"));
	let meta = checked_metadata(&path)?;
	if !meta.is_file() {
		return Err(invalid());
	}
	let file = File::open(path)?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::MetadataExt;
		let opened = file.metadata()?;
		if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
			return Err(invalid());
		}
	}
	let mut reader = BufReader::new(file);
	let mut line = Vec::new();
	reader
		.by_ref()
		.take(MAX_HEADER)
		.read_until(b'\n', &mut line)?;
	let header: Header = serde_json::from_slice(&line)?;
	if line.last() != Some(&b'\n')
		|| header.checkpoint.id != id
		|| header.bytes == 0
		|| meta.len().checked_sub(line.len() as u64) != Some(header.bytes)
	{
		return Err(invalid());
	}
	Ok((header.checkpoint, reader))
}

/// Newest first. Ignore unrelated files, broken entries and unfinished writes.
pub fn list(root: &Path) -> Vec<Checkpoint> {
	let Ok(dir) = directory(root, false) else {
		return Vec::new();
	};
	let Ok(entries) = fs::read_dir(&dir) else {
		return Vec::new();
	};
	let mut checkpoints: Vec<_> = entries
		.flatten()
		.filter_map(|entry| {
			let name = entry.file_name();
			let id = name.to_str()?.strip_suffix(SUFFIX)?;
			Some(open(&dir, id).ok()?.0)
		})
		.collect();
	checkpoints.sort_unstable_by(|a, b| b.id.cmp(&a.id));
	checkpoints
}

pub fn save(root: &Path, project: &Project, label: &str) -> Result<Checkpoint, String> {
	project.validate().map_err(|e| e.to_string())?;
	store(root, project, label).map_err(|e| trf("Could not save checkpoint: {e}", &[("e", &e)]))
}

fn store(root: &Path, project: &Project, label: &str) -> io::Result<Checkpoint> {
	static NEXT: AtomicU32 = AtomicU32::new(0);
	if !(1..=FORMAT_VERSION).contains(&project.format_version) {
		return Err(invalid());
	}
	let bytes = serde_json::to_vec(project)?;
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default();
	// Sort by full clock resolution, with distinct IDs even on coarse clocks.
	let id = format!(
		"{:032x}{:08x}{:08x}",
		now.as_nanos(),
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	);
	let header = Header {
		checkpoint: Checkpoint {
			id,
			label: label.into(),
			timestamp: now.as_secs(),
			fingerprint: digest(&bytes),
		},
		bytes: bytes.len() as u64,
	};
	let line = serde_json::to_vec(&header)?;
	if line.len() as u64 >= MAX_HEADER {
		return Err(invalid());
	}
	let checkpoint = header.checkpoint;
	let dir = directory(root, true)?;
	let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
	temp.write_all(&line)?;
	temp.write_all(b"\n")?;
	temp.write_all(&bytes)?;
	temp.as_file().sync_all()?;
	temp.persist_noclobber(dir.join(format!("{}{SUFFIX}", checkpoint.id)))?;
	#[cfg(unix)]
	File::open(&dir)?.sync_all()?;

	// Publish before pruning. Keep this save even if the system clock moved back.
	for old in list(root)
		.into_iter()
		.filter(|c| c.id != checkpoint.id)
		.skip(KEEP - 1)
	{
		let _ = fs::remove_file(dir.join(format!("{}{SUFFIX}", old.id)));
	}
	Ok(checkpoint)
}

/// Retire only the previous intermediate image of the same running stage.
/// A crashed worker leaves its latest recovery image available in Checkpoints.
pub(super) fn retire(root: &Path, checkpoint: &Checkpoint) {
	if let Ok(dir) = directory(root, false)
		&& let Ok((stored, _)) = open(&dir, &checkpoint.id)
		&& stored == *checkpoint
	{
		let _ = fs::remove_file(dir.join(format!("{}{SUFFIX}", checkpoint.id)));
	}
}

pub fn load(root: &Path, checkpoint: &Checkpoint) -> Result<Project, String> {
	let read = || -> io::Result<String> {
		let (stored, mut reader) = open(&directory(root, false)?, &checkpoint.id)?;
		if stored != *checkpoint {
			return Err(invalid());
		}
		let mut json = String::new();
		reader.read_to_string(&mut json)?;
		if digest(json.as_bytes()) != checkpoint.fingerprint {
			return Err(invalid());
		}
		Ok(json)
	};
	let json = read().map_err(|e| trf("Could not load checkpoint: {e}", &[("e", &e)]))?;
	Project::from_json_str(&json).map_err(|e| e.to_string())
}

/// One ordinary document edit. Preserve the session epoch, project path and chat.
pub fn restore(state: &mut AppState, project: Project) -> Result<(), String> {
	if state.ai.busy() || state.is_recording() {
		return Err(
			tr("Wait for the AI or recording to finish before restoring a checkpoint.").into(),
		);
	}
	{
		let mut session = state.session();
		if session.change_key() != state.session_key || session.path() != state.path() {
			return Err(tr("The project changed. Select the checkpoint again.").into());
		}
		session
			.document_mut()
			.restore_snapshot(project, tr("Restore checkpoint"))
			.map_err(|e| e.to_string())?;
	}
	state.keep_ai_changes();
	state.sync_session(true);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{Clip, Command, Device, Document, SampleZone, Track, TrackKind};
	use tempfile::tempdir;

	fn file(root: &Path, checkpoint: &Checkpoint) -> PathBuf {
		root.join("checkpoints")
			.join(format!("{}{SUFFIX}", checkpoint.id))
	}

	#[test]
	fn fingerprint_is_stable_for_the_same_serialized_song() {
		assert_eq!(fingerprint(&Project::new("Song")), "2f7e804bfcd13ec6");
	}

	#[cfg(unix)]
	#[test]
	fn an_unserializable_path_cannot_skip_the_first_snapshot() {
		use std::os::unix::ffi::OsStrExt;
		let dir = tempdir().unwrap();
		let mut song = Project::new("Song");
		let mut track = Track::new("Audio", TrackKind::Audio);
		let path = dir.path().join(std::ffi::OsStr::from_bytes(b"\xff.wav"));
		track
			.clips
			.push(Clip::audio("Take", Tick::ZERO, Tick(960), path));
		song.tracks.push(track);
		assert!(!fingerprint(&song).is_empty());
		assert!(save(dir.path(), &song, "Before").is_err());
		assert!(list(dir.path()).is_empty());
	}

	#[test]
	fn round_trip_preserves_audio_and_sampler_paths_without_touching_the_song() {
		let dir = tempdir().unwrap();
		let root = dir.path().join("app").join("project");
		let path = dir.path().join("Song.cdz");
		let audio = dir.path().join("vocals.wav");
		let sample = dir.path().join("piano.wav");
		fs::write(&audio, b"recording").unwrap();
		fs::write(&sample, b"sample").unwrap();
		let mut song = Project::new("Song");
		let mut voice = Track::new("Vocal", TrackKind::Audio);
		voice
			.clips
			.push(Clip::audio("Take", Tick::ZERO, Tick(960), &audio));
		let mut keys = Track::new("Keys", TrackKind::Instrument);
		let mut sampler = Device::builtin("sampler", "Sampler");
		let mut zone = SampleZone::full_keyboard(&sample, 60);
		// A real sample offset that loses precision without serde_json's float_roundtrip.
		zone.start = 4.0 / 44_100.0;
		sampler.zones.push(zone);
		keys.instrument = Some(sampler);
		song.tracks = vec![voice, keys];
		song.save_json(&path).unwrap();
		let disk = fs::read(&path).unwrap();
		let label = "../Mix\n\u{1f399}";
		assert!(list(&root).is_empty());
		assert!(!root.exists());
		let saved = save(&root, &song, label).unwrap();
		assert_eq!(saved.label, label);
		assert_eq!(saved.fingerprint, fingerprint(&song));
		assert_eq!(list(&root), std::slice::from_ref(&saved));
		let restored = load(&root, &saved).unwrap();
		assert_eq!(song, restored);
		assert_eq!(fingerprint(&restored), saved.fingerprint);
		assert!(restored.missing_files().is_empty());
		assert_eq!(fs::read(&path).unwrap(), disk);
		assert!(!cadenza_model::backup_path(&path).exists());
		assert_eq!(fs::read(&audio).unwrap(), b"recording");
		assert_eq!(fs::read(&sample).unwrap(), b"sample");
	}

	#[test]
	fn retention_keeps_the_latest_writes_and_leaves_other_files_alone() {
		let dir = tempdir().unwrap();
		let root = dir.path();
		let song = Project::new("Song");
		let first = save(root, &song, "Same").unwrap();
		let folder = root.join("checkpoints");
		let other = folder.join("anything.jsonl");
		fs::write(&other, "other file").unwrap();
		let mut newest = Vec::new();
		for _ in 0..KEEP {
			newest.push(save(root, &song, "Same").unwrap());
		}
		newest.reverse();
		assert_eq!(list(root), newest);
		assert!(!file(root, &first).exists());
		assert!(load(root, &first).is_err());
		assert_eq!(fs::read_to_string(other).unwrap(), "other file");
		assert_eq!(fs::read_dir(folder).unwrap().count(), KEEP + 1);
	}

	#[test]
	fn refuses_stale_foreign_corrupt_or_invalid_snapshots() {
		let dir = tempdir().unwrap();
		let root = dir.path();
		let mut song = Project::new("Song");
		let checkpoint = save(root, &song, "Before").unwrap();
		song.master.pan = 2.0;
		assert_ne!(fingerprint(&song), checkpoint.fingerprint);
		assert!(save(root, &song, "Invalid").is_err());
		assert!(load(&root.join("other"), &checkpoint).is_err());
		let mut forged = checkpoint.clone();
		forged.fingerprint.clear();
		assert!(load(root, &forged).is_err());
		forged.id = "../outside".into();
		assert!(load(root, &forged).is_err());
		let path = file(root, &checkpoint);
		let contents = fs::read_to_string(&path).unwrap();
		fs::write(&path, contents.replace("Song", "Edit")).unwrap();
		assert!(load(root, &checkpoint).is_err());
		fs::write(&path, &contents[..contents.len() - 1]).unwrap();
		assert!(load(root, &checkpoint).is_err());
		assert!(list(root).is_empty());
	}

	#[cfg(unix)]
	#[test]
	fn linked_roots_directories_and_files_cannot_redirect_checkpoints() {
		use std::os::unix::fs::symlink;
		let dir = tempdir().unwrap();
		let root = dir.path();
		let outside = tempdir().unwrap();
		let song = Project::new("Song");
		let linked = root.join("linked");
		symlink(outside.path(), &linked).unwrap();
		assert!(save(&linked, &song, "unsafe").is_err());
		let folder = root.join("checkpoints");
		symlink(outside.path(), &folder).unwrap();
		assert!(save(root, &song, "unsafe").is_err());
		assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
		fs::remove_file(folder).unwrap();
		let checkpoint = save(root, &song, "Before").unwrap();
		let path = file(root, &checkpoint);
		let target = outside.path().join("snapshot");
		fs::rename(&path, &target).unwrap();
		symlink(&target, &path).unwrap();
		assert!(list(root).is_empty());
		assert!(load(root, &checkpoint).is_err());
		assert!(target.is_file());
	}

	#[test]
	fn restore_is_an_edit_in_the_same_session_and_preserves_chat() {
		use crate::state::ai::ChatItem;
		let dir = tempdir().unwrap();
		let path = dir.path().join("Song.cdz");
		let original = Project::new("Song");
		original.save_json(&path).unwrap();
		let mut state = AppState::headless();
		state.load_document(Document::new(original.clone()), Some(path.clone()));
		state.ai.items.push(ChatItem::User("Keep this chat".into()));
		let chat = state.ai.items.clone();
		state.ai.input = "Unsent draft".into();
		let track = Track::new("Added", TrackKind::Audio);
		let id = track.id;
		assert!(state.apply(Command::AddTrack { track, index: None }));
		state.selection.select_track(id);
		let edited = state.project().clone();
		let (epoch, revision) = state.session_key;
		restore(&mut state, original.clone()).unwrap();
		assert_eq!(state.session_key, (epoch, revision + 1));
		assert_eq!(state.path(), Some(path.as_path()));
		assert_eq!(state.ai.items, chat);
		assert_eq!(state.ai.input, "Unsent draft");
		assert!(state.dirty);
		assert_eq!(state.selection.track, None);
		assert_eq!(state.project(), &original);
		state.undo();
		assert_eq!(state.project(), &edited);
		state.redo();
		assert_eq!(state.project(), &original);
	}

	#[test]
	fn restore_cannot_overwrite_a_different_session_between_syncs() {
		let mut state = AppState::headless();
		let other = Project::new("Just opened");
		state.session().reset(Document::new(other.clone()), None);
		assert!(restore(&mut state, Project::new("Old")).is_err());
		assert_eq!(state.session().document().project(), &other);
		assert!(state.session().is_clean());
	}
}
