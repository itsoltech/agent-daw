//! Windows locks running executables. Preflight synchronously while the app can
//! still report errors, then let an independent, non-elevated helper wait for
//! exit and repeat the checks against the signed manifest's original digest.

use std::ffi::OsString;
use std::io;
use std::os::windows::{ffi::OsStringExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::UpdateError;

const HELPER: &str = concat!(
	include_str!("windows/update.ps1"),
	"\ntry { Invoke-AgentUpdate } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }"
);

pub(crate) fn personal_dir() -> Result<PathBuf, UpdateError> {
	std::env::var_os("LOCALAPPDATA")
		.map(PathBuf::from)
		.filter(|dir| dir.is_absolute())
		.map(|dir| dir.join("Agent DAW Portable"))
		.ok_or_else(|| UpdateError::Install("LocalAppData is unavailable".into()))
}

pub(crate) struct Zip<'a> {
	pub dir: &'a Path,
	pub version: &'a str,
	pub personal: bool,
}

struct Handoff<'a> {
	relaunch: bool,
	reopen: Option<&'a Path>,
	digest: &'a str,
}

fn system_directory() -> io::Result<PathBuf> {
	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
	}
	let mut buf = [0; 261];
	// SAFETY: the buffer is writable for exactly the supplied number of WCHARs.
	let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
	if len == 0 {
		return Err(io::Error::last_os_error());
	}
	if len >= buf.len() {
		return Err(io::Error::other("Windows system directory is too long"));
	}
	Ok(OsString::from_wide(&buf[..len]).into())
}

fn helper(asset: &Path, zip: Option<Zip<'_>>, launch: Option<Handoff<'_>>) -> io::Result<Command> {
	// Neither PATH nor the working directory is trusted. Keep all dynamic
	// strings out of the command, including paths with PowerShell metacharacters.
	let system = system_directory()?;
	let home = system.join(r"WindowsPowerShell\v1.0");
	let mut cmd = Command::new(home.join("powershell.exe"));
	let exe = cadenza_core::paths::real_path(std::env::current_exe()?)?;
	let Zip {
		dir,
		version,
		personal,
	} = zip.unwrap_or(Zip {
		dir: Path::new(""),
		version: "",
		personal: false,
	});
	let (relaunch, digest, reopen) = if let Some(Handoff {
		relaunch,
		reopen,
		digest,
	}) = launch
	{
		if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
			return Err(io::Error::other("missing verified Windows update digest"));
		}
		if personal && !relaunch {
			return Err(io::Error::other(
				"a personal installation requires editor confirmation",
			));
		}
		let project = reopen
			.filter(|_| relaunch)
			.map(std::path::absolute)
			.transpose()?;
		(relaunch, digest, project.unwrap_or_default())
	} else {
		(false, "", PathBuf::new())
	};
	cmd.current_dir(system)
		.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
		.stdin(Stdio::null())
		.env("PSModulePath", home.join("Modules"))
		.env("DAW_UPDATE_EXE", exe)
		.env("DAW_UPDATE_ASSET", std::path::absolute(asset)?)
		.env("DAW_UPDATE_DIR", dir)
		.env("DAW_UPDATE_VERSION", version)
		.env("DAW_UPDATE_PERSONAL", if personal { "1" } else { "0" })
		.env("DAW_UPDATE_REOPEN", reopen)
		.env("DAW_UPDATE_PARENT", std::process::id().to_string())
		.env("DAW_UPDATE_SHA256", digest)
		.env("DAW_UPDATE_RELAUNCH", if relaunch { "1" } else { "0" })
		.args([
			"-NoLogo",
			"-NoProfile",
			"-NonInteractive",
			"-Command",
			HELPER,
		]);
	Ok(cmd)
}

pub(crate) fn preflight(asset: &Path, zip: Option<Zip<'_>>) -> Result<(), UpdateError> {
	let output = helper(asset, zip, None)
		.and_then(|mut cmd| cmd.output())
		.map_err(UpdateError::io(
			"starting Windows PowerShell to verify the update",
		))?;
	if !output.status.success() {
		return Err(UpdateError::Install(format!(
			"Windows update verification failed. {}",
			String::from_utf8_lossy(&output.stderr).trim()
		)));
	}
	Ok(())
}

pub(crate) fn launch(
	asset: &Path,
	zip: Option<Zip<'_>>,
	digest: &str,
	relaunch: bool,
	reopen: Option<&Path>,
) -> io::Result<()> {
	let handoff = Handoff {
		relaunch,
		reopen,
		digest,
	};
	helper(asset, zip, Some(handoff))?
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.map(drop)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paths_are_data_and_only_system_powershell_is_used() {
		let dir = Path::new(r"C:\Apps\O'Brien [$env:TEMP] & echo");
		let asset = dir.join("x.zip");
		let zip = || {
			Some(Zip {
				dir,
				version: "1.0.0",
				personal: true,
			})
		};
		let cmd = helper(&asset, zip(), None).unwrap();
		assert_eq!(
			cmd.get_program(),
			system_directory()
				.unwrap()
				.join(r"WindowsPowerShell\v1.0\powershell.exe")
		);
		assert!(
			cmd.get_args()
				.all(|arg| !arg.to_string_lossy().contains("O'Brien"))
		);
		assert!(
			cmd.get_envs()
				.any(|(k, v)| k == "DAW_UPDATE_DIR" && v == Some(dir.as_os_str()))
		);
		let project = dir.join("Próba 音 & $title.cdz");
		let handoff = |relaunch| {
			Some(Handoff {
				relaunch,
				reopen: Some(&project),
				digest: "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef",
			})
		};
		let gui = helper(&asset, zip(), handoff(true)).unwrap();
		assert!(
			gui.get_args()
				.all(|s| !s.to_string_lossy().contains("Próba"))
		);
		assert!(
			gui.get_envs()
				.any(|(k, v)| k == "DAW_UPDATE_REOPEN" && v == Some(project.as_os_str()))
		);
		assert!(
			gui.get_envs()
				.any(|(k, v)| k == "DAW_UPDATE_PERSONAL" && v == Some("1".as_ref()))
		);
		let cli = helper(&asset, None, handoff(false)).unwrap();
		for command in [&cmd, &cli] {
			assert!(
				command
					.get_envs()
					.any(|(k, v)| k == "DAW_UPDATE_REOPEN" && v == Some("".as_ref()))
			);
		}
		assert!(helper(&asset, zip(), handoff(false)).is_err());
		assert!(
			helper(
				&asset,
				None,
				Some(Handoff {
					relaunch: false,
					reopen: None,
					digest: ""
				})
			)
			.is_err()
		);
		assert!(HELPER.encode_utf16().count() < 30_000);
	}

	#[test]
	fn unsigned_executables_fail_preflight() {
		let temp = tempfile::tempdir().unwrap();
		let setup = temp.path().join("unsigned.exe");
		std::fs::write(&setup, b"MZ").unwrap();
		let error = preflight(&setup, None).unwrap_err();
		assert!(error.to_string().contains("Authenticode"), "{error}");
	}
}
