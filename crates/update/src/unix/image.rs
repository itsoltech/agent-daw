//! AppImage replacement is a single file exchange. Keep the displaced
//! image in the private staging directory until the editor has started.
use super::{directory, exchange, lock_destination, move_new, personal_staging, staging_dir};
use crate::{UpdateError, sha256_file};
use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;

const NAME: &str = "Agent DAW.AppImage";

fn inspect(path: &Path) -> io::Result<Metadata> {
	let meta = path.symlink_metadata()?;
	if !meta.is_file() {
		return Err(io::Error::other("expected a regular AppImage"));
	}
	let mut header = [0u8; 11];
	fs::File::open(path)?.read_exact(&mut header)?;
	if &header[..4] != b"\x7fELF" || &header[8..] != b"AI\x02" {
		return Err(io::Error::other("invalid type 2 AppImage"));
	}
	Ok(meta)
}

// Renaming can change ctime. Check it as well before the first exchange.
fn matches(path: &Path, expected: &Metadata, before: bool) -> bool {
	let identity = |m: &Metadata| {
		(
			m.dev(),
			m.ino(),
			m.size(),
			m.mode(),
			m.mtime(),
			m.mtime_nsec(),
		)
	};
	path.symlink_metadata().is_ok_and(|m| {
		identity(&m) == identity(expected)
			&& (!before || (m.ctime(), m.ctime_nsec()) == (expected.ctime(), expected.ctime_nsec()))
	})
}

#[derive(Debug)]
pub struct Image {
	pub(crate) current: PathBuf,
	pub(crate) staged: PathBuf,
	tmp: Mutex<Option<TempDir>>,
	original: Option<Metadata>,
	new: Metadata,
	digest: String,
}

impl Image {
	pub(crate) fn prepare(
		file: Option<&Path>,
		download: &Path,
		digest: String,
		home: Option<&Path>,
	) -> io::Result<Self> {
		inspect(download)?;
		let (current, tmp, original) = if let Some(file) = file {
			let original = inspect(file)?;
			let parent = file
				.parent()
				.ok_or_else(|| io::Error::other("invalid AppImage location"))?;
			(file.to_owned(), staging_dir(parent)?, Some(original))
		} else {
			let home = home.ok_or_else(|| io::Error::other("missing home folder"))?;
			let (path, tmp) = personal_staging(home, NAME)?.ok_or_else(|| {
				io::Error::other(
					"~/Applications/Agent DAW.AppImage already exists or is unavailable",
				)
			})?;
			(path, tmp, None)
		};
		let staged = tmp.path().join("new");
		fs::copy(download, &staged)?;
		let mode = original.as_ref().map_or(0, |m| m.mode() & 0o755);
		fs::set_permissions(&staged, fs::Permissions::from_mode(mode | 0o700))?;
		let new = inspect(&staged)?;
		Ok(Self {
			current,
			staged,
			tmp: Mutex::new(Some(tmp)),
			original,
			new,
			digest,
		})
	}

	pub(crate) fn is_personal(&self) -> bool {
		self.original.is_none()
	}

	pub(crate) fn finish(
		&self,
		launch: impl FnOnce(&Path) -> io::Result<()>,
	) -> Result<(), UpdateError> {
		self.commit(launch)
			.map_err(UpdateError::io("installing the Agent DAW AppImage"))
	}

	fn commit(&self, launch: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
		let mut tmp = self
			.tmp
			.lock()
			.unwrap()
			.take()
			.ok_or_else(|| io::Error::other("update already applied"))?;
		directory(tmp.path())?;
		if !matches(&self.staged, &self.new, true) || sha256_file(&self.staged)? != self.digest {
			return Err(io::Error::other(
				"staged AppImage changed during the update",
			));
		}
		let _parent = lock_destination(&self.current, self.is_personal())?;
		if let Some(old) = &self.original {
			if !matches(&self.current, old, true) {
				return Err(io::Error::other(
					"installed AppImage changed during the update",
				));
			}
			exchange(&self.current, &self.staged)?;
		} else {
			move_new(&self.staged, &self.current)?;
		}
		// Never recursively discard a backup if rollback fails or an
		// unexpected file appears while the AppImage runtime starts.
		tmp.disable_cleanup(true);
		let intact = || {
			matches(&self.current, &self.new, false)
				&& self
					.original
					.as_ref()
					.is_none_or(|old| matches(&self.staged, old, false))
		};
		if !intact() {
			return Err(io::Error::other(format!(
				"AppImage changed during replacement. Check {} and {}",
				self.current.display(),
				tmp.path().display()
			)));
		}
		let result = launch(&self.current);
		if result.is_err() {
			let rollback = if !intact() {
				false
			} else if self.original.is_some() {
				exchange(&self.current, &self.staged).is_ok()
			} else {
				move_new(&self.current, &self.staged).is_ok()
			};
			if !rollback {
				return Err(io::Error::other(format!(
					"AppImage rollback failed. Check {} and {}",
					self.current.display(),
					tmp.path().display()
				)));
			}
		}
		let obsolete = if result.is_err() {
			Some(&self.new)
		} else {
			self.original.as_ref()
		};
		if obsolete.is_some_and(|m| matches(&self.staged, m, false)) {
			let _ = fs::remove_file(&self.staged);
		}
		let _ = fs::remove_dir(tmp.path());
		result
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::os::unix::fs::symlink;

	const OLD: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02old";
	const NEW: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02new";

	#[test]
	fn rollback_restores_exact_image_or_removes_the_new_personal_copy() {
		for personal in [false, true] {
			let home = tempfile::tempdir().unwrap();
			let file = home.path().join("Stacja 音.AppImage");
			let download = home.path().join("download");
			fs::write(&file, OLD).unwrap();
			fs::write(&download, NEW).unwrap();
			let digest = sha256_file(&download).unwrap();
			let image = Image::prepare(
				(!personal).then_some(file.as_path()),
				&download,
				digest,
				Some(home.path()),
			)
			.unwrap();
			assert_eq!(image.is_personal(), personal);
			let inode = file.metadata().unwrap().ino();
			assert!(
				image
					.finish(|path| {
						assert_eq!(fs::read(path)?, NEW);
						Err(io::Error::other("exec failed"))
					})
					.is_err()
			);
			assert_eq!(file.metadata().unwrap().ino(), inode);
			assert_eq!(fs::read(&file).unwrap(), OLD);
			assert_eq!(image.current.exists(), !personal);
			assert!(!image.staged.parent().unwrap().exists());
			assert!(image.finish(|_| panic!("duplicate restart")).is_err());
		}
	}

	#[test]
	fn personal_install_never_overwrites_a_file_or_follows_a_symlink() {
		for link in [false, true] {
			let home = tempfile::tempdir().unwrap();
			let download = home.path().join("download");
			fs::write(&download, NEW).unwrap();
			let prepare = || {
				Image::prepare(
					None,
					&download,
					sha256_file(&download).unwrap(),
					Some(home.path()),
				)
			};
			let cancelled = prepare().unwrap();
			let current = cancelled.current.clone();
			drop(cancelled);
			assert!(!current.parent().unwrap().exists());
			let image = prepare().unwrap();
			fs::create_dir(current.parent().unwrap()).unwrap();
			if link {
				symlink("missing", &current).unwrap();
			} else {
				fs::write(&current, OLD).unwrap();
			}
			assert!(prepare().is_err());
			assert!(image.finish(|_| panic!("unexpected launch")).is_err());
			if link {
				assert!(current.is_symlink());
			} else {
				assert_eq!(fs::read(current).unwrap(), OLD);
			}
		}
	}
}
