//! Update check and self-update (Help → Check for updates…, the status-bar chip, the
//! update window). The work is `cadenza-update` on worker threads; this holds what the UI
//! shows and the per-user preferences. Never modal, never on the audio thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadenza_update::{
	Fetcher, HttpFetcher, InstallKind, ManualReason, Prepared, Progress, Release, UpdateError,
	Version,
};
use serde::{Deserialize, Serialize};

use crate::APP_VERSION as CURRENT_VERSION;
use crate::audio::Waker;
use crate::i18n::{tr, trf};
use crate::jobs::Job;

use super::notices::Notices;

/// Automatic checks run at most this often (seconds).
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// Saved in `Prefs.updates`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePrefs {
	/// Check at startup (at most once per [`CHECK_INTERVAL_SECS`]).
	// Builds with the updater disabled still saved auto_check = true by
	// default. That value is not consent, even under agent_daw_updates.
	#[serde(rename = "daily_check_opt_in")]
	pub auto_check: bool,
	/// Unix seconds of the last check (0 = never).
	pub last_check: u64,
	/// The newest release seen that is newer than the running build (empty = none), so
	/// the chip survives restarts between checks.
	pub latest: String,
	/// A version the user chose to skip: no chip or notice for it.
	pub skipped: String,
	/// Why the update staged for the last quit could not be put in place (shown once at
	/// the next start).
	pub install_error: String,
	/// Approved target at the last shutdown. A detached installer can fail
	/// after the editor has exited and can no longer display an error.
	pub pending_version: String,
}

impl UpdatePrefs {
	/// Whether the startup check runs (a clock set back counts as due).
	pub fn check_due(&self, now: u64) -> bool {
		self.auto_check
			&& (self.last_check == 0
				|| now < self.last_check
				|| now - self.last_check >= CHECK_INTERVAL_SECS)
	}

	/// The version the status-bar chip offers, if any.
	pub fn offered(&self, current: &str) -> Option<&str> {
		let latest = Version::parse(&self.latest)?;
		(!latest.is_prerelease()
			&& latest > Version::parse(current)?
			&& self.latest != self.skipped)
			.then_some(self.latest.as_str())
	}
}

/// The user-facing advice for installs that cannot update themselves.
pub fn manual_advice(reason: ManualReason) -> &'static str {
	match reason {
		ManualReason::Development => {
			tr("This is a development build: update it with git and cargo.")
		}
		ManualReason::PackageManager => {
			tr("This copy is managed by a package manager: update it with that package manager.")
		}
		ManualReason::ReadOnly => tr(
			"The install folder cannot be written by this user: update Agent DAW the way it was installed.",
		),
		ManualReason::Unmanaged => tr(
			"This copy was not installed from a release package: download the new version from the release page.",
		),
		ManualReason::Unsupported => tr(
			"There are no release builds for this system yet: build the new version from source.",
		),
	}
}

type CheckJob = Job<Result<(Release, InstallKind), UpdateError>>;
type InstallJob = Job<Result<Prepared, UpdateError>>;

/// Headless states have no network backend. Only the desktop enables GitHub.
#[derive(Clone, Default)]
enum Source {
	#[default]
	Offline,
	GitHub,
	Custom(Arc<dyn Fetcher>),
}

impl Source {
	/// Construct and drop the blocking HTTP client on the worker.
	fn fetcher(self) -> Result<Arc<dyn Fetcher>, UpdateError> {
		match self {
			Self::Offline => Err(UpdateError::Network("offline".into())),
			Self::GitHub => Ok(Arc::new(HttpFetcher::new()?)),
			Self::Custom(fetcher) => Ok(fetcher),
		}
	}
}

#[derive(Default)]
pub struct UpdateState {
	pub prefs: UpdatePrefs,
	/// The update window is open.
	pub window: bool,
	/// The latest release from the last check.
	pub release: Option<Release>,
	/// GitHub has no published stable release yet.
	pub no_release: bool,
	/// The last check or download failure (shown in the window).
	pub error: Option<String>,
	/// A verified update waiting for the restart (or the installer run).
	pub ready: Option<Prepared>,
	check: Option<(bool, CheckJob)>,
	download: Option<(Arc<Progress>, InstallJob)>,
	kind: Option<InstallKind>,
	/// Launch `ready` once the app has quit.
	relaunch: bool,
	source: Source,
}

impl UpdateState {
	pub(crate) fn desktop() -> Self {
		Self {
			source: Source::GitHub,
			..Self::default()
		}
	}

	/// Provide a controlled release source and install layout for headless tests.
	pub fn with_fetcher(fetcher: Arc<dyn Fetcher>, kind: InstallKind) -> Self {
		Self {
			source: Source::Custom(fetcher),
			kind: Some(kind),
			..Self::default()
		}
	}

	/// Detected off the UI thread when a release is found.
	pub fn kind(&self) -> &InstallKind {
		self.kind
			.as_ref()
			.unwrap_or(&InstallKind::Manual(ManualReason::Unmanaged))
	}

	pub fn checking(&self) -> bool {
		self.check.is_some()
	}

	pub fn downloading(&self) -> Option<&Progress> {
		self.download.as_ref().map(|(p, _)| p.as_ref())
	}

	pub fn busy(&self) -> bool {
		self.check.is_some() || self.download.is_some()
	}

	/// The release offered for download: newer than this build (skipped or not).
	pub fn available(&self) -> Option<&Release> {
		self.release
			.as_ref()
			.filter(|r| r.is_newer_than(CURRENT_VERSION))
	}

	/// The startup check, when enabled and due.
	pub fn auto_check(&mut self, now: u64, waker: Option<Waker>) {
		if self.prefs.check_due(now) {
			self.start_check(false, now, waker);
		}
	}

	/// Asks GitHub for the latest release on a worker. `manual` (the menu) opens the
	/// window with the answer and reports "up to date" and failures; automatic checks
	/// stay quiet unless there is something new.
	pub fn start_check(&mut self, manual: bool, now: u64, waker: Option<Waker>) {
		if manual {
			self.window = true;
		}
		// Keep the version, notes and approval tied to the same download.
		if self.download.is_some() || self.ready.is_some() {
			return;
		}
		if let Some((m, _)) = &mut self.check {
			*m |= manual;
			return;
		}
		self.error = None;
		self.no_release = false;
		self.release = None;
		self.prefs.last_check = now;
		let source = self.source.clone();
		let kind = self.kind.clone();
		let job = Job::spawn("update-check", waker, move || {
			let release = cadenza_update::check(source.fetcher()?.as_ref())?;
			if release.draft
				|| release.prerelease
				|| release.version().is_some_and(|v| v.is_prerelease())
			{
				return Err(UpdateError::NoRelease);
			}
			let kind = kind.unwrap_or_else(|| match cadenza_update::Context::current() {
				Ok(ctx) => cadenza_update::detect(&ctx, &cadenza_update::RealProbe),
				Err(_) => InstallKind::Manual(ManualReason::Unmanaged),
			});
			Ok((release, kind))
		});
		self.check = Some((manual, job));
	}

	/// Download and verify only after an explicit request in the update window.
	pub fn start_download(&mut self, waker: Option<Waker>) {
		if self.busy() || self.ready.is_some() || !self.kind().can_download() {
			return;
		}
		let Some(release) = self.available().cloned() else {
			return;
		};
		let source = self.source.clone();
		let kind = self.kind().clone();
		self.error = None;
		let progress = Arc::new(Progress::default());
		let p = progress.clone();
		let job = Job::spawn("update-download", waker, move || {
			let work = tempfile::tempdir().map_err(|e| UpdateError::Install(e.to_string()))?;
			cadenza_update::install(&kind, &release, source.fetcher()?.as_ref(), work.path(), &p)
		});
		self.download = Some((progress, job));
	}

	pub fn cancel_download(&self) {
		if let Some((p, _)) = &self.download {
			p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		}
	}

	/// "Skip this version": no chip or notice until a newer one.
	pub fn skip(&mut self) {
		if let Some(v) = self.available().and_then(Release::version) {
			self.prefs.skipped = v.to_string();
		} else {
			self.prefs.skipped = self.prefs.latest.clone();
		}
		self.window = false;
	}

	/// The chip / menu: shows the window, checking first when nothing is known yet.
	pub fn open_window(&mut self, now: u64, waker: Option<Waker>) {
		self.window = true;
		if self.release.is_none() {
			self.start_check(true, now, waker);
		}
	}

	/// Collects finished checks and downloads (once per frame).
	pub fn poll(&mut self, notices: &mut Notices) {
		if let Some(r) = self.check.as_ref().and_then(|(_, j)| j.poll()) {
			let manual = self.check.take().is_some_and(|(m, _)| m);
			let r = r.unwrap_or_else(|| {
				Err(UpdateError::Install(tr("the worker thread stopped").into()))
			});
			match r {
				Ok((release, kind)) => {
					self.kind = Some(kind);
					self.checked(release, manual, notices);
				}
				Err(UpdateError::NoRelease) => {
					self.prefs.latest.clear();
					self.no_release = true;
				}
				Err(e) => {
					if manual {
						let e = e.to_string();
						notices.error(trf("Update check failed: {e}", &[("e", &e)]));
						self.error = Some(e);
					}
				}
			}
		}
		if let Some(r) = self.download.as_ref().and_then(|(_, j)| j.poll()) {
			let cancelled = self.downloading().is_some_and(Progress::cancelled);
			self.download = None;
			match r {
				_ if cancelled => notices.info(tr("Update cancelled")),
				Some(Ok(prepared)) => self.ready = Some(prepared),
				Some(Err(UpdateError::Cancelled)) => notices.info(tr("Update cancelled")),
				Some(Err(e)) => {
					let e = e.to_string();
					notices.error(trf("Update failed: {e}", &[("e", &e)]));
					self.error = Some(e);
				}
				None => self.error = Some(tr("the worker thread stopped").to_string()),
			}
		}
	}

	fn checked(&mut self, release: Release, manual: bool, notices: &mut Notices) {
		let newer = release
			.is_newer_than(CURRENT_VERSION)
			.then(|| release.version())
			.flatten();
		match newer {
			Some(v) => {
				let v = v.to_string();
				let first_time = self.prefs.latest != v;
				self.prefs.latest = v.clone();
				if !manual && first_time && self.prefs.skipped != v {
					notices.info(trf(
						"Agent DAW {version} is available: click “Update” in the status bar",
						&[("version", &v)],
					));
				}
			}
			None => {
				self.prefs.latest.clear();
				if manual {
					notices.info(trf(
						"Agent DAW {version} is up to date",
						&[("version", &CURRENT_VERSION)],
					));
				}
			}
		}
		self.release = Some(release);
	}

	/// The user chose to open a verified DMG for a manual installation.
	pub fn open_disk_image(&mut self, notices: &mut Notices) {
		let Some(opened @ Prepared::OpenFile { .. }) = self.ready.as_ref() else {
			return;
		};
		self.error = None;
		match cadenza_update::launch(opened, None, false) {
			Ok(()) => notices.info(tr(
				"Opened the new disk image: drag Agent DAW onto Applications to finish",
			)),
			Err(e) => {
				let e = e.to_string();
				notices.error(trf("Update failed: {e}", &[("e", &e)]));
				self.error = Some(e);
			}
		}
	}

	/// Called when the user confirmed the restart (after the unsaved-changes prompt).
	pub fn arm_relaunch(&mut self) -> bool {
		self.relaunch = self.ready.as_ref().is_some_and(Prepared::needs_quit);
		if self.relaunch
			&& let Some(v) = self.available().and_then(Release::version)
		{
			// eframe saves preferences before on_exit hands this off to the launcher.
			self.prefs.pending_version = v.to_string();
		}
		self.relaunch
	}

	pub(crate) fn disarm_relaunch(&mut self) -> bool {
		self.prefs.pending_version.clear();
		std::mem::take(&mut self.relaunch)
	}

	/// A plain quit (including after "Later") only drops the staging files.
	pub(crate) fn on_quit(&mut self, reopen: Option<PathBuf>) -> Option<PendingUpdate> {
		self.cancel_download();
		let prepared = self.ready.take()?;
		if !std::mem::take(&mut self.relaunch) {
			return None;
		}
		Some(PendingUpdate { prepared, reopen })
	}

	/// The failure of the last on-quit install, once (startup notice).
	pub fn take_install_error(&mut self) -> Option<String> {
		let pending = std::mem::take(&mut self.prefs.pending_version);
		if !self.prefs.install_error.is_empty() {
			return Some(std::mem::take(&mut self.prefs.install_error));
		}
		let target = Version::parse(&pending)?;
		(target > Version::parse(CURRENT_VERSION)?).then(|| {
			trf(
				"Agent DAW {version} is not active. Check for updates again or visit the release page.",
				&[("version", &target)],
			)
		})
	}
}

/// A verified update explicitly approved for installation and restart. The
/// launcher consumes this only after the editor and its project have closed.
pub struct PendingUpdate {
	prepared: Prepared,
	reopen: Option<PathBuf>,
}

impl PendingUpdate {
	/// A merged working copy must reopen through the session, not as a loose file.
	fn reopen_path(&self, working_copy: Option<&Path>) -> Option<&Path> {
		self.reopen.as_deref().filter(|p| Some(*p) != working_copy)
	}

	pub fn apply(self, working_copy: Option<&Path>) -> Result<(), crate::AppError> {
		let error = |e: String| crate::AppError::Update(trf("Update failed: {e}", &[("e", &e)]));
		cadenza_update::finish(&self.prepared).map_err(|e| error(e.to_string()))?;
		cadenza_update::launch(&self.prepared, self.reopen_path(working_copy), true)
			.map_err(|e| error(e.to_string()))
	}
}

/// Unix seconds now (0 if the clock is before 1970).
pub fn unix_now() -> u64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::time::{Duration, Instant};

	struct FakeFetcher {
		json: String,
		calls: AtomicUsize,
	}

	impl Fetcher for FakeFetcher {
		fn text(&self, url: &str) -> Result<String, UpdateError> {
			assert_eq!(
				url,
				"https://api.github.com/repos/itsoltech/agent-daw/releases/latest"
			);
			assert_eq!(
				std::thread::current().name(),
				Some("cadenza-job-update-check")
			);
			self.calls.fetch_add(1, Ordering::Relaxed);
			if self.json.is_empty() {
				return Err(UpdateError::NoRelease);
			}
			Ok(self.json.clone())
		}
		fn download(&self, _: &str, _: &Path, _: &Progress) -> Result<(), UpdateError> {
			Err(UpdateError::Network("offline".into()))
		}
	}

	fn release(version: &str) -> String {
		let tag = format!("agent-daw-v{version}");
		format!(
			r#"{{"tag_name":"{tag}","html_url":"https://github.com/itsoltech/agent-daw/releases/tag/{tag}","draft":false,"prerelease":false,"assets":[]}}"#
		)
	}

	fn wait(u: &mut UpdateState, notices: &mut Notices) {
		let t = Instant::now();
		while u.busy() && t.elapsed() < Duration::from_secs(5) {
			std::thread::sleep(Duration::from_millis(5));
			u.poll(notices);
		}
		assert!(!u.busy());
	}

	#[test]
	fn checks_are_opt_in_and_an_unpublished_release_is_not_an_error() {
		let fake = Arc::new(FakeFetcher {
			json: String::new(),
			calls: AtomicUsize::new(0),
		});
		let mut u = UpdateState::with_fetcher(fake.clone(), InstallKind::WindowsInstaller);
		let mut notices = Notices::default();
		u.prefs.latest = "999.0.0".into();
		u.auto_check(42, None);
		assert!(!u.busy());
		assert_eq!(u.prefs.last_check, 0);
		u.prefs.auto_check = true;
		u.auto_check(43, None);
		// A click on a cached chip joins the in-flight check.
		u.open_window(44, None);
		wait(&mut u, &mut notices);
		assert!(u.window && u.no_release && u.error.is_none());
		assert!(u.prefs.latest.is_empty() && u.available().is_none());
		assert!(notices.log().is_empty());
		assert_eq!(fake.calls.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn prefs_decide_when_to_check_and_what_to_offer() {
		let mut p = UpdatePrefs::default();
		assert!(!p.check_due(1_000));
		p.auto_check = true;
		assert!(p.check_due(1_000));
		p.last_check = 1_000;
		assert!(!p.check_due(1_000 + CHECK_INTERVAL_SECS - 1));
		assert!(p.check_due(1_000 + CHECK_INTERVAL_SECS));
		assert!(p.check_due(10), "clock set back");
		p.auto_check = false;
		assert!(!p.check_due(u64::MAX));

		assert_eq!(p.offered("0.3.2"), None);
		p.latest = "0.4.0".into();
		assert_eq!(p.offered("0.3.2"), Some("0.4.0"));
		assert_eq!(p.offered("0.4.0"), None, "already running it");
		p.skipped = "0.4.0".into();
		assert_eq!(p.offered("0.3.2"), None);
	}

	#[test]
	fn a_newer_release_is_offered_once_and_can_be_skipped() {
		let fake = Arc::new(FakeFetcher {
			json: release("999.0.0"),
			calls: AtomicUsize::new(0),
		});
		let mut u = UpdateState::with_fetcher(fake.clone(), InstallKind::WindowsInstaller);
		let mut notices = Notices::default();
		u.prefs.auto_check = true;
		u.auto_check(5, None);
		wait(&mut u, &mut notices);
		assert_eq!(u.prefs.last_check, 5);
		assert_eq!(u.prefs.offered(CURRENT_VERSION), Some("999.0.0"));
		assert!(!u.window, "automatic checks never open a window");
		assert_eq!(notices.log().len(), 1);
		// Not due again the same day; a manual check opens the window, no new notice.
		u.auto_check(6, None);
		assert!(!u.busy());
		u.start_check(true, 7, None);
		wait(&mut u, &mut notices);
		assert!(u.window && u.available().is_some());
		assert_eq!(notices.log().len(), 1);
		assert_eq!(fake.calls.load(Ordering::Relaxed), 2);
		u.skip();
		assert_eq!(u.prefs.offered(CURRENT_VERSION), None);
		assert!(!u.window);
	}

	#[test]
	fn up_to_date_and_failed_downloads_are_reported() {
		let fake = Arc::new(FakeFetcher {
			json: release(CURRENT_VERSION),
			calls: AtomicUsize::new(0),
		});
		let mut u = UpdateState::with_fetcher(fake, InstallKind::WindowsInstaller);
		u.prefs.latest = "0.0.1".into();
		let mut notices = Notices::default();
		u.start_check(true, 1, None);
		wait(&mut u, &mut notices);
		assert!(u.available().is_none() && u.prefs.latest.is_empty());
		assert!(notices.last().unwrap().text.contains("up to date"));

		let fake = Arc::new(FakeFetcher {
			json: release("999.0.0"),
			calls: AtomicUsize::new(0),
		});
		let mut u = UpdateState::with_fetcher(fake, InstallKind::WindowsInstaller);
		u.start_check(true, 1, None);
		wait(&mut u, &mut notices);
		u.start_download(None);
		wait(&mut u, &mut notices);
		assert!(u.ready.is_none());
		assert!(
			u.error
				.as_deref()
				.unwrap()
				.contains("agent-daw-999.0.0-windows-x86_64-setup.exe"),
			"{:?}",
			u.error
		);
		assert!(!u.arm_relaunch());
	}

	#[test]
	fn a_plain_quit_never_installs_or_restarts() {
		let mut u = UpdateState::default();
		let mut notices = Notices::default();
		u.release = Some(Release::parse(&release("999.0.0")).unwrap());
		let restart = || Prepared::Restart {
			app: "missing-agent-daw".into(),
		};
		u.ready = Some(restart());
		u.start_check(true, 1, None);
		u.start_download(None);
		assert!(
			u.window && !u.busy(),
			"never replace an approval in progress"
		);
		assert!(u.on_quit(None).is_none());
		assert!(u.ready.is_none());
		u.ready = Some(Prepared::OpenFile {
			file: "unused.dmg".into(),
			storage: Default::default(),
		});
		assert!(!u.arm_relaunch());
		assert!(u.on_quit(None).is_none());

		// Even a successful worker result received just after cancellation
		// must be dropped, not made available for installation.
		u.download = Some((
			Arc::new(Progress::default()),
			Job::spawn("cancelled-test", None, move || Ok(restart())),
		));
		u.cancel_download();
		wait(&mut u, &mut notices);
		assert!(u.ready.is_none());
		assert_eq!(notices.last().unwrap().text, "Update cancelled");
	}

	#[test]
	fn approved_update_is_handed_off_once_and_suppresses_only_the_working_copy() {
		let dir = tempfile::tempdir().unwrap();
		let mut u = UpdateState {
			ready: Some(Prepared::Restart {
				app: dir.path().join("missing-agent-daw"),
			}),
			..UpdateState::default()
		};
		assert!(u.arm_relaunch());
		let path = Path::new("working-copy.cdz");
		let update = u.on_quit(Some(path.to_owned())).unwrap();
		assert!(u.on_quit(None).is_none());
		assert_eq!(update.reopen_path(Some(path)), None);
		assert_eq!(
			update.reopen_path(Some(Path::new("another.cdz"))),
			Some(path)
		);
		assert_eq!(update.reopen_path(None), Some(path));
		assert!(matches!(
			update.apply(None),
			Err(crate::AppError::Update(_))
		));
	}

	#[test]
	fn an_edit_after_approval_requires_a_fresh_save_before_the_exit_handoff() {
		use crate::state::{AppState, Pending};
		let dir = tempfile::tempdir().unwrap();
		let project = dir.path().join("song.cdz");
		let mut state = AppState::headless();
		assert!(state.save_as(project.clone()));
		state.update.release = Some(Release::parse(&release("999.0.0")).unwrap());
		state.update.ready = Some(Prepared::Restart {
			app: dir.path().join("unused"),
		});
		state.request(Pending::Update);
		assert!(state.quit_confirmed);
		assert!(state.apply(cadenza_model::Command::SetTempo {
			tick: cadenza_core::Tick::ZERO,
			bpm: 117.0,
		}));
		let (tx, rx) = std::sync::mpsc::channel();
		let mut app = crate::CadenzaApp::with_state(state);
		app.update_on_exit = Some(tx);
		egui::Context::default()
			.run_ui(Default::default(), |ui| app.logic(ui.ctx()))
			.textures_delta
			.clear();
		assert_eq!(app.state.confirm, Some(Pending::Update));
		assert!(!app.state.quit_confirmed);
		assert!(app.state.prefs().updates.pending_version.is_empty());
		app.state.save_then(Pending::Update);
		assert!(app.state.quit_confirmed && !app.state.dirty);
		assert_eq!(
			cadenza_model::Project::load_json(&project)
				.unwrap()
				.tempo
				.bpm_at(cadenza_core::Tick::ZERO),
			117.0
		);
		let prefs = app.state.prefs();
		assert_eq!(prefs.updates.pending_version, "999.0.0");
		assert!(rx.try_recv().is_err());
		eframe::App::on_exit(&mut app);
		let pending = rx.try_recv().unwrap();
		assert_eq!(pending.reopen_path(None), Some(project.as_path()));

		// If a detached installation never finished, show this only once.
		let mut next = UpdateState {
			prefs: prefs.updates,
			..UpdateState::default()
		};
		assert!(next.take_install_error().unwrap().contains("999.0.0"));
		assert!(next.take_install_error().is_none());
		next.prefs.pending_version = CURRENT_VERSION.into();
		assert!(next.take_install_error().is_none());
	}
}
