//! Verify signed release assets before staging anything. Only finish() can
//! replace running Unix programs. Windows helpers wait for process exit.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use tempfile::TempDir;

use crate::{Fetcher, InstallKind, Progress, Release, UpdateError, expected_hash, sha256_file};

/// A verified download pending an explicit restart or OS installer handoff.
#[derive(Debug)]
pub enum Prepared {
	Restart {
		app: PathBuf,
	},
	Swap {
		app: PathBuf,
		swap: Replacement,
	},
	RunInstaller {
		download: Download,
	},
	WindowsZip {
		download: Download,
		dir: PathBuf,
		version: String,
	},
	OpenFile {
		file: PathBuf,
		storage: std::sync::Mutex<Option<TempDir>>,
	},
}

impl Prepared {
	pub fn needs_quit(&self) -> bool {
		!matches!(self, Self::OpenFile { .. })
	}
}

/// A Windows helper takes ownership of its download only after successful spawn.
#[derive(Debug)]
pub struct Download {
	#[cfg(windows)]
	path: PathBuf,
	#[cfg(windows)]
	digest: String,
	#[cfg(windows)]
	storage: std::sync::Mutex<Option<TempDir>>,
}

#[cfg(windows)]
impl Download {
	fn handoff(
		&self,
		spawn: impl FnOnce(&Path, &str) -> std::io::Result<()>,
	) -> std::io::Result<()> {
		let mut storage = self
			.storage
			.lock()
			.map_err(|_| std::io::Error::other("installer lock failed"))?;
		if storage.is_none() {
			return Err(std::io::Error::other("installer already launched"));
		}
		spawn(&self.path, &self.digest)?;
		if let Some(dir) = storage.take() {
			let _ = dir.keep();
		}
		Ok(())
	}
}

#[derive(Debug)]
pub enum Replacement {
	#[cfg(unix)]
	Directory(Box<crate::unix::Swap>),
	#[cfg(target_os = "linux")]
	AppImage {
		stage: TempDir,
		original: Box<std::fs::Metadata>,
		digest: String,
	},
}

// The repo contains only the Ed25519 public key (RFC 8410 SubjectPublicKeyInfo).
fn release_key() -> Result<[u8; 32], UpdateError> {
	let pem = include_str!("../../../packaging/update-public.pem");
	let der = STANDARD
		.decode(
			pem.lines()
				.filter(|line| !line.starts_with("-----"))
				.collect::<String>(),
		)
		.map_err(|_| UpdateError::Signature)?;
	let raw = der
		.strip_prefix(&[
			0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
		])
		.ok_or(UpdateError::Signature)?;
	raw.try_into().map_err(|_| UpdateError::Signature)
}

fn authenticate(key: &[u8], sums: &str, signature: &str) -> Result<(), UpdateError> {
	let bytes = STANDARD
		.decode(signature.trim())
		.map_err(|_| UpdateError::Signature)?;
	UnparsedPublicKey::new(&ED25519, key)
		.verify(sums.as_bytes(), &bytes)
		.map_err(|_| UpdateError::Signature)
}

/// Download into a private directory. The trusted key is compiled into the app,
/// never taken from the GitHub response or a user's environment.
pub fn install(
	kind: &InstallKind,
	release: &Release,
	fetcher: &dyn Fetcher,
	work: &Path,
	progress: &Progress,
) -> Result<Prepared, UpdateError> {
	prepare(kind, release, fetcher, work, progress, &release_key()?)
}

fn prepare(
	kind: &InstallKind,
	release: &Release,
	fetcher: &dyn Fetcher,
	work: &Path,
	progress: &Progress,
	key: &[u8],
) -> Result<Prepared, UpdateError> {
	release.validate()?;
	let version = release
		.version()
		.ok_or_else(|| UpdateError::Parse("invalid version".into()))?
		.to_string();
	let name = kind
		.asset_name(&version)
		.ok_or_else(|| UpdateError::Install("this installation must be updated manually".into()))?;
	let asset = |name: &str| {
		release
			.asset(name)
			.ok_or_else(|| UpdateError::NoAsset(name.into()))
	};
	let package = asset(&name)?;
	let sums_asset = asset("SHA256SUMS")?;
	let sig_asset = asset("SHA256SUMS.sig")?;
	if progress.cancelled() {
		return Err(UpdateError::Cancelled);
	}
	let sums = fetcher.text(&sums_asset.url)?;
	authenticate(key, &sums, &fetcher.text(&sig_asset.url)?)?;
	// The full asset name binds the signed digest to this exact version and platform.
	let digest = expected_hash(&sums, &name).ok_or(UpdateError::Signature)?;
	if progress.cancelled() {
		return Err(UpdateError::Cancelled);
	}
	// Keep detached installers out of any caller-owned temporary directory.
	let detach = matches!(
		kind,
		InstallKind::WindowsInstaller | InstallKind::WindowsZip { .. } | InstallKind::MacDmg
	);
	let mut builder = tempfile::Builder::new();
	builder.prefix("agent-daw-update-");
	#[cfg(unix)]
	builder.permissions(std::fs::Permissions::from_mode(0o700));
	let temp = if detach {
		builder.tempdir()
	} else {
		builder.tempdir_in(work)
	}
	.map_err(UpdateError::io("creating a private update directory"))?;
	let dest = temp.path().join(&name);
	fetcher.download(&package.url, &dest, progress)?;
	if progress.cancelled() {
		return Err(UpdateError::Cancelled);
	}
	if sha256_file(&dest).map_err(UpdateError::io("reading downloaded update"))? != digest {
		return Err(UpdateError::Checksum(name));
	}
	if progress.cancelled() {
		return Err(UpdateError::Cancelled);
	}
	match kind {
		#[cfg(target_os = "linux")]
		InstallKind::AppImage { file } => stage_image(file, &dest, digest),
		#[cfg(target_os = "linux")]
		InstallKind::Folder { dir } => Ok(Prepared::Swap {
			app: dir.join("agent-daw-gui"),
			swap: Replacement::Directory(Box::new(crate::unix::stage(
				dir, &dest, &version, false,
			)?)),
		}),
		#[cfg(target_os = "macos")]
		InstallKind::MacApp { bundle } => Ok(Prepared::Swap {
			app: bundle.clone(),
			swap: Replacement::Directory(Box::new(crate::unix::stage(
				bundle, &dest, &version, true,
			)?)),
		}),
		#[cfg(target_os = "macos")]
		InstallKind::MacDmg => {
			crate::unix::verify_dmg(&dest)?;
			Ok(Prepared::OpenFile {
				file: dest,
				storage: std::sync::Mutex::new(Some(temp)),
			})
		}
		#[cfg(windows)]
		InstallKind::WindowsInstaller | InstallKind::WindowsZip { .. } => {
			let download = Download {
				path: dest,
				digest,
				storage: std::sync::Mutex::new(Some(temp)),
			};
			if let InstallKind::WindowsZip { dir } = kind {
				crate::windows::prepare_zip(dir, &download.path, &version)?;
				Ok(Prepared::WindowsZip {
					download,
					dir: dir.clone(),
					version,
				})
			} else {
				crate::windows::verify_installer(&download.path)?;
				Ok(Prepared::RunInstaller { download })
			}
		}
		_ => Err(UpdateError::Install(
			"incompatible installation or platform".into(),
		)),
	}
}

#[cfg(target_os = "linux")]
fn stage_image(file: &Path, download: &Path, digest: String) -> Result<Prepared, UpdateError> {
	use std::io::Read;
	let check = |path: &Path| -> std::io::Result<std::fs::Metadata> {
		let meta = path.symlink_metadata()?;
		if !meta.is_file() {
			return Err(std::io::Error::other("expected a regular AppImage"));
		}
		let mut header = [0u8; 11];
		std::fs::File::open(path)?.read_exact(&mut header)?;
		if &header[..4] != b"\x7fELF" || &header[8..] != b"AI\x02" {
			return Err(std::io::Error::other("invalid type 2 AppImage"));
		}
		Ok(meta)
	};
	let original = check(file).map_err(UpdateError::io("checking the installed AppImage"))?;
	check(download).map_err(UpdateError::io("checking the new AppImage"))?;
	let parent = file
		.parent()
		.ok_or_else(|| UpdateError::Install("invalid AppImage location".into()))?;
	let stage = tempfile::Builder::new()
		.prefix(".agent-daw-")
		.permissions(std::fs::Permissions::from_mode(0o700))
		.tempdir_in(parent)
		.map_err(UpdateError::io("staging next to the AppImage"))?;
	let new = stage.path().join("new");
	std::fs::copy(download, &new).map_err(UpdateError::io("staging AppImage"))?;
	let mode = original.permissions().mode() & 0o755;
	std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode | 0o700))
		.map_err(UpdateError::io("setting AppImage permissions"))?;
	Ok(Prepared::Swap {
		app: file.to_owned(),
		swap: Replacement::AppImage {
			stage,
			original: Box::new(original),
			digest,
		},
	})
}

/// Commit a verified replacement after project saves and session merges succeed.
pub fn finish(prepared: &Prepared) -> Result<(), UpdateError> {
	match prepared {
		#[cfg(unix)]
		Prepared::Swap {
			swap: Replacement::Directory(swap),
			..
		} => swap.finish(),
		#[cfg(target_os = "linux")]
		Prepared::Swap {
			app,
			swap: Replacement::AppImage {
				stage,
				original,
				digest,
			},
		} => {
			use std::os::unix::fs::MetadataExt;
			let now = app
				.symlink_metadata()
				.map_err(UpdateError::io("checking the AppImage before replacement"))?;
			let fingerprint =
				|m: &std::fs::Metadata| (m.dev(), m.ino(), m.size(), m.ctime(), m.ctime_nsec());
			if !now.is_file() || fingerprint(&now) != fingerprint(original) {
				return Err(UpdateError::Install(
					"the installed AppImage changed during the update".into(),
				));
			}
			let new = stage.path().join("new");
			if new.is_symlink()
				|| &sha256_file(&new).map_err(UpdateError::io("checking staged AppImage"))?
					!= digest
			{
				return Err(UpdateError::Checksum("AppImage".into()));
			}
			std::fs::rename(new, app).map_err(UpdateError::io("replacing AppImage"))
		}
		_ => Ok(()),
	}
}

/// Start the GUI launcher, the native installer or a verified disk image.
pub fn launch(prepared: &Prepared, reopen: Option<&Path>, relaunch: bool) -> std::io::Result<()> {
	#[cfg(not(windows))]
	let _ = relaunch;
	match prepared {
		Prepared::Restart { app } | Prepared::Swap { app, .. } => {
			let mut cmd =
				if cfg!(target_os = "macos") && app.extension().is_some_and(|e| e == "app") {
					let mut c = Command::new("/usr/bin/open");
					c.arg("-n").arg(app);
					if reopen.is_some() {
						c.arg("--args");
					}
					c
				} else {
					let mut c = Command::new(app);
					c.env_remove("APPIMAGE").env_remove("APPDIR");
					c
				};
			if let Some(p) = reopen {
				cmd.arg(p);
			}
			cmd.spawn().map(drop)
		}
		Prepared::OpenFile { file, storage } => {
			// A cancelled download or a failed handoff must not leak the DMG.
			let mut storage = storage
				.lock()
				.map_err(|_| std::io::Error::other("DMG lock failed"))?;
			if storage.is_none() {
				return Err(std::io::Error::other("disk image already opened"));
			}
			open::that_detached(file)?;
			if let Some(dir) = storage.take() {
				let _ = dir.keep();
			}
			Ok(())
		}
		#[cfg(windows)]
		Prepared::RunInstaller { download } => download
			.handoff(|path, digest| crate::windows::launch_installer(path, relaunch, digest)),
		#[cfg(windows)]
		Prepared::WindowsZip {
			download,
			dir,
			version,
		} => download.handoff(|path, digest| {
			crate::windows::launch_zip(dir, path, version, relaunch, digest)
		}),
		#[cfg(not(windows))]
		_ => Err(std::io::Error::other(
			"Windows installer on a different platform",
		)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::release::tests::release_json;
	use ring::signature::{Ed25519KeyPair, KeyPair};
	use sha2::{Digest, Sha256};
	use std::sync::atomic::{AtomicUsize, Ordering};

	const IMAGE: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02new";
	const NAME: &str = "agent-daw-999.0.0-linux-x86_64.AppImage";

	struct Fixture {
		sums: String,
		signature: String,
		bytes: Vec<u8>,
		downloads: AtomicUsize,
	}

	impl Fetcher for Fixture {
		fn text(&self, url: &str) -> Result<String, UpdateError> {
			match url.rsplit('/').next().unwrap() {
				"SHA256SUMS" => Ok(self.sums.clone()),
				"SHA256SUMS.sig" => Ok(self.signature.clone()),
				_ => panic!("unexpected metadata URL"),
			}
		}
		fn download(
			&self,
			url: &str,
			dest: &Path,
			_progress: &Progress,
		) -> Result<(), UpdateError> {
			assert!(url.ends_with(NAME));
			#[cfg(unix)]
			assert_eq!(
				dest.parent()
					.unwrap()
					.metadata()
					.unwrap()
					.permissions()
					.mode() & 0o077,
				0
			);
			self.downloads.fetch_add(1, Ordering::Relaxed);
			std::fs::write(dest, &self.bytes).unwrap();
			Ok(())
		}
	}

	fn fixture() -> (Release, Fixture, Vec<u8>) {
		let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
		let key = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
		let release = Release::parse(&release_json("v999.0.0", false)).unwrap();
		let hex: String = Sha256::digest(IMAGE)
			.iter()
			.map(|b| format!("{b:02x}"))
			.collect();
		let sums = format!("{hex}  {NAME}\n");
		let signature = STANDARD.encode(key.sign(sums.as_bytes()).as_ref());
		(
			release,
			Fixture {
				sums,
				signature,
				bytes: IMAGE.to_vec(),
				downloads: AtomicUsize::new(0),
			},
			key.public_key().as_ref().to_vec(),
		)
	}

	#[test]
	fn rejects_wrong_key_bad_signature_incomplete_manifest_and_cancel_before_download() {
		let (mut release, mut f, key) = fixture();
		let temp = tempfile::tempdir().unwrap();
		let kind = InstallKind::AppImage {
			file: temp.path().join("AppImage"),
		};
		let p = Progress::default();
		assert!(matches!(
			install(&kind, &release, &f, temp.path(), &p),
			Err(UpdateError::Signature)
		));
		let good = f.sums.clone();
		f.sums.push(' ');
		assert!(matches!(
			prepare(&kind, &release, &f, temp.path(), &p, &key),
			Err(UpdateError::Signature)
		));
		f.sums = good;
		p.cancel.store(true, Ordering::Relaxed);
		assert!(matches!(
			prepare(&kind, &release, &f, temp.path(), &p, &key),
			Err(UpdateError::Cancelled)
		));
		release.assets.retain(|a| a.name != "SHA256SUMS.sig");
		assert!(matches!(
			prepare(&kind, &release, &f, temp.path(), &Progress::default(), &key),
			Err(UpdateError::NoAsset(_))
		));
		assert_eq!(f.downloads.load(Ordering::Relaxed), 0);
	}

	#[test]
	fn wrong_content_is_never_installed() {
		let (release, mut f, key) = fixture();
		f.bytes.push(0);
		let temp = tempfile::tempdir().unwrap();
		let kind = InstallKind::AppImage {
			file: temp.path().join("AppImage"),
		};
		let result = prepare(&kind, &release, &f, temp.path(), &Progress::default(), &key);
		assert!(matches!(result, Err(UpdateError::Checksum(_))));
		assert_eq!(temp.path().read_dir().unwrap().count(), 0);
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn appimage_commits_only_after_consent_and_refuses_changed_files() {
		use std::{fs, os::unix::fs::PermissionsExt};
		let (release, f, key) = fixture();
		let temp = tempfile::tempdir().unwrap();
		let file = temp.path().join("Stacja 音.AppImage");
		let kind = InstallKind::AppImage { file: file.clone() };
		let old = b"\x7fELF\x02\x01\x01\0AI\x02old";
		fs::write(&file, old).unwrap();
		let stage =
			|| prepare(&kind, &release, &f, temp.path(), &Progress::default(), &key).unwrap();
		drop(stage());
		assert_eq!(fs::read(&file).unwrap(), old);
		assert_eq!(temp.path().read_dir().unwrap().count(), 1);
		let pending = stage();
		fs::write(&file, b"another file").unwrap();
		assert!(finish(&pending).is_err());
		assert_eq!(fs::read(&file).unwrap(), b"another file");
		fs::write(&file, old).unwrap();
		let changed = stage();
		if let Prepared::Swap {
			swap: Replacement::AppImage { stage, .. },
			..
		} = &changed
		{
			assert_eq!(
				stage.path().metadata().unwrap().permissions().mode() & 0o077,
				0
			);
			fs::write(stage.path().join("new"), b"tamper").unwrap();
		} else {
			panic!("expected a staged image")
		}
		assert!(finish(&changed).is_err());
		assert_eq!(fs::read(&file).unwrap(), old);
		let ready = stage();
		finish(&ready).unwrap();
		assert_eq!(fs::read(&file).unwrap(), IMAGE);
		assert_ne!(fs::metadata(&file).unwrap().permissions().mode() & 0o100, 0);
		assert!(finish(&ready).is_err());
	}
}
