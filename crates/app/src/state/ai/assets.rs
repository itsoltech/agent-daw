//! Project-local chat mentions. The picker searches a snapshot, but sending a
//! mention always resolves its identity against the open document or file.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use cadenza_agent::tools::broad_project_root;
use cadenza_core::paths::real_path;
use cadenza_core::{ClipId, Tick, TrackId};
use cadenza_model::Project;
use cadenza_model::files::{AUDIO_DIR, RENDERS_DIR, SAMPLES_DIR};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::i18n::{self, Language, tr, trf};
use crate::jobs::Job;
use crate::state::{AUDIO_EXTENSIONS, AppState, edits, export};

const IMPORTS: &str = "Audio/Imports";
const LIMIT: usize = 10;
const LOCAL_TARGET: &str = "_target_v1";

fn files_root(state: &AppState) -> Option<PathBuf> {
	// AppContext uses a display string. Never let a lossy conversion silently
	// select another project's directory with a replacement character in its name.
	let path = state.producer_files();
	path.to_str()?;
	Some(path)
}

/// The session epoch changes even when reopening the same path or replacing an
/// untitled document. Save As can change the root without an edit or epoch change.
#[derive(Debug)]
struct Scope {
	conversation: u64,
	/// Persistent ID in the project's archive. The process-local conversation
	/// ID and session epoch are deliberately refreshed on restoration.
	chat: String,
	epoch: u64,
	path: Option<PathBuf>,
	root: Option<PathBuf>,
}

impl Scope {
	fn new(state: &AppState) -> Self {
		Self {
			conversation: state.ai.conversation_id(),
			chat: state.ai.work.id.clone(),
			epoch: state.session_key.0,
			path: state.path().map(Path::to_owned),
			root: files_root(state),
		}
	}

	fn matches(&self, state: &AppState) -> bool {
		self.conversation == state.ai.conversation_id()
			&& self.chat == state.ai.work.id
			&& self.epoch == state.session_key.0
			&& self.path.as_deref() == state.path()
	}
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Target {
	Master,
	Track(TrackId),
	Clip(ClipId),
	Section(Tick),
	File {
		path: PathBuf,
		stamp: Stamp,
		reference: bool,
	},
}

/// An archived selection contains no root directory, permission, or absolute
/// file path. Preserve the original stamp even when restoring a missing file.
#[derive(Serialize, Deserialize)]
struct SavedTarget {
	chat: String,
	mention: String,
	label: String,
	target: Target,
}

fn stale(mention: &str) -> String {
	trf(
		"{mention} changed or is unavailable. Select it again with @.",
		&[("mention", &mention)],
	)
}

#[derive(Clone, Debug)]
pub struct Asset {
	pub label: String,
	pub detail: String,
	pub kind: String,
	scope: Arc<Scope>,
	target: Target,
	token: String,
}

impl Asset {
	pub fn mention(&self) -> String {
		self.token.clone()
	}

	pub(crate) fn snapshot(&self) -> Value {
		json!(SavedTarget {
			chat: self.scope.chat.clone(),
			mention: self.token.clone(),
			label: self.label.clone(),
			target: self.target.clone(),
		})
	}

	pub(crate) fn restore(state: &AppState, value: &Value) -> Result<Self, String> {
		let saved: SavedTarget = serde_json::from_value(value.clone())
			.map_err(|_| stale(value["mention"].as_str().unwrap_or("@")))?;
		if saved.chat != state.ai.work.id
			|| !saved.mention.starts_with('@')
			|| saved.mention.chars().any(char::is_control)
			|| matches!(&saved.target, Target::File { path, .. } if !relative_audio(path))
		{
			return Err(stale(&saved.mention));
		}
		Ok(Self {
			scope: Arc::new(Scope::new(state)),
			target: saved.target,
			token: saved.mention,
			label: saved.label,
			// Restored bindings are never picker rows. Search rebuilds display
			// fields from the actual project in the current UI language.
			detail: String::new(),
			kind: String::new(),
		})
	}

	/// Bind the readable token to an exact tool target. Encode user-supplied
	/// names as JSON data, including any quotes, line breaks or delimiters.
	pub fn context(&self, state: &AppState) -> Result<String, String> {
		let stale = || stale(&self.token);
		if !self.scope.matches(state) {
			return Err(stale());
		}
		let project = state.project();
		let mut data = match &self.target {
			Target::Master => json!({"type": "master", "track_id": null}),
			Target::Track(id) => {
				let t = project
					.track(*id)
					.filter(|t| t.name == self.label)
					.ok_or_else(stale)?;
				json!({"type": "track", "track_id": t.id, "name": t.name, "kind": t.kind})
			}
			Target::Clip(id) => {
				let (t, c) = project
					.find_clip(*id)
					.filter(|(_, c)| c.name == self.label)
					.ok_or_else(stale)?;
				json!({
					"type": "clip", "clip_id": c.id, "name": c.name,
					"track_id": t.id, "track_name": t.name,
					"kind": if c.is_midi() { "midi" } else { "audio" },
					"start_beat": c.start.beats(), "end_beat": c.end().beats(),
				})
			}
			Target::Section(tick) => {
				let i = project
					.markers
					.binary_search_by_key(tick, |m| m.tick)
					.map_err(|_| stale())?;
				if project.markers[i].name != self.label {
					return Err(stale());
				}
				json!({
					"type": "section", "name": self.label, "beat": tick.beats(),
					"end_beat": section_end(project, i).map(Tick::beats),
				})
			}
			Target::File {
				path,
				stamp,
				reference,
			} => {
				let folder = files_root(state)
					.filter(|path| Some(path) == self.scope.root.as_ref())
					.ok_or_else(stale)?;
				let root = project_dir(&folder).ok_or_else(stale)?;
				if audio_stamp(&root, path).as_ref() != Some(stamp) {
					return Err(stale());
				}
				json!({
					"type": if *reference { "mix_reference" } else { "audio_file" },
					"path": portable(path),
				})
			}
		};
		data["mention"] = json!(self.token);
		data[LOCAL_TARGET] = self.snapshot();
		Ok(data.to_string())
	}
}

/// The queue stores one JSON object per picked asset alongside any plain context
/// supplied by other callers. Validate the public coordinates too: if a clip
/// moved, its original queued range must not be sent as if it were current.
pub fn validate_targets(state: &AppState, context: &str) -> Result<(), String> {
	for line in context.lines() {
		let Ok(Value::Object(row)) = serde_json::from_str(line) else {
			continue;
		};
		let Some(snapshot) = row.get(LOCAL_TARGET) else {
			if row.contains_key("mention")
				|| matches!(
					row.get("type").and_then(Value::as_str),
					Some("master" | "section" | "track" | "clip" | "audio_file" | "mix_reference")
				) {
				return Err(stale(
					row.get("mention").and_then(Value::as_str).unwrap_or("@"),
				));
			}
			continue;
		};
		let asset = Asset::restore(state, snapshot)?;
		if asset.context(state)? != line.trim() {
			return Err(stale(&asset.token));
		}
	}
	Ok(())
}

/// The agent may have moved a clip or renamed a track before pausing. It must
/// refresh those via get_project. File changes are external and need a fresh
/// explicit selection of that file, even if the visible name is unchanged.
pub(super) fn resume_context(
	state: &AppState,
	original: &str,
	updates: &str,
) -> Result<String, String> {
	fn file_path(line: &str) -> Option<String> {
		let row: Value = serde_json::from_str(line).ok()?;
		match row.get("type")?.as_str()? {
			"audio_file" | "mix_reference" => Some(row.get("path")?.as_str()?.to_owned()),
			_ => None,
		}
	}

	validate_targets(state, updates)?;
	let selected: std::collections::HashSet<_> = updates.lines().filter_map(file_path).collect();
	let mut retained = Vec::new();
	for line in original.lines() {
		if let Some(path) = file_path(line) {
			if selected.contains(&path) {
				continue;
			}
			validate_targets(state, line)?;
		}
		retained.push(line);
	}
	Ok(retained.join("\n"))
}

/// Keep file stamps and local archive identifiers off the model wire.
pub fn model_context(context: &str) -> String {
	context
		.lines()
		.map(|line| {
			if let Ok(Value::Object(mut row)) = serde_json::from_str(line)
				&& row.remove(LOCAL_TARGET).is_some()
			{
				return Value::Object(row).to_string();
			}
			line.to_owned()
		})
		.collect::<Vec<_>>()
		.join("\n")
}

fn section_end(project: &Project, i: usize) -> Option<Tick> {
	let end = project
		.markers
		.get(i + 1)
		.map_or_else(|| project.end_tick(), |m| m.tick);
	(end > project.markers[i].tick).then_some(end)
}

/// Built once per document revision or directory scan. Fold names and search
/// terms once. Only the ten matches returned to the picker are cloned.
#[derive(Default)]
struct Index {
	rows: Vec<Row>,
	names: HashMap<String, usize>,
}

struct Row {
	target: Target,
	label: String,
	detail: String,
	kind: &'static str,
	name: String,
	terms: String,
	order: usize,
}

impl Row {
	fn asset(&self, scope: &Arc<Scope>, duplicate: bool) -> Asset {
		let label = self.label.trim().replace(char::is_control, " ");
		// Reserve paths for files and bracketed suffixes for disambiguation,
		// even if a track is itself named "Audio/...wav" or "Bass [Track #1]".
		let qualify = duplicate || label.is_empty() || label.contains('/') || label.ends_with(']');
		let label = if label.is_empty() { self.kind } else { &label };
		let token = match self.target {
			Target::File { .. } if duplicate => format!("@{}", self.detail),
			Target::Section(beat) if qualify => {
				format!("@{label} [{} {}]", tr("Beat"), beat.beats())
			}
			Target::Track(_) | Target::Clip(_) if qualify => {
				format!("@{label} [{} #{}]", self.kind, self.order + 1)
			}
			_ => format!("@{label}"),
		};
		Asset {
			label: self.label.clone(),
			detail: self.detail.clone(),
			kind: self.kind.into(),
			scope: scope.clone(),
			target: self.target.clone(),
			token,
		}
	}
}

impl Index {
	fn push(
		&mut self,
		target: Target,
		label: &str,
		kind: &'static str,
		detail: String,
		extra: &str,
		order: usize,
	) {
		let name = label.trim().replace(char::is_control, " ").to_lowercase();
		let terms = format!("{kind} {detail} {extra}").to_lowercase();
		*self.names.entry(name.clone()).or_default() += 1;
		self.rows.push(Row {
			target,
			label: label.into(),
			detail,
			kind,
			name,
			terms,
			order,
		});
	}

	fn project(project: &Project) -> Self {
		let mut index = Self::default();
		index.push(
			Target::Master,
			tr("Master"),
			tr("Master"),
			tr("Mix").into(),
			"master",
			0,
		);
		for (i, marker) in project.markers.iter().enumerate() {
			let detail = match section_end(project, i) {
				Some(end) => beats(marker.tick, end),
				None => format!("{} {}", tr("Beat"), beat(marker.tick)),
			};
			index.push(
				Target::Section(marker.tick),
				&marker.name,
				tr("Section"),
				detail,
				"marker section",
				i,
			);
		}
		let mut clip_order = 0;
		for (i, track) in project.tracks.iter().enumerate() {
			let number = i + 1;
			index.push(
				Target::Track(track.id),
				&track.name,
				tr("Track"),
				format!("#{number} · {}", edits::kind_name(track.kind)),
				&track.id.to_string(),
				i,
			);
			for clip in &track.clips {
				let kind = if clip.is_midi() {
					tr("MIDI")
				} else {
					tr("Audio")
				};
				index.push(
					Target::Clip(clip.id),
					&clip.name,
					tr("Clip"),
					format!(
						"#{} · {} · {kind} · {}",
						clip_order + 1,
						track.name,
						beats(clip.start, clip.end())
					),
					&clip.id.to_string(),
					clip_order,
				);
				clip_order += 1;
			}
		}
		index
	}
}

fn beat(tick: Tick) -> String {
	i18n::decimal(((tick.beats() * 1000.).round() / 1000.).to_string())
}

fn beats(start: Tick, end: Tick) -> String {
	format!("{} {}–{}", tr("Beats"), beat(start), beat(end))
}

#[derive(Default)]
pub struct Assets {
	scope: Option<Arc<Scope>>,
	language: Option<Language>,
	revision: Option<u64>,
	reference: Option<PathBuf>,
	project: Index,
	files: Index,
	scan: Option<Job<Index>>,
	refresh: bool,
	cached: Option<(String, Vec<Asset>)>,
}

impl Assets {
	/// Recheck the disk after the user opens the import folder. Never block on
	/// the previous job or start a second concurrent scan of the same folder.
	pub fn refresh(&mut self) {
		self.refresh = true;
	}

	pub fn search(&mut self, state: &AppState, query: &str) -> Vec<Asset> {
		let language = i18n::current();
		if self.language != Some(language)
			|| self.scope.as_ref().is_none_or(|s| !s.matches(state))
			|| self.reference != state.mix.reference
		{
			*self = Self {
				scope: Some(Arc::new(Scope::new(state))),
				language: Some(language),
				reference: state.mix.reference.clone(),
				refresh: true,
				..Self::default()
			};
		}
		let scope = self.scope.as_ref().unwrap();
		if self.revision != Some(state.session_key.1) {
			self.revision = Some(state.session_key.1);
			self.project = Index::project(state.project());
			self.cached = None;
		}
		if let Some(result) = self.scan.as_ref().and_then(Job::poll) {
			self.scan = None;
			self.files = result.unwrap_or_default();
			self.cached = None;
		}
		if self.scan.is_none()
			&& std::mem::take(&mut self.refresh)
			&& let Some(root) = scope.root.clone()
		{
			let reference = self.reference.clone();
			let refs = state.project().file_refs();
			self.scan = Some(Job::spawn("chat-assets", state.waker.clone(), move || {
				i18n::set_thread(Some(language));
				scan(
					&root,
					reference.as_deref(),
					refs.into_iter().map(|r| r.path),
				)
			}));
		}
		let query = query.trim().trim_start_matches('@').to_lowercase();
		if let Some((old, rows)) = &self.cached
			&& query == *old
		{
			return rows.clone();
		}
		let rows = self.matches(scope, &query);
		self.cached = Some((query, rows.clone()));
		rows
	}

	fn matches(&self, scope: &Arc<Scope>, query: &str) -> Vec<Asset> {
		let mut best = Vec::with_capacity(LIMIT + 1);
		for row in self.files.rows.iter().chain(&self.project.rows) {
			let score = if row.name == query || row.detail.eq_ignore_ascii_case(query) {
				0
			} else if row.name.starts_with(query) {
				1
			} else if row.name.contains(query) {
				2
			} else if row.terms.contains(query) {
				3
			} else {
				continue;
			};
			// Interleave file, master, section, track and clip on a bare @.
			let rank = (score, row.order);
			let i = best.partition_point(|(other, _)| *other <= rank);
			if i < LIMIT {
				best.insert(i, (rank, row));
				best.truncate(LIMIT);
			}
		}
		best.into_iter()
			.map(|(_, row)| {
				let count = |index: &Index| index.names.get(&row.name).copied().unwrap_or_default();
				row.asset(scope, count(&self.files) + count(&self.project) > 1)
			})
			.collect()
	}
}

fn portable(relative: &Path) -> String {
	relative
		.to_string_lossy()
		.replace(std::path::MAIN_SEPARATOR, "/")
}

fn metadata(path: &Path) -> Option<fs::Metadata> {
	let meta = path.symlink_metadata().ok()?;
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt;
		// Directory junctions are reparse points too.
		if meta.file_attributes() & 0x400 != 0 {
			return None;
		}
	}
	(!meta.is_symlink()).then_some(meta)
}

fn project_dir(root: &Path) -> Option<PathBuf> {
	if !metadata(root)?.is_dir() {
		return None;
	}
	real_path(root).ok().filter(|dir| !broad_project_root(dir))
}

fn plain_dir(dir: &Path) -> bool {
	metadata(dir).is_some_and(|meta| meta.is_dir()) && real_path(dir).ok().as_deref() == Some(dir)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
	bytes: u64,
	modified_ns: String,
	#[cfg(unix)]
	inode: u64,
}

fn relative_audio(relative: &Path) -> bool {
	let Some(raw) = relative.to_str() else {
		return false;
	};
	raw.trim() == raw
		&& !raw.chars().any(char::is_control)
		&& !(cfg!(windows) && raw.contains(':'))
		&& relative
			.extension()
			.is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
		&& relative.components().all(
			|part| matches!(part, Component::Normal(name) if !name.as_encoded_bytes().starts_with(b".")),
		)
}

fn audio_stamp(root: &Path, relative: &Path) -> Option<Stamp> {
	// Reject paths the agent would trim or reinterpret, and inspect each
	// component before following it, including for document-supplied paths.
	if !relative_audio(relative) {
		return None;
	}
	let mut path = root.to_path_buf();
	let mut parts = relative.components().peekable();
	while let Some(component) = parts.next() {
		path.push(component);
		if parts.peek().is_some() && !metadata(&path)?.is_dir() {
			return None;
		}
	}
	let meta = metadata(&path)?;
	if !meta.is_file() || real_path(&path).ok()? != path {
		return None;
	}
	Some(Stamp {
		bytes: meta.len(),
		modified_ns: match meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH) {
			Ok(t) => t.as_nanos().to_string(),
			Err(e) => format!("-{}", e.duration().as_nanos()),
		},
		#[cfg(unix)]
		inode: std::os::unix::fs::MetadataExt::ino(&meta),
	})
}

fn scan(folder: &Path, reference: Option<&Path>, refs: impl Iterator<Item = PathBuf>) -> Index {
	#[derive(PartialEq, Eq, PartialOrd, Ord)]
	enum Group {
		Reference,
		Import,
		Other,
	}

	let Some(root) = project_dir(folder) else {
		return Index::default();
	};
	let relative = |p: &Path| {
		p.strip_prefix(folder)
			.or_else(|_| p.strip_prefix(&root))
			.ok()
			.map(Path::to_owned)
	};
	let reference = reference.and_then(relative);
	let mut files = BTreeMap::new();
	let mut add = |path: PathBuf| {
		let group = if reference.as_ref() == Some(&path) || path.starts_with("References") {
			Group::Reference
		} else if path.starts_with(IMPORTS) {
			Group::Import
		} else {
			Group::Other
		};
		if let std::collections::btree_map::Entry::Vacant(slot) = files.entry((group, path))
			&& let Some(stamp) = audio_stamp(&root, &slot.key().1)
		{
			slot.insert(stamp);
		}
	};
	for path in reference
		.iter()
		.cloned()
		.chain(refs.filter_map(|p| relative(&p)))
	{
		add(path);
	}
	visit_audio(&root, add);
	let mut index = Index::default();
	for (order, ((group, path), stamp)) in files.into_iter().enumerate() {
		let reference = group == Group::Reference;
		let kind = if reference {
			tr("Reference")
		} else {
			tr("File")
		};
		let label = path.file_name().unwrap().to_string_lossy().into_owned();
		let detail = portable(&path);
		index.push(
			Target::File {
				path,
				stamp,
				reference,
			},
			&label,
			kind,
			detail,
			"audio file reference",
			order,
		);
	}
	index
}

fn visit_audio(root: &Path, mut add: impl FnMut(PathBuf)) {
	// Only inspect direct children of the project and its known media trees.
	let mut dirs = ["", "References", RENDERS_DIR, SAMPLES_DIR, AUDIO_DIR]
		.map(PathBuf::from)
		.to_vec();
	// Pop Imports first, even if a large sample library exhausts the scan.
	if plain_dir(&root.join(AUDIO_DIR)) {
		dirs.push(PathBuf::from(IMPORTS));
	}
	let mut remaining = 65_536;
	while let Some(dir) = dirs.pop() {
		let absolute = root.join(&dir);
		if !plain_dir(&absolute) {
			continue;
		}
		let Ok(entries) = fs::read_dir(absolute) else {
			continue;
		};
		for entry in entries.flatten() {
			if remaining == 0 {
				return;
			}
			remaining -= 1;
			let Ok(kind) = entry.file_type() else {
				continue;
			};
			let name = entry.file_name();
			if name.to_string_lossy().starts_with('.') {
				continue;
			}
			let path = dir.join(name);
			if kind.is_dir()
				&& !dir.as_os_str().is_empty()
				&& path != Path::new(IMPORTS)
				&& path.components().count() <= 16
			{
				dirs.push(path);
			} else if kind.is_file() {
				add(path);
			}
		}
	}
}

fn imports(root: &Path) -> std::io::Result<PathBuf> {
	// Untitled songs and projects stored directly in a home folder may
	// have no media directory yet when the Open folder button is pressed.
	fs::create_dir_all(root)?;
	let mut dir = project_dir(root).ok_or(std::io::ErrorKind::NotADirectory)?;
	for component in Path::new(IMPORTS) {
		dir.push(component);
		// Check Audio before creating Imports, even when Audio already existed.
		if let Err(error) = fs::create_dir(&dir)
			&& error.kind() != std::io::ErrorKind::AlreadyExists
		{
			return Err(error);
		}
		if !plain_dir(&dir) {
			return Err(std::io::ErrorKind::PermissionDenied.into());
		}
	}
	Ok(dir)
}

/// Show the folder in the OS file manager. This grants no additional file or
/// listening permissions and does not import anything into the arrangement.
pub fn open_imports(state: &mut AppState) {
	if let Err(error) = files_root(state)
		.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))
		.and_then(|root| imports(&root))
		.and_then(|dir| {
			// A minimal Linux desktop may not have xdg-open. Leave the full
			// path in the notice log so the user can still find the folder.
			export::open_folder(&dir).map_err(|error| {
				std::io::Error::new(error.kind(), format!("{error} ({})", dir.display()))
			})
		}) {
		state.notices.error(trf(
			"Could not open Audio/Imports. {error}",
			&[("error", &error)],
		));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Clip, ClipPatch, Command, Document, Marker, Track, TrackKind};
	use serde_json::Value;
	use std::time::{Duration, Instant};
	use tempfile::tempdir;

	fn saved(root: &Path, project: Project) -> AppState {
		let mut state = AppState::headless();
		state.load_document(Document::new(project), Some(root.join("Song.cdz")));
		state
	}

	fn context(asset: &Asset, state: &AppState) -> Value {
		serde_json::from_str(&asset.context(state).unwrap()).unwrap()
	}

	fn scanned(index: &mut Assets, state: &AppState, query: &str) -> Vec<Asset> {
		let start = Instant::now();
		loop {
			let results = index.search(state, query);
			if index.scan.is_none() {
				return results;
			}
			assert!(start.elapsed() < Duration::from_secs(5));
			std::thread::sleep(Duration::from_millis(2));
		}
	}

	#[test]
	fn resolves_ids_and_live_ranges_and_rejects_removed_targets() {
		let dir = tempdir().unwrap();
		let beat = Tick::from_beats;
		let mut song = Project::new("Song");
		let mut track = Track::new("Lead Vocal", TrackKind::Instrument);
		let clip = Clip::midi("Vocal line", beat(8.5), beat(16.0));
		let (track_id, clip_id) = (track.id, clip.id);
		track.clips.push(clip);
		song.tracks.push(track);
		song.markers.push(Marker::new(beat(8.0), "Chorus"));
		song.markers.push(Marker::new(beat(16.0), "Bridge"));
		let mut state = saved(dir.path(), song);
		let mut index = Assets::default();
		let first = |index: &mut Assets, text: &str| index.search(&state, text).remove(0);
		let track = first(&mut index, "@lead vocal");
		assert_eq!(track.mention(), "@Lead Vocal");
		assert_eq!(context(&track, &state)["track_id"], json!(track_id));
		let clip = first(&mut index, "Vocal line");
		let data = context(&clip, &state);
		let queued = clip.context(&state).unwrap();
		assert!(validate_targets(&state, &queued).is_ok());
		assert_eq!(data["track_id"], json!(track_id));
		assert_eq!(data["clip_id"], json!(clip_id));
		assert_eq!(data["start_beat"], 8.5);
		let chorus = first(&mut index, "chorus");
		assert_eq!(context(&chorus, &state)["beat"], 8.0);
		assert_eq!(context(&chorus, &state)["end_beat"], 16.0);
		let bridge = first(&mut index, "bridge");
		assert_eq!(context(&bridge, &state)["end_beat"], 24.5);
		assert_eq!(
			context(&first(&mut index, "master"), &state)["type"],
			"master"
		);
		assert!(state.apply(Command::UpdateClip {
			clip: clip_id,
			patch: ClipPatch {
				start: Some(beat(10.0)),
				..Default::default()
			},
		}));
		assert_eq!(context(&clip, &state)["start_beat"], 10.0);
		assert!(validate_targets(&state, &queued).is_err());
		let restored = Asset::restore(&state, &clip.snapshot()).unwrap();
		assert_eq!(context(&restored, &state)["start_beat"], 10.0);
		assert_eq!(context(&bridge, &state)["end_beat"], 26.0);
		assert!(state.apply(Command::RemoveTrack { track: track_id }));
		assert!(track.context(&state).is_err());
		assert!(clip.context(&state).is_err());
		assert!(index.search(&state, "vocal").is_empty());
		assert!(state.apply(Command::RemoveMarker { tick: beat(8.0) }));
		assert!(chorus.context(&state).is_err());
	}

	#[test]
	fn disambiguates_duplicate_labels_and_finds_ids_beyond_the_first_ten() {
		let dir = tempdir().unwrap();
		let mut song = Project::new("Song");
		for _ in 0..15 {
			let mut track = Track::new("Bass", TrackKind::Instrument);
			track
				.clips
				.push(Clip::midi("Bass", Tick::ZERO, Tick::from_beats(1.0)));
			song.tracks.push(track);
		}
		song.markers.push(Marker::new(Tick::ZERO, "Bass"));
		let id = song.tracks.last().unwrap().clips[0].id;
		song.tracks
			.push(Track::new("Bass [Track #1]", TrackKind::Audio));
		let state = saved(dir.path(), song);
		let mut index = Assets::default();
		let hits = index.search(&state, "BASS");
		assert_eq!(hits.len(), 10);
		let tokens: std::collections::HashSet<_> = hits.iter().map(Asset::mention).collect();
		assert_eq!(tokens.len(), hits.len());
		assert!(!tokens.contains(&index.search(&state, "Bass [Track #1]")[0].mention()));
		let selected = &index.search(&state, &id.to_string())[0];
		assert_eq!(context(selected, &state)["clip_id"], json!(id));
	}

	#[test]
	fn indexes_relative_audio_paths_and_mix_references_only_within_the_project() {
		let dir = tempdir().unwrap();
		let root = dir.path();
		let outside = tempdir().unwrap();
		let imports = imports(root).unwrap();
		fs::create_dir(imports.join("Take 1")).unwrap();
		fs::write(imports.join("Take 1/Vocal.WAV"), b"a").unwrap();
		fs::write(root.join("Vocal.WAV"), b"b").unwrap();
		fs::write(imports.join("notes.txt"), b"no").unwrap();
		fs::create_dir(root.join("Other project")).unwrap();
		fs::write(root.join("Other project/Hidden.wav"), b"no").unwrap();
		fs::create_dir(root.join("Takes")).unwrap();
		let local = root.join("Takes/Selected.flac");
		fs::write(&local, b"mix").unwrap();
		let external = outside.path().join("Private.wav");
		fs::write(&external, b"private").unwrap();
		let mut song = Project::new("Song");
		let mut vox = Track::new("Voice", TrackKind::Audio);
		let take = root.join("Takes/First.wav");
		fs::write(&take, b"take").unwrap();
		vox.clips
			.push(Clip::audio("Sing", Tick::ZERO, Tick::from_beats(2.), take));
		song.tracks.push(vox);
		let mut state = saved(root, song);
		state.mix.reference = Some(local);
		let mut index = Assets::default();
		let files = scanned(&mut index, &state, "vocal.wav");
		assert_eq!(files.len(), 2);
		assert_ne!(files[0].mention(), files[1].mention());
		let path = "Audio/Imports/Take 1/Vocal.WAV";
		let hit = &index.search(&state, path)[0];
		assert_eq!(context(hit, &state)["path"], path);
		assert!(
			!hit.context(&state)
				.unwrap()
				.contains(root.to_str().unwrap())
		);
		assert!(index.search(&state, "notes.txt").is_empty());
		assert!(index.search(&state, "hidden").is_empty());
		assert_eq!(
			index.search(&state, "first.wav")[0].detail,
			"Takes/First.wav"
		);
		let selected = &index.search(&state, "selected.flac")[0];
		assert_eq!(context(selected, &state)["type"], "mix_reference");
		state.mix.reference = Some(external);
		assert!(scanned(&mut index, &state, "private").is_empty());
		fs::write(root.join(path), b"new file").unwrap();
		assert!(hit.context(&state).is_err());
		index.refresh();
		let new = &scanned(&mut index, &state, path)[0];
		assert!(new.context(&state).is_ok());
		fs::remove_file(root.join(path)).unwrap();
		assert!(new.context(&state).is_err());
	}

	#[test]
	fn projects_at_a_volume_root_use_separate_durable_media_folders() {
		let dir = tempdir().unwrap();
		let canonical = real_path(dir.path()).unwrap();
		let volume = canonical.ancestors().last().unwrap();
		let media = |folder: &Path, name: &str| {
			let mut state = AppState::headless();
			state.enable_producer(dir.path().join("producer"));
			state.load_document(Document::new(Project::new("Song")), Some(folder.join(name)));
			let root = files_root(&state).unwrap();
			assert!(root.starts_with(dir.path().join("producer/media")));
			assert_eq!(root, PathBuf::from(state.ai_context().files_root));
			root
		};
		let first = media(volume, "First.cdz");
		let file = imports(&first).unwrap().join("Lead.wav");
		fs::write(file, b"take one").unwrap();
		let reopened = media(volume, "First.cdz");
		assert_eq!(first, reopened);
		assert_eq!(scan(&reopened, None, std::iter::empty()).rows.len(), 1);
		assert_ne!(first, media(volume, "Second.cdz"));
		if let Some(home) = cadenza_core::paths::home_dir().filter(|h| h.is_dir()) {
			assert_ne!(media(&home, "First.cdz"), home);
		}
	}

	#[test]
	fn replacing_a_paused_file_requires_reselecting_that_exact_path() {
		let dir = tempdir().unwrap();
		let path = imports(dir.path()).unwrap().join("Lead.wav");
		fs::write(&path, b"take one").unwrap();
		fs::write(dir.path().join("Lead.wav"), b"different").unwrap();
		let state = saved(dir.path(), Project::new("Song"));
		let mut index = Assets::default();
		let pick = |index: &mut Assets, query| {
			scanned(index, &state, "Lead.wav")
				.into_iter()
				.find(|a| a.detail == query)
				.unwrap()
				.context(&state)
				.unwrap()
		};
		let first = pick(&mut index, "Audio/Imports/Lead.wav");
		let original = format!("Chorus\n{first}");
		assert_eq!(resume_context(&state, &original, "").unwrap(), original);
		fs::write(path, b"new recording").unwrap();
		index.refresh();
		let other = pick(&mut index, "Lead.wav");
		assert!(resume_context(&state, &original, "").is_err());
		assert!(resume_context(&state, &original, &other).is_err());
		assert!(resume_context(&state, &original, &first).is_err());
		let new = pick(&mut index, "Audio/Imports/Lead.wav");
		assert_eq!(resume_context(&state, &original, &new).unwrap(), "Chorus");
	}

	#[test]
	fn queued_file_versions_are_local_and_are_checked_again_before_dispatch() {
		let dir = tempdir().unwrap();
		let path = imports(dir.path()).unwrap().join("Vocal.wav");
		fs::write(&path, b"first").unwrap();
		let mut state = saved(dir.path(), Project::new("Song"));
		let mut index = Assets::default();
		let asset = scanned(&mut index, &state, "Vocal.wav").remove(0);
		let context = asset.context(&state).unwrap();
		assert!(!context.contains(dir.path().to_str().unwrap()));
		assert!(validate_targets(&state, &format!("Master meter\nnull\n{context}")).is_ok());
		let public: Value = serde_json::from_str(&model_context(&context)).unwrap();
		assert_eq!(
			public,
			json!({
				"mention": "@Vocal.wav", "type": "audio_file", "path": "Audio/Imports/Vocal.wav"
			})
		);
		assert!(validate_targets(&state, &public.to_string()).is_err());
		let mut forged: Value = serde_json::from_str(&context).unwrap();
		forged["path"] = json!("../Other.wav");
		assert!(validate_targets(&state, &forged.to_string()).is_err());
		let mut snapshot = asset.snapshot();
		for path in ["../Other.wav", "/tmp/Other.wav", "Audio/../../Other.wav"] {
			snapshot["target"]["File"]["path"] = json!(path);
			assert!(Asset::restore(&state, &snapshot).is_err());
		}
		state.ai.work.paused = true;
		assert!(state.submit_producer("Import @Vocal.wav", &context, false));
		state.ai.work.paused = false;
		fs::write(path, b"replacement").unwrap();
		assert!(validate_targets(&state, &context).is_err());
		assert!(!state.producer_run_next());
		assert!(!state.ai.busy());
		assert_eq!(state.ai.work.queue.len(), 1);
		let master = index.search(&state, "master").remove(0);
		let master_context = master.context(&state).unwrap();
		state.ai.clear();
		assert!(validate_targets(&state, &master_context).is_err());
	}

	#[test]
	fn unsaved_imports_and_cache_stay_bound_to_their_project() {
		let dir = tempdir().unwrap();
		let mut state = AppState::headless();
		state.ai.session_dir = dir.path().join("chat");
		let root = PathBuf::from(state.ai_context().files_root);
		let folder = imports(&root).unwrap();
		assert_eq!(folder, real_path(&root).unwrap().join(IMPORTS));
		fs::write(folder.join("Unsaved.wav"), b"audio").unwrap();
		let mut index = Assets::default();
		let file = &scanned(&mut index, &state, "unsaved.wav")[0];
		assert_eq!(context(file, &state)["path"], "Audio/Imports/Unsaved.wav");
		let master = &index.search(&state, "master")[0];
		index.refresh();
		index.search(&state, "");
		state.load_document(Document::new(Project::new("Next")), None);
		assert_ne!(files_root(&state).unwrap(), root);
		assert!(scanned(&mut index, &state, "unsaved.wav").is_empty());
		assert!(file.context(&state).is_err());
		assert!(master.context(&state).is_err());
		state.load_document(
			Document::new(Project::new("Saved")),
			Some(dir.path().join("Song.cdz")),
		);
		assert!(file.context(&state).is_err());
		assert!(master.context(&state).is_err());
		assert!(scanned(&mut index, &state, "unsaved.wav").is_empty());
		let saved_master = &index.search(&state, "master")[0];
		state.load_document(
			Document::new(Project::new("Reload")),
			Some(dir.path().join("Song.cdz")),
		);
		assert!(saved_master.context(&state).is_err());
	}

	#[cfg(unix)]
	#[test]
	fn an_unrepresentable_project_path_cannot_select_another_folder() {
		use std::os::unix::ffi::OsStrExt;
		let dir = tempdir().unwrap();
		let root = dir.path().join(std::ffi::OsStr::from_bytes(b"Song-\xff"));
		let wrong = PathBuf::from(root.to_string_lossy().as_ref());
		fs::create_dir(&wrong).unwrap();
		fs::write(wrong.join("private.wav"), b"private").unwrap();
		let state = saved(&root, Project::new("Song"));
		assert!(files_root(&state).is_none());
		assert!(state.ai_context().files_root.is_empty());
		assert!(scanned(&mut Assets::default(), &state, "private.wav").is_empty());
	}

	#[cfg(unix)]
	#[test]
	fn symlinks_are_never_indexed_opened_or_followed_when_creating_imports() {
		use std::os::unix::fs::symlink;
		let dir = tempdir().unwrap();
		let root = dir.path();
		let outside = tempdir().unwrap();
		let secret = outside.path().join("Private.wav");
		fs::write(&secret, b"a").unwrap();
		symlink(outside.path(), root.join(AUDIO_DIR)).unwrap();
		assert!(imports(root).is_err());
		assert!(!outside.path().join("Imports").exists());
		fs::remove_file(root.join(AUDIO_DIR)).unwrap();
		let folder = imports(root).unwrap();
		symlink(&secret, folder.join("linked.wav")).unwrap();
		symlink(outside.path(), folder.join("mixes")).unwrap();
		let original = folder.join("Original.wav");
		fs::write(&original, b"a").unwrap();
		let state = saved(root, Project::new("Song"));
		let mut index = Assets::default();
		let hits = scanned(&mut index, &state, ".wav");
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].mention(), "@Original.wav");
		fs::remove_file(&original).unwrap();
		symlink(&secret, &original).unwrap();
		assert!(hits[0].context(&state).is_err());
		fs::rename(&folder, root.join("Previous")).unwrap();
		symlink(outside.path(), &folder).unwrap();
		assert!(imports(root).is_err());
		assert!(!outside.path().join("Original.wav").exists());
	}
}
