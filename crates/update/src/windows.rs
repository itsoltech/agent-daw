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

fn helper(
	asset: &Path,
	zip: Option<(&Path, &str)>,
	launch: Option<(bool, &str)>,
) -> io::Result<Command> {
	// Neither PATH nor the working directory is trusted. Keep all dynamic
	// strings out of the command, including paths with PowerShell metacharacters.
	let system = system_directory()?;
	let home = system.join(r"WindowsPowerShell\v1.0");
	let mut cmd = Command::new(home.join("powershell.exe"));
	let exe = cadenza_core::paths::real_path(std::env::current_exe()?)?;
	let (dir, version) = zip.unwrap_or((Path::new(""), ""));
	let (relaunch, digest) = launch.unwrap_or_default();
	if launch.is_some() && (digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())) {
		return Err(io::Error::other("missing verified Windows update digest"));
	}
	cmd.current_dir(system)
		.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
		.stdin(Stdio::null())
		.env("PSModulePath", home.join("Modules"))
		.env("DAW_UPDATE_EXE", exe)
		.env("DAW_UPDATE_ASSET", std::path::absolute(asset)?)
		.env("DAW_UPDATE_DIR", dir)
		.env("DAW_UPDATE_VERSION", version)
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

fn preflight(asset: &Path, zip: Option<(&Path, &str)>) -> Result<(), UpdateError> {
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

fn launch(mut helper: Command) -> io::Result<()> {
	helper
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.map(drop)
}

pub(crate) fn verify_installer(file: &Path) -> Result<(), UpdateError> {
	preflight(file, None)
}

pub(crate) fn launch_installer(
	file: &Path,
	relaunch: bool,
	expected_sha256: &str,
) -> io::Result<()> {
	launch(helper(file, None, Some((relaunch, expected_sha256)))?)
}

pub(crate) fn prepare_zip(dir: &Path, asset: &Path, version: &str) -> Result<(), UpdateError> {
	preflight(asset, Some((dir, version)))
}

pub(crate) fn launch_zip(
	dir: &Path,
	asset: &Path,
	version: &str,
	relaunch: bool,
	expected_sha256: &str,
) -> io::Result<()> {
	launch(helper(
		asset,
		Some((dir, version)),
		Some((relaunch, expected_sha256)),
	)?)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paths_are_data_and_only_system_powershell_is_used() {
		let dir = Path::new(r"C:\Apps\O'Brien [$env:TEMP] & echo");
		let asset = dir.join("x.zip");
		let cmd = helper(&asset, Some((dir, "1.0.0")), None).unwrap();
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
		assert!(helper(&asset, None, Some((false, ""))).is_err());
	}

	#[test]
	fn unsigned_executables_fail_preflight() {
		let temp = tempfile::tempdir().unwrap();
		let setup = temp.path().join("unsigned.exe");
		std::fs::write(&setup, b"MZ").unwrap();
		let error = verify_installer(&setup).unwrap_err();
		assert!(error.to_string().contains("Authenticode"), "{error}");
	}
}
