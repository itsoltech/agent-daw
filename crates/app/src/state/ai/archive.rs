//! Project-local chat history. Each conversation has a small manifest and immutable
//! blocks of rows. The manifest rename commits draft, work and rows together. Listing
//! conversations never reads their transcripts, and editing a draft writes no rows.
//! Only chat data crosses this boundary. Provider settings, keys and audio stay out.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tempfile::{NamedTempFile, TempPath};

use super::ChatItem;
use crate::i18n::tr;

const ROWS: usize = 128;
const VERSION: u32 = 1;
const MEMORY: &str = "memory.txt";

#[derive(Clone)]
pub struct Conversation {
	pub id: String,
	pub title: String,
	pub items: Vec<ChatItem>,
	pub draft: String,
	pub total_usd: f64,
	pub work: Value,
}

impl Conversation {
	pub fn new() -> Self {
		Self {
			id: fresh_id(),
			title: String::new(),
			items: Vec::new(),
			draft: String::new(),
			total_usd: 0.0,
			work: Value::Null,
		}
	}
}

impl Default for Conversation {
	fn default() -> Self {
		Self::new()
	}
}

fn timestamp() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos() as u64
}

fn fresh_id() -> String {
	static NEXT: AtomicU64 = AtomicU64::new(0);
	format!(
		"{:016x}-{:x}-{:x}",
		timestamp(),
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	)
}

fn valid_id(id: &str) -> bool {
	(1..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
}

#[derive(Serialize, Deserialize)]
struct Header {
	version: u32,
	saved: u64,
	title: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
	#[serde(flatten)]
	header: Header,
	draft: String,
	total_usd: f64,
	work: Value,
	count: usize,
	blocks: Vec<String>,
}

fn invalid() -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, tr("Invalid conversation data."))
}

fn conflict() -> io::Error {
	io::Error::other(tr(
		"Chat history or project memory changed on disk. Your changes were not saved.",
	))
}

// Compare the entire manifest, including draft-only edits. File timestamps can
// have coarse resolution. These fingerprints live only within one open archive.
fn revision(bytes: &[u8]) -> u64 {
	let mut hasher = DefaultHasher::new();
	hasher.write(bytes);
	hasher.finish()
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
	if !path.symlink_metadata()?.is_file() {
		return Err(invalid());
	}
	fs::read(path)
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
	match read(path) {
		Ok(bytes) => Ok(Some(bytes)),
		Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
		Err(e) => Err(e),
	}
}

fn read_memory(root: &Path) -> io::Result<Option<String>> {
	let path = root.join(MEMORY);
	// Replacing a symlink is safe, reading the linked file is not.
	if path.is_symlink() {
		return Ok(None);
	}
	read_optional(&path)?
		.map(|b| String::from_utf8(b).map_err(|_| invalid()))
		.transpose()
}

fn manifest(bytes: &[u8]) -> io::Result<Manifest> {
	let state: Manifest = serde_json::from_slice(bytes).map_err(|_| invalid())?;
	if state.header.version != VERSION
		|| state.blocks.len() != state.count.div_ceil(ROWS)
		|| !state.blocks.iter().all(|key| valid_id(key))
	{
		return Err(invalid());
	}
	Ok(state)
}

fn block_path(root: &Path, id: &str, index: usize, key: &str) -> PathBuf {
	root.join(format!("chat-{id}.{index}.{key}.rows"))
}

fn sync_dir(_root: &Path) -> io::Result<()> {
	#[cfg(unix)]
	File::open(_root)?.sync_all()?;
	Ok(())
}

pub(super) fn prepare(root: &Path) -> io::Result<()> {
	if root.as_os_str().is_empty() || root.is_symlink() {
		return Err(invalid());
	}
	let mut dir = fs::DirBuilder::new();
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		dir.mode(0o700);
	}
	dir.recursive(true).create(root)
}

// Readers hold the same lock through their last block read, so a concurrent save
// cannot retire a block just as another app instance is opening the conversation.
fn lock(root: &Path) -> io::Result<File> {
	let path = root.join(".archive.lock");
	if root.as_os_str().is_empty() || root.is_symlink() || path.is_symlink() {
		return Err(invalid());
	}
	let mut options = File::options();
	#[cfg(unix)]
	{
		use std::os::unix::fs::OpenOptionsExt;
		options.mode(0o600);
	}
	let file = options
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(path)?;
	file.lock()?;
	Ok(file)
}

fn replace(root: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
	let mut tmp = NamedTempFile::new_in(root)?;
	tmp.write_all(bytes)?;
	tmp.as_file().sync_all()?;
	tmp.persist(path)?;
	Ok(())
}

#[derive(Clone)]
struct Block {
	key: String,
	rows: Arc<[ChatItem]>,
}

/// Default is memory-only, including before a project directory has been chosen.
#[derive(Default)]
pub struct Archive {
	root: Option<PathBuf>,
	index: Vec<(String, String)>,
	last_saved: u64,
	memory: Option<String>,
	local: HashMap<String, Conversation>,
	// Keep the baseline per conversation, including destinations discovered by
	// open() for Save As. Only a successful load or commit refreshes it.
	revisions: RefCell<HashMap<String, u64>>,
	// Only the active conversation. Compare complete rows so even a tool result
	// arriving out of order or a change deep in the history is noticed.
	cache: RefCell<Vec<Block>>,
}

impl Archive {
	pub fn open(root: PathBuf) -> Self {
		if root.as_os_str().is_empty() || root.is_symlink() {
			return Self {
				root: Some(root),
				..Self::default()
			};
		}
		let mut entries = Vec::new();
		let mut revisions = HashMap::new();
		if let Ok(files) = fs::read_dir(&root) {
			for file in files.flatten() {
				let name = file.file_name();
				let Some(id) = name
					.to_str()
					.and_then(|n| n.strip_prefix("chat-")?.strip_suffix(".json"))
				else {
					continue;
				};
				if valid_id(id)
					&& let Ok(bytes) = read(&file.path())
					&& let Ok(header) = serde_json::from_slice::<Header>(&bytes)
					&& header.version == VERSION
				{
					revisions.insert(id.to_owned(), revision(&bytes));
					entries.push((header.saved, (id.to_owned(), header.title)));
				}
			}
		}
		entries.sort_unstable_by(|a, b| b.cmp(a));
		Self {
			memory: read_memory(&root).unwrap_or_default(),
			root: Some(root),
			last_saved: entries.first().map_or(0, |entry| entry.0),
			index: entries.into_iter().map(|(_, item)| item).collect(),
			revisions: RefCell::new(revisions),
			..Self::default()
		}
	}

	pub fn list(&self) -> Vec<(String, String)> {
		self.index.clone()
	}

	pub fn latest(&self) -> Option<Conversation> {
		self.index.iter().find_map(|(id, _)| self.load(id).ok())
	}

	pub fn load(&self, id: &str) -> Result<Conversation, String> {
		self.read_conversation(id).map_err(|e| e.to_string())
	}

	fn read_conversation(&self, id: &str) -> io::Result<Conversation> {
		if !valid_id(id) {
			return Err(invalid());
		}
		let Some(root) = &self.root else {
			return self.local.get(id).cloned().ok_or_else(invalid);
		};
		let _lock = lock(root)?;
		let bytes = read(&root.join(format!("chat-{id}.json")))?;
		let state = manifest(&bytes)?;
		let mut cache = Vec::new();
		let mut items = Vec::new();
		for (i, key) in state.blocks.into_iter().enumerate() {
			let bytes = read(&block_path(root, id, i, &key))?;
			let rows: Vec<ChatItem> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
			if rows.len() != ROWS.min(state.count - items.len()) {
				return Err(invalid());
			}
			items.extend_from_slice(&rows);
			cache.push(Block {
				key,
				rows: rows.into(),
			});
		}
		self.revisions
			.borrow_mut()
			.insert(id.to_owned(), revision(&bytes));
		self.cache.replace(cache);
		Ok(Conversation {
			id: id.into(),
			title: state.header.title,
			items,
			draft: state.draft,
			total_usd: state.total_usd,
			work: state.work,
		})
	}

	pub fn save(&mut self, c: &Conversation) -> Result<(), String> {
		if !valid_id(&c.id) || !c.total_usd.is_finite() {
			return Err(invalid().to_string());
		}
		let saved = timestamp().max(self.last_saved.saturating_add(1));
		let title = if c.title.trim().is_empty() {
			let first = c.items.iter().find_map(|row| match row {
				ChatItem::User(text) => Some(text.as_str()),
				_ => None,
			});
			let title = excerpt(first.unwrap_or(&c.draft), 160);
			if title.is_empty() {
				tr("New conversation").into()
			} else {
				title
			}
		} else {
			safe_text(&c.title).to_owned()
		};
		let mut work = c.work.clone();
		scrub_work(&mut work);
		let state = Manifest {
			header: Header {
				version: VERSION,
				saved,
				title: title.clone(),
			},
			draft: safe_text(&c.draft).to_owned(),
			total_usd: c.total_usd,
			work,
			count: c.items.len(),
			blocks: Vec::new(),
		};
		if let Some(root) = &self.root {
			let cache = self.commit(root, c, state).map_err(|e| e.to_string())?;
			self.cache.replace(cache);
		} else {
			let mut local = c.clone();
			local.title = title.clone();
			local.work = state.work;
			local.draft = state.draft;
			scrub_rows(&mut local.items).map_err(|e| e.to_string())?;
			self.local.insert(c.id.clone(), local);
		}
		self.index.retain(|(id, _)| id != &c.id);
		self.index.insert(0, (c.id.clone(), title));
		self.last_saved = saved;
		Ok(())
	}

	fn commit(&self, root: &Path, c: &Conversation, mut state: Manifest) -> io::Result<Vec<Block>> {
		prepare(root)?;
		let _lock = lock(root)?;
		let id = &c.id;
		let path = root.join(format!("chat-{id}.json"));
		let previous = read_optional(&path)?;
		if previous.as_deref().map(revision) != self.revisions.borrow().get(id).copied() {
			return Err(conflict());
		}
		let old = previous
			.as_deref()
			.map(manifest)
			.transpose()?
			.map_or_else(Vec::new, |m| m.blocks);
		let cache = self.cache.borrow();
		let mut next = Vec::new();
		// If any write fails before publish, remove all newly staged blocks.
		let mut staged = Vec::new();
		for (i, rows) in c.items.chunks(ROWS).enumerate() {
			let block = if let Some(block) = cache.get(i)
				&& old.get(i) == Some(&block.key)
				&& block.rows.as_ref() == rows
			{
				block.clone()
			} else {
				let mut rows = rows.to_vec();
				scrub_rows(&mut rows)?;
				let key = fresh_id();
				let mut tmp = NamedTempFile::new_in(root)?;
				tmp.write_all(&serde_json::to_vec(&rows)?)?;
				tmp.as_file().sync_all()?;
				let path = block_path(root, id, i, &key);
				tmp.persist_noclobber(&path)?;
				staged.push(TempPath::try_from_path(path)?);
				Block {
					key,
					rows: rows.into(),
				}
			};
			state.blocks.push(block.key.clone());
			next.push(block);
		}
		if !staged.is_empty() {
			sync_dir(root)?;
		}
		let bytes = serde_json::to_vec(&state)?;
		replace(root, &path, &bytes)?;
		// The rename has made the new blocks visible, even if the directory
		// sync fails. Keep both generations until we know the commit is durable.
		for file in &mut staged {
			file.disable_cleanup(true);
		}
		sync_dir(root)?;
		self.revisions
			.borrow_mut()
			.insert(id.clone(), revision(&bytes));
		// Once the new manifest is durable, the previous blocks can be retired.
		for (i, key) in old.iter().enumerate() {
			if state.blocks.get(i) != Some(key) {
				let _ = fs::remove_file(block_path(root, id, i, key));
			}
		}
		Ok(next)
	}

	pub fn memory(&self) -> String {
		self.memory.clone().unwrap_or_default()
	}

	pub fn save_memory(&mut self, memory: &str) -> Result<(), String> {
		let memory = safe_text(memory);
		if let Some(root) = &self.root {
			prepare(root)
				.and_then(|()| {
					let _lock = lock(root)?;
					if read_memory(root)? != self.memory {
						return Err(conflict());
					}
					replace(root, &root.join(MEMORY), memory.as_bytes())?;
					sync_dir(root)
				})
				.map_err(|e| e.to_string())?;
		}
		self.memory = Some(memory.to_owned());
		Ok(())
	}
}

// Credentials are managed separately in secrets.rs. Also guard against an API key
// pasted into a message, echoed in a diagnostic, or accidentally added to work data.
fn sensitive_field(key: &str) -> bool {
	matches!(
		key,
		"api_key"
			| "api-key"
			| "apikey"
			| "authorization"
			| "password"
			| "token" | "access_token"
			| "accesstoken"
			| "refresh_token"
			| "refreshtoken"
			| "client_secret"
			| "clientsecret"
			| "secret"
			| "audio_url"
			| "audiourl"
			| "input_audio"
	) || key.ends_with("_api_key")
		|| key.ends_with("-api-key")
}

pub(super) fn safe_text(text: &str) -> &str {
	let lower = text.to_ascii_lowercase();
	if lower.contains("data:audio/")
		|| lower.contains(";base64,")
		|| lower.contains("bearer ")
		|| lower.contains("bearer\t")
		|| lower.match_indices("sk-").any(|(i, _)| {
			!lower[..i].ends_with(|c: char| c.is_ascii_alphanumeric()) && lower.len() - i > 5
		}) || lower.match_indices([':', '=']).any(|(i, _)| {
		let name = lower[..i].trim_end_matches([' ', '\t', '"', '\'']);
		sensitive_field(
			name.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
				.next()
				.unwrap_or(""),
		)
	}) {
		"[redacted]"
	} else {
		text
	}
}

pub(super) fn scrub_work(value: &mut Value) {
	match value {
		Value::Object(map) => {
			map.retain(|key, _| {
				!sensitive_field(&key.to_ascii_lowercase()) && safe_text(key) == key
			});
			map.values_mut().for_each(scrub_work);
		}
		Value::Array(items) => items.iter_mut().for_each(scrub_work),
		Value::String(text) => scrub(text),
		_ => {}
	}
}

fn scrub(text: &mut String) {
	if safe_text(text) != text {
		*text = "[redacted]".into();
	}
}

fn scrub_rows(rows: &mut [ChatItem]) -> io::Result<()> {
	for row in rows {
		match row {
			ChatItem::User(text)
			| ChatItem::Assistant { text, .. }
			| ChatItem::Thinking { text, .. }
			| ChatItem::Notice(text)
			| ChatItem::Error { text, .. } => scrub(text),
			ChatItem::Tool {
				agent,
				name,
				args,
				targets,
				summary,
				result,
				..
			} => {
				if let Some(agent) = agent {
					scrub(&mut agent.name);
				}
				scrub(name);
				scrub(args);
				for (label, target) in targets {
					scrub(label);
					scrub(target);
				}
				scrub(summary);
				if let Some(result) = result {
					scrub(result);
				}
			}
			ChatItem::Footer {
				status,
				cost_usd,
				total_usd,
				undo_label,
				..
			} => {
				if !cost_usd.is_finite() || !total_usd.is_finite() {
					return Err(invalid());
				}
				scrub(status);
				if let Some(label) = undo_label {
					scrub(label);
				}
			}
		}
	}
	Ok(())
}

// Preserve the conclusion as well as the opening of a long reply.
fn excerpt(text: &str, bytes: usize) -> String {
	let text = safe_text(text.trim());
	let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
	if text.len() <= bytes {
		return flat(text);
	}
	let tail = bytes / 3;
	let start = text.floor_char_boundary(bytes - tail - " … ".len());
	let end = text.ceil_char_boundary(text.len() - tail);
	format!("{} … {}", flat(&text[..start]), flat(&text[end..]))
}

fn dialogue(item: &ChatItem) -> Option<(&'static str, &str)> {
	match item {
		ChatItem::User(text) if !text.trim().is_empty() => Some(("User", text)),
		ChatItem::Assistant {
			text,
			streaming: false,
		} if !text.trim().is_empty() => Some(("Assistant", text)),
		_ => None,
	}
}

const HANDOFF_BYTES: usize = 8192;

/// Bounded, model-facing background for a fresh backend. Never forward diagnostics,
/// reasoning, raw tool arguments or result payloads. A burst of tools has its own
/// budget so it cannot displace the most recent musical instructions.
pub fn handoff(items: &[ChatItem]) -> String {
	let mut recent = Vec::new();
	let mut remaining = HANDOFF_BYTES - 2048;
	let mut tools = 1200;
	let mut older = &items[..0];
	for (i, item) in items.iter().enumerate().rev() {
		let line = if let Some((role, text)) = dialogue(item) {
			format!("{role}: {}\n", excerpt(text, 1024))
		} else if let ChatItem::Tool {
			name,
			args,
			targets,
			ok,
			summary,
			..
		} = item
		{
			if tools < 64 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
				continue;
			}
			let outcome = match ok {
				Some(true) => "ok",
				Some(false) => "failed",
				None => "unconfirmed",
			};
			let mut line = format!("Tool {} ({outcome})", excerpt(name, 64));
			if let Some((_, target)) = targets.first() {
				line.push_str(&format!(" {}", excerpt(target, 64)));
			}
			// Failure messages may echo invalid arguments. A successful summary may
			// itself be a serialized MCP result instead of a short measurement.
			if *ok == Some(true)
				&& !summary.is_empty()
				&& !summary.contains(['{', '[', '"'])
				&& (args.is_empty() || !summary.contains(args))
			{
				line.push_str(&format!(" {}", excerpt(summary, 120)));
			}
			line.push('\n');
			if line.len() > tools {
				continue;
			}
			tools -= line.len();
			line
		} else {
			continue;
		};
		if line.len() > remaining {
			older = &items[..=i];
			break;
		}
		remaining -= line.len();
		recent.push(line);
	}
	if recent.is_empty() {
		return String::new();
	}
	let mut out = String::new();
	// Sample the entire omitted interval, including the original brief and the
	// last older decision. Use constant extra space even for very long histories.
	let last_request = older
		.iter()
		.rposition(|item| matches!(item, ChatItem::User(_)));
	let notes = older
		.iter()
		.enumerate()
		.filter_map(|(i, item)| dialogue(item).map(|(role, text)| (i, role, text)));
	let count = notes.clone().count();
	if count > 0 {
		out.push_str("Earlier notes (condensed):\n");
		let mut next = 0;
		let mut selected = 0;
		for (i, (row, role, text)) in notes.enumerate() {
			if i == next || Some(row) == last_request {
				out.push_str(&format!("{role}: {}\n", excerpt(text, 160)));
			}
			if i == next {
				selected += 1;
				next = if count <= 10 {
					selected
				} else {
					selected * (count - 1) / 9
				};
			}
		}
	}
	out.push_str("Recent history (verify current project state):\n");
	for line in recent.iter().rev() {
		out.push_str(line);
	}
	debug_assert!(out.len() <= HANDOFF_BYTES);
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn assistant(text: &str) -> ChatItem {
		ChatItem::Assistant {
			text: text.into(),
			streaming: false,
		}
	}

	fn measurement() -> ChatItem {
		ChatItem::Tool {
			agent: None,
			name: "analyze_mix".into(),
			targets: vec![("Track".into(), "Vocal".into())],
			args: r#"{"id":"private-argument"}"#.into(),
			summary: "-14 LUFS".into(),
			result: Some(r#"{"device":"private-result"}"#.into()),
			ok: Some(true),
		}
	}

	#[test]
	fn conversations_reopen_in_save_order_with_separate_work_and_shared_project_memory() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("song");
		let mut archive = Archive::open(root.clone());
		assert!(archive.latest().is_none());
		archive.save_memory("Natural vocals").unwrap();
		let mut mix = Conversation::new();
		mix.items = vec![
			ChatItem::User("Mix @Vocal".into()),
			measurement(),
			assistant("Done"),
		];
		mix.total_usd = 1.25;
		archive.save(&mix).unwrap();
		let mut outro = Conversation::new();
		outro.title = "Outro".into();
		archive.save(&outro).unwrap();
		assert_eq!(archive.latest().unwrap().id, outro.id);
		mix.work = json!({"queue":["listen"], "plan":{"step":2}});
		mix.draft = "Try another take\n🎧".into();
		archive.save(&mix).unwrap();
		let mut opened = Archive::open(root);
		assert_eq!(
			opened.list(),
			vec![
				(mix.id.clone(), "Mix @Vocal".into()),
				(outro.id.clone(), "Outro".into())
			]
		);
		let latest = opened.latest().unwrap();
		assert_eq!(latest.id, mix.id);
		assert_eq!(latest.items, mix.items);
		assert_eq!(latest.total_usd, mix.total_usd);
		assert_eq!(latest.work, mix.work);
		assert_eq!(latest.draft, mix.draft);
		assert!(opened.load(&outro.id).unwrap().work.is_null());
		assert_eq!(opened.memory(), "Natural vocals");
		assert!(Archive::open(dir.path().join("other")).memory().is_empty());
		opened.save_memory("").unwrap();
		assert!(Archive::open(dir.path().join("song")).memory().is_empty());
	}

	#[test]
	fn stale_windows_cannot_overwrite_drafts_work_or_rows_until_reloaded() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().to_owned();
		let mut first = Archive::open(root.clone());
		let mut c = Conversation::new();
		c.items.push(assistant("Before"));
		first.save(&c).unwrap();
		let mut second = Archive::open(root.clone());
		let mut old = second.load(&c.id).unwrap();
		let old_index = second.list();

		// No row or title changes. A check against block keys alone would miss this.
		c.draft = "Current draft".into();
		c.work = json!({"queue":["Current task"]});
		first.save(&c).unwrap();
		old.title = "Old window".into();
		old.items.push(assistant("Stale tail"));
		assert!(second.save(&old).is_err());
		assert!(second.save(&old).is_err());
		assert_eq!(second.list(), old_index);
		let mut current = second.load(&c.id).unwrap();
		assert_eq!(current.draft, c.draft);
		assert_eq!(current.work, c.work);
		assert_eq!(current.items, c.items);
		current.items.push(assistant("After reload"));
		second.save(&current).unwrap();
		assert!(first.save(&c).is_err());
		assert_eq!(Archive::open(root).latest().unwrap().items, current.items);
	}

	#[test]
	fn save_as_accepts_known_destinations_but_rejects_replaced_created_or_removed_manifests() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("destination");
		let mut other = Archive::open(root.clone());
		let mut c = Conversation::new();
		other.save(&c).unwrap();

		// Save As opens the destination and copies from the source without
		// loading the destination's rows first.
		let mut dest = Archive::open(root.clone());
		c.items.push(assistant("Copied"));
		dest.save(&c).unwrap();
		let mut dest = Archive::open(root.clone());
		let mut changed = other.load(&c.id).unwrap();
		changed.items.push(assistant("Concurrent edit"));
		other.save(&changed).unwrap();
		assert!(dest.save(&c).is_err());

		let duplicate = Conversation::new();
		other.save(&duplicate).unwrap();
		assert!(dest.save(&duplicate).is_err());
		let unique = Conversation::new();
		dest.save(&unique).unwrap();
		assert_eq!(other.load(&c.id).unwrap().items, changed.items);
		let path = root.join(format!("chat-{}.json", unique.id));
		fs::remove_file(&path).unwrap();
		assert!(dest.save(&unique).is_err());
		assert!(!path.exists());
	}

	#[test]
	fn shared_memory_compares_against_the_last_successful_write_in_each_window() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().to_owned();
		let mut first = Archive::open(root.clone());
		let mut empty = Archive::open(root.clone());
		first.save_memory("Dry vocal").unwrap();
		assert!(empty.save_memory("Stale").is_err());
		assert!(empty.memory().is_empty());
		let mut second = Archive::open(root.clone());
		first.save_memory("Warm vocal").unwrap();
		assert!(second.save_memory("").is_err());
		assert_eq!(second.memory(), "Dry vocal");
		assert_eq!(Archive::open(root.clone()).memory(), "Warm vocal");
		// A conflict in project preferences does not lock unrelated chats.
		second.save(&Conversation::new()).unwrap();
		let mut refreshed = Archive::open(root.clone());
		refreshed.save_memory("").unwrap();
		assert!(first.save_memory("Stale").is_err());
		assert!(Archive::open(root).memory().is_empty());
	}

	#[test]
	fn draft_edits_reuse_history_and_late_tool_results_replace_only_their_block() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().to_owned();
		let mut c = Conversation::new();
		c.items = vec![measurement(); ROWS * 16];
		let keys = || {
			manifest(&read(&root.join(format!("chat-{}.json", c.id))).unwrap())
				.unwrap()
				.blocks
		};
		Archive::open(root.clone()).save(&c).unwrap();
		let original = keys();
		let mut archive = Archive::open(root.clone());
		let mut loaded = archive.latest().unwrap();
		loaded.draft = "recheck the chorus".into();
		archive.save(&loaded).unwrap();
		assert_eq!(keys(), original);
		loaded.items[ROWS + 5] = assistant("revised");
		loaded.items.push(ChatItem::User("And the bridge".into()));
		archive.save(&loaded).unwrap();
		let changed = keys();
		assert_eq!(changed.len(), original.len() + 1);
		assert_ne!(changed[1], original[1]);
		assert_eq!(changed[0], original[0]);
		assert_eq!(&changed[2..original.len()], &original[2..]);
		assert!(!block_path(&root, &c.id, 1, &original[1]).exists());
		assert_eq!(archive.latest().unwrap().items, loaded.items);
		loaded.items.truncate(2);
		archive.save(&loaded).unwrap();
		assert_eq!(
			Archive::open(root.clone()).latest().unwrap().items,
			loaded.items
		);
	}

	#[test]
	fn interrupted_or_damaged_history_never_becomes_a_partial_conversation() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().to_owned();
		let mut archive = Archive::open(root.clone());
		let old = Conversation::new();
		archive.save(&old).unwrap();
		let mut c = Conversation::new();
		c.items = vec![assistant("original"); ROWS + 2];
		archive.save(&c).unwrap();
		let initial = archive.list();
		let file_count = fs::read_dir(&root).unwrap().count();
		let mut invalid = c.clone();
		invalid.title = "should not commit".into();
		invalid.items[0] = assistant("changed");
		invalid.items.push(ChatItem::Footer {
			provider: super::super::settings::ProviderKind::Codex,
			status: "done".into(),
			cost_usd: f64::NAN,
			estimated: false,
			total_usd: 0.0,
			undo_label: None,
		});
		assert!(archive.save(&invalid).is_err());
		assert_eq!(fs::read_dir(&root).unwrap().count(), file_count);
		assert_eq!(archive.list(), initial);
		assert_eq!(Archive::open(root.clone()).latest().unwrap().items, c.items);
		let path = root.join(format!("chat-{}.json", c.id));
		let key = &manifest(&read(&path).unwrap()).unwrap().blocks[1];
		fs::write(block_path(&root, &c.id, 1, key), "[]").unwrap();
		fs::write(root.join("chat-bad.json"), "{").unwrap();
		let archive = Archive::open(root);
		assert_eq!(archive.list(), initial);
		assert!(archive.load(&c.id).is_err());
		assert_eq!(archive.latest().unwrap().id, old.id);
	}

	#[test]
	fn detached_archives_are_local_and_invalid_paths_are_rejected() {
		let mut archive = Archive::default();
		let mut c = Conversation::new();
		c.draft = "Use the reference".into();
		archive.save(&c).unwrap();
		assert_eq!(archive.latest().unwrap().draft, c.draft);
		assert!(Archive::default().list().is_empty());
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("song");
		let mut disk = Archive::open(root.clone());
		for id in ["", "../../outside", "/absolute", "a\\b", ".", "a/b"] {
			c.id = id.into();
			assert!(disk.save(&c).is_err());
			assert!(disk.load(id).is_err());
		}
		assert!(!root.exists());
	}

	#[cfg(unix)]
	#[test]
	fn redirected_directories_and_files_are_not_opened_as_private_history() {
		use std::os::unix::fs::symlink;
		let dir = tempfile::tempdir().unwrap();
		let other = tempfile::tempdir().unwrap();
		let root = dir.path().join("song");
		symlink(other.path(), &root).unwrap();
		assert!(Archive::open(root).save_memory("private").is_err());
		assert!(!other.path().join(MEMORY).exists());
		let foreign = other.path().join("note");
		fs::write(&foreign, "private").unwrap();
		symlink(&foreign, dir.path().join(MEMORY)).unwrap();
		let mut archive = Archive::open(dir.path().to_owned());
		assert!(archive.memory().is_empty());
		archive.save_memory("local").unwrap();
		assert_eq!(fs::read_to_string(foreign).unwrap(), "private");
	}

	#[test]
	fn private_files_omit_audio_and_credentials() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("private");
		let mut archive = Archive::open(root.clone());
		let mut c = Conversation::new();
		c.work = json!({"nested":[{"apiKey":"private-value"}],"phase":"mix"});
		c.items
			.push(assistant("data:audio/wav;base64,private-audio"));
		c.items.push(ChatItem::User("sk-or-v1-private-key".into()));
		c.items.push(ChatItem::Notice(
			"Authorization: Bearer private-token".into(),
		));
		c.draft = "OPENAI_API_KEY=private-key".into();
		archive.save(&c).unwrap();
		archive.save_memory("Bearer private-token").unwrap();
		assert_eq!(archive.latest().unwrap().work["phase"], "mix");
		for file in fs::read_dir(root).unwrap() {
			let path = file.unwrap().path();
			assert!(!fs::read_to_string(&path).unwrap().contains("private-"));
			#[cfg(unix)]
			{
				use std::os::unix::fs::PermissionsExt;
				assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
			}
		}
	}

	#[test]
	fn handoff_keeps_old_brief_and_recent_decisions_in_a_fixed_utf8_budget() {
		let mut items = vec![ChatItem::User("Open with just cello".into())];
		for i in 0..800 {
			items.push(ChatItem::User(format!("Check bar {i}")));
			items.push(assistant("Keep the dynamics."));
		}
		items.push(ChatItem::User("Last request: keep the vocal dry".into()));
		items.extend(vec![assistant(&"🎵".repeat(900)); 12]);
		items.extend(vec![measurement(); 200]);
		items.push(assistant(&format!("{} Close on C", "Ł".repeat(3000))));
		let result = handoff(&items);
		assert!(result.len() <= HANDOFF_BYTES);
		assert!(result.contains("condensed"));
		assert!(result.contains("Open with just cello"));
		assert!(result.contains("Last request: keep the vocal dry"));
		assert!(result.contains("analyze_mix (ok) Vocal -14 LUFS"));
		assert!(result.contains("Close on C"));
		assert!(!result.contains("private-"));
	}

	#[test]
	fn handoff_skips_diagnostics_partial_replies_and_tool_payloads() {
		let mut items = vec![
			ChatItem::Thinking {
				text: "private-reasoning".into(),
				streaming: false,
			},
			ChatItem::Assistant {
				text: "private-partial".into(),
				streaming: true,
			},
			ChatItem::Notice("private-notice".into()),
			ChatItem::Error {
				text: "private-diagnostic".into(),
				settings: true,
			},
		];
		assert!(handoff(&items).is_empty());
		items.push(assistant("data:audio/wav;base64,private-audio"));
		items.push(ChatItem::User("Bearer private-token".into()));
		let mut failed = measurement();
		if let ChatItem::Tool { ok, summary, .. } = &mut failed {
			*ok = Some(false);
			*summary = "Received: private-argument".into();
		}
		items.push(failed);
		let mut echo = measurement();
		if let ChatItem::Tool { args, summary, .. } = &mut echo {
			*args = "private-argument".into();
			*summary = "Received private-argument".into();
		}
		items.push(echo);
		let result = handoff(&items);
		assert!(result.contains("analyze_mix (failed)"));
		assert!(!result.contains("private-"));
	}
}
