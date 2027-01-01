//! The AI producer panel (F10): conversation, streaming replies, compact tool rows,
//! per-request cost, Stop, follow-up suggestions and the input box; plus the AI settings dialog.
//! All logic lives in [`crate::state::ai`]; this only draws and forwards clicks.

mod composer;
mod details;
mod history;
mod mentions;
mod models;
pub(super) mod permission;
mod table;
mod tool_label;
mod work;

use crate::i18n::{tr, trf};
use egui::cache::{ComputerMut, FrameCache};
use egui::text::LayoutJob;
use egui::{
	Align, Color32, FontId, Frame, Id, Layout, Margin, RichText, ScrollArea, Stroke, TextFormat,
	Ui, vec2,
};
use std::sync::Arc;

use crate::state::AppState;
use crate::state::ai::ChatItem;
use crate::state::ai::markdown::{self, Block, Span};
use crate::state::ai::secrets::mask;
use crate::state::ai::settings::{AiSettings, ProviderKind, ReplyLanguage};
use crate::theme;

/// Id of the input box (tests focus it).
pub const INPUT_ID: &str = "ai-chat-input";

const BODY_SIZE: f32 = 13.5;
const LINE_HEIGHT: f32 = 20.0;
const GUTTER: i8 = 8;

/// Match the piano roll's notation. The UI fonts lack the Unicode musical
/// accidentals, which may appear in scales and chords supplied by the agent.
fn display_accidentals(text: String) -> String {
	if text.contains(['\u{266f}', '\u{266d}']) {
		text.replace('\u{266f}', "#").replace('\u{266d}', "b")
	} else {
		text
	}
}

/// UI-only state of the panel.
#[derive(Default)]
pub struct ChatUi {
	history: history::History,
	mentions: mentions::Mentions,
	models: models::Models,
	/// Provider whose key status was last requested while the settings were open.
	key_checked: Option<ProviderKind>,
}

impl ChatUi {
	pub fn show(&mut self, ui: &mut Ui, state: &mut AppState) {
		ui.spacing_mut().item_spacing.y = 0.;
		Frame::new()
			.inner_margin(Margin::symmetric(GUTTER, 4))
			.show(ui, |ui| header(ui, state));
		if state.mix.open {
			ui.spacing_mut().item_spacing.y = 8.;
			ui.separator();
			crate::ui::mix_assistant::show(ui, state);
			self.settings_dialog(ui.ctx(), state);
			return;
		}
		// Reserve the controls from the bottom up. A longer draft takes space
		// from the conversation, never from the buttons underneath the cursor.
		ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
			ui.spacing_mut().item_spacing.y = 0.;
			Frame::new()
				.inner_margin(Margin {
					left: GUTTER,
					right: GUTTER,
					top: 10,
					bottom: 3,
				})
				.show(ui, |ui| {
					ui.spacing_mut().item_spacing.y = 2.;
					let mut status = bottom_row(ui, "producer-status", 24.);
					ui.spacing_mut().item_spacing.y = 0.;
					let anchor = input(ui, state, &mut self.mentions, &mut self.models);
					composer::status(&mut status, state, anchor);
					if !state.ai.work.plan.is_empty() {
						let mut strip = bottom_row(ui, "producer-plan", 30.);
						work::plan_strip(&mut strip, state);
					}
					ui.spacing_mut().item_spacing.y = 8.;
					if !state.ai.suggestions().is_empty() {
						ui.add_space(8.);
						let mut row = bottom_row(ui, "suggestions", 28.);
						suggestions(&mut row, state);
						fit_row(&row, row.min_rect().height());
					}
				});
			ui.vertical(|ui| {
				ui.spacing_mut().item_spacing.y = 8.;
				ui.shrink_clip_rect(ui.max_rect());
				work::bar(ui, state);
				self.history.show(ui, state);
			});
		});
		self.mentions.handle_imports(ui, state);
		self.settings_dialog(ui.ctx(), state);
	}

	/// The AI settings dialog (provider, model, effort, budget, key).
	pub fn settings_dialog(&mut self, ctx: &egui::Context, state: &mut AppState) {
		if !state.ai.settings_open {
			self.key_checked = None;
			return;
		}
		let modal = egui::Modal::new(Id::new("ai-settings"))
			.frame(
				Frame::new()
					.fill(theme::BG_RAISED)
					.stroke(Stroke::new(1.0, theme::BORDER_STRONG))
					.corner_radius(theme::RADIUS_LG)
					.inner_margin(Margin::same(16)),
			)
			.show(ctx, |ui| {
				let width = (ctx.content_rect().width() - 64.).clamp(240., 460.);
				ui.set_width(width);
				let control_width = (width - 124.).clamp(116., 280.);
				ui.horizontal(|ui| {
					ui.heading(tr("AI settings"));
					ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
						if ui.button(tr("Close")).clicked() {
							state.ai.settings_open = false;
						}
					});
				});
				ui.add_space(8.0);
				let s = &mut state.ai.settings;
				let previous_provider = s.provider;
				let previous_model = s.current_model().to_owned();
				egui::Grid::new("ai-settings-grid")
					.num_columns(2)
					.max_col_width(control_width)
					.spacing(vec2(12.0, 8.0))
					.show(ui, |ui| {
						ui.label(tr("Provider"));
						egui::ComboBox::from_id_salt("ai-provider")
							.selected_text(s.provider.name())
							.width(control_width)
							.show_ui(ui, |ui| {
								for p in ProviderKind::ALL {
									ui.selectable_value(&mut s.provider, p, p.name());
								}
							});
						ui.end_row();
						if s.provider == ProviderKind::OpenAiCompatible {
							ui.label(tr("Base URL"));
							ui.add(
								egui::TextEdit::singleline(&mut s.base_url)
									.desired_width(control_width)
									.hint_text("http://localhost:11434/v1"),
							);
							ui.end_row();
						}
						ui.label(tr("Model"));
						ui.vertical(|ui| {
							let presets = s.presets();
							let codex = s.provider == ProviderKind::Codex;
							let model = s.model_mut();
							let mut edit =
								egui::TextEdit::singleline(model).desired_width(control_width);
							if codex {
								edit = edit.hint_text(tr("Codex default"));
							}
							ui.add(edit);
							if !presets.is_empty() {
								egui::ComboBox::from_id_salt("ai-presets")
									.selected_text(tr("Presets…"))
									.width(control_width)
									.show_ui(ui, |ui| {
										for (id, note) in presets {
											let r = ui.selectable_label(
												model == id,
												format!("{id}\n{note}"),
											);
											if r.clicked() {
												*model = (*id).to_owned();
											}
										}
									});
							}
						});
						ui.end_row();
						if previous_provider != s.provider || previous_model != s.current_model() {
							self.models.model_changed(s);
						}
						ui.label(tr("Reasoning"));
						egui::ComboBox::from_id_salt("ai-effort")
							.selected_text(s.reasoning.label(s.provider))
							.width(control_width)
							.show_ui(ui, |ui| {
								for e in self.models.levels(s) {
									ui.selectable_value(&mut s.reasoning, e, e.label(s.provider));
								}
							});
						ui.end_row();
						if s.provider != ProviderKind::Codex {
							ui.label(tr("Budget per request"));
							ui.add(
								egui::DragValue::new(&mut s.max_cost_usd)
									.range(0.01..=20.0)
									.speed(0.01)
									.prefix("$")
									.max_decimals(2),
							);
							ui.end_row();
						}
						if s.provider == ProviderKind::OpenAiCompatible {
							ui.label(tr("Price estimate"));
							ui.horizontal_wrapped(|ui| {
								let mut custom = s.custom_price.is_some();
								if crate::ui::widgets::checkbox(ui, &mut custom, "custom").changed()
								{
									s.custom_price = custom.then_some((0.0, 0.0));
								}
								if let Some((input, output)) = &mut s.custom_price {
									ui.add(
										egui::DragValue::new(input)
											.range(0.0..=100.0)
											.speed(0.01)
											.prefix("in $"),
									);
									ui.add(
										egui::DragValue::new(output)
											.range(0.0..=200.0)
											.speed(0.01)
											.prefix("out $"),
									);
									ui.label(
										RichText::new("/MTok")
											.font(theme::small())
											.color(theme::TEXT_FAINT),
									);
								}
							});
							ui.end_row();
						}
						if s.provider != ProviderKind::Codex {
							ui.label(tr("Plugins"));
							crate::ui::widgets::checkbox(
								ui,
								&mut s.allow_plugins,
								tr("let the AI use installed CLAP/VST3"),
							);
							ui.end_row();
						}
						ui.label(tr("Reply language"));
						ui.vertical(|ui| {
							egui::ComboBox::from_id_salt("ai-reply-language")
								.selected_text(s.reply_language.label())
								.width(control_width)
								.show_ui(ui, |ui| {
									if ui
										.selectable_label(
											matches!(s.reply_language, ReplyLanguage::UiLanguage),
											tr("UI language"),
										)
										.clicked()
									{
										s.reply_language = ReplyLanguage::UiLanguage;
									}
									if ui
										.selectable_label(
											matches!(s.reply_language, ReplyLanguage::English),
											tr("English"),
										)
										.clicked()
									{
										s.reply_language = ReplyLanguage::English;
									}
									let is_other =
										matches!(s.reply_language, ReplyLanguage::Other(_));
									if ui.selectable_label(is_other, tr("Other…")).clicked()
										&& !is_other
									{
										s.reply_language = ReplyLanguage::Other(String::new());
									}
								});
							if let ReplyLanguage::Other(name) = &mut s.reply_language {
								ui.add(
									egui::TextEdit::singleline(name)
										.desired_width(control_width)
										.hint_text(tr("e.g. Italiano")),
								);
							}
						});
						ui.end_row();
					});
				ui.add_space(8.0);
				ui.separator();
				let provider = s.provider;
				if provider != previous_provider {
					state.ai.key_input.clear();
					state.ai.key_message = None;
					state.ai.key_source = None;
				}
				if let Some(key_env) = provider.key_env() {
					if self.key_checked != Some(provider) {
						self.key_checked = Some(provider);
						state.ai.check_key(&state.session);
					}
					key_section(ui, state, key_env);
				} else {
					self.key_checked = None;
					permission::settings(
						ui,
						&mut state.ai.settings.audio_permission,
						&state.ai.listening,
					);
					ui.add_space(8.);
					ui.separator();
					codex_section(ui, state);
				}
			});
		if modal.should_close() {
			state.ai.settings_open = false;
		}
	}
}

/// Direct access to setup from the producer, mix assistant and start screen.
pub(super) fn codex_settings_link(ui: &mut Ui, state: &mut AppState) {
	if ui
		.link(RichText::new(tr("Codex settings…")).font(theme::small()))
		.clicked()
	{
		state.ai.settings_open = true;
	}
}

fn codex_section(ui: &mut Ui, state: &mut AppState) {
	const CLI_GUIDE: &str = "https://developers.openai.com/codex/cli/";
	if ui
		.link(tr("Install Codex CLI"))
		.on_hover_text(CLI_GUIDE)
		.clicked()
	{
		super::updates::open_url(state, CLI_GUIDE);
	}
	ui.label(
		RichText::new(tr(
			"Make sure codex is on your PATH, then run “codex login” in a terminal.",
		))
		.color(theme::TEXT),
	);
	codex_usage(ui);
}

fn codex_usage(ui: &mut Ui) {
	hint_paragraph(
		ui,
		tr(
			"Codex can only use tools in Agent DAW. Your Codex usage limits apply. Agent DAW cannot track or cap spending.",
		),
	);
}

fn hint_paragraph(ui: &mut Ui, text: &str) {
	prose(
		ui,
		LayoutJob::simple_format(
			text.to_owned(),
			TextFormat {
				font_id: FontId::proportional(12.),
				line_height: Some(18.),
				color: theme::TEXT_DIM,
				..Default::default()
			},
		),
		false,
	);
}

fn key_section(ui: &mut Ui, state: &mut AppState, key_env: &str) {
	let provider = state.ai.settings.provider;
	ui.label(
		RichText::new(tr("API key"))
			.font(theme::heading())
			.color(theme::TEXT),
	);
	let status = state
		.ai
		.key_source
		.as_ref()
		.map(|s| s.describe())
		.unwrap_or_else(|| tr("checking…").into());
	ui.label(
		RichText::new(status)
			.font(theme::small())
			.color(theme::TEXT_DIM),
	);
	ui.horizontal_wrapped(|ui| {
		ui.add(
			egui::TextEdit::singleline(&mut state.ai.key_input)
				.password(true)
				.desired_width(260.0),
		);
		let has_input = !state.ai.key_input.trim().is_empty();
		let session = state.session.clone();
		if ui
			.add_enabled(has_input, egui::Button::new(tr("Save")))
			.clicked()
		{
			let key = std::mem::take(&mut state.ai.key_input);
			state.ai.store_key(Some(key), &session);
		}
		if ui.button(tr("Remove stored")).clicked() {
			state.ai.store_key(None, &session);
		}
	});
	if !state.ai.key_input.is_empty() {
		ui.label(
			RichText::new(trf(
				"new key {mask}",
				&[("mask", &mask(&state.ai.key_input))],
			))
			.font(theme::small())
			.color(theme::TEXT_FAINT),
		);
	}
	if let Some(message) = &state.ai.key_message {
		let (text, color) = match message {
			Ok(t) => (t.as_str(), theme::PLAYING),
			Err(e) => (e.as_str(), theme::ERROR),
		};
		ui.label(RichText::new(text).font(theme::small()).color(color));
	}
	ui.label(
		RichText::new(trf("Order: {key_env} in the environment, then a .env file, then the stored key (system keyring; a 0600 file when no keyring runs).{local}", &[("key_env", &key_env), ("local", &if provider.needs_key() {
				""
			} else {
				tr(" Local servers usually need no key.")
			})]))
		.font(theme::small())
		.color(theme::TEXT_FAINT),
	);
}

fn header(ui: &mut Ui, state: &mut AppState) {
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 2.;
		// PRODUCER | MIX as one segmented group (designs 05 and 06).
		Frame::new()
			.fill(theme::BG_DEEP)
			.corner_radius(theme::RADIUS_MD)
			.inner_margin(Margin::same(2))
			.show(ui, |ui| tabs(ui, state));
		ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
			header_menu(ui, state);
			pin_button(ui, state);
			if !state.mix.open && state.ai.settings.provider != ProviderKind::Codex {
				let amount = crate::i18n::decimal(format!("{:.3}", state.ai.total_usd));
				let total = trf("session ${total_usd}", &[("total_usd", &amount)]);
				let label = if composer::width(ui, &total, theme::small()) <= ui.available_width() {
					total
				} else {
					format!("${amount}")
				};
				ui.add(egui::Label::new(meta(label)).truncate())
					.on_hover_text(tr("What this conversation has cost so far"));
			}
		});
	});
}

/// Pin controls Escape on smaller screens. Available space determines docking.
fn pin_button(ui: &mut Ui, state: &mut AppState) {
	use crate::state::layout::CHAT_DOCK_MIN;
	if state.view.responsive.width >= CHAT_DOCK_MIN {
		return;
	}
	let pinned = state.view.panels.chat_pinned;
	let (label, hint) = if pinned {
		(tr("Unpin"), tr("Allow Esc to close the AI panel"))
	} else {
		(tr("Pin"), tr("Keep the AI panel open when pressing Esc"))
	};
	let button = composer::target(ui, 28., 28., label);
	let color = composer::surface(ui, &button, pinned);
	composer::Icon::Pin.paint(ui.painter(), button.rect.center(), color);
	if button.on_hover_text(format!("{label}\n{hint}")).clicked() {
		state.view.panels.chat_pinned = !pinned;
	}
}

fn tabs(ui: &mut Ui, state: &mut AppState) {
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 2.0;
		for (mix, label, hint) in [
			(false, tr("Producer"), tr("Chat with the AI producer")),
			(
				true,
				tr("Mix"),
				tr("Mix assistant: analysis, fixes and the AI mix pass"),
			),
		] {
			let on = state.mix.open == mix;
			let button =
				egui::Button::new(RichText::new(label).font(theme::medium(12.5)).color(if on {
					theme::TEXT
				} else {
					theme::TEXT_DIM
				}))
				.fill(if on {
					theme::BG_HOVER
				} else {
					egui::Color32::TRANSPARENT
				})
				.stroke(Stroke::NONE)
				.corner_radius(theme::RADIUS)
				.min_size(vec2(54.0, 22.0));
			let resp = ui.add(button).on_hover_text(hint);
			resp.widget_info(|| {
				egui::WidgetInfo::selected(
					egui::WidgetType::SelectableLabel,
					true,
					on,
					if mix { tr("MIX") } else { tr("AI PRODUCER") },
				)
			});
			if resp.clicked() {
				state.mix.open = mix;
			}
		}
	});
}

fn header_menu(ui: &mut Ui, state: &mut AppState) {
	let button = composer::target(ui, 28., 28., tr("More")).on_hover_text(tr("More"));
	let menu = egui::Popup::menu(&button).gap(4.);
	let open = menu.is_open();
	let color = composer::surface(ui, &button, open);
	composer::Icon::More.paint(ui.painter(), button.rect.center(), color);
	ui.ctx()
		.accesskit_node_builder(button.id, |node| node.set_expanded(open));
	menu.show(|ui| {
		ui.set_min_width(260.0);
		let advice = state.ai.input.split_whitespace().next() == Some("/advice");
		if ui
			.add_enabled(
				!state.ai.busy() && !state.ai.work.paused,
				egui::Button::selectable(advice, format!("{}  /advice", tr("Explain"))),
			)
			.clicked()
		{
			if advice {
				state.ai.input = state
					.ai
					.input
					.trim_start()
					.trim_start_matches("/advice")
					.trim_start()
					.to_owned();
			} else {
				state.ai.input.insert_str(0, "/advice ");
			}
			ui.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
			ui.close();
		}
		if ui
			.add_enabled(!state.ai.busy(), egui::Button::new(tr("New conversation")))
			.clicked()
		{
			state.ai.clear();
			ui.close();
		}
		if ui.button(tr("AI settings…")).clicked() {
			state.ai.settings_open = true;
			ui.close();
		}
		ui.separator();
		let path = state.ai.transcript_path();
		ui.label(
			RichText::new(tr("Transcript (JSONL, no secrets)"))
				.font(theme::small())
				.color(theme::TEXT_DIM),
		);
		if ui
			.button(RichText::new(path.display().to_string()).font(theme::mono(10.0)))
			.on_hover_text(tr("Copy the path"))
			.clicked()
		{
			ui.ctx().copy_text(path.display().to_string());
			ui.close();
		}
	});
	if composer::icon(ui, composer::Icon::Settings, tr("AI settings"), 28.)
		.on_hover_text(tr("AI settings"))
		.clicked()
	{
		state.ai.settings_open = true;
	}
}

fn empty(ui: &mut Ui, provider: ProviderKind) {
	let intro =
		tr("Try “Add a bridge after the second chorus.” You can undo the changes in one step.");
	prose(ui, body(intro, theme::TEXT), false);
	if provider == ProviderKind::Codex {
		ui.add_space(8.0);
		codex_usage(ui);
	}
}

/// A top-down row in the bottom-up composer. Each row has its own bounds
/// so wrapping in one row cannot move or overlap the rows below it.
fn bottom_row(ui: &mut Ui, name: &str, initial: f32) -> Ui {
	let id = ui.make_persistent_id(name);
	let height = ui.data_mut(|d| *d.get_temp_mut_or(id, initial));
	let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
	let mut row = ui.new_child(
		egui::UiBuilder::new()
			.id(id)
			.max_rect(rect)
			.layout(Layout::top_down(Align::Min)),
	);
	row.shrink_clip_rect(rect);
	row
}

fn fit_row(row: &Ui, height: f32) {
	let old = row.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default(row.id()), height));
	if (old - height).abs() > 0.1 {
		row.ctx().request_discard("composer row resized");
		if !row.ctx().will_discard() {
			row.request_repaint();
		}
	}
}

fn suggestions(ui: &mut Ui, state: &mut AppState) {
	// Bind clicks to this reply, even if a different chat opens at the same position.
	let reply = (state.ai.conversation_id(), state.ai.items.len());
	let mut clicked = None;
	ui.push_id(reply, |ui| {
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = vec2(8., 6.);
			ui.spacing_mut().button_padding = vec2(10., 6.);
			for text in state.ai.suggestions() {
				let button = egui::Button::new(
					RichText::new(text)
						.font(theme::medium(12.))
						.color(theme::TEXT),
				)
				.wrap()
				.min_size(vec2(0., 28.));
				if ui
					.add(button)
					.on_hover_text(tr("Send this suggestion as a new request"))
					.clicked()
				{
					clicked = Some(text.clone());
				}
			}
		});
	});
	if let Some(text) = clicked {
		// Send exactly what was shown. Leave the user's draft and @ bindings alone.
		state.submit_producer(&text, "", false);
	}
}

fn input(
	ui: &mut Ui,
	state: &mut AppState,
	mentions: &mut mentions::Mentions,
	models: &mut models::Models,
) -> egui::Rect {
	let id = Id::new(INPUT_ID);
	let focused = ui.memory(|m| m.has_focus(id));
	let task = state.ai.busy() || state.ai.work.paused;
	let key = mentions.keyboard(ui, state);
	let frame = Frame::new()
		.fill(theme::BG_RAISED)
		.stroke(Stroke::new(
			1.0,
			if focused {
				theme::ACCENT
			} else {
				theme::BORDER_STRONG
			},
		))
		.corner_radius(theme::RADIUS_XL)
		.inner_margin(Margin {
			left: 10,
			right: 10,
			top: 12,
			bottom: 8,
		})
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing.y = 8.;
			// Reserve the footer first, but process the edit before its buttons
			// so they use the latest text, cursor and selection.
			let mut tools = if task {
				bottom_row(ui, "task-tools", 68.)
			} else {
				bottom_row(ui, "tools", composer::HEIGHT)
			};
			mentions.error(ui);
			let steer = if state.ai.work.paused {
				tr("Steer & resume")
			} else {
				tr("Steer")
			};
			let shortcuts = task && task_shortcuts_fit(&tools, steer);
			// Steer and Queue take the spare lines of a short draft. Keep the
			// history viewport the same size until the text itself needs room.
			let min_draft =
				(3. * LINE_HEIGHT + composer::HEIGHT - tools.max_rect().height()).max(LINE_HEIGHT);
			let mut edit = bottom_row(ui, if task { "task-draft" } else { "draft" }, min_draft);
			let draft = ScrollArea::vertical()
				.id_salt("ai-draft")
				.min_scrolled_height(0.)
				.auto_shrink([false, false])
				.show(&mut edit, |ui| {
					ui.spacing_mut().extra_text_line_spacing = 2.0;
					ui.visuals_mut().weak_text_color = Some(theme::TEXT_DIM);
					let mut hint = if !task {
						format!(
							"{}\n{}",
							tr("Ask producer…"),
							tr("@ files, tracks, clips and sections")
						)
					} else if shortcuts {
						tr("Ask producer…").to_owned()
					} else if state.ai.work.paused {
						tr("Alt+Enter resumes with your instruction").to_owned()
					} else {
						tr("Enter queues, Alt+Enter steers").to_owned()
					};
					if task
						&& composer::width(ui, &hint, FontId::proportional(BODY_SIZE))
							> ui.available_width()
					{
						hint = tr("Ask producer…").to_owned();
					}
					// When editing, preserve the normal cursor and line layout on every keypress.
					let mut draft = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
						let mut job = mentions.draft(text.as_str());
						job.wrap.max_width = width;
						job.keep_trailing_whitespace = true;
						let galley = ui.painter().layout_job(job);
						if focused {
							galley
						} else {
							balance_tail(ui, galley)
						}
					};
					egui::TextEdit::multiline(&mut state.ai.input)
						.id(id)
						.frame(Frame::NONE)
						.font(FontId::proportional(BODY_SIZE))
						.layouter(&mut draft)
						.desired_rows(if task { 1 } else { 3 })
						.desired_width(f32::INFINITY)
						.hint_text(
							RichText::new(hint)
								.size(BODY_SIZE)
								.line_height(Some(LINE_HEIGHT)),
						)
						.show(ui)
				});
			fit_row(
				&edit,
				draft.content_size.y.clamp(min_draft, 6. * LINE_HEIGHT),
			);
			let output = draft.inner;
			let ui = &mut tools;
			let can_send = !state.ai.input.trim().is_empty();
			let anchor = edit.max_rect().expand2(vec2(11., 13.));
			let sent = ui
				.allocate_ui_with_layout(
					vec2(ui.available_width(), composer::HEIGHT),
					Layout::right_to_left(Align::Center),
					|ui| {
						ui.spacing_mut().item_spacing.x = 3.;
						let sent = !task && composer::send(ui, can_send);
						ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
							mentions.tools(ui, state, &output);
							ui.separator();
							ui.add_enabled_ui(!state.ai.busy(), |ui| {
								models.controls(ui, state, anchor)
							})
							.response
							.on_disabled_hover_text(tr("The AI producer is busy with a request"));
						});
						sent
					},
				)
				.inner;
			let clicked = if task {
				task_buttons(ui, state, can_send, steer, shortcuts)
			} else {
				sent.then_some(false)
			};
			fit_row(ui, ui.min_rect().height());
			(output, clicked)
		});
	let (output, clicked) = frame.inner;
	mentions.finish(ui, state, output, frame.response.rect, key, clicked);
	frame.response.rect
}

fn can_steer(state: &AppState) -> bool {
	state.ai.work.paused || state.ai.running.as_ref().is_some_and(|r| !r.stopping)
}

fn task_shortcuts_fit(ui: &Ui, action: &str) -> bool {
	let button_width = |label: &str| {
		(ui.painter()
			.layout_no_wrap(label.to_owned(), theme::medium(12.5), theme::TEXT)
			.size()
			.x + 2. * ui.spacing().button_padding.x)
			.max(64.)
	};
	ui.available_width() >= button_width(action) + button_width(tr("Queue")) + 118.
}

/// Keep the same shortcuts while paused. Only an explicit steer resumes the task.
fn task_buttons(
	ui: &mut Ui,
	state: &AppState,
	can_send: bool,
	action: &str,
	shortcuts: bool,
) -> Option<bool> {
	let mut clicked = None;
	ui.allocate_ui_with_layout(
		vec2(ui.available_width(), 28.),
		Layout::right_to_left(Align::Center).with_main_wrap(true),
		|ui| {
			if send_button(
				ui,
				tr("Queue"),
				can_send,
				tr("Run after the current task (Enter)"),
			) {
				clicked = Some(false);
			}
			if shortcuts {
				ui.label(meta("Enter"));
			}
			ui.add_space(8.);
			let steer = egui::Button::new(RichText::new(action).font(theme::medium(12.5)))
				.min_size(vec2(64., 28.));
			let hint = if state.ai.work.paused {
				tr("Resume with this instruction (Alt+Enter)")
			} else {
				tr("Guide the current task (Alt+Enter)")
			};
			if ui
				.add_enabled(can_send && can_steer(state), steer)
				.on_hover_text(hint)
				.on_disabled_hover_text(hint)
				.clicked()
			{
				clicked = Some(true);
			}
			if shortcuts {
				ui.label(meta("Alt+Enter"));
			}
		},
	);
	clicked
}

fn send_button(ui: &mut Ui, label: &str, enabled: bool, hint: &str) -> bool {
	let color = if enabled {
		theme::TEXT_ON_ACCENT
	} else {
		theme::TEXT_DIM
	};
	ui.add_enabled(
		enabled,
		egui::Button::new(RichText::new(label).font(theme::medium(12.5)).color(color))
			.fill(if enabled {
				theme::ACCENT
			} else {
				theme::BG_HOVER
			})
			.corner_radius(theme::RADIUS_LG)
			.min_size(vec2(64.0, 28.0)),
	)
	.on_hover_text(hint)
	.on_disabled_hover_text(hint)
	.clicked()
}

fn meta(text: impl Into<String>) -> RichText {
	RichText::new(text)
		.font(theme::small())
		.color(theme::TEXT_DIM)
}

fn request_cost(cost: f64, estimated: bool) -> String {
	format!(
		"${}{}",
		crate::i18n::decimal(format!("{cost:.4}")),
		if estimated { tr(" est.") } else { "" }
	)
}

fn budget(settings: &AiSettings) -> String {
	trf(
		"${max_cost_usd}/request",
		&[(
			"max_cost_usd",
			&crate::i18n::decimal(format!("{:.2}", settings.max_cost_usd)),
		)],
	)
}

pub(super) fn model_budget(ui: &mut Ui, settings: &AiSettings) {
	let mut line = LayoutJob::default();
	let style = TextFormat::simple(theme::small(), theme::TEXT_DIM);
	line.append(settings.current_model(), 0., style.clone());
	line.append(&format!(" {}", budget(settings)), 8., style);
	ui.add(egui::Label::new(line).wrap());
}

pub(super) fn mix_budget(ui: &mut Ui, settings: &AiSettings, total: f64) {
	let hint = tr("Budget of one request and what this conversation has cost so far");
	ui.label(meta(trf(
		"session ${total_usd}",
		&[("total_usd", &crate::i18n::decimal(format!("{total:.3}")))],
	)))
	.on_hover_text(hint);
	ui.label(meta(budget(settings))).on_hover_text(hint);
}

fn producer_header(ui: &mut Ui) {
	ui.add_space(8.);
	super::widgets::panel_title(ui, tr("Producer"), None);
}

fn item_ui(ui: &mut Ui, item: &ChatItem, after_user: bool) -> bool {
	let mut open_settings = false;
	match item {
		ChatItem::User(text) => {
			ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
				Frame::new()
					.fill(theme::ACCENT_DIM)
					.stroke(Stroke::new(1.0, theme::ACCENT_BORDER))
					.corner_radius(theme::RADIUS_XL)
					.inner_margin(Margin::symmetric(12, 8))
					.show(ui, |ui| {
						// Anchor the bubble to the right, but read every line from the left.
						ui.set_max_width((ui.available_width() - 20.0).max(0.0));
						prose(ui, body(text, theme::TEXT), false);
					});
			});
		}
		ChatItem::Assistant { text, streaming } => {
			if after_user {
				producer_header(ui);
			}
			markdown_ui(ui, text, *streaming);
			if *streaming {
				ui.label(RichText::new("▍").color(theme::ACCENT));
			}
		}
		ChatItem::Thinking { text, streaming } => {
			if after_user {
				producer_header(ui);
			}
			egui::CollapsingHeader::new(
				RichText::new(if *streaming {
					tr("thinking…")
				} else {
					"thinking"
				})
				.font(theme::small())
				.italics()
				.color(theme::TEXT_FAINT),
			)
			.id_salt("ai-thinking")
			.default_open(false)
			.show(ui, |ui| {
				ui.label(
					RichText::new(text)
						.font(theme::small())
						.color(theme::TEXT_FAINT),
				);
			});
		}
		ChatItem::Tool {
			agent,
			name,
			args,
			ok,
			summary,
			result,
			targets,
		} => {
			if after_user {
				producer_header(ui);
			}
			tool_row(
				ui,
				agent.as_ref(),
				details::Call {
					name,
					args,
					ok: *ok,
					summary,
					result: result.as_deref(),
					targets,
				},
			);
			if *ok == Some(false) {
				mentions::imports_hint(ui, summary);
			}
		}
		ChatItem::Notice(text) => {
			ui.label(
				RichText::new(text)
					.font(theme::small())
					.italics()
					.color(theme::TEXT_FAINT),
			);
		}
		ChatItem::Error { text, settings } => {
			Frame::new()
				.fill(theme::ERROR_SOFT)
				.stroke(Stroke::new(1.0, theme::ERROR.gamma_multiply(0.6)))
				.corner_radius(theme::RADIUS_LG)
				.inner_margin(Margin::symmetric(12, 10))
				.show(ui, |ui| {
					prose(ui, body(text, theme::TEXT), false);
					mentions::imports_hint(ui, text);
					if *settings && ui.button(tr("AI settings…")).clicked() {
						open_settings = true;
					}
				});
		}
		ChatItem::Footer {
			provider,
			status,
			cost_usd,
			estimated,
			total_usd,
			undo_label,
		} => {
			// Only show information specific to this turn. Generated undo labels
			// repeat the prompt, so keep the full history entry on the shortcut.
			let show_cost = *provider != ProviderKind::Codex;
			if status != "done" || show_cost || undo_label.is_some() {
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = vec2(12., 4.);
					if status != "done" {
						ui.label(meta(status).color(theme::WARNING));
					}
					if show_cost {
						ui.label(meta(request_cost(*cost_usd, *estimated)));
						ui.label(meta(trf(
							"session ${total_usd}",
							&[(
								"total_usd",
								&crate::i18n::decimal(format!("{total_usd:.4}")),
							)],
						)));
					}
					if let Some(label) = undo_label {
						let description = if label.starts_with("AI: ") {
							tr("Undo")
						} else {
							label
						};
						ui.label(meta(description)).on_hover_text(label);
						ui.label(meta("Ctrl+Z").font(theme::mono(11.)))
							.on_hover_text(label);
					}
				});
			}
			ui.add_space(12.);
		}
	}
	open_settings
}

// FrameCache drops data once it scrolls out of the working set. Avoid repeatedly
// parsing Markdown or large tool arguments while the DAW redraws during playback.
#[derive(Default)]
struct ChatDisplay;

impl ComputerMut<(&str, &str, crate::i18n::Language), tool_label::Headline> for ChatDisplay {
	fn compute(
		&mut self,
		(name, args, _): (&str, &str, crate::i18n::Language),
	) -> tool_label::Headline {
		tool_label::headline(name, args)
	}
}

impl ComputerMut<&str, Arc<[Block]>> for ChatDisplay {
	fn compute(&mut self, text: &str) -> Arc<[Block]> {
		markdown::parse(text).into()
	}
}

impl ComputerMut<&str, Arc<str>> for ChatDisplay {
	fn compute(&mut self, args: &str) -> Arc<str> {
		serde_json::from_str::<serde_json::Value>(args)
			.ok()
			.and_then(|v| serde_json::to_string_pretty(&v).ok())
			.map_or_else(|| args.into(), Into::into)
	}
}

/// Shared by the timer tooltip and the status bar when the drawer is closed.
/// Never surface arguments or attribute a completed tool call to the next turn.
pub(super) fn running_action(state: &AppState) -> Option<&'static str> {
	let running = state.ai.running.as_ref()?;
	Some(if state.ai.work.pausing {
		tr("Pausing…")
	} else if running.stopping {
		tr("Stopping…")
	} else if let Some(ChatItem::Tool { name, ok: None, .. }) = state.ai.items.last() {
		tool_label::action(name)
	} else {
		tr("Producer working")
	})
}

fn tool_row(
	ui: &mut Ui,
	agent: Option<&cadenza_agent::observer::Subagent>,
	call: details::Call<'_>,
) {
	let status = match call.ok {
		Some(true) => ("✔", tr("Done"), theme::PLAYING),
		Some(false) => ("✖", tr("Failed"), theme::ERROR),
		None => (
			"○",
			tr("In progress…"),
			super::activity::color(agent.map_or(0, |a| a.id)),
		),
	};
	let mut caption = LayoutJob::default();
	if let Some(agent) = agent {
		let color = super::activity::color(agent.id);
		caption.append(
			&agent.name,
			0.,
			TextFormat::simple(theme::semibold(12.5), color),
		);
		caption.append("  ", 0., TextFormat::simple(theme::small(), color));
	}
	if agent.is_some() && call.name == cadenza_agent::session::RUN_SUBAGENTS {
		// Keep the full assignment, latest plan and report behind one disclosure.
		let task = cadenza_agent::observer::clip(call.args, 96);
		caption.append(
			&task,
			0.,
			TextFormat::simple(theme::medium(12.5), theme::TEXT_DIM),
		);
		disclosure_row(ui, "ai-delegate", caption, Some(status), |ui, _| {
			ui.label(call.args);
			if let Some(plan) = call.result {
				ui.label(RichText::new(plan).color(theme::TEXT_DIM));
			}
			if !call.summary.is_empty() {
				markdown_ui(ui, call.summary, false);
			}
		});
		return;
	}
	let headline = ui.memory_mut(|mem| {
		mem.caches
			.cache::<FrameCache<tool_label::Headline, ChatDisplay>>()
			.get((call.name, call.args, crate::i18n::current()))
			.clone()
	});
	headline.append(&mut caption);
	disclosure_row(ui, "ai-tool", caption, Some(status), |ui, elided| {
		// Only omit duplicate fields when their full value is visible in the header.
		call.show(
			ui,
			headline
				.context
				.as_deref()
				.filter(|v| !elided && !v.ends_with('…')),
		)
	});
}

/// One keyboard focus target and one click target across the entire row, including
/// the space between the caption and the panel's disclosure triangle.
fn disclosure_row(
	ui: &mut Ui,
	salt: &str,
	mut caption: LayoutJob,
	status: Option<(&str, &str, Color32)>,
	body: impl FnOnce(&mut Ui, bool),
) {
	use egui::collapsing_header::CollapsingState;
	let id = ui.make_persistent_id(salt);
	let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
	let inset = if status.is_some() { 12. } else { 0. };
	let width = ui.available_width();
	let reserved = 2. * inset + if status.is_some() { 36. } else { 16. };
	caption.wrap = egui::text::TextWrapping::truncate_at_width((width - reserved).max(0.));
	let galley = ui.painter().layout_job(caption);
	let height = (galley.size().y + 8.).max(24.);
	let (_, rect) = ui.allocate_space(vec2(width, height));
	let mut response = ui.interact(rect, id, egui::Sense::click());
	if response.clicked() {
		state.toggle(ui);
		response.mark_changed();
	}
	response.widget_info(|| {
		let mut label = galley.text().to_owned();
		if let Some((_, name, _)) = status {
			label.push(' ');
			label.push_str(name);
		}
		egui::WidgetInfo::selected(
			egui::WidgetType::CollapsingHeader,
			ui.is_enabled(),
			state.is_open(),
			label,
		)
	});
	if ui.is_rect_visible(rect) {
		let active = response.hovered() || response.has_focus();
		let p = ui.painter();
		if active {
			p.rect_filled(rect, theme::RADIUS_MD, theme::BG_HOVER);
		}
		let text = rect.left_center() + vec2(inset, -galley.size().y / 2.);
		p.galley(text, galley.clone(), theme::TEXT);
		let arrow = rect.right_center() - vec2(inset + 4., 0.);
		super::widgets::paint_disclosure(
			p,
			arrow,
			state.is_open(),
			if active { theme::TEXT } else { theme::TEXT_DIM },
		);
		if let Some((symbol, _, color)) = status {
			p.text(
				arrow - vec2(20., 0.),
				egui::Align2::CENTER_CENTER,
				symbol,
				theme::small(),
				color,
			);
		}
	}
	if galley.elided {
		response.on_hover_text(galley.text());
	}
	state.show_body_unindented(ui, |ui| body(ui, galley.elided));
}

fn code_block(ui: &mut Ui, text: &str) {
	Frame::new()
		.fill(theme::BG_DEEP)
		.corner_radius(theme::RADIUS)
		.inner_margin(Margin::symmetric(10, 8))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.add(
				egui::Label::new(
					RichText::new(text)
						.font(theme::mono(11.5))
						.line_height(Some(17.0))
						.color(theme::TEXT),
				)
				.wrap(),
			);
		});
}

fn body(text: &str, color: Color32) -> LayoutJob {
	LayoutJob::simple_format(text.to_owned(), body_format(color))
}

fn body_format(color: Color32) -> TextFormat {
	TextFormat {
		font_id: FontId::proportional(BODY_SIZE),
		color,
		line_height: Some(LINE_HEIGHT),
		..Default::default()
	}
}

fn prose(ui: &mut Ui, mut job: LayoutJob, streaming: bool) {
	job.wrap.max_width = ui.available_width();
	job.halign = Align::LEFT;
	let galley = ui.painter().layout_job(job);
	// Avoid shifting words back and forth while a reply is arriving.
	let galley = if streaming {
		galley
	} else {
		balance_tail(ui, galley)
	};
	ui.add(egui::Label::new(galley));
}

/// Find the width just before a stranded single letter, e.g. "i" or "w".
fn hanging_letter(galley: &egui::Galley) -> Option<f32> {
	galley
		.rows
		.iter()
		.rev()
		.skip(1)
		.find_map(|row| match row.glyphs.as_slice() {
			[.., before, letter, after]
				if before.chr.is_whitespace()
					&& letter.chr.is_alphabetic()
					&& after.chr.is_whitespace() =>
			{
				Some(letter.pos.x)
			}
			_ => None,
		})
}

/// Try a few widths between the average and the available line length. Only
/// reflow if all text still fits in the same number of rows.
/// Keep the original text, byte ranges, explicit line breaks and selection.
fn balance_tail(ui: &Ui, original: Arc<egui::Galley>) -> Arc<egui::Galley> {
	let rows = &original.rows;
	let Some(last) = rows.last() else {
		return original;
	};
	let width = original.job.wrap.max_width;
	if rows.len() < 2 || original.text().contains('\n') || !original.text().contains(' ') {
		return original;
	}
	let short_tail = last.size.x < width * 0.4;
	let before_letter = hanging_letter(&original);
	if !short_tail && before_letter.is_none() {
		return original;
	}
	let mean = rows.iter().map(|row| row.size.x).sum::<f32>() / rows.len() as f32;
	let widths = [0.2, 0.4, 0.8].map(|fraction| mean + fraction * (width - mean));
	let mut fallback = None;
	for target in before_letter.into_iter().chain(widths) {
		let mut job = (*original.job).clone();
		job.wrap.max_width = target;
		let candidate = ui.painter().layout_job(job);
		if candidate.rows.len() == rows.len()
			&& candidate.size().x <= width
			&& let Some(tail) = candidate.rows.last()
			&& tail.size.x > last.size.x
			&& tail.text().split_whitespace().nth(1).is_some()
		{
			if hanging_letter(&candidate).is_none() {
				return candidate;
			}
			if short_tail {
				fallback.get_or_insert(candidate);
			}
		}
	}
	fallback.unwrap_or(original)
}

fn markdown_ui(ui: &mut Ui, text: &str, streaming: bool) {
	let blocks = ui.memory_mut(|mem| {
		mem.caches
			.cache::<FrameCache<Arc<[Block]>, ChatDisplay>>()
			.get(text)
			.clone()
	});
	for (index, block) in markdown::visible(&blocks, streaming).iter().enumerate() {
		match block {
			Block::Heading(level, spans) => {
				if index > 0 {
					ui.add_space(8.0);
				}
				let size = match level {
					1 => 17.,
					2 => 15.5,
					_ => 14.5,
				};
				prose(
					ui,
					styled(spans, size, size + 6., true, theme::TEXT),
					streaming,
				);
			}
			Block::Paragraph(spans) => {
				if index > 0 {
					ui.add_space(4.0);
				}
				prose(ui, job(spans), streaming);
			}
			Block::Quote(spans) => {
				let rect = Frame::new()
					.inner_margin(Margin {
						left: 12,
						..Default::default()
					})
					.show(ui, |ui| {
						prose(
							ui,
							styled(spans, BODY_SIZE, LINE_HEIGHT, false, theme::TEXT_DIM),
							streaming,
						);
					})
					.response
					.rect;
				ui.painter().vline(
					rect.left() + 2.,
					rect.y_range(),
					Stroke::new(2., theme::ACCENT_BORDER),
				);
			}
			Block::Rule => {
				ui.separator();
			}
			Block::Table(data) => table::show(ui, index, data),
			Block::Item {
				marker,
				level,
				spans,
			} => {
				ui.horizontal_top(|ui| {
					let indent = (*level as f32 * 16.0).min(ui.available_width() * 0.3);
					ui.add_space(4.0 + indent);
					ui.label(
						RichText::new(marker)
							.color(theme::ACCENT)
							.size(BODY_SIZE)
							.line_height(Some(LINE_HEIGHT)),
					);
					prose(ui, job(spans), streaming);
				});
			}
			Block::Code(code) => code_block(ui, code),
		}
	}
}

fn job(spans: &[Span]) -> LayoutJob {
	styled(spans, BODY_SIZE, LINE_HEIGHT, false, theme::TEXT)
}

fn styled(spans: &[Span], size: f32, height: f32, strong: bool, color: Color32) -> LayoutJob {
	let mut job = LayoutJob::default();
	for span in spans {
		let font_id = if span.code {
			theme::mono(size - 1.0)
		} else if span.bold || strong {
			theme::semibold(size)
		} else {
			FontId::proportional(size)
		};
		let format = TextFormat {
			font_id,
			line_height: Some(height),
			color: if span.code { theme::AUTOMATION } else { color },
			background: if span.code {
				theme::BG_DEEP
			} else {
				Color32::TRANSPARENT
			},
			italics: span.italic,
			strikethrough: if span.strike {
				Stroke::new(1., color)
			} else {
				Stroke::NONE
			},
			..TextFormat::default()
		};
		job.append(&span.text, 0.0, format);
	}
	job
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::i18n::{Language, set_thread};
	use crate::state::ai::Running;
	use egui_kittest::{Harness, kittest::Queryable};
	use std::time::{Duration, Instant};

	fn chat_harness(state: AppState) -> Harness<'static, (ChatUi, AppState)> {
		Harness::builder().build_ui_state(
			|ui, (chat, state): &mut (ChatUi, AppState)| {
				if theme::needs_apply(ui.ctx()) {
					theme::apply(ui.ctx());
					ui.ctx().request_discard("fonts");
					return;
				}
				chat.show(ui, state);
			},
			(ChatUi::default(), state),
		)
	}

	#[test]
	fn advice_toggle_keeps_the_request_in_the_composer() {
		let mut state = AppState::headless();
		let draft = "How can I leave room for a vocal over Warm Keys?";
		state.ai.input = draft.into();
		let mut h = chat_harness(state);
		h.run_steps(3);
		for expected in [format!("/advice {draft}"), draft.to_owned()] {
			h.get_by_label("More").click();
			h.run_steps(3);
			h.get_by_label_contains("/advice").click();
			h.run_steps(2);
			assert_eq!(h.state().1.ai.input, expected);
			assert!(!h.state().1.ai.busy());
		}
	}

	#[test]
	fn work_controls_and_history_stay_put_through_the_whole_turn() {
		let mut state = AppState::headless();
		state.ai.items.push(ChatItem::User("Anchor".into()));
		let mut h = chat_harness(state);
		let anchors = |h: &Harness<'_, (ChatUi, AppState)>| {
			[
				"Anchor",
				tr("Chats"),
				tr("Memory"),
				tr("Checkpoints"),
				tr("Pin"),
				tr("More"),
			]
			.map(|name| h.get_by_label(name).rect())
		};
		for language in Language::ALL {
			set_thread(Some(language));
			for width in [320., 380., 480.] {
				h.set_size(vec2(width, 680.));
				h.state_mut().1.ai.settings.provider = if width == 380. {
					ProviderKind::Codex
				} else {
					ProviderKind::OpenRouter
				};
				h.run_steps(3);
				let before = anchors(&h);
				let draft_top = h.ctx.read_response(Id::new(INPUT_ID)).unwrap().rect.top();
				let mut buttons = None;
				for seconds in [9, 760, 36_001] {
					let state = &mut h.state_mut().1;
					state.ai.running = Some(Running {
						provider: state.ai.settings.provider,
						request: "Lower the pad".into(),
						started: Instant::now()
							.checked_sub(Duration::from_secs(seconds))
							.unwrap_or_else(Instant::now),
						cost_usd: 0.125,
						estimated: true,
						stopping: false,
					});
					if seconds == 760 {
						assert!(state.submit_producer("Check bass", "", false));
					}
					h.step();
					assert_eq!(anchors(&h), before, "{language:?} {width} {seconds}");
					let pair = [tr("Pause"), tr("Stop")].map(|name| h.get_by_label(name).rect());
					assert_eq!(*buttons.get_or_insert(pair), pair);
					assert!(h.ctx.content_rect().contains_rect(pair[1]));
					assert!(pair[0].right() < pair[1].left());
					if seconds >= 760 {
						let queue = h.get_by_label(&trf("Queue {n}", &[("n", &1)])).rect();
						assert!(queue.right() < pair[0].left());
					}
					assert_eq!(
						draft_top,
						h.ctx.read_response(Id::new(INPUT_ID)).unwrap().rect.top(),
						"{language:?} {width}"
					);
				}
				h.state_mut().1.producer_pause();
				h.step();
				assert_eq!(anchors(&h), before);
				h.get_by_label(tr("Pausing…"));
				let ai = &mut h.state_mut().1.ai;
				ai.running = None;
				ai.work.pausing = false;
				ai.work.paused = true;
				h.step();
				assert_eq!(anchors(&h), before);
				assert_eq!(
					draft_top,
					h.ctx.read_response(Id::new(INPUT_ID)).unwrap().rect.top(),
					"{language:?} {width} paused"
				);
				assert_eq!(
					buttons.unwrap(),
					[tr("Resume"), tr("Discard task")].map(|name| h.get_by_label(name).rect())
				);
				h.state_mut().1.producer_cancel();
				h.state_mut().1.producer_dequeue(0);
				h.step();
				assert_eq!(anchors(&h), before);
			}
		}
		set_thread(None);
	}

	#[test]
	fn wrapping_preserves_text_and_styles_without_stranding_the_bar_number() {
		let ctx = egui::Context::default();
		theme::apply(&ctx);
		ctx.run_ui(Default::default(), |ui| {
			let line = "Dodaj instrument **Celesta** i oznacz jego start w takcie";
			let mut prefix = job(&markdown::inline(line));
			let width = ui.painter().layout_job(prefix.clone()).size().x + 5.0;
			prefix.append(
				" 6.",
				0.0,
				TextFormat::simple(FontId::proportional(BODY_SIZE), theme::TEXT),
			);
			prefix.wrap.max_width = width;
			let original = ui.painter().layout_job(prefix);
			assert_eq!(original.rows.last().unwrap().text().trim(), "6.");
			let balanced = balance_tail(ui, original.clone());
			assert_eq!(balanced.text(), original.text());
			assert_eq!(balanced.job.sections, original.job.sections);
			assert_eq!(balanced.rows.len(), original.rows.len());
			assert!(balanced.size().x <= width);
			assert!(balanced.rows.last().unwrap().text().ends_with("takcie 6."));
			assert!(hanging_letter(&balanced).is_none());

			// Don't reinterpret intentional line breaks or unbroken identifiers.
			for text in ["Pierwszy wiersz\n6.", "bardzodługiidentyfikatorbezspacji"] {
				let mut job = body(text, theme::TEXT);
				job.wrap.max_width = 88.0;
				let original = ui.painter().layout_job(job);
				assert!(Arc::ptr_eq(&original, &balance_tail(ui, original.clone())));
			}
		})
		.drop_without_applying_deltas();
	}
}
