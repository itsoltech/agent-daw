//! install.sh keeps a receipt next to the installation. Never use the names
//! in it for deletion. Compare it with an inventory of the entire real tree.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use tempfile::TempDir;

use crate::{UpdateError, sha256_file};

#[cfg(target_os = "linux")]
pub(crate) mod image;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod mac_tests;
mod macos;
#[cfg(all(test, target_os = "linux"))]
mod tests;

const APP: &str = "Agent DAW.app";
const RECEIPT: &str = "Agent DAW install v1";

pub(crate) fn receipt_path(current: &Path) -> PathBuf {
	let mut name = OsString::from(".");
	name.push(current.file_name().unwrap_or_default());
	name.push(".agent-daw-install");
	current.with_file_name(name)
}

fn run(cmd: &mut Command) -> io::Result<Output> {
	let out = cmd
		.env_clear()
		.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
		.env("LC_ALL", "C")
		.output()?;
	if !out.status.success() {
		return Err(io::Error::other(format!(
			"{} failed: {}",
			cmd.get_program().to_string_lossy(),
			String::from_utf8_lossy(&out.stderr).trim()
		)));
	}
	Ok(out)
}

fn regular(path: &Path) -> io::Result<fs::Metadata> {
	let m = path.symlink_metadata()?;
	if !m.is_file() || m.nlink() != 1 || m.mode() & 0o6000 != 0 {
		return Err(io::Error::other(format!(
			"unexpected file at {}",
			path.display()
		)));
	}
	Ok(m)
}

fn directory(path: &Path) -> io::Result<fs::Metadata> {
	let m = path.symlink_metadata()?;
	if !m.is_dir() {
		return Err(io::Error::other(format!(
			"expected a directory at {}",
			path.display()
		)));
	}
	Ok(m)
}

/// Equivalent to find + sha256sum + LC_ALL=C sort in install.sh. Refuse
/// names requiring checksum escaping or ambiguous line boundaries.
fn entries(root: &Path, dir: &Path, dev: u64, lines: &mut Vec<String>) -> io::Result<()> {
	let rel = dir.strip_prefix(root).unwrap();
	let name = rel
		.to_str()
		.filter(|s| !s.contains(['\n', '\r', '\\']))
		.ok_or_else(|| io::Error::other("unsupported file name in Agent DAW installation"))?;
	let m = dir.symlink_metadata()?;
	if m.dev() != dev {
		return Err(io::Error::other(
			"unexpected mount in Agent DAW installation",
		));
	}
	if m.is_dir() {
		// A bind mount may have the same device number as the installation.
		// Never recurse into another tree when cleaning the displaced copy.
		#[cfg(target_os = "linux")]
		{
			use rustix::fs::{AtFlags, CWD, StatxAttributes, StatxFlags, statx};
			let stat = statx(CWD, dir, AtFlags::SYMLINK_NOFOLLOW, StatxFlags::empty())?;
			if !stat
				.stx_attributes_mask
				.contains(StatxAttributes::MOUNT_ROOT)
				|| stat.stx_attributes.contains(StatxAttributes::MOUNT_ROOT)
			{
				return Err(io::Error::other(
					"cannot verify mount boundaries in Agent DAW installation",
				));
			}
		}
		lines.push(if name.is_empty() {
			".".into()
		} else {
			format!("./{name}")
		});
		for child in fs::read_dir(dir)? {
			entries(root, &child?.path(), dev, lines)?;
		}
	} else {
		regular(dir)?;
		lines.push(format!("{}  ./{name}", sha256_file(dir)?));
	}
	Ok(())
}

#[derive(Debug, PartialEq)]
struct Tree {
	dev: u64,
	ino: u64,
	inventory: String,
}

impl Tree {
	fn read(root: &Path, macos: bool) -> io::Result<Self> {
		let m = directory(root)?;
		let mut lines = Vec::new();
		entries(root, root, m.dev(), &mut lines)?;
		let bin = if macos {
			root.join("Contents/MacOS")
		} else {
			root.to_owned()
		};
		for exe in ["agent-daw", "agent-daw-gui"] {
			if regular(&bin.join(exe))?.mode() & 0o111 == 0 {
				return Err(io::Error::other(format!("{exe} is not executable")));
			}
		}
		if !macos {
			regular(&root.join("agent-daw.desktop"))?;
			regular(&root.join("agent-daw.svg"))?;
		}
		lines.sort_unstable();
		Ok(Self {
			dev: m.dev(),
			ino: m.ino(),
			inventory: lines.join("\n") + "\n",
		})
	}
}

fn receipt(root: &Path) -> io::Result<Option<String>> {
	let path = receipt_path(root);
	match regular(&path) {
		Ok(_) => fs::read_to_string(path).map(Some),
		Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
		Err(e) => Err(e),
	}
}

/// Preserve all installation paths, including custom --bin-dir, XDG_DATA_HOME
/// and symlinked parents. Neither the command nor desktop links need rewriting.
fn header<'a>(root: &Path, tree: &Tree, text: &'a str) -> io::Result<(&'a str, &'a str)> {
	let invalid = || {
		io::Error::other(
			"Agent DAW installation or receipt changed. Preserve your files and update manually",
		)
	};
	let header = text.strip_suffix(&tree.inventory).ok_or_else(invalid)?;
	let fields: Vec<_> = header.split_terminator('\n').collect();
	if fields.len() != 4
		|| fields[0] != RECEIPT
		|| !header.ends_with('\n')
		|| fields[1..].iter().any(|p| {
			!p.starts_with('/')
				|| p.ends_with('/')
				|| p.contains("//")
				|| p.split('/').any(|s| matches!(s, "." | ".."))
		}) {
		return Err(invalid());
	}
	let dest = Path::new(fields[1]);
	if dest.file_name() != root.file_name()
		|| directory(dest).is_err()
		|| dest.canonicalize()? != root.canonicalize()?
	{
		return Err(invalid());
	}
	Ok((header, fields[1]))
}

fn unpack(asset: &Path, version: &str, tmp: &Path, dest: &str) -> io::Result<PathBuf> {
	if version.is_empty()
		|| !version
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
	{
		return Err(io::Error::other("invalid Agent DAW version"));
	}
	run(Command::new("/usr/bin/tar")
		.args(["--no-same-owner", "--no-same-permissions", "-xkzf"])
		.arg(asset.canonicalize()?)
		.arg("-C")
		.arg(tmp))?;
	let root = tmp.join(format!("agent-daw-{version}-linux-x86_64"));
	directory(&root)?;
	if fs::read_dir(tmp)?.count() != 1 {
		return Err(io::Error::other("unexpected Agent DAW archive layout"));
	}
	// Match install.sh's two layers of escaping (desktop entry and Exec).
	let mut escaped = String::new();
	for c in dest.chars() {
		match c {
			'\\' => escaped.push_str(r"\\\\"),
			'"' | '$' | '`' => {
				escaped.push_str(r"\\");
				escaped.push(c);
			}
			'%' => escaped.push_str("%%"),
			_ => escaped.push(c),
		}
	}
	let path = root.join("agent-daw.desktop");
	regular(&path)?;
	let template = fs::read_to_string(&path)?;
	let mut desktop = String::new();
	let mut found = false;
	for line in template.lines() {
		if line.starts_with("Exec=") {
			found = true;
			desktop.push_str(&format!("Exec=\"{escaped}/agent-daw-gui\" %f"));
		} else {
			desktop.push_str(line);
		}
		desktop.push('\n');
	}
	if !found {
		return Err(io::Error::other("missing Agent DAW desktop command"));
	}
	fs::write(path, desktop)?;
	Ok(root)
}

#[cfg(target_os = "macos")]
pub(crate) fn verify_dmg(asset: &Path, version: &str) -> Result<(), UpdateError> {
	macos::prepare(asset, version, None, None)
		.map_err(UpdateError::io("verifying the Agent DAW disk image"))
}

pub(crate) fn staging_dir(parent: &Path) -> io::Result<TempDir> {
	tempfile::Builder::new()
		.prefix(".agent-daw-update-")
		.permissions(fs::Permissions::from_mode(0o700))
		.tempdir_in(parent)
}

#[cfg(target_os = "macos")]
pub(crate) fn stage_for_user(asset: &Path, version: &str) -> Result<Option<Swap>, UpdateError> {
	let Some(home) = std::env::home_dir() else {
		return Ok(None);
	};
	prepare_for_user(&home, |staged| {
		macos::prepare(asset, version, None, Some(staged))
	})
	.map_err(UpdateError::io("preparing Agent DAW for this user"))
}

/// Only offer a fresh copy. An occupied path (including a dangling symlink)
/// or a leftover install.sh receipt belongs to the user. Never replace it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn personal_staging(home: &Path, name: &str) -> io::Result<Option<(PathBuf, TempDir)>> {
	if !home.is_absolute() {
		return Ok(None);
	}
	let Ok(home) = home.canonicalize() else {
		return Ok(None);
	};
	if home.parent().is_none() {
		return Ok(None);
	}
	let apps = home.join("Applications");
	let current = apps.join(name);
	// When Applications is missing, defer creating it until confirmation.
	let parent = match apps.symlink_metadata() {
		Ok(m) if m.is_dir() => &apps,
		Err(e) if e.kind() == io::ErrorKind::NotFound => &home,
		_ => return Ok(None),
	};
	for path in [&current, &receipt_path(&current)] {
		if !matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound) {
			return Ok(None);
		}
	}
	let Ok(tmp) = staging_dir(parent) else {
		return Ok(None);
	};
	Ok(Some((current, tmp)))
}

#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
fn prepare_for_user(
	home: &Path,
	copy_verified: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<Option<Swap>> {
	let Some((current, mut tmp)) = personal_staging(home, APP)? else {
		return Ok(None);
	};
	let staged = tmp.path().join(APP);
	// Signature, notarization and copy errors must propagate even when the
	// original location is read-only.
	copy_verified(&staged)?;
	let new = Tree::read(&staged, true)?;
	tmp.disable_cleanup(true);
	Ok(Some(Swap {
		current,
		staged,
		tmp: Mutex::new(Some(tmp)),
		old: None,
		new,
		header: None,
		macos: true,
	}))
}

pub(crate) fn stage(
	current: &Path,
	asset: &Path,
	version: &str,
	macos: bool,
) -> Result<Swap, UpdateError> {
	prepare(current, asset, version, macos)
		.map_err(UpdateError::io("preparing the Agent DAW update"))
}

fn prepare(current: &Path, asset: &Path, version: &str, macos: bool) -> io::Result<Swap> {
	let parent = current
		.parent()
		.filter(|p| p.is_absolute() && p.parent().is_some())
		.ok_or_else(|| io::Error::other("invalid Agent DAW install path"))?;
	regular(asset)?;
	let text = receipt(current)?;
	if !macos && text.is_none() {
		return Err(io::Error::other(
			"only installations managed by install.sh can be updated",
		));
	}
	let old = Tree::read(current, macos)?;
	let paths = text
		.as_deref()
		.map(|s| header(current, &old, s))
		.transpose()?;
	let mut tmp = staging_dir(parent)?;
	let staged = if macos {
		let staged = tmp.path().join(APP);
		macos::prepare(asset, version, Some(current), Some(&staged))?;
		if paths.is_none() {
			macos::check_seal(current, &old.inventory)?;
		}
		staged
	} else {
		let (_, dest) = paths.expect("Linux receipt checked above");
		unpack(asset, version, tmp.path(), dest)?
	};
	let new = Tree::read(&staged, macos)?;
	let header = paths.map(|(header, _)| header);
	if let Some(header) = header {
		let mut file = fs::OpenOptions::new()
			.create_new(true)
			.write(true)
			.mode(0o600)
			.open(receipt_path(&staged))?;
		write!(file, "{header}{}", new.inventory)?;
	}
	// Once handed to the caller, even the private tree must be rechecked
	// before dropping it. It may contain the old install after an exchange.
	tmp.disable_cleanup(true);
	Ok(Swap {
		current: current.to_owned(),
		staged,
		tmp: Mutex::new(Some(tmp)),
		old: Some(old),
		new,
		header: header.map(str::to_owned),
		macos,
	})
}

fn lock_destination(current: &Path, personal: bool) -> io::Result<fs::File> {
	let folder = current
		.parent()
		.ok_or_else(|| io::Error::other("missing install folder"))?;
	if personal {
		// A symlink created while the user was saving must not redirect
		// this install. Check the home before creating a missing folder.
		let home = folder.parent().unwrap();
		if home.canonicalize()? != home {
			return Err(io::Error::other("home directory changed"));
		}
		if let Err(e) = fs::create_dir(folder)
			&& e.kind() != io::ErrorKind::AlreadyExists
		{
			return Err(e);
		}
		if !folder.symlink_metadata()?.is_dir() {
			return Err(io::Error::other("personal Applications folder changed"));
		}
	}
	let parent = fs::File::open(folder)?;
	parent.try_lock()?;
	Ok(parent)
}

/// A one-shot, deferred update. The private sibling doubles as the backup.
#[derive(Debug)]
pub struct Swap {
	current: PathBuf,
	staged: PathBuf,
	tmp: Mutex<Option<TempDir>>,
	/// Absent only for a new personal copy in ~/Applications.
	old: Option<Tree>,
	new: Tree,
	header: Option<String>,
	macos: bool,
}

impl Swap {
	pub(crate) fn installs_for_user(&self) -> bool {
		self.old.is_none()
	}

	#[cfg(target_os = "macos")]
	pub(crate) fn destination(&self) -> &Path {
		&self.current
	}

	fn check(&self, folder: &Path, tree: &Tree) -> io::Result<()> {
		let expected = self
			.header
			.as_ref()
			.map(|h| format!("{h}{}", tree.inventory));
		if receipt(folder)? != expected || Tree::read(folder, self.macos)? != *tree {
			return Err(io::Error::other(format!(
				"installation changed at {}",
				folder.display()
			)));
		}
		Ok(())
	}

	fn cleanup(&self, mut tmp: TempDir, expected: &Tree) {
		let count = 1 + usize::from(self.header.is_some());
		if directory(tmp.path()).is_ok()
			&& fs::read_dir(tmp.path()).is_ok_and(|entries| entries.count() == count)
			&& self.check(&self.staged, expected).is_ok()
		{
			tmp.disable_cleanup(false);
		}
	}

	pub fn finish(&self) -> Result<(), UpdateError> {
		self.finish_with(exchange)
			.map_err(UpdateError::io("installing the Agent DAW update"))
	}

	fn finish_with(&self, swap: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
		self.transaction(swap, |_| Ok(()))
	}

	#[cfg(any(target_os = "macos", target_os = "linux"))]
	pub(crate) fn finish_and_launch(
		&self,
		launch: impl FnOnce(&Path) -> io::Result<()>,
	) -> Result<(), UpdateError> {
		self.transaction(exchange, launch)
			.map_err(UpdateError::io("installing and restarting Agent DAW"))
	}

	fn transaction(
		&self,
		swap: impl Fn(&Path, &Path) -> io::Result<()>,
		launch: impl FnOnce(&Path) -> io::Result<()>,
	) -> io::Result<()> {
		let tmp = self
			.tmp
			.lock()
			.unwrap()
			.take()
			.ok_or_else(|| io::Error::other("update already applied"))?;
		let result = directory(tmp.path()).and_then(|_| self.commit(swap, launch));
		match (&result, &self.old) {
			(Ok(()), None) => {
				let _ = fs::remove_dir(tmp.path());
			}
			(Ok(()), Some(old)) => self.cleanup(tmp, old),
			(Err(_), _) => self.cleanup(tmp, &self.new),
		}
		result
	}

	fn commit(
		&self,
		swap: impl Fn(&Path, &Path) -> io::Result<()>,
		launch: impl FnOnce(&Path) -> io::Result<()>,
	) -> io::Result<()> {
		// Serialize the GUI and CLI across both exchanges. A second pending
		// update will fail the old-tree identity check after the first commits.
		let _parent = lock_destination(&self.current, self.installs_for_user())?;
		self.check(&self.staged, &self.new)?;
		let Some(old) = &self.old else {
			return self.install_new(launch);
		};
		self.check(&self.current, old)?;
		swap(&self.current, &self.staged)?;
		let receipt = receipt_path(&self.current);
		let staged_receipt = receipt_path(&self.staged);
		let mut exchanged = false;
		let result = (|| {
			if self.header.is_some() {
				swap(&receipt, &staged_receipt)?;
				exchanged = true;
			}
			self.check(&self.staged, old)?;
			self.check(&self.current, &self.new)?;
			launch(&self.current)
		})();
		if result.is_err() {
			let receipt_ok = !exchanged || swap(&receipt, &staged_receipt).is_ok();
			if swap(&self.current, &self.staged).is_err() || !receipt_ok {
				return Err(io::Error::other(format!(
					"rollback failed. Check {} and {}",
					self.current.display(),
					self.staged.display()
				)));
			}
		}
		result
	}

	fn install_new(&self, launch: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
		if receipt(&self.current)?.is_some() {
			return Err(io::Error::other(
				"personal installation receipt already exists",
			));
		}
		// Exclusive rename closes the race with a Finder install after consent.
		move_new(&self.staged, &self.current)?;
		let result = self
			.check(&self.current, &self.new)
			.and_then(|_| launch(&self.current));
		if result.is_err()
			&& (Tree::read(&self.current, true).as_ref().ok() != Some(&self.new)
				|| move_new(&self.current, &self.staged).is_err())
		{
			return Err(io::Error::other(format!(
				"rollback failed. Check {}",
				self.current.display()
			)));
		}
		result
	}
}

impl Drop for Swap {
	fn drop(&mut self) {
		if let Some(tmp) = self.tmp.get_mut().unwrap().take() {
			self.cleanup(tmp, &self.new);
		}
	}
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn move_new(a: &Path, b: &Path) -> io::Result<()> {
	use rustix::fs::{CWD, RenameFlags, renameat_with};
	renameat_with(CWD, a, CWD, b, RenameFlags::NOREPLACE)?;
	Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn move_new(_: &Path, _: &Path) -> io::Result<()> {
	Err(io::Error::other("unsupported update platform"))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
	use rustix::fs::{CWD, RenameFlags, renameat_with};
	// No window with a missing app and no clobbering a stale backup.
	renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?;
	Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exchange(_: &Path, _: &Path) -> io::Result<()> {
	Err(io::Error::other("unsupported update platform"))
}
