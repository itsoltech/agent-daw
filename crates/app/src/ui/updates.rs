//! The status-bar update chip and the update window (`state::update`).

use cadenza_update::{InstallKind, Prepared};
use egui::{Id, RichText, Ui, vec2};

use crate::APP_VERSION as CURRENT_VERSION;
use crate::i18n::{tr, trf};
use crate::state::{AppState, Pending};
use crate::theme;

/// Also reachable without first starting a network request.
pub fn preference(ui: &mut Ui, state: &mut AppState) {
	ui.checkbox(
		&mut state.update.prefs.auto_check,
		tr("Check GitHub for updates at startup (once a day)"),
	);
}

/// Shown only when there is something to do: an offered version, a download running or
/// an update waiting for the restart.
pub fn chip(ui: &mut Ui, state: &mut AppState) -> bool {
	let text = if let Some(ready) = state.update.ready.as_ref() {
		if ready.needs_quit() {
			tr("Restart to update").to_string()
		} else {
			tr("Open disk image").to_string()
		}
	} else if let Some(p) = state.update.downloading() {
		let pct = p.fraction().map_or(0.0, |f| f * 100.0);
		trf(
			"Updating… {percent}%",
			&[("percent", &crate::i18n::decimal(format!("{pct:.0}")))],
		)
	} else if let Some(v) = state.update.prefs.offered(CURRENT_VERSION) {
		trf("Update {version}", &[("version", &v)])
	} else {
		return false;
	};
	let r = ui
		.add(
			egui::Button::new(
				RichText::new(format!("⬆ {text}"))
					.font(theme::small())
					.color(theme::ACCENT_TEXT),
			)
			.fill(theme::ACCENT_DIM)
			.small(),
		)
		.on_hover_text(tr("A new version of Agent DAW is available"));
	if r.clicked() {
		state.open_update_window();
	}
	ui.add_space(6.0);
	true
}

pub fn window(ctx: &egui::Context, state: &mut AppState) {
	if !state.update.window {
		return;
	}
	let mut open = true;
	let mut close = false;
	egui::Window::new(tr("Update Agent DAW"))
		.id(Id::new("update-window"))
		.open(&mut open)
		.frame(theme::dialog_frame())
		.default_width(460.0)
		.default_pos(ctx.content_rect().center() - vec2(230.0, 180.0))
		.resizable(false)
		.collapsible(false)
		.show(ctx, |ui| {
			// Only the notes and error details scroll, keeping the consent
			// controls visible at the minimum desktop window size.
			ui.set_width(426.0);
			close = body(ui, state);
			ui.add_space(4.0);
			ui.separator();
			preference(ui, state);
		});
	if !open || close {
		state.update.window = false;
	}
}

fn error_details(ui: &mut Ui, error: &str) {
	egui::ScrollArea::vertical()
		.id_salt("update-error")
		.max_height(80.0)
		.show(ui, |ui| {
			ui.label(RichText::new(error).color(theme::ERROR));
		});
}

/// A separate copy needs explicit approval for its destination at restart.
fn install_prompt(destination: Option<&str>, ordinary_message: &str) -> (String, &'static str) {
	if let Some(path) = destination {
		(
			trf(
				"Install Agent DAW at {path} and restart with the new copy? The original stays in place.",
				&[("path", &path)],
			),
			tr("Install for me and restart"),
		)
	} else {
		(ordinary_message.to_owned(), tr("Install and restart"))
	}
}

/// Returns true when the window should close.
fn body(ui: &mut Ui, state: &mut AppState) -> bool {
	if state.update.checking() {
		ui.horizontal(|ui| {
			ui.spinner();
			ui.label(tr("Checking for updates…"));
		});
		return false;
	}
	let Some(release) = state.update.available() else {
		if let Some(e) = &state.update.error {
			error_details(ui, e);
		} else if state.update.no_release {
			ui.label(tr("No stable release of Agent DAW has been published yet."));
		} else if state.update.release.is_some() {
			ui.label(trf(
				"Agent DAW {version} is up to date",
				&[("version", &CURRENT_VERSION)],
			));
		}
		ui.add_space(8.0);
		if ui.link(tr("Release notes on GitHub")).clicked() {
			open_url(state, crate::RELEASES_URL);
		}
		return ui.button(tr("Close")).clicked();
	};
	let latest = release.version().map(|v| v.to_string()).unwrap_or_default();
	// Only ever hand an Agent DAW GitHub URL to the OS, even for custom sources.
	let page = format!("{}/tag/{}", crate::RELEASES_URL, release.tag);
	ui.label(
		RichText::new(trf(
			"Agent DAW {latest} is available (you have {current}).",
			&[("latest", &latest), ("current", &CURRENT_VERSION)],
		))
		.strong(),
	);
	ui.add_space(6.0);
	let (notes, _) = release.notes_excerpt(2000);
	if !notes.is_empty() {
		let reserved = if state.update.error.is_some() {
			480.0
		} else {
			390.0
		};
		let height = (ui.ctx().content_rect().height() - reserved).clamp(72.0, 192.0);
		egui::Frame::new()
			.fill(theme::BG_DEEP)
			.corner_radius(4)
			.inner_margin(8)
			.show(ui, |ui| {
				egui::ScrollArea::vertical()
					.max_height(height)
					.show(ui, |ui| {
						ui.set_width(ui.available_width());
						ui.label(RichText::new(notes).color(theme::TEXT_DIM));
					});
			});
	}
	if ui.link(tr("Release notes on GitHub")).clicked() {
		open_url(state, &page);
	}
	ui.add_space(8.0);
	if let Some(e) = &state.update.error {
		error_details(ui, e);
		ui.add_space(6.0);
	}
	let mut close = false;
	if let Some(ready) = state.update.ready.as_ref() {
		let restart = ready.needs_quit();
		let (text, button) = match ready {
			Prepared::RunInstaller { .. } | Prepared::WindowsZip { .. } => install_prompt(
				ready.personal_destination(),
				tr(
					"The installer is ready. Agent DAW closes while it upgrades and starts again afterwards.",
				),
			),
			Prepared::Swap { .. } => install_prompt(
				ready.personal_destination(),
				tr("The update is verified. Install it now to restart Agent DAW."),
			),
			Prepared::Restart { .. } => (
				tr("The update is installed. Restart Agent DAW to use it.").to_owned(),
				tr("Restart now"),
			),
			Prepared::OpenFile { .. } => (
				tr("Open the verified disk image and drag Agent DAW to Applications.").to_owned(),
				tr("Open disk image"),
			),
		};
		ui.label(text);
		ui.add_space(8.0);
		let blocked = restart && state.update_blocked();
		if blocked {
			ui.label(tr(
				"Finish recording and other active tasks before updating.",
			));
		}
		ui.horizontal_wrapped(|ui| {
			if ui
				.add_enabled_ui(!blocked, |ui| theme::primary_button(ui, button))
				.inner
				.clicked()
			{
				if restart {
					state.request(Pending::Update);
					close = state.quit_confirmed || state.confirm == Some(Pending::Update);
				} else {
					state.update.open_disk_image(&mut state.notices);
					close = state.update.error.is_none();
				}
			}
			if ui.button(tr("Later")).clicked() {
				close = true;
			}
		});
		return close;
	}
	if let Some(p) = state.update.downloading() {
		let bar = match p.fraction() {
			Some(f) => egui::ProgressBar::new(f).show_percentage(),
			None => egui::ProgressBar::new(0.0).animate(true),
		};
		ui.add(bar.desired_width(ui.available_width()));
		ui.add_space(6.0);
		if ui.button(tr("Cancel")).clicked() {
			state.update.cancel_download();
		}
		return false;
	}
	let kind = state.update.kind();
	let asset = kind.asset_name(&latest).filter(|name| {
		state.update.release.as_ref().is_some_and(|r| {
			[name.as_str(), "SHA256SUMS", "SHA256SUMS.sig"]
				.iter()
				.all(|n| r.asset(n).is_some())
		})
	});
	if let InstallKind::Manual(reason) = kind {
		ui.label(crate::state::update::manual_advice(*reason));
	} else if let Some(name) = &asset {
		ui.label(RichText::new(name).strong());
		ui.label(tr("Agent DAW will download this file from GitHub and verify it against the signed SHA-256 checksums. You choose when to install it."));
	} else {
		ui.label(tr(
			"A signed download for this system is unavailable. Check the release page for details.",
		));
	}
	ui.add_space(8.0);
	ui.horizontal_wrapped(|ui| {
		if asset.is_some() {
			if theme::primary_button(ui, tr("Download update")).clicked() {
				state.download_update();
			}
		} else if theme::primary_button(ui, tr("Open the download page")).clicked() {
			open_url(state, &page);
		}
		if ui.button(tr("Later")).clicked() {
			close = true;
		}
		if ui.button(tr("Skip this version")).clicked() {
			state.update.skip();
			close = true;
		}
	});
	close
}

pub(crate) fn open_url(state: &mut AppState, url: &str) {
	if let Err(e) = cadenza_update::open_in_browser(url) {
		state.notices.error(trf(
			"Could not open the browser: {e}",
			&[("e", &e.to_string())],
		));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::i18n::{Language, set_thread};

	#[test]
	fn only_a_per_user_install_names_the_destination_and_requests_separate_consent() {
		for lang in Language::ALL {
			set_thread(Some(lang));
			let swap = tr("The update is verified. Install it now to restart Agent DAW.");
			let installer = tr(
				"The installer is ready. Agent DAW closes while it upgrades and starts again afterwards.",
			);
			for (path, ordinary) in [
				("~/Applications/Agent DAW.app", swap),
				("~/Applications/Agent DAW.AppImage", swap),
				(r"%LOCALAPPDATA%\Agent DAW Portable", installer),
			] {
				let (message, button) = install_prompt(Some(path), ordinary);
				assert_eq!(message.matches(path).count(), 1, "{lang:?} {path}");
				assert!(!message.contains("{path}"), "{lang:?}");
				assert_eq!(button, tr("Install for me and restart"));

				let (ordinary_message, ordinary_button) = install_prompt(None, ordinary);
				assert_eq!(ordinary_message, ordinary);
				assert!(!ordinary_message.contains(path), "{lang:?}");
				assert_eq!(ordinary_button, tr("Install and restart"));
				assert_ne!(button, ordinary_button, "{lang:?}");
			}
		}
		set_thread(None);
	}
}
