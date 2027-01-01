//! Finder and the Dock don't inherit the user's interactive shell PATH.
//! Resolve the launcher and its interpreter without running shell startup files.

use std::env;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const USER_BINS: &[&str] = &[
	".local/bin",
	".bun/bin",
	".volta/bin",
	"Library/pnpm",
	".npm-global/bin",
	".yarn/bin",
	".local/share/mise/shims",
	".asdf/shims",
	"Library/Application Support/fnm/aliases/default/bin",
	".local/share/fnm/aliases/default/bin",
];

pub(super) fn command(path: &OsStr, home: Option<&Path>) -> Result<Command, &'static str> {
	let mut fallback = Vec::new();
	if let Some(home) = home.filter(|dir| dir.is_absolute()) {
		fallback.extend(USER_BINS.iter().map(|dir| home.join(dir)));
	}
	fallback.extend([
		PathBuf::from("/opt/homebrew/bin"),
		PathBuf::from("/usr/local/bin"),
	]);
	resolve(path, &fallback)
}

fn executable(path: &Path) -> bool {
	// Follow symlinks for validation, but invoke the public launcher so shims
	// see their original name and updates can replace the selected version.
	path.metadata()
		.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn resolve(path: &OsStr, fallback: &[PathBuf]) -> Result<Command, &'static str> {
	let mut dirs: Vec<_> = env::split_paths(path)
		.filter(|dir| dir.is_absolute())
		.collect();
	let bin = dirs
		.iter()
		.chain(fallback)
		.find(|dir| executable(&dir.join("codex")))
		.ok_or("Codex CLI not found. Check `command -v codex` in Terminal or install Codex CLI.")?;
	let mut command = Command::new(bin.join("codex"));
	if !dirs.contains(bin) {
		dirs.push(bin.clone());
	}
	// A Bun or npm launcher can use #!/usr/bin/env node with Node installed
	// elsewhere. Keep existing PATH precedence and only extend the child.
	if !dirs.iter().any(|dir| executable(&dir.join("node")))
		&& let Some(node) = fallback.iter().find(|dir| executable(&dir.join("node")))
	{
		dirs.push(node.clone());
	}
	command.env(
		"PATH",
		env::join_paths(dirs).map_err(|_| "Invalid Codex CLI search path.")?,
	);
	Ok(command)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;
	use std::os::unix::fs::symlink;

	fn install(path: &Path, script: &str) {
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, script).unwrap();
		fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
	}

	#[test]
	fn bun_launcher_can_use_node_from_a_different_directory() {
		let tmp = tempfile::tempdir().unwrap();
		let home = tmp.path().join("Home With Spaces");
		let script = home.join(".bun/install/global/codex.js");
		install(&script, "#!/usr/bin/env node\n");
		let bin = home.join(".bun/bin");
		fs::create_dir_all(&bin).unwrap();
		symlink(&script, bin.join("codex")).unwrap();
		install(
			&home.join(".local/bin/node"),
			"#!/bin/sh\nprintf '%s' \"$2\"\n",
		);
		let mut cmd = command(OsStr::new(":.:"), Some(&home)).unwrap();
		assert_eq!(cmd.get_program(), bin.join("codex"));
		let output = cmd
			.current_dir(tmp.path())
			.arg("app-server")
			.output()
			.unwrap();
		assert!(output.status.success());
		assert_eq!(output.stdout, b"app-server");
	}

	#[test]
	fn inherited_paths_win_and_relative_entries_are_removed() {
		let tmp = tempfile::tempdir().unwrap();
		let bin = tmp.path().join("custom");
		for dir in [&bin, &tmp.path().join(".local/bin")] {
			install(&dir.join("codex"), "#!/bin/sh\n");
			install(&dir.join("node"), "#!/bin/sh\n");
		}
		let path =
			env::join_paths([Path::new("."), Path::new(""), Path::new("bin"), &bin]).unwrap();
		let cmd = command(&path, Some(tmp.path())).unwrap();
		assert_eq!(cmd.get_program(), bin.join("codex"));
		assert_eq!(
			cmd.get_envs().next(),
			Some((OsStr::new("PATH"), Some(bin.as_os_str())))
		);
	}

	#[test]
	fn skip_broken_symlinks_directories_and_non_executables() {
		let tmp = tempfile::tempdir().unwrap();
		let dirs = ["broken", "folder", "data", "valid"].map(|name| tmp.path().join(name));
		for dir in &dirs {
			fs::create_dir(dir).unwrap();
		}
		symlink("missing", dirs[0].join("codex")).unwrap();
		fs::create_dir(dirs[1].join("codex")).unwrap();
		fs::write(dirs[2].join("codex"), "").unwrap();
		let empty = OsStr::new("");
		assert!(
			resolve(empty, &dirs)
				.unwrap_err()
				.contains("Codex CLI not found")
		);
		install(&dirs[3].join("codex"), "#!/bin/sh\n");
		let cmd = resolve(empty, &dirs).unwrap();
		assert_eq!(cmd.get_program(), dirs[3].join("codex"));
	}
}
