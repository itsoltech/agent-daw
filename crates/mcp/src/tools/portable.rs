//! Portable projects: collect external files into the project folder, find missing files
//! again, and pack/unpack a project folder as a single archive.
//!
//! Folder layout and on-disk path rules live in [`cadenza_model::files`]. Every change to
//! file references is one undoable `Batch` through the document.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use cadenza_model::files::{
	ARCHIVE_SUFFIX, AUDIO_DIR, CACHE_DIR, LEGACY_PROJECT_SUFFIX, PROJECT_SUFFIX, SAMPLES_DIR,
	reference_name, sanitize_file_name,
};
use cadenza_model::{Command, Document, FileRef, Project, ProjectLayout};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::McpError;
use crate::session::Session;

mod plugins;
pub use plugins::*;

/// Extensions of project archives: `.cdzpack` is written; archives made before 0.2
/// (`.cadenzapack`, `.cadenza.zip`) and plain `.zip` files are still read.
pub const ARCHIVE_EXTENSIONS: &[&str] = &["cdzpack", "cadenzapack", "zip"];

/// Label of the undo step written by [`collect_files`].
pub const COLLECT_LABEL: &str = "Collect project files";
/// Label of the undo step written by [`relink_files`].
pub const RELINK_LABEL: &str = "Relink missing files";

fn io(path: &Path, e: impl std::fmt::Display) -> McpError {
	McpError::Io {
		path: path.display().to_string(),
		message: e.to_string(),
	}
}

fn absolute(path: &Path) -> Result<PathBuf, McpError> {
	std::path::absolute(path).map_err(|e| io(path, e))
}

/// Never follow a pre-existing temporary file or truncate an unrelated one.
struct PendingFile(PathBuf);

impl PendingFile {
	fn create(path: PathBuf) -> Result<(Self, File), McpError> {
		let file = File::create_new(&path).map_err(|e| io(&path, e))?;
		Ok((Self(path), file))
	}

	fn finish(mut self, dest: &Path) -> Result<(), McpError> {
		std::fs::rename(&self.0, dest).map_err(|e| io(dest, e))?;
		self.0.clear();
		Ok(())
	}
}

impl Drop for PendingFile {
	fn drop(&mut self) {
		if !self.0.as_os_str().is_empty() {
			let _ = std::fs::remove_file(&self.0);
		}
	}
}

/// Avoid writing through redirecting directories, including Windows junctions.
pub(super) fn check_directory(path: &Path) -> Result<(), McpError> {
	match path.symlink_metadata() {
		Ok(meta) => {
			#[cfg(windows)]
			{
				use std::os::windows::fs::MetadataExt;
				if meta.file_attributes() & 0x400 != 0 {
					// FILE_ATTRIBUTE_REPARSE_POINT
					return Err(McpError::Invalid(format!(
						"Refusing linked folder '{}'",
						path.display()
					)));
				}
			}
			if !meta.is_dir() {
				return Err(McpError::Invalid(format!(
					"Expected a regular folder at '{}'",
					path.display()
				)));
			}
		}
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
		Err(e) => return Err(io(path, e)),
	}
	Ok(())
}

/// SHA-256 of a file's content.
pub fn hash_file(path: &Path) -> Result<[u8; 32], McpError> {
	let mut file = File::open(path).map_err(|e| io(path, e))?;
	let mut hasher = Sha256::new();
	let mut buf = vec![0u8; 1 << 16];
	loop {
		let n = file.read(&mut buf).map_err(|e| io(path, e))?;
		if n == 0 {
			break;
		}
		hasher.update(&buf[..n]);
	}
	Ok(hasher.finalize().into())
}

// --- collect ----------------------------------------------------------------------------

/// One file to copy into the project folder.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PlannedCopy {
	pub from: PathBuf,
	pub to: PathBuf,
	pub bytes: u64,
}

/// What [`plan_collect`] decided; [`run_copies`] executes it.
#[derive(Debug, Clone, Default)]
pub struct CollectPlan {
	pub copies: Vec<PlannedCopy>,
	/// Every external path -> its place in the project folder (copied or deduplicated).
	pub mapping: HashMap<PathBuf, PathBuf>,
	/// External files whose content already exists in the project (or another source):
	/// referenced without a new copy.
	pub deduplicated: usize,
	/// References already inside the project folder.
	pub inside: usize,
	/// Factory samples left in the shared factory folder.
	pub factory_skipped: usize,
	/// Referenced files that do not exist.
	pub missing: Vec<PathBuf>,
}

impl CollectPlan {
	pub fn bytes(&self) -> u64 {
		self.copies.iter().map(|c| c.bytes).sum()
	}
}

/// `dir/name`, or `dir/stem (n).ext` for the first `n` whose name is free (neither on
/// disk nor already planned) or holds the same content (`hash`).
fn destination(
	dir: &Path,
	name: &str,
	hash: &[u8; 32],
	reserved: &HashMap<String, Option<PathBuf>>,
) -> Result<(PathBuf, bool), McpError> {
	let mut name = sanitize_file_name(name);
	if !portable_component(&name) {
		name.insert(0, '_');
	}
	let p = Path::new(&name);
	let stem = p
		.file_stem()
		.map(|s| s.to_string_lossy().into_owned())
		.unwrap_or_else(|| "audio".into());
	let ext = p
		.extension()
		.map(|e| format!(".{}", e.to_string_lossy()))
		.unwrap_or_default();
	for n in 1.. {
		let candidate = if n == 1 {
			dir.join(format!("{stem}{ext}"))
		} else {
			dir.join(format!("{stem} ({n}){ext}"))
		};
		let known = reserved.get(&candidate.to_string_lossy().to_lowercase());
		// Reuse existing content under its real on-disk spelling. A planned name or
		// several existing case variants reserve the slot without choosing an alias.
		let existing = known.and_then(Option::as_ref).unwrap_or(&candidate);
		if existing.is_symlink() {
			continue;
		}
		if known.is_some() || existing.exists() {
			if existing.is_file() && hash_file(existing)? == *hash {
				return Ok((existing.clone(), true));
			}
			continue;
		}
		return Ok((candidate, false));
	}
	unreachable!("an unbounded range always yields a free name")
}

/// Plans copying every referenced file outside the folder of `project_file` into
/// `Audio/` (clips) or `Samples/` (zones, under their original names). Identical content
/// is copied once and reuses a copy already in the folder. Factory samples (`factory`
/// folder) stay shared unless `include_factory`.
pub fn plan_collect(
	project: &Project,
	project_file: &Path,
	include_factory: bool,
	factory: &Path,
) -> Result<CollectPlan, McpError> {
	let layout = ProjectLayout::new(absolute(project_file)?);
	let mut plan = CollectPlan::default();
	let mut by_hash: HashMap<[u8; 32], PathBuf> = HashMap::new();
	let mut reserved = HashMap::new();
	let mut indexed = HashSet::new();
	let mut seen: HashSet<PathBuf> = HashSet::new();
	for r in project.file_refs() {
		if !seen.insert(r.path.clone()) {
			continue;
		}
		let Ok(meta) = r.path.metadata() else {
			plan.missing.push(r.path);
			continue;
		};
		if !meta.is_file() {
			plan.missing.push(r.path);
			continue;
		}
		if layout.contains(&r.path) && !r.path.is_symlink() {
			plan.inside += 1;
			continue;
		}
		if !include_factory && r.path.starts_with(factory) {
			plan.factory_skipped += 1;
			continue;
		}
		let hash = hash_file(&r.path)?;
		if let Some(dest) = by_hash.get(&hash) {
			plan.mapping.insert(r.path.clone(), dest.clone());
			plan.deduplicated += 1;
			continue;
		}
		let dir = if r.is_sample() {
			layout.samples_dir()
		} else {
			layout.audio_dir()
		};
		if indexed.insert(dir.clone()) {
			check_directory(&dir)?;
			if dir.try_exists().map_err(|e| io(&dir, e))? {
				for entry in std::fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
					let path = entry.map_err(|e| io(&dir, e))?.path();
					reserved
						.entry(path.to_string_lossy().to_lowercase())
						.and_modify(|slot| *slot = None)
						.or_insert(Some(path));
				}
			}
		}
		let name = if r.name.is_empty() {
			file_name(&r.path)
		} else {
			r.name.clone()
		};
		let (dest, exists) = destination(&dir, &name, &hash, &reserved)?;
		if exists {
			plan.deduplicated += 1;
		} else {
			reserved.insert(dest.to_string_lossy().to_lowercase(), None);
			plan.copies.push(PlannedCopy {
				from: r.path.clone(),
				to: dest.clone(),
				bytes: meta.len(),
			});
		}
		by_hash.insert(hash, dest.clone());
		plan.mapping.insert(r.path.clone(), dest);
	}
	Ok(plan)
}

fn file_name(path: &Path) -> String {
	path.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_else(|| "file".into())
}

/// Copies the planned files (creating `Audio/`/`Samples/`); returns the bytes copied.
/// `progress(done, total)` is called after each file.
pub fn run_copies(
	plan: &CollectPlan,
	mut progress: impl FnMut(usize, usize),
) -> Result<u64, McpError> {
	let mut bytes = 0;
	for (i, c) in plan.copies.iter().enumerate() {
		if let Some(dir) = c.to.parent() {
			check_directory(dir)?;
			std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
		}
		// Copy to a temp name first so an interrupted copy never looks like a good file.
		let (tmp, mut output) = PendingFile::create(c.to.with_extension("collecting"))?;
		let mut input = File::open(&c.from).map_err(|e| io(&c.from, e))?;
		bytes += std::io::copy(&mut input, &mut output).map_err(|e| io(&c.to, e))?;
		drop(output);
		if c.to.try_exists().map_err(|e| io(&c.to, e))? || c.to.is_symlink() {
			return Err(McpError::Invalid(format!(
				"'{}' already exists. Retry collection.",
				c.to.display()
			)));
		}
		tmp.finish(&c.to)?;
		progress(i + 1, plan.copies.len());
	}
	Ok(bytes)
}

/// The one undoable step pointing `project`'s references at their collected copies.
pub fn relink_command(
	project: &Project,
	mapping: &HashMap<PathBuf, PathBuf>,
	label: &str,
) -> Option<Command> {
	let commands = project.relink_commands(|p| mapping.get(p).cloned());
	(!commands.is_empty()).then(|| Command::Batch {
		label: label.into(),
		commands,
	})
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct CollectFilesArgs {
	/// Also copy the factory samples the project uses (default false: they live in the
	/// shared factory library, which every Agent DAW install recreates).
	#[serde(default)]
	pub include_factory: Option<bool>,
	/// Only report what would be copied (default false).
	#[serde(default)]
	pub dry_run: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CollectFilesOutput {
	pub project_folder: String,
	pub copied: Vec<PlannedCopy>,
	pub bytes_copied: u64,
	/// External files whose content was already in the project (no new copy).
	pub deduplicated: usize,
	pub already_inside: usize,
	pub factory_skipped: usize,
	/// References rewritten (one undo step).
	pub references_rewritten: usize,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub missing: Vec<String>,
	pub dry_run: bool,
}

/// Copies every external file the project uses into its folder and rewrites the
/// references in one undo step. The project must have been saved (it needs a folder).
pub fn collect_files(
	session: &mut Session,
	args: CollectFilesArgs,
) -> Result<CollectFilesOutput, McpError> {
	let file = session.path().map(Path::to_path_buf).ok_or_else(|| {
		McpError::Invalid(
			"the project has no folder yet; save it first (save_project with a path), then \
			 collect its files"
				.into(),
		)
	})?;
	let factory = crate::tools::samples::factory_folder();
	let project = session.document().project().clone();
	let plan = plan_collect(
		&project,
		&file,
		args.include_factory.unwrap_or(false),
		&factory,
	)?;
	let dry_run = args.dry_run.unwrap_or(false);
	let mut rewritten = 0;
	let mut bytes = 0;
	if !dry_run {
		bytes = run_copies(&plan, |_, _| {})?;
		if let Some(cmd) = relink_command(&project, &plan.mapping, COLLECT_LABEL) {
			if let Command::Batch { commands, .. } = &cmd {
				rewritten = commands.len();
			}
			session.document_mut().execute(cmd)?;
		}
	}
	Ok(CollectFilesOutput {
		project_folder: ProjectLayout::new(&file).root.display().to_string(),
		bytes_copied: bytes,
		copied: plan.copies,
		deduplicated: plan.deduplicated,
		already_inside: plan.inside,
		factory_skipped: plan.factory_skipped,
		references_rewritten: rewritten,
		missing: plan
			.missing
			.iter()
			.map(|p| p.display().to_string())
			.collect(),
		dry_run,
	})
}

// --- missing files / relink --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MissingFile {
	pub path: String,
	/// Original file name (what a search looks for).
	pub name: String,
	/// "audio_clip" or "sample_zone".
	pub used_by: String,
}

fn missing_out(r: &FileRef) -> MissingFile {
	MissingFile {
		path: r.path.display().to_string(),
		name: r.name.clone(),
		used_by: match r.used_by {
			cadenza_model::FileUse::AudioClip { .. } => "audio_clip".into(),
			cadenza_model::FileUse::SampleZone { .. } => "sample_zone".into(),
		},
	}
}

/// Referenced files that are not on disk.
pub fn list_missing_files(session: &Session) -> Vec<MissingFile> {
	session
		.document()
		.project()
		.missing_files()
		.iter()
		.map(missing_out)
		.collect()
}

/// Most files a relink search looks at.
pub const MAX_SEARCH_FILES: usize = 200_000;

/// Files under `root` (recursive, symlinked folders not followed, hidden folders skipped)
/// indexed by lower-case file name.
pub fn index_folder(root: &Path) -> Result<(HashMap<String, Vec<PathBuf>>, usize), McpError> {
	if !root.is_dir() {
		return Err(McpError::Invalid(format!(
			"'{}' is not a folder; pass the folder to search for the missing files",
			root.display()
		)));
	}
	let mut index: HashMap<String, Vec<PathBuf>> = HashMap::new();
	let mut stack = vec![absolute(root)?];
	let mut count = 0;
	while let Some(dir) = stack.pop() {
		let Ok(entries) = std::fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.flatten() {
			let Ok(kind) = entry.file_type() else {
				continue;
			};
			let path = entry.path();
			let name = entry.file_name().to_string_lossy().into_owned();
			if kind.is_dir() {
				if !name.starts_with('.') {
					stack.push(path);
				}
			} else if kind.is_file() || (kind.is_symlink() && path.is_file()) {
				count += 1;
				if count > MAX_SEARCH_FILES {
					return Err(McpError::Invalid(format!(
						"'{}' holds more than {MAX_SEARCH_FILES} files; search a smaller folder",
						root.display()
					)));
				}
				index.entry(name.to_lowercase()).or_default().push(path);
			}
		}
	}
	for paths in index.values_mut() {
		paths.sort();
	}
	Ok((index, count))
}

/// How many trailing folder names `a` and `b` share (ranks same-named candidates).
fn shared_tail(a: &Path, b: &Path) -> usize {
	a.to_string_lossy()
		.rsplit(['/', '\\'])
		.zip(b.to_string_lossy().rsplit(['/', '\\']))
		.take_while(|(x, y)| x.eq_ignore_ascii_case(y))
		.count()
}

/// For every missing file, the best match under the indexed folder: same original name
/// (or same file name), preferring candidates whose folders match the old path's.
/// Tied best matches stay missing until the search is narrowed.
pub fn find_relinks(
	missing: &[FileRef],
	index: &HashMap<String, Vec<PathBuf>>,
) -> HashMap<PathBuf, PathBuf> {
	let mut out = HashMap::new();
	for r in missing {
		let names = [
			r.name.to_lowercase(),
			reference_name(&r.path).to_lowercase(),
		];
		let mut best = None;
		let mut score = 0;
		let mut tied = false;
		for candidate in names.iter().filter_map(|n| index.get(n)).flatten() {
			let rank = shared_tail(candidate, &r.path);
			if best.is_none() || rank > score {
				best = Some(candidate);
				score = rank;
				tied = false;
			} else if rank == score && best != Some(candidate) {
				tied = true;
			}
		}
		if !tied && let Some(found) = best {
			out.insert(r.path.clone(), found.clone());
		}
	}
	out
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RelinkFilesArgs {
	/// Folder searched recursively for the missing files (matched by original file name;
	/// only a unique best match is used. Narrow the folder to resolve ties).
	pub search_folder: String,
	/// Only report the matches (default false).
	#[serde(default)]
	pub dry_run: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Relinked {
	pub missing: String,
	pub found: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RelinkFilesOutput {
	pub relinked: Vec<Relinked>,
	pub still_missing: Vec<MissingFile>,
	pub files_searched: usize,
	pub dry_run: bool,
}

/// Searches a folder for every missing file and relinks all matches in one undo step.
pub fn relink_files(
	session: &mut Session,
	args: RelinkFilesArgs,
) -> Result<RelinkFilesOutput, McpError> {
	let project = session.document().project().clone();
	let missing = project.missing_files();
	let (index, files_searched) = index_folder(Path::new(args.search_folder.trim()))?;
	let mapping = find_relinks(&missing, &index);
	let dry_run = args.dry_run.unwrap_or(false);
	if !dry_run && let Some(cmd) = relink_command(&project, &mapping, RELINK_LABEL) {
		session.document_mut().execute(cmd)?;
	}
	let mut relinked: Vec<Relinked> = mapping
		.iter()
		.map(|(m, f)| Relinked {
			missing: m.display().to_string(),
			found: f.display().to_string(),
		})
		.collect();
	relinked.sort_by(|a, b| a.missing.cmp(&b.missing));
	Ok(RelinkFilesOutput {
		relinked,
		still_missing: missing
			.iter()
			.filter(|r| !mapping.contains_key(&r.path))
			.map(missing_out)
			.collect(),
		files_searched,
		dry_run,
	})
}

/// Missing factory samples (a project made on another machine, or an older factory
/// folder) pointed at this machine's factory folder, when it has a file of that name.
pub fn factory_relinks(project: &Project, factory: &Path) -> HashMap<PathBuf, PathBuf> {
	let mut out = HashMap::new();
	for r in project.missing_files() {
		let normalized = r.path.to_string_lossy().replace('\\', "/");
		let parent = Path::new(&normalized).parent().unwrap_or(Path::new(""));
		let from_factory = parent.ends_with("samples/factory") || parent.starts_with(factory);
		if !from_factory {
			continue;
		}
		let name = reference_name(&r.path);
		if !portable_component(&name) {
			continue;
		}
		let local = factory.join(name);
		if local != r.path && local.is_file() {
			out.insert(r.path.clone(), local);
		}
	}
	out
}

/// Loads a project file for editing: relative paths resolved, factory samples moved to
/// this machine's factory folder (outside the undo history). Returns the document and
/// the files still missing.
pub fn open_document(path: &Path) -> Result<(Document, Vec<FileRef>), McpError> {
	let project = Project::load_json(path)?;
	let mut document = Document::new(project);
	if !document.project().missing_files().is_empty() {
		let factory = cadenza_engine::factory::ensure_factory_samples()
			.unwrap_or_else(|_| crate::tools::samples::factory_folder());
		let mapping = factory_relinks(document.project(), &factory);
		if let Some(cmd) = relink_command(document.project(), &mapping, RELINK_LABEL) {
			document.execute(cmd)?;
			document.clear_history();
		}
	}
	let missing = document.project().missing_files();
	Ok((document, missing))
}

// --- archives ----------------------------------------------------------------------------

/// One ordinary file or folder name on all supported platforms. Reject Windows
/// device names, NTFS streams and names that Windows would silently shorten.
fn portable_component(part: &str) -> bool {
	if part.is_empty()
		|| part.ends_with(['.', ' '])
		|| part.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
		|| part.chars().any(char::is_control)
	{
		return false;
	}
	let stem = part
		.split('.')
		.next()
		.unwrap_or_default()
		.trim_end()
		.to_ascii_uppercase();
	if matches!(
		stem.as_str(),
		"CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
	) {
		return false;
	}
	!stem
		.strip_prefix("COM")
		.or_else(|| stem.strip_prefix("LPT"))
		.is_some_and(|n| {
			matches!(
				n,
				"1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
			)
		})
}

/// Check the original spelling too. ZIP readers may silently strip a drive or
/// root prefix. Older Windows writers used backslashes for relative paths.
fn archive_path(raw: &str) -> Option<PathBuf> {
	if raw.starts_with(['/', '\\']) {
		return None;
	}
	let mut path = PathBuf::new();
	for part in raw
		.split(['/', '\\'])
		.filter(|p| !p.is_empty() && *p != ".")
	{
		if !portable_component(part) {
			return None;
		}
		path.push(part);
	}
	(!path.as_os_str().is_empty()).then_some(path)
}

/// Reject paths that would collide on another filesystem, including a file
/// that is also used as a parent folder. Check both packing and unpacking.
#[derive(Default)]
struct ArchiveNames(HashMap<String, (PathBuf, bool)>);

impl ArchiveNames {
	fn reserve(&mut self, name: &Path, dir: bool, dest_dir: Option<&Path>) -> Result<(), McpError> {
		let mut current = PathBuf::new();
		for part in name.components() {
			current.push(part);
			let is_dir = dir || current != name;
			let key = current.to_string_lossy().to_lowercase();
			if let Some((previous, previous_dir)) = self.0.insert(key, (current.clone(), is_dir)) {
				if is_dir && previous_dir && previous == current {
					continue;
				}
				return Err(McpError::Invalid(format!(
					"Conflicting archive entries for '{}'. Rename duplicate files before packing.",
					current.display()
				)));
			}
			// A pre-existing symlink under the extraction folder must not redirect a write.
			if let Some(root) = dest_dir {
				let dest = root.join(&current);
				if is_dir {
					check_directory(&dest)?;
				} else if dest.try_exists().map_err(|e| io(&dest, e))? || dest.is_symlink() {
					return Err(McpError::Invalid(format!(
						"'{}' already exists. Extract the archive into an empty folder.",
						dest.display()
					)));
				}
			}
		}
		Ok(())
	}

	fn packed(&mut self, name: String) -> Result<String, McpError> {
		if !name.split('/').all(portable_component) {
			return Err(McpError::Invalid(format!(
				"Cannot pack '{name}'. Rename it to a portable file name."
			)));
		}
		self.reserve(Path::new(&name), false, None)?;
		Ok(name)
	}
}

/// Whether `path` names a project archive (see [`ARCHIVE_EXTENSIONS`]).
pub fn is_archive(path: &Path) -> bool {
	let name = path
		.file_name()
		.map(|n| n.to_string_lossy().to_lowercase())
		.unwrap_or_default();
	ARCHIVE_EXTENSIONS
		.iter()
		.any(|ext| name.ends_with(&format!(".{ext}")))
}

/// Whether `path` ends in `.cdzpack`, the only extension new archives are written with.
pub fn has_archive_suffix(path: &Path) -> bool {
	path.file_name()
		.is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with(ARCHIVE_SUFFIX))
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PackOutput {
	pub path: String,
	pub files: usize,
	/// Uncompressed size of the packed files.
	pub bytes: u64,
	/// Referenced files missing from the archive, including skipped or external files.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub outside: Vec<String>,
}

/// Zips the folder of `project_file` as `<folder name>/...`, with `project` written fresh
/// (so unsaved edits are included), skipping caches/autosaves (`.cadenza/`), backups and,
/// unless `include_renders`, `Renders/`.
pub fn pack_project(
	project: &Project,
	project_file: &Path,
	out: &Path,
	include_renders: bool,
) -> Result<PackOutput, McpError> {
	let layout = ProjectLayout::new(absolute(project_file)?);
	let top = layout
		.root
		.file_name()
		.map(|n| n.to_string_lossy().into_owned())
		.unwrap_or_else(|| layout.stem());
	let json = project.to_json_string_at(project_file)?;
	if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
		std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
	}
	let out_abs = absolute(out)?;
	if out_abs == layout.file {
		return Err(McpError::Invalid(
			"Choose an archive path distinct from the project.".into(),
		));
	}
	let (tmp, file) = PendingFile::create(out_abs.with_extension("packing"))?;
	let mut zip = zip::ZipWriter::new(file);
	let options = zip::write::SimpleFileOptions::default()
		.compression_method(zip::CompressionMethod::Deflated)
		.large_file(true);
	let zerr = |e: zip::result::ZipError| io(out, e);
	let project_name = file_name(project_file);
	let mut names = ArchiveNames::default();
	zip.start_file(names.packed(format!("{top}/{project_name}"))?, options)
		.map_err(zerr)?;
	zip.write_all(json.as_bytes()).map_err(|e| io(out, e))?;
	let mut files = 1;
	let mut bytes = json.len() as u64;
	let mut stack = vec![layout.root.clone()];
	let mut entries: Vec<PathBuf> = Vec::new();
	while let Some(dir) = stack.pop() {
		let list = std::fs::read_dir(&dir).map_err(|e| io(&dir, e))?;
		for entry in list {
			let entry = entry.map_err(|e| io(&dir, e))?;
			let path = entry.path();
			let kind = entry.file_type().map_err(|e| io(&path, e))?;
			let rel = path.strip_prefix(&layout.root).unwrap_or(&path);
			let first = rel
				.components()
				.next()
				.map(|c| c.as_os_str().to_string_lossy().into_owned())
				.unwrap_or_default();
			if first == CACHE_DIR
				|| (!include_renders && first == cadenza_model::files::RENDERS_DIR)
			{
				continue;
			}
			if kind.is_dir() {
				check_directory(&path)?;
				stack.push(path);
				continue;
			}
			let name = file_name(&path);
			let skip = path == layout.file
				|| path == out_abs
				|| name.ends_with(".packing")
				|| name.ends_with(".bak")
				|| name.contains(".tmp-")
				|| name.ends_with(".collecting")
				|| (path.parent() == Some(layout.root.as_path()) && is_archive(&path));
			if kind.is_file() && !skip {
				entries.push(path);
			}
		}
	}
	entries.sort();
	for path in &entries {
		let rel = path.strip_prefix(&layout.root).unwrap_or(path);
		let rel: Vec<String> = rel
			.components()
			.map(|c| c.as_os_str().to_string_lossy().into_owned())
			.collect();
		zip.start_file(names.packed(format!("{top}/{}", rel.join("/")))?, options)
			.map_err(zerr)?;
		let mut f = File::open(path).map_err(|e| io(path, e))?;
		bytes += std::io::copy(&mut f, &mut zip).map_err(|e| io(path, e))?;
		files += 1;
	}
	zip.finish().map_err(zerr)?;
	tmp.finish(out)?;
	let outside = project
		.file_refs()
		.into_iter()
		.filter(|r| entries.binary_search(&r.path).is_err())
		.map(|r| r.path.display().to_string())
		.collect::<HashSet<_>>()
		.into_iter()
		.collect::<Vec<_>>();
	let mut outside = outside;
	outside.sort();
	Ok(PackOutput {
		path: out.display().to_string(),
		files,
		bytes,
		outside,
	})
}

/// Extracts an archive made by [`pack_project`] (or any zip holding a `.cdz`)
/// into `dest_dir` and returns the project file. The project file of an archive made
/// before 0.2 (`<Name>.cadenza.json`) is extracted as `<Name>.cdz`. Entries that would land outside
/// `dest_dir` are rejected; existing files are never overwritten.
pub fn unpack_project(archive: &Path, dest_dir: &Path) -> Result<PathBuf, McpError> {
	let file = File::open(archive).map_err(|e| io(archive, e))?;
	let zerr = |e: zip::result::ZipError| io(archive, e);
	let mut zip = zip::ZipArchive::new(file).map_err(zerr)?;
	let mut targets = Vec::with_capacity(zip.len());
	for i in 0..zip.len() {
		let entry = zip.by_index(i).map_err(zerr)?;
		let raw = entry.name().map_err(zerr)?;
		if entry.is_dir() && matches!(raw.as_ref(), "./" | ".\\") {
			continue;
		}
		let name = archive_path(&raw)
			.filter(|_| !entry.is_symlink() && entry.enclosed_name().is_some())
			.ok_or_else(|| {
				McpError::Invalid(format!(
					"'{}' contains an unsafe path ('{raw}'). Extraction cancelled.",
					archive.display()
				))
			})?;
		targets.push((i, name, entry.is_dir()));
	}
	let shallowest = |suffix: &str| {
		targets
			.iter()
			.enumerate()
			.filter(|(_, (_, p, dir))| {
				!dir && p
					.file_name()
					.is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(suffix))
			})
			.min_by_key(|(_, (_, p, _))| p.components().count())
			.map(|(k, _)| k)
	};
	let project = if let Some(k) = shallowest(PROJECT_SUFFIX) {
		targets[k].1.clone()
	} else if let Some(k) = shallowest(LEGACY_PROJECT_SUFFIX) {
		let old = &targets[k].1;
		let name = file_name(old);
		let stem = &name[..name.len() - LEGACY_PROJECT_SUFFIX.len()];
		let renamed = old.with_file_name(format!("{stem}{PROJECT_SUFFIX}"));
		targets[k].1 = renamed.clone();
		renamed
	} else {
		return Err(McpError::Invalid(format!(
			"'{}' holds no {PROJECT_SUFFIX} project file",
			archive.display()
		)));
	};
	let mut names = ArchiveNames::default();
	for (_, name, dir) in &targets {
		names.reserve(name, *dir, Some(dest_dir))?;
	}
	std::fs::create_dir_all(dest_dir).map_err(|e| io(dest_dir, e))?;
	for (i, name, dir) in targets {
		let dest = dest_dir.join(name);
		if dir {
			std::fs::create_dir_all(&dest).map_err(|e| io(&dest, e))?;
			continue;
		}
		if let Some(parent) = dest.parent() {
			std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
		}
		let mut entry = zip.by_index(i).map_err(zerr)?;
		let mut out = File::create_new(&dest).map_err(|e| io(&dest, e))?;
		std::io::copy(&mut entry, &mut out).map_err(|e| io(&dest, e))?;
	}
	Ok(dest_dir.join(project))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PackProjectArgs {
	/// Archive to write; ends in .cdzpack.
	pub path: String,
	/// Also pack the Renders/ folder (default false).
	#[serde(default)]
	pub include_renders: Option<bool>,
}

/// Packs the open (saved) project's folder into one archive for sharing.
pub fn pack_current(session: &Session, args: PackProjectArgs) -> Result<PackOutput, McpError> {
	let file = session.path().map(Path::to_path_buf).ok_or_else(|| {
		McpError::Invalid(
			"the project has no folder yet; save it first (save_project), then pack it".into(),
		)
	})?;
	let out = PathBuf::from(args.path.trim());
	if !has_archive_suffix(&out) {
		return Err(McpError::Invalid(format!(
			"archive path '{}' must end in {ARCHIVE_SUFFIX} (e.g. 'Song{ARCHIVE_SUFFIX}')",
			out.display()
		)));
	}
	pack_project(
		session.document().project(),
		&file,
		&out,
		args.include_renders.unwrap_or(false),
	)
}

/// Where new audio for a project goes (`Audio/` of its folder) — `None` when unsaved.
pub fn audio_dir(session_path: Option<&Path>) -> Option<PathBuf> {
	session_path.map(|p| ProjectLayout::new(p).root.join(AUDIO_DIR))
}

/// Where collected samples go (`Samples/` of its folder) — `None` when unsaved.
pub fn samples_dir(session_path: Option<&Path>) -> Option<PathBuf> {
	session_path.map(|p| ProjectLayout::new(p).root.join(SAMPLES_DIR))
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{Clip, Track, TrackKind};

	#[test]
	fn incremental_collect_reserves_existing_names_and_reuses_identical_audio() {
		let tmp = tempfile::tempdir().unwrap();
		let dir = tmp.path().join("Song/Audio");
		std::fs::create_dir_all(&dir).unwrap();
		let existing = dir.join("Lead.wav");
		std::fs::write(&existing, b"first").unwrap();
		let file = tmp.path().join("Song/Song.cdz");
		let collect = |name: &str, data: &[u8]| {
			let source = tmp.path().join(name);
			std::fs::write(&source, data).unwrap();
			let mut track = Track::new("Vocal", TrackKind::Audio);
			track
				.clips
				.push(Clip::audio("Lead", Tick::ZERO, Tick(960), &source));
			let mut project = Project::new("Song");
			project.tracks.push(track);
			let plan = plan_collect(&project, &file, true, tmp.path()).unwrap();
			run_copies(&plan, |_, _| {}).unwrap();
			(plan.mapping[&source].clone(), plan.deduplicated)
		};
		assert_eq!(collect("Lead.wav", b"first"), (existing.clone(), 1));
		assert_eq!(collect("lead.wav", b"first"), (existing.clone(), 1));
		let second = dir.join("lead (2).wav");
		assert_eq!(collect("lead.wav", b"second"), (second.clone(), 0));
		assert_eq!(std::fs::read(existing).unwrap(), b"first");
		assert_eq!(std::fs::read(second).unwrap(), b"second");
	}
}
