use super::*;
use std::cell::Cell;
use std::os::unix::fs::symlink;

fn executable(path: &Path, text: &str) {
	fs::write(path, text).unwrap();
	fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn package(base: &Path, version: &str, edit: impl FnOnce(&Path)) -> PathBuf {
	let name = format!("agent-daw-{version}-linux-x86_64");
	let src = base.join(&name);
	fs::create_dir_all(src.join("samples/empty")).unwrap();
	fs::write(src.join("samples/Kit 1.flac"), version).unwrap();
	fs::write(src.join("agent-daw.svg"), version).unwrap();
	fs::write(src.join("LICENSE"), "license").unwrap();
	fs::write(
		src.join("agent-daw.desktop"),
		format!("[Desktop Entry]\nName=Agent DAW {version}\nExec=agent-daw-gui %f\n"),
	)
	.unwrap();
	for exe in ["agent-daw", "agent-daw-gui"] {
		executable(&src.join(exe), version);
	}
	edit(&src);
	let asset = base.join(format!("{name}.tar.gz"));
	run(Command::new("/usr/bin/tar")
		.arg("-czf")
		.arg(&asset)
		.arg("-C")
		.arg(base)
		.arg(name))
	.unwrap();
	asset
}

/// Real install.sh, using an offline release fixture instead of GitHub.
struct Install {
	base: TempDir,
	current: PathBuf,
	asset: PathBuf,
}

impl Install {
	fn new() -> Self {
		let base = tempfile::tempdir().unwrap();
		let dir = base.path();
		let current = dir.join("apps/DAW & \"$`%\\");
		let old = package(dir, "1.0.0", |_| {});
		fs::write(
			dir.join("SHA256SUMS"),
			format!(
				"{}  {}\n",
				sha256_file(&old).unwrap(),
				old.file_name().unwrap().to_string_lossy()
			),
		)
		.unwrap();
		executable(
			&dir.join("curl"),
			r#"#!/bin/sh
set -eu
while [ "$1" != -o ]; do shift; done
cp "$HOME/${3##*/}" "$2"
"#,
		);
		executable(
			&dir.join("uname"),
			"#!/bin/sh\ncase $1 in -s) echo Linux;; -m) echo x86_64;; esac\n",
		);
		executable(&dir.join("update-desktop-database"), "#!/bin/sh\nexit 0\n");
		let asset = package(dir, "2.0.0", |_| {});
		let install = Self {
			base,
			current,
			asset,
		};
		install.script(&["--version", "1.0.0"]);
		install
	}

	fn script(&self, args: &[&str]) {
		let dir = self.base.path();
		let out = Command::new("/bin/sh")
			.env_clear()
			.env("HOME", dir)
			.env("TMPDIR", dir)
			.env("XDG_DATA_HOME", dir.join("user data"))
			.env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
			.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh"))
			.arg("--bin-dir")
			.arg(dir.join("my bin"))
			.arg("--app-dir")
			.arg(&self.current)
			.args(args)
			.output()
			.unwrap();
		assert!(
			out.status.success(),
			"{}",
			String::from_utf8_lossy(&out.stderr)
		);
	}

	fn prepare(&self) -> Result<Swap, UpdateError> {
		stage(&self.current, &self.asset, "2.0.0", false)
	}
}

#[test]
fn updater_reopens_the_project_and_restores_the_receipt_on_early_failure() {
	use crate::apply::{Prepared, Replacement, finish_and_launch};
	for success in [true, false] {
		let mut fixture = Install::new();
		let project = fixture.base.path().join("Mix & '$HOME' 音.cdz");
		fs::write(&project, "saved").unwrap();
		let receipt = receipt_path(&fixture.current);
		let before = fs::read(&receipt).unwrap();
		let script = if success {
			"#!/bin/sh\nset -eu\n[ \"$#\" = 1 ]\nprintf '%s' \"$1\" > \"$1.opened\"\n"
		} else {
			"#!/bin/sh\nexit 127\n"
		};
		fixture.asset = package(fixture.base.path(), "2.0.0", |root| {
			executable(&root.join("agent-daw-gui"), script)
		});
		let update = Prepared::Swap {
			app: fixture.current.join("agent-daw-gui"),
			swap: Replacement::Directory(Box::new(fixture.prepare().unwrap())),
		};
		assert_eq!(finish_and_launch(&update, Some(&project)).is_ok(), success);
		assert_eq!(fs::read(&receipt).unwrap() != before, success);
		assert_eq!(fs::read_to_string(&project).unwrap(), "saved");
		assert_eq!(
			fs::read_to_string(fixture.current.join("agent-daw")).unwrap(),
			if success { "2.0.0" } else { "1.0.0" }
		);
		if success {
			assert_eq!(
				fs::read_to_string(project.with_extension("cdz.opened")).unwrap(),
				project.to_str().unwrap()
			);
		}
		fixture.script(&["--uninstall"]);
	}
}

#[test]
fn shell_install_upgrade_then_shell_uninstall() {
	let fixture = Install::new();
	let dir = fixture.base.path();
	let gui = dir.join("my bin/agent-daw-gui");
	let launcher = dir.join("user data/applications/agent-daw.desktop");
	let desktop = fs::read_to_string(&launcher).unwrap();
	let receipt = receipt_path(&fixture.current);
	let original = fs::read(&receipt).unwrap();
	for ext in ["old", "update"] {
		let unrelated = fixture.current.with_extension(ext);
		fs::create_dir(&unrelated).unwrap();
		fs::write(unrelated.join("song"), "safe").unwrap();
	}
	let swap = fixture.prepare().unwrap();
	let stale = fixture.prepare().unwrap();
	let cancelled = fixture.prepare().unwrap();
	let cancelled_dir = cancelled.staged.parent().unwrap().to_owned();
	drop(cancelled);
	assert!(!cancelled_dir.exists());
	assert_eq!(fs::read_to_string(&gui).unwrap(), "1.0.0");
	assert_eq!(fs::read(&receipt).unwrap(), original);
	swap.finish().unwrap();
	assert!(!swap.staged.parent().unwrap().exists());
	assert!(swap.finish().is_err());
	assert!(stale.finish().is_err());
	assert!(gui.is_symlink() && launcher.is_symlink());
	assert_eq!(fs::read_to_string(&gui).unwrap(), "2.0.0");
	assert_eq!(
		fs::read_to_string(&launcher).unwrap(),
		desktop.replace("1.0.0", "2.0.0")
	);
	assert_ne!(fs::read(&receipt).unwrap(), original);
	fixture.script(&["--uninstall"]);
	assert!(
		!fixture.current.exists()
			&& !receipt.exists()
			&& !gui.is_symlink()
			&& !launcher.is_symlink()
	);
	for ext in ["old", "update"] {
		assert_eq!(
			fs::read_to_string(fixture.current.with_extension(ext).join("song")).unwrap(),
			"safe"
		);
	}
}

#[test]
fn unowned_or_changed_install_is_never_replaced() {
	let fixture = Install::new();
	let receipt = receipt_path(&fixture.current);
	let original = fs::read_to_string(&receipt).unwrap();
	fs::remove_file(&receipt).unwrap();
	assert!(fixture.prepare().is_err());
	let elsewhere = fixture.base.path().join("elsewhere");
	fs::write(&elsewhere, &original).unwrap();
	symlink(&elsewhere, &receipt).unwrap();
	assert!(fixture.prepare().is_err());
	fs::remove_file(&receipt).unwrap();
	fs::write(
		&receipt,
		original.replace(fixture.current.to_str().unwrap(), "/other"),
	)
	.unwrap();
	assert!(fixture.prepare().is_err());
	fs::write(&receipt, &original).unwrap();
	let pending = fixture.prepare().unwrap();
	let song = fixture.current.join("samples/song.cdz");
	fs::write(&song, "mine").unwrap();
	assert!(fixture.prepare().is_err());
	assert!(pending.finish().is_err());
	assert_eq!(fs::read_to_string(&song).unwrap(), "mine");
	assert_eq!(fs::read_to_string(&receipt).unwrap(), original);
	fs::remove_file(song).unwrap();
	fs::write(fixture.current.join("samples/Kit 1.flac"), "edited").unwrap();
	assert!(fixture.prepare().is_err());
}

#[test]
fn receipt_failure_rolls_the_directory_back() {
	let fixture = Install::new();
	let swap = fixture.prepare().unwrap();
	let receipt = receipt_path(&fixture.current);
	let original = fs::read(&receipt).unwrap();
	let result = swap.finish_with(|a, b| {
		if a == receipt {
			assert_eq!(
				fs::read_to_string(fixture.current.join("agent-daw")).unwrap(),
				"2.0.0"
			);
			return Err(io::Error::other("receipt exchange failed"));
		}
		exchange(a, b)
	});
	assert!(result.is_err());
	assert_eq!(fs::read(&receipt).unwrap(), original);
	assert!(!swap.staged.parent().unwrap().exists());
	fixture.script(&["--uninstall"]);
}

#[test]
fn unexpected_file_during_commit_restores_both_directory_and_receipt() {
	let fixture = Install::new();
	let swap = fixture.prepare().unwrap();
	let receipt = receipt_path(&fixture.current);
	let original = fs::read(&receipt).unwrap();
	let changed = Cell::new(false);
	let result = swap.finish_with(|a, b| {
		exchange(a, b)?;
		if a == receipt && !changed.replace(true) {
			// A file was added to the old tree after the initial checks.
			fs::write(swap.staged.join("song.cdz"), "mine")?;
		}
		Ok(())
	});
	assert!(result.is_err());
	assert_eq!(fs::read(&receipt).unwrap(), original);
	assert_eq!(
		fs::read_to_string(fixture.current.join("agent-daw")).unwrap(),
		"1.0.0"
	);
	assert_eq!(
		fs::read_to_string(fixture.current.join("song.cdz")).unwrap(),
		"mine"
	);
	assert!(!swap.staged.parent().unwrap().exists());
}

#[test]
fn failed_rollback_retains_the_original() {
	let fixture = Install::new();
	let swap = fixture.prepare().unwrap();
	let backup = swap.staged.clone();
	let moved = Cell::new(false);
	let err = swap
		.finish_with(|a, b| {
			if moved.replace(true) {
				return Err(io::Error::other("filesystem error"));
			}
			exchange(a, b)
		})
		.unwrap_err();
	assert!(err.to_string().contains(backup.to_str().unwrap()));
	drop(swap);
	assert_eq!(
		fs::read_to_string(backup.join("agent-daw")).unwrap(),
		"1.0.0"
	);
}

#[test]
fn linked_desktop_and_tampered_staging_are_rejected() {
	let fixture = Install::new();
	let outside = fixture.base.path().join("mine");
	fs::write(&outside, "Exec=mine\n").unwrap();
	let asset = package(fixture.base.path(), "3.0.0", |root| {
		let path = root.join("agent-daw.desktop");
		fs::remove_file(&path).unwrap();
		symlink(&outside, path).unwrap();
	});
	assert!(stage(&fixture.current, &asset, "3.0.0", false).is_err());
	assert_eq!(fs::read_to_string(&outside).unwrap(), "Exec=mine\n");
	let swap = fixture.prepare().unwrap();
	let added = swap.staged.join("unknown");
	fs::write(&added, "mine").unwrap();
	assert!(swap.finish().is_err());
	drop(swap);
	assert_eq!(fs::read_to_string(added).unwrap(), "mine");
	fixture.script(&["--uninstall"]);
}
