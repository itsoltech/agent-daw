//! Update check and self-update from the GitHub releases of Agent DAW, shared by the app
//! (`Help → Check for updates…`) and the CLI (`agent-daw update`). No UI and no async: the
//! callers run these blocking functions on a worker thread.
//!
//! - [`check`] reads `releases/latest` (one anonymous request, nothing else is sent).
//! - [`detect`] tells how this copy was installed ([`InstallKind`]), which decides
//!   whether it can update itself and which release asset it needs.
//! - [`install`] downloads that asset, verifies it against the release's `SHA256SUMS`
//!   and stages it. The GUI uses [`install_for_editor`] and [`finish_and_launch`]
//!   so that it can ask for confirmation before installing and restarting.

mod apply;
mod fetch;
mod install;
mod release;
mod sums;
#[cfg(unix)]
mod unix;
mod version;
#[cfg(windows)]
mod windows;

pub use apply::{Prepared, finish, finish_and_launch, install, install_for_editor, launch};
pub use fetch::{Fetcher, HttpFetcher, Progress};
pub use install::{
	Context, InstallKind, ManualReason, Os, Probe, RealProbe, detect, detect_for_editor,
};
pub use release::{Asset, Release, check};
pub use sums::{expected_hash, parse_sums, sha256_file, verify_file};
pub use version::Version;

/// The GitHub repository releases come from.
pub const REPO: &str = "itsoltech/agent-daw";
/// The latest published (non-draft, non-prerelease) release, GitHub REST API.
pub const LATEST_URL: &str = "https://api.github.com/repos/itsoltech/agent-daw/releases/latest";
/// The release list, for people who update by hand.
pub const RELEASES_URL: &str = "https://github.com/itsoltech/agent-daw/releases";
/// This build's version.
pub const CURRENT_VERSION: &str = env!("AGENT_DAW_VERSION");

/// Why a check or an update failed. The text is shown to the user as is.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
	#[error("no stable Agent DAW release is published yet")]
	NoRelease,
	#[error("the update signature is missing or invalid; nothing was installed")]
	Signature,
	#[error("could not reach GitHub ({0}); check the internet connection and try again later")]
	Network(String),
	#[error(
		"GitHub answered something unexpected ({0}); try again later or update by hand from {RELEASES_URL}"
	)]
	Parse(String),
	#[error("the release has no {0} download for this system; update by hand from {RELEASES_URL}")]
	NoAsset(String),
	#[error(
		"the download of {0} is damaged (its SHA-256 does not match SHA256SUMS); nothing was changed, try again"
	)]
	Checksum(String),
	#[error("the update was cancelled; nothing was changed")]
	Cancelled,
	#[error("{0}")]
	Install(String),
	#[error("{context}: {source}")]
	Io {
		context: String,
		#[source]
		source: std::io::Error,
	},
}

impl UpdateError {
	pub(crate) fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
		let context = context.into();
		move |source| Self::Io { context, source }
	}
}

/// Opens `url` (or a file) with the system's default handler, detached.
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
	open::that_detached(url)
}
