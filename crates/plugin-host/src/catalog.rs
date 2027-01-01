//! Persistent catalog of scanned plugins with a crash blocklist.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::descriptor::{PluginDescriptor, PluginFormat};
use crate::discovery::{find_plugin_files, plugin_format};
use crate::error::PluginError;
use crate::scanner::{DEFAULT_SCAN_TIMEOUT, ScanFailure, scan_in_subprocess};

/// Identity of a plugin file on disk; a change means it must be rescanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileStamp {
	/// Modification time, nanoseconds since the Unix epoch.
	pub mtime_ns: u128,
	pub size: u64,
}

impl FileStamp {
	/// Stamp of a file or bundle directory (for bundles, the newest entry
	/// inside counts, so updating the binary inside a bundle is noticed).
	pub fn of(path: &Path) -> Option<FileStamp> {
		let meta = std::fs::metadata(path).ok()?;
		let mut stamp = FileStamp {
			mtime_ns: mtime(&meta),
			size: meta.len(),
		};
		if meta.is_dir() {
			stamp.size = 0;
			bundle_stamp(path, &mut stamp, 0);
		}
		Some(stamp)
	}
}

fn mtime(meta: &std::fs::Metadata) -> u128 {
	meta.modified()
		.ok()
		.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
		.map_or(0, |d| d.as_nanos())
}

fn bundle_stamp(dir: &Path, stamp: &mut FileStamp, depth: usize) {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return;
	};
	for entry in entries.flatten() {
		let Ok(meta) = std::fs::metadata(entry.path()) else {
			continue;
		};
		stamp.mtime_ns = stamp.mtime_ns.max(mtime(&meta));
		if meta.is_dir() {
			if depth < 8 {
				bundle_stamp(&entry.path(), stamp, depth + 1);
			}
		} else {
			stamp.size += meta.len();
		}
	}
}

/// A plugin file that failed scanning and will not be loaded again until it
/// changes on disk or is explicitly unblocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BlockedPlugin {
	pub path: PathBuf,
	/// What happened (crash signal, timeout, load error...).
	pub reason: String,
	pub stamp: FileStamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ScannedFile {
	stamp: FileStamp,
	plugins: Vec<PluginDescriptor>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
	version: u32,
	files: BTreeMap<PathBuf, ScannedFile>,
	blocked: BTreeMap<PathBuf, BlockedPlugin>,
}

/// Outcome of [`PluginCatalog::scan`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScanReport {
	/// Ids of plugins that are new to the catalog.
	pub added: Vec<String>,
	/// Ids of plugins whose file changed and was rescanned.
	pub updated: Vec<String>,
	/// Ids of plugins whose file disappeared.
	pub removed: Vec<String>,
	/// Files that failed during this scan (crash, timeout, invalid binary).
	pub blocked: Vec<BlockedPlugin>,
	/// Plugin files found on disk.
	pub files_found: usize,
	/// Files actually loaded by the scanner (the rest were unchanged or blocked).
	pub files_scanned: usize,
}

/// All known third-party plugins, persisted as JSON so that rescans only load
/// new or changed files.
#[derive(Debug)]
pub struct PluginCatalog {
	cache_path: PathBuf,
	data: CacheFile,
	timeout: Duration,
}

/// Why an existing project device cannot safely use a local plugin.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PluginResolutionError {
	#[error("No installed copy with this format and ID. Install it and run scan_plugins.")]
	Missing,
	#[error("Multiple installed copies match. Keep only the intended copy and run scan_plugins.")]
	Ambiguous(Vec<PathBuf>),
	#[error(
		"The saved file exists but has no matching scanned plugin. Check it and run scan_plugins."
	)]
	Unscanned,
	#[error("Cannot verify '{}' against its scan. Check access and run scan_plugins.", .0.display())]
	Unverified(PathBuf),
}

impl PluginDescriptor {
	/// Check the project's storage format without loading any plugin code. Only
	/// the plugin can verify the vendor-specific bytes inside this envelope.
	pub fn validate_project_state(&self, encoded: &str) -> Result<(), String> {
		let bytes = crate::decode_state(&self.id, encoded).map_err(|error| match error {
			PluginError::State { reason, .. } => reason,
			other => other.to_string(),
		})?;
		if self.format == PluginFormat::Vst3 {
			crate::vst3::state::decode(&bytes)?;
		}
		Ok(())
	}
}

/// Default cache location: `$XDG_CACHE_HOME/cadenza/plugins.json` (or
/// `~/.cache/...`) on Linux, `~/Library/Caches/cadenza/plugins.json` on macOS,
/// `%LOCALAPPDATA%\cadenza\plugins.json` on Windows.
pub fn default_cache_path() -> PathBuf {
	let var = |k: &str| {
		std::env::var_os(k)
			.filter(|v| !v.is_empty())
			.map(PathBuf::from)
	};
	let base = if cfg!(windows) {
		var("LOCALAPPDATA")
	} else if cfg!(target_os = "macos") {
		var("HOME").map(|h| h.join("Library/Caches"))
	} else {
		var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
	};
	base.unwrap_or_else(std::env::temp_dir)
		.join("cadenza")
		.join("plugins.json")
}

impl PluginCatalog {
	/// Version 3 recognizes enum, list and program controls as discrete.
	/// A previous scan cannot tell if a target is safe to modulate.
	pub const CACHE_VERSION: u32 = 3;

	/// Loads the catalog cached at `cache_path`, or starts empty if the file is
	/// missing or unreadable. Keep crash blocks when invalidating descriptors.
	pub fn load_or_default(cache_path: impl Into<PathBuf>) -> Self {
		let cache_path = cache_path.into();
		let mut data = std::fs::read(&cache_path)
			.ok()
			.and_then(|b| serde_json::from_slice::<CacheFile>(&b).ok())
			.unwrap_or_default();
		if data.version != Self::CACHE_VERSION {
			data.files.clear();
			data.version = Self::CACHE_VERSION;
		}
		Self {
			cache_path,
			data,
			timeout: DEFAULT_SCAN_TIMEOUT,
		}
	}

	/// Per-file timeout for the scanner subprocess (default 20 s).
	pub fn set_timeout(&mut self, timeout: Duration) {
		self.timeout = timeout;
	}

	pub fn cache_path(&self) -> &Path {
		&self.cache_path
	}

	/// Scans every `.clap` and `.vst3` plugin under `roots` (directories or files) using the
	/// scanner executable, one subprocess per new or changed file. Unchanged
	/// files and blocked files are skipped. Plugins previously found under one
	/// of `roots` whose file is gone are removed.
	///
	/// Fails only if the scanner itself cannot be run; plugin failures are
	/// recorded in the blocklist and the report.
	pub fn scan(
		&mut self,
		roots: &[PathBuf],
		scanner_exe: &Path,
	) -> Result<ScanReport, PluginError> {
		if !scanner_exe.is_file() {
			return Err(PluginError::ScannerMissing(scanner_exe.to_path_buf()));
		}
		// A catalog entry can outlive the scanning process's working directory.
		let roots = roots
			.iter()
			.map(|root| {
				std::path::absolute(root).map_err(|e| PluginError::Scan {
					path: root.clone(),
					reason: e.to_string(),
				})
			})
			.collect::<Result<Vec<_>, _>>()?;
		let files = find_plugin_files(&roots);
		let mut report = ScanReport {
			files_found: files.len(),
			..Default::default()
		};
		let known_ids: std::collections::HashSet<String> =
			self.descriptors().map(|d| d.id.clone()).collect();

		for file in &files {
			let Some(stamp) = FileStamp::of(file) else {
				continue;
			};
			if self.data.files.get(file).is_some_and(|f| f.stamp == stamp) {
				continue;
			}
			if let Some(b) = self.data.blocked.get(file) {
				if b.stamp == stamp {
					continue;
				}
				// The file changed since it failed: give it another chance.
				self.data.blocked.remove(file);
			}
			report.files_scanned += 1;
			match scan_in_subprocess(scanner_exe, file, self.timeout) {
				Ok(plugins) => {
					let old = self.data.files.remove(file);
					let old_ids: Vec<String> = old
						.map(|o| o.plugins.into_iter().map(|p| p.id).collect())
						.unwrap_or_default();
					for p in &plugins {
						if old_ids.contains(&p.id) || known_ids.contains(&p.id) {
							report.updated.push(p.id.clone());
						} else {
							report.added.push(p.id.clone());
						}
					}
					for id in old_ids {
						if !plugins.iter().any(|p| p.id == id) {
							report.removed.push(id);
						}
					}
					self.data
						.files
						.insert(file.clone(), ScannedFile { stamp, plugins });
				}
				Err(ScanFailure::Spawn(reason)) => {
					return Err(PluginError::Scan {
						path: file.clone(),
						reason,
					});
				}
				Err(ScanFailure::Plugin(reason)) => {
					if let Some(old) = self.data.files.remove(file) {
						report.removed.extend(old.plugins.into_iter().map(|p| p.id));
					}
					let blocked = BlockedPlugin {
						path: file.clone(),
						reason,
						stamp,
					};
					self.data.blocked.insert(file.clone(), blocked.clone());
					report.blocked.push(blocked);
				}
			}
		}

		// Forget files that vanished from the scanned roots (or from disk).
		let under_roots = |p: &Path| roots.iter().any(|r| p.starts_with(r));
		let gone: Vec<PathBuf> = self
			.data
			.files
			.keys()
			.filter(|p| !p.is_absolute() || !p.exists() || (under_roots(p) && !files.contains(p)))
			.cloned()
			.collect();
		for p in gone {
			if let Some(f) = self.data.files.remove(&p) {
				report.removed.extend(f.plugins.into_iter().map(|d| d.id));
			}
		}
		self.data
			.blocked
			.retain(|p, _| p.exists() && (!under_roots(p) || files.contains(p)));
		Ok(report)
	}

	/// Every scanned plugin, ordered by file path.
	pub fn descriptors(&self) -> impl Iterator<Item = &PluginDescriptor> {
		self.data.files.values().flat_map(|f| f.plugins.iter())
	}

	/// Catalog metadata only. An id shared by multiple descriptors needs a format or path.
	pub fn find(&self, id: &str) -> Option<&PluginDescriptor> {
		let mut matches = self.descriptors().filter(|d| d.id == id);
		let first = matches.next()?;
		matches.next().is_none().then_some(first)
	}

	/// Metadata lookup for editors. Infer the format from the saved file extension.
	/// For loading code or rewriting a path use [`Self::resolve_project_plugin`].
	pub fn find_at(&self, id: &str, path: &Path) -> Option<&PluginDescriptor> {
		let format = plugin_format(path)?;
		if let Some(file) = self.data.files.get(path) {
			return file
				.plugins
				.iter()
				.find(|d| d.id == id && d.format == format && d.path == path);
		}
		self.resolve_project_plugin(format, id, path).ok()
	}

	/// Prefer the scanned file saved in the project. Only a *missing* file permits
	/// relocation, and then only to a single installed copy with the exact format
	/// and ID. Never load a plugin to identify it. A changed binary needs a rescan.
	pub fn resolve_project_plugin(
		&self,
		format: PluginFormat,
		id: &str,
		path: &Path,
	) -> Result<&PluginDescriptor, PluginResolutionError> {
		use PluginResolutionError::*;
		if id.trim().is_empty() {
			return Err(Missing);
		}
		let exists = |p: &Path| p.try_exists().map_err(|_| Unverified(p.to_owned()));
		let exact = exists(path)?;
		let mut matches = Vec::new();
		for (file, scan) in &self.data.files {
			if exact && file != path {
				continue;
			}
			for desc in scan
				.plugins
				.iter()
				.filter(|p| p.format == format && p.id == id)
			{
				if !exact && !exists(file)? {
					continue;
				}
				if !file.is_absolute()
					|| desc.path != *file
					|| plugin_format(file) != Some(format)
					|| self.data.blocked.contains_key(file)
					|| FileStamp::of(file) != Some(scan.stamp)
				{
					return Err(Unverified(file.clone()));
				}
				matches.push(desc);
			}
		}
		match matches.as_slice() {
			[] if exact => Err(Unscanned),
			[] => Err(Missing),
			[only] => Ok(*only),
			_ => Err(Ambiguous(matches.iter().map(|d| d.path.clone()).collect())),
		}
	}

	/// Like [`PluginCatalog::find`], with an LLM-actionable error.
	pub fn get(&self, id: &str) -> Result<&PluginDescriptor, PluginError> {
		self.find(id)
			.ok_or_else(|| PluginError::NotFound(id.to_string()))
	}

	/// Files that failed scanning.
	pub fn blocked(&self) -> impl Iterator<Item = &BlockedPlugin> {
		self.data.blocked.values()
	}

	/// Removes a file from the blocklist so the next scan retries it. Returns
	/// whether it was blocked.
	pub fn unblock(&mut self, path: &Path) -> bool {
		self.data.blocked.remove(path).is_some()
	}

	/// Writes the catalog to its cache file (atomically, via a temp file).
	pub fn save(&self) -> Result<(), PluginError> {
		let err = |reason: String| PluginError::Cache {
			path: self.cache_path.clone(),
			reason,
		};
		if let Some(dir) = self.cache_path.parent() {
			std::fs::create_dir_all(dir).map_err(|e| err(e.to_string()))?;
		}
		let json = serde_json::to_vec_pretty(&self.data).map_err(|e| err(e.to_string()))?;
		let tmp = self.cache_path.with_extension("json.tmp");
		std::fs::write(&tmp, json).map_err(|e| err(e.to_string()))?;
		std::fs::rename(&tmp, &self.cache_path).map_err(|e| err(e.to_string()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn missing_cache_starts_empty_and_saves() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("sub/plugins.json");
		let cat = PluginCatalog::load_or_default(&path);
		assert_eq!(cat.descriptors().count(), 0);
		cat.save().unwrap();
		assert!(path.is_file());
		let again = PluginCatalog::load_or_default(&path);
		assert_eq!(again.blocked().count(), 0);
	}

	#[test]
	fn old_scans_are_invalidated_without_retrying_blocked_files() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("plugins.json");
		let plugin = dir.path().join("old.clap");
		let blocked = dir.path().join("blocked.clap");
		std::fs::write(&plugin, b"old").unwrap();
		std::fs::write(&blocked, b"blocked").unwrap();
		let mut old = CacheFile {
			version: 2,
			..CacheFile::default()
		};
		old.files.insert(
			plugin.clone(),
			ScannedFile {
				stamp: FileStamp::of(&plugin).unwrap(),
				plugins: vec![],
			},
		);
		old.blocked.insert(
			blocked.clone(),
			BlockedPlugin {
				path: blocked.clone(),
				reason: "crash".into(),
				stamp: FileStamp::of(&blocked).unwrap(),
			},
		);
		std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
		let current = PluginCatalog::load_or_default(&path);
		assert!(current.data.files.is_empty());
		assert_eq!(current.data.blocked, old.blocked);
		current.save().unwrap();
		let persisted: CacheFile = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
		assert_eq!(persisted.version, PluginCatalog::CACHE_VERSION);
		assert_eq!(persisted.blocked, old.blocked);
	}

	#[test]
	fn corrupt_cache_is_ignored() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("plugins.json");
		std::fs::write(&path, b"{not json").unwrap();
		let cat = PluginCatalog::load_or_default(&path);
		assert_eq!(cat.descriptors().count(), 0);
		assert!(matches!(cat.get("x"), Err(PluginError::NotFound(_))));
	}

	#[test]
	fn stamp_changes_with_content() {
		let dir = tempfile::tempdir().unwrap();
		let f = dir.path().join("a.clap");
		std::fs::write(&f, b"1").unwrap();
		let a = FileStamp::of(&f).unwrap();
		std::fs::write(&f, b"22").unwrap();
		assert_ne!(a, FileStamp::of(&f).unwrap());
	}

	#[test]
	fn default_cache_path_ends_in_cadenza() {
		assert!(default_cache_path().ends_with("cadenza/plugins.json"));
	}
}
