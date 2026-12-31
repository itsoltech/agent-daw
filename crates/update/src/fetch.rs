//! HTTP behind a trait, so tests run without the network.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use reqwest::{StatusCode, Url};

use crate::release::asset_parts;
use crate::{CURRENT_VERSION, LATEST_URL, UpdateError, Version};

const MAX_DOWNLOAD: u64 = 1024 * 1024 * 1024;

/// Shared between a download worker and the UI: bytes so far, total (0 = unknown) and a
/// cancel request.
#[derive(Debug, Default)]
pub struct Progress {
	pub done: AtomicU64,
	pub total: AtomicU64,
	pub cancel: AtomicBool,
}

impl Progress {
	pub fn cancelled(&self) -> bool {
		self.cancel.load(Ordering::Relaxed)
	}

	/// 0..1, or `None` while the size is unknown.
	pub fn fraction(&self) -> Option<f32> {
		let total = self.total.load(Ordering::Relaxed);
		(total > 0)
			.then(|| (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0) as f32)
	}
}

pub trait Fetcher: Send + Sync {
	/// A small text document (the release JSON, `SHA256SUMS` or its signature).
	fn text(&self, url: &str) -> Result<String, UpdateError>;
	/// Streams `url` into `dest`, updating `progress`; stops with
	/// [`UpdateError::Cancelled`] (and no file left) when asked to.
	fn download(&self, url: &str, dest: &Path, progress: &Progress) -> Result<(), UpdateError>;
}

/// Anonymous HTTPS restricted to the Agent DAW release endpoint and its assets.
pub struct HttpFetcher {
	client: reqwest::blocking::Client,
}

impl HttpFetcher {
	pub fn new() -> Result<Self, UpdateError> {
		let client = reqwest::blocking::Client::builder()
			.user_agent(format!("agent-daw/{CURRENT_VERSION}"))
			.https_only(true)
			.referer(false)
			.redirect(reqwest::redirect::Policy::custom(|attempt| {
				if allow_redirect(attempt.previous(), attempt.url()) {
					attempt.follow()
				} else {
					attempt.error("unexpected update redirect")
				}
			}))
			.connect_timeout(Duration::from_secs(15))
			.build()
			.map_err(network)?;
		Ok(Self { client })
	}
}

fn network(e: reqwest::Error) -> UpdateError {
	UpdateError::Network(e.without_url().to_string())
}

fn stable_asset(url: &str) -> Option<&str> {
	let (tag, name) = asset_parts(url)?;
	let version = Version::from_release_tag(tag)?;
	(!version.is_prerelease()).then_some(name)
}

// GitHub redirects asset requests to short-lived signed URLs. Never redirect
// the metadata API or accept a CDN URL as a caller-supplied starting point.
fn allow_redirect(previous: &[Url], target: &Url) -> bool {
	previous.len() <= 3
		&& previous
			.first()
			.is_some_and(|url| stable_asset(url.as_str()).is_some())
		&& target.scheme() == "https"
		&& target.username().is_empty()
		&& target.password().is_none()
		&& target.port().is_none()
		&& target.fragment().is_none()
		&& matches!(
			target.host_str(),
			Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
		)
}

fn check_status(url: &str, status: StatusCode) -> Result<(), UpdateError> {
	match status {
		StatusCode::OK => Ok(()),
		StatusCode::NOT_FOUND if url == LATEST_URL => Err(UpdateError::NoRelease),
		_ => Err(UpdateError::Network(format!("HTTP {status}"))),
	}
}

fn check_size(size: u64, limit: u64) -> Result<(), UpdateError> {
	if size > limit {
		return Err(UpdateError::Network(
			"update response exceeds size limit".into(),
		));
	}
	Ok(())
}

fn read_text(reader: impl Read, limit: u64) -> Result<String, UpdateError> {
	let mut bytes = Vec::new();
	reader
		.take(limit + 1)
		.read_to_end(&mut bytes)
		.map_err(|e| UpdateError::Network(e.to_string()))?;
	check_size(bytes.len() as u64, limit)?;
	// Preserve the exact bytes covered by the checksum file's signature.
	String::from_utf8(bytes).map_err(|_| UpdateError::Parse("invalid UTF-8".into()))
}

impl Fetcher for HttpFetcher {
	fn text(&self, url: &str) -> Result<String, UpdateError> {
		let limit = match url {
			LATEST_URL => 1024 * 1024,
			_ => match stable_asset(url) {
				Some("SHA256SUMS") => 64 * 1024,
				Some("SHA256SUMS.sig") => 1024,
				_ => return Err(UpdateError::Parse("unexpected update URL".into())),
			},
		};
		let mut request = self.client.get(url).timeout(Duration::from_secs(20));
		if url == LATEST_URL {
			request = request.header("Accept", "application/vnd.github+json");
		}
		let response = request.send().map_err(network)?;
		check_status(url, response.status())?;
		check_size(response.content_length().unwrap_or(0), limit)?;
		read_text(response, limit)
	}

	fn download(&self, url: &str, dest: &Path, progress: &Progress) -> Result<(), UpdateError> {
		if stable_asset(url).is_none() {
			return Err(UpdateError::Parse("unexpected download URL".into()));
		}
		if progress.cancelled() {
			return Err(UpdateError::Cancelled);
		}
		let response = self.client.get(url).send().map_err(network)?;
		check_status(url, response.status())?;
		let length = response.content_length();
		save_download(response, length, dest, progress, MAX_DOWNLOAD)
	}
}

fn save_download(
	mut reader: impl Read,
	length: Option<u64>,
	dest: &Path,
	progress: &Progress,
	limit: u64,
) -> Result<(), UpdateError> {
	check_size(length.unwrap_or(0), limit)?;
	progress.total.store(length.unwrap_or(0), Ordering::Relaxed);
	progress.done.store(0, Ordering::Relaxed);
	// Cleanup is only armed once we own the new file. A collision, including
	// with a symlink, must never truncate or unlink the existing destination.
	let mut file = std::fs::File::create_new(dest)
		.map_err(UpdateError::io(format!("creating {}", dest.display())))?;
	let result = (|| {
		let mut buf = vec![0u8; 1 << 16];
		let mut done = 0;
		loop {
			if progress.cancelled() {
				return Err(UpdateError::Cancelled);
			}
			let n = reader
				.read(&mut buf)
				.map_err(|e| UpdateError::Network(e.to_string()))?;
			if n == 0 {
				break;
			}
			done += n as u64;
			check_size(done, length.unwrap_or(limit))?;
			file.write_all(&buf[..n])
				.map_err(UpdateError::io(format!("writing {}", dest.display())))?;
			progress.done.store(done, Ordering::Relaxed);
		}
		if progress.cancelled() {
			return Err(UpdateError::Cancelled);
		}
		if length.is_some_and(|expected| expected != done) {
			return Err(UpdateError::Network("incomplete download".into()));
		}
		file.sync_all()
			.map_err(UpdateError::io(format!("writing {}", dest.display())))
	})();
	drop(file);
	if result.is_err() {
		let _ = std::fs::remove_file(dest);
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	const SUMS: &str =
		"https://github.com/itsoltech/agent-daw/releases/download/agent-daw-v1.2.3/SHA256SUMS";

	#[test]
	fn only_canonical_stable_downloads_can_start_an_asset_request() {
		assert_eq!(stable_asset(SUMS), Some("SHA256SUMS"));
		assert_eq!(stable_asset(&format!("{SUMS}.sig")), Some("SHA256SUMS.sig"));
		for url in [
			LATEST_URL.to_owned(),
			SUMS.replace("https:", "http:"),
			SUMS.replace("github.com", "localhost"),
			SUMS.replace("github.com", "release-assets.githubusercontent.com"),
			SUMS.replace("itsoltech", "other"),
			SUMS.replace("agent-daw-v1.2.3", "v1.2.3"),
			SUMS.replace("1.2.3", "1.2.3-rc.1"),
			SUMS.replace("1.2.3", "1.2.3/../1.2.3"),
			format!("{SUMS}?x"),
		] {
			assert!(stable_asset(&url).is_none(), "{url}");
		}
	}

	#[test]
	fn only_assets_can_redirect_to_githubs_https_file_hosts() {
		let asset = Url::parse(SUMS).unwrap();
		let previous = std::slice::from_ref(&asset);
		let target =
			Url::parse("https://release-assets.githubusercontent.com/file?sig=abc").unwrap();
		assert!(allow_redirect(previous, &target));
		assert!(allow_redirect(
			previous,
			&Url::parse("https://objects.githubusercontent.com/file").unwrap()
		));
		assert!(!allow_redirect(&[Url::parse(LATEST_URL).unwrap()], &target));
		assert!(!allow_redirect(
			&[
				asset.clone(),
				target.clone(),
				target.clone(),
				target.clone()
			],
			&target
		));
		for url in [
			"http://release-assets.githubusercontent.com/file",
			"https://release-assets.githubusercontent.com.evil.example/file",
			"https://release-assets.githubusercontent.com:8080/file",
			"https://user@objects.githubusercontent.com/file",
			"https://objects.githubusercontent.com@localhost/file",
			"https://127.0.0.1/",
			"https://[::1]/",
			"https://github.com/other/project",
			"https://raw.githubusercontent.com/file",
			"file:///tmp/file",
		] {
			assert!(
				!allow_redirect(previous, &Url::parse(url).unwrap()),
				"{url}"
			);
		}
	}

	#[test]
	fn only_a_missing_latest_release_counts_as_no_release() {
		assert!(matches!(
			check_status(LATEST_URL, StatusCode::NOT_FOUND),
			Err(UpdateError::NoRelease)
		));
		assert!(matches!(
			check_status(SUMS, StatusCode::NOT_FOUND),
			Err(UpdateError::Network(_))
		));
		assert!(check_status(LATEST_URL, StatusCode::FORBIDDEN).is_err());
		assert!(check_status(SUMS, StatusCode::PARTIAL_CONTENT).is_err());
		assert!(check_status(SUMS, StatusCode::OK).is_ok());
	}

	#[test]
	fn small_documents_are_bounded_and_exact() {
		let bytes = b"sum  file\r\n";
		assert_eq!(
			read_text(&bytes[..], bytes.len() as u64)
				.unwrap()
				.as_bytes(),
			bytes
		);
		assert!(read_text(&bytes[..], 3).is_err());
		assert!(read_text(&[0xff][..], 1).is_err());
	}

	#[test]
	fn download_progress_and_no_clobber() {
		let dir = tempfile::tempdir().unwrap();
		let dest = dir.path().join("package");
		let progress = Progress::default();
		save_download(&b"new"[..], Some(3), &dest, &progress, 3).unwrap();
		assert_eq!(progress.done.load(Ordering::Relaxed), 3);
		assert_eq!(progress.fraction(), Some(1.0));
		assert!(save_download(&b"bad"[..], None, &dest, &progress, 3).is_err());
		assert_eq!(fs::read(dest).unwrap(), b"new");
	}

	#[cfg(unix)]
	#[test]
	fn download_never_follows_or_unlinks_a_symlink() {
		let dir = tempfile::tempdir().unwrap();
		let dest = dir.path().join("package");
		let target = dir.path().join("other");
		std::os::unix::fs::symlink(&target, &dest).unwrap();
		assert!(save_download(&b"bad"[..], None, &dest, &Progress::default(), 3).is_err());
		assert!(dest.is_symlink());
		assert!(!target.exists());
	}

	#[test]
	fn removes_cancelled_oversized_and_incomplete_downloads() {
		let dir = tempfile::tempdir().unwrap();
		let dest = dir.path().join("package");
		let progress = Progress::default();
		for length in [Some(5), None, Some(2)] {
			assert!(save_download(&b"abcd"[..], length, &dest, &progress, 3).is_err());
			assert!(!dest.exists());
		}
		assert!(save_download(&b"ab"[..], Some(3), &dest, &progress, 3).is_err());
		assert!(!dest.exists());
		progress.cancel.store(true, Ordering::Relaxed);
		assert!(matches!(
			save_download(&b"ab"[..], None, &dest, &progress, 3),
			Err(UpdateError::Cancelled)
		));
		assert!(!dest.exists());
	}
}
