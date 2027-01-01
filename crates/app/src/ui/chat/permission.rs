//! Consent to send a **new** excerpt or to save one built-in device locally.
//! The Codex conversation keeps its context, including audio already sent.
use crate::{
	i18n::{tr, tr_str},
	state::ai::AiChat,
	theme,
};
use cadenza_agent::listen::{AudioAccess, AudioPermission, AudioRequest};
use cadenza_agent::session::PresetRequest;
use egui::{Context, Frame, Id, Margin, RichText, Stroke, Ui};

pub(super) fn settings(ui: &mut Ui, mode: &mut AudioPermission, access: &AudioAccess) {
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing.x = 8.;
		ui.label(tr("Audio sharing"));
		for (value, label) in [
			(AudioPermission::Ask, tr("Ask")),
			(AudioPermission::AllowAll, tr("Allow all")),
			(AudioPermission::Block, tr("Block")),
		] {
			if ui.selectable_value(mode, value, label).changed() {
				access.set_mode(value);
			}
		}
	});
	ui.add_space(4.);
	for notice in [
		tr(
			"The Codex model provider can receive up to 15 seconds of project or reference audio per excerpt. A/B comparisons use two excerpts.",
		),
		history_warning(),
		allow_warning(),
	] {
		super::hint_paragraph(ui, notice);
	}
}

fn history_warning() -> &'static str {
	tr(
		"Audio may be sent again with later messages in this conversation. Changing permissions only affects new excerpts.",
	)
}

fn allow_warning() -> &'static str {
	tr("Allow all applies to audio requests in all projects until changed in AI settings.")
}

// Only translate the source kind. A project name such as "Bass" or "Loop"
// must stay exactly as the user entered it, even when it matches a UI key.
fn source_label(source: &str) -> String {
	match source {
		"Master" => tr("Master").into(),
		"Loop" => format!("{} · {}", tr("Master"), tr("Loop")),
		"A · Before" => format!("A · {} · {}", tr("Master"), tr("Before")),
		"B · After" => format!("B · {} · {}", tr("Master"), tr("After")),
		_ => match source.split_once(" · ") {
			Some((kind @ ("Track" | "Clip" | "Bus" | "Reference"), name)) => {
				format!("{} · {name}", tr_str(kind))
			}
			Some(("Selection", n)) => format!("{} · {n}", tr("Selected clips")),
			_ => source.into(),
		},
	}
}

pub(in crate::ui) fn show(ctx: &Context, ai: &mut AiChat) {
	if !ai.busy() {
		return;
	}
	// Keep the gate reachable even if the drawer is closed or the mixer is showing.
	ctx.request_repaint_after(std::time::Duration::from_millis(150));
	if let Some(request) = ai.preset_access.pending() {
		if let Some(allow) = preset_dialog(ctx, &request) {
			ai.preset_access.answer(request.id, allow);
		}
		return;
	}
	let Some(request) = ai.listening.pending() else {
		return;
	};
	if let Some(decision) = dialog(ctx, &request) {
		match decision {
			Choice::Stop => ai.stop(),
			Choice::AllowAll => {
				if ai.listening.allow_all(request.id) {
					ai.settings.audio_permission = AudioPermission::AllowAll;
				}
			}
			Choice::Once | Choice::Deny => {
				ai.listening
					.answer(request.id, matches!(decision, Choice::Once));
			}
		}
	}
}

fn preset_dialog(ctx: &Context, request: &PresetRequest) -> Option<bool> {
	let mut decision = None;
	let device =
		cadenza_dsp::device_info(&request.device).map_or(request.device.as_str(), |d| d.name);
	let modal = egui::Modal::new(Id::new(("save-preset", request.id))).show(ctx, |ui| {
		ui.set_width((ctx.content_rect().width() - 64.).clamp(240., 400.));
		ui.spacing_mut().item_spacing.y = 8.;
		ui.heading(tr("Save preset"));
		ui.label(tr("Save these settings as a user preset"));
		egui::ScrollArea::vertical()
			.max_height((ctx.content_rect().height() - 200.).clamp(72., 240.))
			.show(ui, |ui| {
				for (label, value) in [
					(tr("Preset"), request.name.as_str()),
					(tr("Device"), device),
					(
						tr("Track"),
						request.track.as_deref().unwrap_or(tr("Master")),
					),
					(tr("Project"), &request.project),
				] {
					ui.horizontal_top(|ui| {
						ui.label(RichText::new(label).color(theme::TEXT_DIM));
						ui.add(egui::Label::new(value).wrap());
					});
				}
				if request.zones > 0 {
					ui.label(format!("{}  {}", tr("Zones"), request.zones));
				}
			});
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().interact_size.y = 28.;
			if ui.button(tr("Cancel")).clicked() {
				decision = Some(false);
			}
			if theme::primary_button(ui, tr("Save")).clicked() {
				decision = Some(true);
			}
		});
	});
	if modal.should_close() {
		Some(false)
	} else {
		decision
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
	Once,
	AllowAll,
	Deny,
	Stop,
}

fn dialog(ctx: &Context, request: &AudioRequest) -> Option<Choice> {
	let mut action = None;
	let modal = egui::Modal::new(Id::new(("share-audio", request.id)))
		.frame(
			Frame::new()
				.fill(theme::BG_RAISED)
				.stroke(Stroke::new(1., theme::BORDER_STRONG))
				.corner_radius(theme::RADIUS_LG)
				.inner_margin(Margin::same(16)),
		)
		.show(ctx, |ui| {
			ui.set_width((ctx.content_rect().width() - 64.).clamp(240., 430.));
			ui.spacing_mut().item_spacing.y = 8.;
			ui.heading(RichText::new(tr("Send audio to Codex?")).color(theme::TEXT));
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing.x = 12.;
				ui.label(RichText::new(&request.provider).color(theme::TEXT_DIM));
				ui.label(RichText::new(&request.model).color(theme::TEXT_DIM));
			});
			ui.add_space(4.);
			// Show the source first so a long project name cannot push it out of view.
			let source = source_label(&request.source);
			egui::ScrollArea::vertical()
				.max_height((ctx.content_rect().height() - 320.).clamp(72., 240.))
				.show(ui, |ui| {
					for (label, value) in
						[(tr("Source"), &source), (tr("Project"), &request.project)]
					{
						ui.horizontal_top(|ui| {
							ui.spacing_mut().item_spacing.x = 12.;
							ui.label(RichText::new(label).color(theme::TEXT_DIM));
							ui.add(
								egui::Label::new(
									RichText::new(value)
										.font(theme::medium(13.))
										.color(theme::TEXT),
								)
								.wrap(),
							);
						});
					}
				});
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing.x = 12.;
				ui.label(format!(
					"{} {}–{}",
					tr("Beats"),
					super::details::num(request.start_beat),
					super::details::num(request.end_beat)
				));
				ui.label(
					RichText::new(format!("{} s", super::details::num(request.seconds)))
						.font(theme::medium(13.)),
				);
			});
			ui.add_space(4.);
			if matches!(request.source.as_str(), "A · Before" | "B · After") {
				ui.label(
					RichText::new(tr(
						"Codex receives the two excerpts at matched loudness only if you approve both.",
					))
					.size(12.5)
					.line_height(Some(18.))
					.color(theme::TEXT),
				);
			}
			ui.label(
				RichText::new(format!("{} {}", allow_warning(), history_warning()))
					.size(12.5)
					.line_height(Some(18.))
					.color(theme::TEXT),
			);
			ui.add_space(8.);
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().interact_size.y = 28.;
				ui.spacing_mut().item_spacing.x = 8.;
				if ui.button(tr("Deny")).clicked() {
					action = Some(Choice::Deny);
				}
				if ui.button(tr("Stop")).clicked() {
					action = Some(Choice::Stop);
				}
				if ui.button(tr("Allow all")).clicked() {
					action = Some(Choice::AllowAll);
				}
				if theme::primary_button(ui, tr("Allow this excerpt")).clicked() {
					action = Some(Choice::Once);
				}
			});
		});
	if modal.should_close() {
		Some(Choice::Deny)
	} else {
		action
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui_kittest::{Harness, kittest::Queryable};

	#[test]
	fn source_labels_distinguish_selection_loop_and_both_masters() {
		assert_eq!(source_label("Selection · 3"), "Selected clips · 3");
		assert_eq!(source_label("Loop"), "Master · Loop");
		assert_eq!(source_label("A · Before"), "A · Master · Before");
		assert_eq!(source_label("B · After"), "B · Master · After");
		assert_eq!(
			source_label("Reference · Master.wav"),
			"Reference · Master.wav"
		);
		crate::i18n::set_thread(Some(crate::i18n::Language::German));
		assert_eq!(source_label("Track · Track · Loop"), "Spur · Track · Loop");
		crate::i18n::set_thread(None);
	}

	fn prompt(ui: &mut Ui, choice: &mut Option<Choice>) {
		prompt_for(ui, choice, "Track · Lead vocal");
	}

	fn prompt_for(ui: &mut Ui, choice: &mut Option<Choice>, source: &str) {
		if theme::needs_apply(ui.ctx()) {
			theme::apply(ui.ctx());
			ui.ctx().request_discard("fonts");
			return;
		}
		if choice.is_none() {
			*choice = dialog(
				ui.ctx(),
				&AudioRequest {
					id: 1,
					project: "First Light".into(),
					source: source.into(),
					model: "gpt-6.3-astra".into(),
					provider: "openai".into(),
					start_beat: 16.,
					end_beat: 32.,
					seconds: 8.,
				},
			);
		}
	}

	#[test]
	fn preset_decisions_are_local_and_escape_declines_on_a_small_screen() {
		for (label, expected) in [("Save", true), ("Cancel", false), ("", false)] {
			let mut h = Harness::builder()
				.with_size(egui::vec2(375., 396.))
				.build_ui_state(
					|ui, choice| {
						if theme::needs_apply(ui.ctx()) {
							theme::apply(ui.ctx());
							ui.ctx().request_discard("fonts");
						} else if choice.is_none() {
							*choice = preset_dialog(
								ui.ctx(),
								&PresetRequest {
									id: 42,
									project: "First Light".into(),
									track: Some("Verse".into()),
									device: "instrument_rack".into(),
									name: "Verse Keys".into(),
									zones: 2,
								},
							);
						}
					},
					None,
				);
			h.run_steps(3);
			for label in ["Verse Keys", "Instrument Rack", "Verse", "First Light"] {
				assert!(h.query_by_label(label).is_some(), "{label}");
			}
			assert!(h.query_by_label("Allow all").is_none());
			if label.is_empty() {
				h.key_press(egui::Key::Escape);
			} else {
				let button = h.get_by_label(label);
				assert!(button.rect().right() <= 375. && button.rect().bottom() <= 396.);
				button.click();
			}
			h.run_steps(2);
			assert_eq!(*h.state(), Some(expected), "{label}");
		}
	}

	#[test]
	fn comparison_prompts_identify_each_excerpt_on_a_small_screen() {
		for (source, label) in [
			("A · Before", "A · Master · Before"),
			("B · After", "B · Master · After"),
		] {
			let mut h = Harness::builder()
				.with_size(egui::vec2(375., 396.))
				.build_ui_state(|ui, choice| prompt_for(ui, choice, source), None);
			h.run_steps(3);
			assert!(h.query_by_label(label).is_some());
			assert!(h.query_by_label_contains("approve both").is_some());
			let once = h.get_by_label("Allow this excerpt");
			assert!(once.rect().right() <= 375. && once.rect().bottom() <= 396.);
			once.click();
			h.run_steps(2);
			assert_eq!(*h.state(), Some(Choice::Once));
		}
	}

	#[test]
	fn permission_choices_and_escape_are_distinct() {
		for (label, expected) in [
			("Allow this excerpt", Choice::Once),
			("Allow all", Choice::AllowAll),
			("Deny", Choice::Deny),
			("Stop", Choice::Stop),
			("", Choice::Deny),
		] {
			let mut h = Harness::builder()
				.with_size(egui::vec2(740., 520.))
				.build_ui_state(prompt, None);
			h.run_steps(3);
			assert!(h.query_by_label("First Light").is_some());
			assert!(h.query_by_label_contains("Lead vocal").is_some());
			assert!(h.query_by_label_contains("Master").is_none());
			assert!(h.query_by_label("gpt-6.3-astra").is_some());
			assert!(h.query_by_label("openai").is_some());
			assert!(h.query_by_label_contains("16–32").is_some());
			assert!(h.query_by_label("8 s").is_some());
			assert!(h.query_by_label_contains("sent again").is_some());
			if label.is_empty() {
				h.key_press(egui::Key::Escape);
			} else {
				h.get_by_label(label).click();
			}
			h.run_steps(2);
			assert_eq!(*h.state(), Some(expected), "{label}");
		}
	}

	#[test]
	#[ignore]
	fn render_permission() {
		let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(std::path::PathBuf::from)
		else {
			return;
		};
		std::fs::create_dir_all(&dir).unwrap();
		let mut h = Harness::builder()
			.with_size(egui::vec2(540., 396.))
			.wgpu()
			.build_ui_state(prompt, None);
		h.run_steps(5);
		h.render()
			.unwrap()
			.save(dir.join("audio_consent.png"))
			.unwrap();
		h.set_size(egui::vec2(375., 520.));
		h.run_steps(5);
		h.render()
			.unwrap()
			.save(dir.join("audio_consent_narrow.png"))
			.unwrap();
	}
}
