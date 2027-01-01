//! Real filesystem operations with a stand-in for the verified ditto copy
//! and Launch Services. Run on APFS in macOS CI and on Linux locally.
use super::*;
use std::os::unix::fs::symlink;

fn bundle(path: &Path, version: &str) -> io::Result<()> {
	let bin = path.join("Contents/MacOS");
	fs::create_dir_all(&bin)?;
	for exe in ["agent-daw", "agent-daw-gui"] {
		let file = bin.join(exe);
		fs::write(&file, version)?;
		fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
	}
	Ok(())
}

fn version(app: &Path) -> String {
	fs::read_to_string(app.join("Contents/MacOS/agent-daw-gui")).unwrap()
}

fn personal(home: &Path) -> Swap {
	prepare_for_user(home, |path| bundle(path, "new"))
		.unwrap()
		.unwrap()
}

fn replacement(home: &Path) -> Swap {
	fs::create_dir(home.join("Applications")).unwrap();
	let mut swap = personal(home);
	bundle(&swap.current, "old").unwrap();
	swap.old = Some(Tree::read(&swap.current, true).unwrap());
	swap
}

#[test]
fn replaces_the_bundle_before_launch_and_rolls_back_a_failed_handoff() {
	for fail in [true, false] {
		let home = tempfile::tempdir().unwrap();
		let swap = replacement(home.path());
		assert!(!swap.installs_for_user());
		assert_eq!(version(&swap.current), "old");
		let result = swap.finish_and_launch(|app| {
			assert_eq!(app, swap.current);
			assert_eq!(version(app), "new");
			assert_eq!(version(&swap.staged), "old");
			if fail {
				Err(io::Error::other("Launch Services refused"))
			} else {
				Ok(())
			}
		});
		assert_eq!(result.is_err(), fail);
		assert_eq!(version(&swap.current), if fail { "old" } else { "new" });
		assert!(!swap.staged.parent().unwrap().exists());
		assert!(
			swap.finish_and_launch(|_| panic!("replayed restart"))
				.is_err()
		);
	}
}

#[test]
fn personal_install_waits_for_consent_and_leaves_the_original_alone() {
	let home = tempfile::tempdir().unwrap();
	let original = home.path().join("system").join(APP);
	bundle(&original, "old").unwrap();
	let apps = home.path().canonicalize().unwrap().join("Applications");
	let cancelled = personal(home.path());
	assert!(cancelled.installs_for_user());
	let staging = cancelled.staged.parent().unwrap().to_owned();
	drop(cancelled);
	assert!(!apps.exists() && !staging.exists());
	let install = personal(home.path());
	assert!(!apps.exists());
	install
		.finish_and_launch(|app| {
			assert_eq!(app, apps.join(APP));
			assert_eq!(version(app), "new");
			Ok(())
		})
		.unwrap();
	assert_eq!(version(&original), "old");
	assert_eq!(version(&apps.join(APP)), "new");
	assert!(!install.staged.parent().unwrap().exists());
}

#[test]
fn failed_personal_launch_removes_only_the_new_bundle() {
	let home = tempfile::tempdir().unwrap();
	let apps = home.path().join("Applications");
	fs::create_dir(&apps).unwrap();
	fs::write(apps.join("keep"), "mine").unwrap();
	let install = personal(home.path());
	assert!(
		install
			.finish_and_launch(|_| Err(io::Error::other("refused")))
			.is_err()
	);
	assert!(!apps.join(APP).exists());
	assert_eq!(fs::read_to_string(apps.join("keep")).unwrap(), "mine");
	assert_eq!(fs::read_dir(apps).unwrap().count(), 1);
}

#[test]
fn personal_install_does_not_replace_an_existing_app_receipt_or_symlink() {
	for conflict in ["bundle", "receipt", "link", "folder"] {
		let home = tempfile::tempdir().unwrap();
		let install = personal(home.path());
		let apps = home.path().join("Applications");
		let app = apps.join(APP);
		if conflict != "folder" {
			fs::create_dir(&apps).unwrap();
		}
		match conflict {
			"bundle" => bundle(&app, "other").unwrap(),
			"receipt" => fs::write(receipt_path(&app), "other").unwrap(),
			"link" => symlink("missing", &app).unwrap(),
			_ => symlink(home.path(), &apps).unwrap(),
		}
		assert!(
			prepare_for_user(home.path(), |_| panic!("unexpected copy"))
				.unwrap()
				.is_none()
		);
		assert!(
			install
				.finish_and_launch(|_| panic!("unexpected restart"))
				.is_err()
		);
		match conflict {
			"bundle" => assert_eq!(version(&app), "other"),
			"receipt" => assert_eq!(fs::read_to_string(receipt_path(&app)).unwrap(), "other"),
			"link" => assert!(app.is_symlink()),
			_ => assert!(apps.is_symlink() && !home.path().join(APP).exists()),
		}
	}
}

#[test]
fn verification_failure_and_tampering_never_launch_the_download() {
	let home = tempfile::tempdir().unwrap();
	assert!(prepare_for_user(home.path(), |_| Err(io::Error::other("invalid signature"))).is_err());
	assert_eq!(home.path().read_dir().unwrap().count(), 0);
	let swap = replacement(home.path());
	fs::write(swap.staged.join("Contents/MacOS/agent-daw"), "changed").unwrap();
	assert!(
		swap.finish_and_launch(|_| panic!("unverified restart"))
			.is_err()
	);
	assert_eq!(version(&swap.current), "old");
}

/// Exercise the real /usr/bin/open handoff without touching the user's copy
/// of Agent DAW or starting a second audio engine. The test app records the
/// exact project argument it received and exits immediately.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a logged-in macOS desktop"]
fn launch_services_starts_the_selected_app_with_the_saved_project() {
	use crate::apply::{Prepared, Replacement, finish_and_launch};
	use std::time::{Duration, Instant};

	let home = tempfile::tempdir().unwrap();
	let project = home.path().join("Próba 音 & mix.cdz");
	fs::write(&project, "untouched").unwrap();
	let swap = prepare_for_user(home.path(), |app| {
		bundle(app, "new")?;
		fs::write(
			app.join("Contents/Info.plist"),
			r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.itsoltech.agent-daw.updater-test</string>
<key>CFBundleExecutable</key><string>agent-daw-gui</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSBackgroundOnly</key><true/>
</dict></plist>"#,
		)?;
		fs::write(
			app.join("Contents/MacOS/agent-daw-gui"),
			"#!/bin/sh\n[ \"$#\" = 1 ] && printf '%s' \"$1\" > \"$1.reopened\"\n",
		)
	})
	.unwrap()
	.unwrap();
	let prepared = Prepared::Swap {
		app: swap.current.clone(),
		swap: Replacement::Directory(Box::new(swap)),
	};
	assert!(prepared.installs_for_user() && prepared.needs_quit());
	finish_and_launch(&prepared, Some(&project)).unwrap();
	let marker = project.with_extension("cdz.reopened");
	let start = Instant::now();
	while fs::read_to_string(&marker).ok().as_deref() != project.to_str() {
		assert!(
			start.elapsed() < Duration::from_secs(10),
			"missing project argument"
		);
		std::thread::sleep(Duration::from_millis(50));
	}
	assert_eq!(fs::read_to_string(project).unwrap(), "untouched");
}
