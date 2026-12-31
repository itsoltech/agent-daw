//! Running the out-of-process scanner (`cadenza-plugin-scanner`).
//!
//! Loading an unknown plugin can crash, hang or corrupt the loading process,
//! so the host never does it directly: a short-lived child process loads one
//! file, writes the descriptors as JSON and exits. Crashes, non-zero exits and
//! timeouts become blocklist entries in the catalog.

use std::io::{self, PipeReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::descriptor::PluginDescriptor;
use crate::error::PluginError;

/// Environment variable overriding the scanner executable location.
pub const SCANNER_ENV: &str = "CADENZA_PLUGIN_SCANNER";
/// Default per-file scan timeout.
pub const DEFAULT_SCAN_TIMEOUT: Duration = Duration::from_secs(20);
/// File name of the scanner executable for this OS.
pub const SCANNER_FILE_NAME: &str = if cfg!(windows) {
	"cadenza-plugin-scanner.exe"
} else {
	"cadenza-plugin-scanner"
};

/// Where the scanner executable is expected: `$CADENZA_PLUGIN_SCANNER` if set,
/// else next to the running executable (also checking the parent directory,
/// which is where Cargo puts binaries relative to test executables in `deps/`).
pub fn scanner_path() -> Result<PathBuf, PluginError> {
	locate_executable(SCANNER_ENV, SCANNER_FILE_NAME).map_err(PluginError::ScannerMissing)
}

/// Finds a helper executable shipped next to the host: `$env` if set, else
/// `file_name` next to the running executable or in its parent directory.
/// The error is the path that was expected.
pub(crate) fn locate_executable(env: &str, file_name: &str) -> Result<PathBuf, PathBuf> {
	if let Some(p) = std::env::var_os(env).filter(|p| !p.is_empty()) {
		let p = PathBuf::from(p);
		return if p.is_file() { Ok(p) } else { Err(p) };
	}
	let exe = std::env::current_exe().map_err(|_| PathBuf::from(file_name))?;
	let dir = exe.parent().unwrap_or(Path::new("."));
	// Cargo also puts test binaries in <profile>/build/<package>/<hash>/out.
	let profile = dir.ancestors().nth(4).filter(|_| {
		dir.ends_with("out") && dir.ancestors().nth(3).is_some_and(|p| p.ends_with("build"))
	});
	let candidates = [
		profile.map(|d| d.join(file_name)),
		Some(dir.join(file_name)),
		dir.parent().map(|d| d.join(file_name)),
	];
	candidates
		.iter()
		.flatten()
		.find(|p| p.is_file())
		.cloned()
		.ok_or_else(|| dir.join(file_name))
}

/// Why a scan subprocess did not yield descriptors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanFailure {
	/// The scanner could not be started at all (not the plugin's fault).
	Spawn(String),
	/// The plugin crashed, failed, timed out or produced unusable output.
	Plugin(String),
}

fn unique_output_path() -> PathBuf {
	static COUNTER: AtomicU64 = AtomicU64::new(0);
	std::env::temp_dir().join(format!(
		"cadenza-scan-{}-{}.json",
		std::process::id(),
		COUNTER.fetch_add(1, Ordering::Relaxed)
	))
}

fn tail_text(bytes: &[u8], max: usize) -> String {
	let text = String::from_utf8_lossy(bytes);
	let text = text.trim();
	let start = text.len().saturating_sub(max);
	let start = (start..text.len())
		.find(|&i| text.is_char_boundary(i))
		.unwrap_or(text.len());
	text[start..].replace('\n', " | ")
}

#[cfg(unix)]
fn describe_exit(status: std::process::ExitStatus) -> String {
	use std::os::unix::process::ExitStatusExt;
	match (status.code(), status.signal()) {
		(_, Some(sig)) => format!("crashed (signal {sig})"),
		(Some(code), _) => format!("exited with code {code}"),
		_ => "exited abnormally".into(),
	}
}

#[cfg(not(unix))]
fn describe_exit(status: std::process::ExitStatus) -> String {
	match status.code() {
		// NTSTATUS crash codes (access violation etc.) have the high bit set.
		Some(code) if code < 0 => format!("crashed (exception 0x{:08X})", code as u32),
		Some(code) => format!("exited with code {code}"),
		None => "exited abnormally".into(),
	}
}

// We own the only read end. Read just the bytes already queued, without
// waiting for EOF: a plugin's helper may keep its inherited stderr for hours.
#[cfg(unix)]
fn available(pipe: &PipeReader) -> usize {
	use std::os::fd::AsRawFd;
	let mut bytes: libc::c_int = 0;
	// SAFETY: a live pipe descriptor and a writable int for FIONREAD.
	if unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut bytes) } == 0 {
		bytes.max(0) as usize
	} else {
		0
	}
}

#[cfg(windows)]
fn available(pipe: &PipeReader) -> usize {
	use std::os::windows::io::AsRawHandle;
	use std::ptr::null_mut;
	use windows_sys::Win32::System::Pipes::PeekNamedPipe;
	let mut bytes = 0;
	// SAFETY: a live pipe handle, no data buffer, and one writable DWORD.
	let ok = unsafe {
		PeekNamedPipe(
			pipe.as_raw_handle(),
			null_mut(),
			0,
			null_mut(),
			&mut bytes,
			null_mut(),
		)
	};
	if ok != 0 { bytes as usize } else { 0 }
}

#[cfg(not(any(unix, windows)))]
fn available(_: &PipeReader) -> usize {
	0
}

const STDERR_TAIL: usize = 4096;

fn drain_stderr(pipe: &mut PipeReader, tail: &mut Vec<u8>) -> bool {
	// Recheck the deadline between batches even with a continuous writer.
	let mut left = available(pipe).min(1 << 20);
	let mut buf = [0; STDERR_TAIL];
	let mut progress = false;
	while left > 0 {
		let take = left.min(buf.len());
		let Ok(n) = pipe.read(&mut buf[..take]) else {
			break;
		};
		if n == 0 {
			break;
		}
		progress = true;
		left -= n;
		tail.drain(..(tail.len() + n).saturating_sub(STDERR_TAIL));
		tail.extend_from_slice(&buf[..n]);
	}
	progress
}

fn wait_for_scanner(
	mut child: Child,
	mut pipe: PipeReader,
	timeout: Duration,
) -> io::Result<Option<(ExitStatus, Vec<u8>)>> {
	let deadline = Instant::now() + timeout;
	let mut tail = Vec::new();
	loop {
		match child.try_wait() {
			Ok(Some(status)) => {
				drain_stderr(&mut pipe, &mut tail);
				return Ok(Some((status, tail)));
			}
			Ok(None) if Instant::now() < deadline => {
				if !drain_stderr(&mut pipe, &mut tail) {
					std::thread::sleep(Duration::from_millis(2));
				}
			}
			result => {
				let _ = child.kill();
				let _ = child.wait();
				return result.map(|_| None);
			}
		}
	}
}

/// Scans one plugin file in a child process. The child writes its JSON result
/// to a temporary file (not stdout, which plugins may pollute with logging).
pub fn scan_in_subprocess(
	scanner: &Path,
	plugin: &Path,
	timeout: Duration,
) -> Result<Vec<PluginDescriptor>, ScanFailure> {
	let output = unique_output_path();
	let mut command = Command::new(scanner);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		command.creation_flags(0x08000000); // CREATE_NO_WINDOW
	}
	let (reader, writer) = io::pipe()
		.map_err(|e| ScanFailure::Spawn(format!("cannot pipe scanner diagnostics: {e}")))?;
	let child = command
		.arg(plugin)
		.arg("--output")
		.arg(&output)
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(if cfg!(any(unix, windows)) {
			writer.into()
		} else {
			Stdio::null()
		})
		.spawn()
		.map_err(|e| ScanFailure::Spawn(format!("cannot run '{}': {e}", scanner.display())))?;

	drop(command);
	let status = wait_for_scanner(child, reader, timeout);
	let result = match &status {
		Ok(Some((s, _))) if s.success() => std::fs::read(&output).ok(),
		_ => None,
	};
	let _ = std::fs::remove_file(&output);

	let Some((status, stderr)) =
		status.map_err(|e| ScanFailure::Spawn(format!("waiting for scanner failed: {e}")))?
	else {
		return Err(ScanFailure::Plugin(format!(
			"timed out after {:.0} s while loading (the plugin hung)",
			timeout.as_secs_f64()
		)));
	};
	let detail = tail_text(&stderr, 400);
	let with_detail = |msg: String| {
		if detail.is_empty() {
			msg
		} else {
			format!("{msg}: {detail}")
		}
	};
	if !status.success() {
		return Err(ScanFailure::Plugin(with_detail(describe_exit(status))));
	}
	let bytes = result
		.ok_or_else(|| ScanFailure::Plugin(with_detail("scanner produced no result".into())))?;
	serde_json::from_slice(&bytes)
		.map_err(|e| ScanFailure::Plugin(format!("scanner output was not valid JSON: {e}")))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tail_text_keeps_the_end() {
		assert_eq!(tail_text(b"abc\ndef", 3), "def");
		assert_eq!(tail_text("ééé".as_bytes(), 3), "é");
		assert_eq!(tail_text(b"  \n", 10), "");
	}

	#[cfg(any(unix, windows))]
	#[test]
	fn scanner_keeps_only_the_tail_and_does_not_wait_for_inherited_stderr() {
		use std::io::Write;
		const ROLE: &str = "AGENT_DAW_TEST_SCANNER_LOG";
		if std::env::var_os(ROLE).is_some() {
			let mut log = io::stderr().lock();
			log.write_all(&vec![b'x'; 1024 * 1024]).unwrap();
			log.write_all("final diagnostic 音\n".as_bytes()).unwrap();
			return;
		}

		let (reader, writer) = io::pipe().unwrap();
		let child = Command::new(std::env::current_exe().unwrap())
			.args([
				"--exact",
				"scanner::tests::scanner_keeps_only_the_tail_and_does_not_wait_for_inherited_stderr",
			])
			.env(ROLE, "child")
			.stdout(Stdio::null())
			.stderr(writer.try_clone().unwrap())
			.spawn()
			.unwrap();
		// Hold an extra writer like a grandchild. Release it even if a regression
		// waits for EOF, so the test fails instead of hanging the test runner.
		let (tx, rx) = std::sync::mpsc::channel();
		let waiter = std::thread::spawn(move || {
			let _ = tx.send(wait_for_scanner(child, reader, Duration::from_secs(8)));
		});
		let result = rx.recv_timeout(Duration::from_secs(10));
		drop(writer);
		waiter.join().unwrap();
		let (status, tail) = result.unwrap().unwrap().unwrap();
		assert!(status.success());
		assert_eq!(tail.len(), STDERR_TAIL);
		assert!(tail_text(&tail, 400).ends_with("final diagnostic 音"));
	}

	#[test]
	fn missing_scanner_is_a_spawn_failure() {
		let r = scan_in_subprocess(
			Path::new("/definitely/not/here/scanner"),
			Path::new("x.clap"),
			Duration::from_secs(1),
		);
		assert!(matches!(r, Err(ScanFailure::Spawn(_))));
	}
}
