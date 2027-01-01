//! Verify signed release assets before staging anything. Unix replacements
//! wait for confirmation. Windows helpers wait for process exit.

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
		personal: bool,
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

	/// The user must explicitly consent to switching to a separate copy.
	pub fn installs_for_user(&self) -> bool {
		self.personal_destination().is_some()
	}

	/// Display this destination before offering to install a separate copy.
	pub fn personal_destination(&self) -> Option<&'static str> {
		match self {
			#[cfg(unix)]
			Self::Swap {
				swap: Replacement::Directory(swap),
				..
			} if swap.installs_for_user() => Some("~/Applications/Agent DAW.app"),
			#[cfg(target_os = "linux")]
			Self::Swap {
				swap: Replacement::AppImage(image),
				..
			} if image.is_personal() => Some("~/Applications/Agent DAW.AppImage"),
			Self::WindowsZip { personal: true, .. } => Some(r"%LOCALAPPDATA%\Agent DAW Portable"),
			_ => None,
		}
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
	AppImage(Box<crate::unix::image::Image>),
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
	prepare(
		kind,
		release,
		fetcher,
		work,
		progress,
		&release_key()?,
		false,
	)
}

/// Like [`install`], but the editor can request separate consent for a new
/// installation in the user's profile when the running app cannot be replaced.
pub fn install_for_editor(
	kind: &InstallKind,
	release: &Release,
	fetcher: &dyn Fetcher,
	work: &Path,
	progress: &Progress,
) -> Result<Prepared, UpdateError> {
	prepare(
		kind,
		release,
		fetcher,
		work,
		progress,
		&release_key()?,
		true,
	)
}

fn prepare(
	kind: &InstallKind,
	release: &Release,
	fetcher: &dyn Fetcher,
	work: &Path,
	progress: &Progress,
	key: &[u8],
	editor: bool,
) -> Result<Prepared, UpdateError> {
	release.validate()?;
	if !editor
		&& matches!(
			kind,
			InstallKind::LinuxPersonal | InstallKind::WindowsPersonal
		) {
		return Err(UpdateError::Install(
			"a separate copy requires editor confirmation".into(),
		));
	}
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
		InstallKind::WindowsInstaller
			| InstallKind::WindowsZip { .. }
			| InstallKind::WindowsPersonal
			| InstallKind::MacDmg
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
		InstallKind::AppImage { file } => stage_image(Some(file), &dest, digest),
		#[cfg(target_os = "linux")]
		InstallKind::LinuxPersonal => stage_image(None, &dest, digest),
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
			if editor && let Some(swap) = crate::unix::stage_for_user(&dest, &version)? {
				return Ok(Prepared::Swap {
					app: swap.destination().to_owned(),
					swap: Replacement::Directory(Box::new(swap)),
				});
			}
			crate::unix::verify_dmg(&dest, &version)?;
			Ok(Prepared::OpenFile {
				file: dest,
				storage: std::sync::Mutex::new(Some(temp)),
			})
		}
		#[cfg(windows)]
		InstallKind::WindowsInstaller
		| InstallKind::WindowsZip { .. }
		| InstallKind::WindowsPersonal => {
			let download = Download {
				path: dest,
				digest,
				storage: std::sync::Mutex::new(Some(temp)),
			};
			let (dir, personal) = match kind {
				InstallKind::WindowsZip { dir } => (dir.clone(), false),
				InstallKind::WindowsPersonal => (crate::windows::personal_dir()?, true),
				_ => {
					crate::windows::preflight(&download.path, None)?;
					return Ok(Prepared::RunInstaller { download });
				}
			};
			crate::windows::preflight(
				&download.path,
				Some(crate::windows::Zip {
					dir: &dir,
					version: &version,
					personal,
				}),
			)?;
			Ok(Prepared::WindowsZip {
				download,
				dir,
				version,
				personal,
			})
		}
		_ => Err(UpdateError::Install(
			"incompatible installation or platform".into(),
		)),
	}
}

#[cfg(target_os = "linux")]
fn stage_image(
	file: Option<&Path>,
	download: &Path,
	digest: String,
) -> Result<Prepared, UpdateError> {
	let image =
		crate::unix::image::Image::prepare(file, download, digest, std::env::home_dir().as_deref())
			.map_err(UpdateError::io("preparing the Agent DAW AppImage"))?;
	Ok(Prepared::Swap {
		app: image.current.clone(),
		swap: Replacement::AppImage(Box::new(image)),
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
			swap: Replacement::AppImage(image),
			..
		} => image.finish(|_| Ok(())),
		_ => Ok(()),
	}
}

/// Keep the displaced Unix installation until the restart succeeds. Windows
/// hands the verified download to a helper that waits for the editor to exit.
pub fn finish_and_launch(prepared: &Prepared, reopen: Option<&Path>) -> Result<(), UpdateError> {
	#[cfg(any(target_os = "linux", target_os = "macos"))]
	if let Prepared::Swap { swap, .. } = prepared {
		return match swap {
			#[cfg(target_os = "macos")]
			Replacement::Directory(swap) => swap.finish_and_launch(|app| open_app(app, reopen)),
			#[cfg(target_os = "linux")]
			Replacement::Directory(swap) => swap
				.finish_and_launch(|dir| start_editor(&dir.join("agent-daw-gui"), reopen, false)),
			#[cfg(target_os = "linux")]
			Replacement::AppImage(image) => image.finish(|app| {
				start_editor(
					app,
					reopen,
					needs_extraction(
						image.is_personal(),
						std::env::var_os("APPDIR").as_deref().map(Path::new),
					),
				)
			}),
		};
	}
	finish(prepared)?;
	launch(prepared, reopen, true).map_err(UpdateError::io("starting the updated Agent DAW"))
}

#[cfg(target_os = "linux")]
fn needs_extraction(personal: bool, appdir: Option<&Path>) -> bool {
	// --appimage-extract-and-run is consumed by the runtime. An extracted
	// launch may have no FUSE support, even when /dev/fuse exists.
	personal
		|| appdir
			.and_then(Path::file_name)
			.is_some_and(|s| s.as_encoded_bytes().starts_with(b"appimage_extracted_"))
}

#[cfg(target_os = "linux")]
fn start_editor(app: &Path, reopen: Option<&Path>, extract: bool) -> std::io::Result<()> {
	use std::time::{Duration, Instant};
	let mut cmd = Command::new(app);
	cmd.env_remove("APPIMAGE").env_remove("APPDIR");
	if extract {
		cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
	}
	if let Some(path) = reopen {
		cmd.arg(path);
	}
	let mut child = cmd.spawn()?;
	// AppImage can exec successfully but fail before reaching the GUI, for
	// example when its runtime cannot mount the image. Detect early errors.
	let started = Instant::now();
	while started.elapsed() < Duration::from_millis(750) {
		if let Some(status) = child.try_wait()? {
			if !status.success() {
				return Err(std::io::Error::other(format!(
					"Agent DAW exited during restart ({status})"
				)));
			}
			break;
		}
		std::thread::sleep(Duration::from_millis(25));
	}
	Ok(())
}

#[cfg(any(test, target_os = "macos"))]
fn open_command(app: &Path, reopen: Option<&Path>) -> Command {
	let mut cmd = Command::new("/usr/bin/open");
	// The old process is still exiting. Target the exact new bundle even
	// when there is another installed copy with the same bundle identifier.
	cmd.arg("-n").arg(app);
	if let Some(project) = reopen {
		cmd.arg("--args").arg(project);
	}
	cmd
}

#[cfg(target_os = "macos")]
fn open_app(app: &Path, reopen: Option<&Path>) -> std::io::Result<()> {
	let out = open_command(app, reopen).output()?;
	if !out.status.success() {
		return Err(std::io::Error::other(format!(
			"could not open {}: {}",
			app.display(),
			String::from_utf8_lossy(&out.stderr).trim(),
		)));
	}
	Ok(())
}

/// Start the GUI launcher, the native installer or a verified disk image.
pub fn launch(prepared: &Prepared, reopen: Option<&Path>, relaunch: bool) -> std::io::Result<()> {
	#[cfg(not(windows))]
	let _ = relaunch;
	match prepared {
		Prepared::Restart { app } | Prepared::Swap { app, .. } => {
			#[cfg(target_os = "macos")]
			if app.extension().is_some_and(|e| e == "app") {
				return open_app(app, reopen);
			}
			let mut cmd = Command::new(app);
			cmd.env_remove("APPIMAGE").env_remove("APPDIR");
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
			.handoff(|path, digest| crate::windows::launch(path, None, digest, relaunch, reopen)),
		#[cfg(windows)]
		Prepared::WindowsZip {
			download,
			dir,
			version,
			personal,
		} => download.handoff(|path, digest| {
			let zip = crate::windows::Zip {
				dir,
				version,
				personal: *personal,
			};
			crate::windows::launch(path, Some(zip), digest, relaunch, reopen)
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

	#[test]
	fn mac_restart_targets_the_selected_copy_and_passes_one_project_argument() {
		let app = "/Users/Test User/Applications/Agent DAW.app";
		let project = "/Users/Test User/Music/Próba 音 & mix.cdz";
		let cmd = open_command(Path::new(app), Some(Path::new(project)));
		assert_eq!(cmd.get_program(), "/usr/bin/open");
		assert_eq!(
			cmd.get_args().collect::<Vec<_>>(),
			["-n", app, "--args", project]
		);
		let cmd = open_command(Path::new(app), None);
		assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["-n", app]);
	}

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
			prepare(&kind, &release, &f, temp.path(), &p, &key, false),
			Err(UpdateError::Signature)
		));
		f.sums = good;
		p.cancel.store(true, Ordering::Relaxed);
		assert!(matches!(
			prepare(&kind, &release, &f, temp.path(), &p, &key, false),
			Err(UpdateError::Cancelled)
		));
		release.assets.retain(|a| a.name != "SHA256SUMS.sig");
		assert!(matches!(
			prepare(
				&kind,
				&release,
				&f,
				temp.path(),
				&Progress::default(),
				&key,
				false
			),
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
		let result = prepare(
			&kind,
			&release,
			&f,
			temp.path(),
			&Progress::default(),
			&key,
			false,
		);
		assert!(matches!(result, Err(UpdateError::Checksum(_))));
		assert_eq!(temp.path().read_dir().unwrap().count(), 0);
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn appimage_remembers_extracted_launches_without_fuse() {
		assert!(needs_extraction(
			false,
			Some(Path::new("/tmp/appimage_extracted_123abc"))
		));
		assert!(!needs_extraction(
			false,
			Some(Path::new("/tmp/.mount_AgentDAW123"))
		));
		assert!(needs_extraction(true, None));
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
		let stage = || {
			prepare(
				&kind,
				&release,
				&f,
				temp.path(),
				&Progress::default(),
				&key,
				false,
			)
			.unwrap()
		};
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
			swap: Replacement::AppImage(image),
			..
		} = &changed
		{
			assert_eq!(
				image
					.staged
					.parent()
					.unwrap()
					.metadata()
					.unwrap()
					.permissions()
					.mode() & 0o077,
				0
			);
			fs::write(&image.staged, b"tamper").unwrap();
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
