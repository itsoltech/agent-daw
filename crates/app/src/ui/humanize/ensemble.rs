use super::{AppState, Audition, Ui, profile_name, theme, tr};
use crate::state::{humanize::ensemble::ROLES, transport::PlayMode};

pub(super) fn show(ui: &mut Ui, state: &mut AppState, which: Audition) {
	let parts = state.humanize_parts(which);
	if parts.is_empty() {
		return;
	}
	let mut edit = None;
	let count = parts
		.iter()
		.filter(|p| state.humanize_role(which, p.id).is_some())
		.count();
	let help = tr(
		"Add other MIDI parts in this clip's time range. They share Amount and Seed. Linked and frozen clips are excluded.",
	);
	let title = format!("{}   {count} / {}", tr("Play together"), parts.len());
	egui::CollapsingHeader::new(
		egui::RichText::new(title)
			.color(theme::ACCENT_TEXT)
			.strong(),
	)
	.id_salt("humanize-parts")
	.default_open(parts.len() <= 4)
	.show(ui, |ui| {
		ui.label(egui::RichText::new(help).small().color(theme::TEXT_DIM));
		if state.view.transport.mode == PlayMode::Pattern {
			ui.colored_label(theme::WARNING, tr("Use Song mode to audition all parts."));
		}
		for part in parts {
			let before = state.humanize_role(which, part.id);
			let mut role = before;
			ui.horizontal(|ui| {
				egui::ComboBox::from_id_salt(("pocket-role", part.id))
					.selected_text(role.map(profile_name).unwrap_or_else(|| tr("Off")))
					.width(150.)
					.show_ui(ui, |ui| {
						ui.selectable_value(&mut role, None, tr("Off"));
						for p in ROLES {
							ui.selectable_value(&mut role, Some(p), profile_name(p));
						}
					});
				ui.add(
					egui::Label::new(egui::RichText::new(&part.label).color(if role.is_some() {
						theme::TEXT
					} else {
						theme::TEXT_DIM
					}))
					.truncate(),
				);
			});
			if before != role {
				edit = Some((part.id, role));
			}
		}
	});
	if let Some((id, role)) = edit
		&& let Err(e) = state.set_humanize_role(which, id, role)
	{
		state.notices.error(e);
	}
}
