//! The start screen (first run and every launch without a project): a full page instead
//! of a modal. Describe a song to the producer, start from a library style, an empty
//! project or the demo, or reopen a recent project; an unclean shutdown shows a recovery
//! banner on top.

use crate::i18n::{tr, trf, trn};
use std::path::PathBuf;
use std::time::SystemTime;

use cadenza_library::Item;
use egui::{
	Align, Align2, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Modifiers, Pos2, Rect,
	RichText, Sense, Stroke, Ui, pos2, vec2,
};

use crate::jobs::FileAction;
use crate::state::AppState;
use crate::state::ai::settings::ProviderKind;
use crate::state::layout::PanelKind;
use crate::state::safety::{RecoveryReason, age};
use crate::state::start::{RecentInfo, THUMB_ROWS, when};
use crate::theme;

/// Widest the page content gets (centered beyond it).
const PAGE_WIDTH: f32 = 1240.0;
/// Styles listed before "All n styles".
const STYLES_SHOWN: usize = 3;
const RECENT_SHOWN: usize = 8;

pub fn show(ui: &mut Ui, state: &mut AppState) {
	let full = ui.available_rect_before_wrap();
	ui.painter().rect_filled(full, 0.0, theme::CANVAS);
	let recent: Vec<PathBuf> = state.recent.iter().take(RECENT_SHOWN).cloned().collect();
	if state.start.update(&recent) {
		ui.ctx()
			.request_repaint_after(std::time::Duration::from_millis(50));
	}
	egui::ScrollArea::vertical()
		.id_salt("start-page")
		.auto_shrink([false, false])
		.show(ui, |ui| {
			let width = ui.available_width().min(PAGE_WIDTH) - 48.0;
			let side = ((ui.available_width() - width) / 2.0).max(24.0);
			ui.horizontal(|ui| {
				ui.add_space(side);
				ui.vertical(|ui| {
					ui.set_width(width);
					ui.add_space(40.0);
					recovery_banner(ui, state);
					ui.label(
						RichText::new(tr("Start a song"))
							.font(theme::semibold(28.0))
							.color(theme::TEXT),
					);
					ui.add_space(24.0);
					cards(ui, state, width);
					ui.add_space(32.0);
					recent_list(ui, state, &recent, width);
					ui.add_space(40.0);
					footer(ui, state);
					ui.add_space(24.0);
				});
			});
		});
}

/// An unclean shutdown or a newer autosave: offered here instead of a modal.
fn recovery_banner(ui: &mut Ui, state: &mut AppState) {
	let Some(r) = state.recovery().cloned() else {
		return;
	};
	let what = r
		.project
		.as_deref()
		.map(cadenza_model::files::project_stem)
		.unwrap_or_else(|| tr("An unsaved project").into());
	let why = match r.reason {
		RecoveryReason::Crashed => tr("wasn't closed cleanly."),
		RecoveryReason::Newer => tr("has newer autosaved changes."),
	};
	let saved = age(r.modified, SystemTime::now());
	Frame::new()
		.fill(theme::WARNING_SOFT)
		.stroke(Stroke::new(1.0, theme::WARNING.gamma_multiply(0.6)))
		.corner_radius(theme::RADIUS_LG)
		.inner_margin(Margin::symmetric(14, 10))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.horizontal(|ui| {
				ui.label(RichText::new("⚠").color(theme::WARNING));
				ui.label(
					RichText::new(&what)
						.font(theme::semibold(12.0))
						.color(theme::TEXT),
				);
				ui.label(
					RichText::new(trf(
						"{why} The last autosave is from {saved}.",
						&[("why", &why), ("saved", &saved)],
					))
					.color(theme::TEXT),
				);
				ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
					let discard = if r.project.is_some() {
						tr("Open saved version")
					} else {
						tr("Discard")
					};
					if ui.button(discard).clicked() {
						state.dismiss_recovery();
					}
					let recover = egui::Button::new(
						RichText::new(tr("Recover autosave"))
							.font(theme::medium(12.0))
							.color(theme::TEXT_ON_COLOR),
					)
					.fill(theme::WARNING);
					if ui.add(recover).clicked() && state.recover() {
						state.view.start_screen = false;
					}
				});
			});
		});
	ui.add_space(20.0);
}

fn card_frame(ui: &mut Ui, width: f32, height: f32, contents: impl FnOnce(&mut Ui)) {
	Frame::new()
		.fill(theme::BG_PANEL)
		.corner_radius(theme::RADIUS_LG)
		.inner_margin(Margin::same(16))
		.show(ui, |ui| {
			ui.set_width(width - 32.0);
			ui.set_height(height - 32.0);
			ui.spacing_mut().item_spacing.y = 8.0;
			contents(ui);
		});
}

/// Producer prompt, style list, and the empty / demo cards, in three columns.
fn cards(ui: &mut Ui, state: &mut AppState, width: f32) {
	let gap = 12.0;
	let first = (width - 2.0 * gap) * 0.38;
	let rest = (width - 2.0 * gap - first) / 2.0;
	let height = 192.0;
	ui.horizontal_top(|ui| {
		ui.spacing_mut().item_spacing.x = gap;
		let down = Layout::top_down(Align::Min);
		ui.allocate_ui_with_layout(vec2(first, height), down, |ui| {
			producer_card(ui, state, first, height)
		});
		ui.allocate_ui_with_layout(vec2(rest, height), down, |ui| {
			style_card(ui, state, rest, height)
		});
		ui.allocate_ui_with_layout(vec2(rest, height), down, |ui| {
			ui.spacing_mut().item_spacing.y = gap;
			let h = (height - gap) / 2.0;
			if action_card(
				ui,
				tr("Empty project"),
				&["120 BPM", "4/4"],
				"Ctrl N",
				vec2(rest, h),
			)
			.clicked()
			{
				state.new_project();
			}
			if action_card(ui, tr("Demo song"), &[tr("First Light")], "", vec2(rest, h)).clicked() {
				state.open_demo();
			}
		});
	});
}

/// The producer's avatar ("C" on accent).
pub fn avatar(ui: &mut Ui) {
	let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
	ui.painter().circle_filled(r.center(), 11.0, theme::ACCENT);
	ui.painter().text(
		r.center(),
		Align2::CENTER_CENTER,
		"C",
		theme::semibold(11.5),
		theme::TEXT_ON_ACCENT,
	);
}

fn producer_card(ui: &mut Ui, state: &mut AppState, width: f32, height: f32) {
	card_frame(ui, width, height, |ui| {
		ui.label(
			RichText::new(tr("Describe it to the producer"))
				.font(theme::semibold(13.5))
				.color(theme::TEXT),
		);
		let id = Id::new("start-prompt");
		let busy = state.ai.busy();
		let focused = ui.memory(|m| m.has_focus(id));
		let enter = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
		ui.add(
			egui::TextEdit::multiline(&mut state.start.prompt)
				.id(id)
				.desired_rows(6)
				.desired_width(f32::INFINITY)
				.hint_text(tr(
					"A chill lo-fi beat at 80 bpm with Rhodes, upright bass and vinyl crackle",
				)),
		);
		ui.horizontal(|ui| {
			let title = tr("Create project");
			let font = theme::medium(12.0);
			if state.ai.settings.provider == ProviderKind::Codex {
				super::chat::codex_settings_link(ui, state);
			} else {
				// Wrap long model names before the localized button.
				let button = ui
					.painter()
					.layout_no_wrap(title.into(), font.clone(), theme::TEXT);
				let reserved = button.size().x
					+ 2.0 * ui.spacing().button_padding.x
					+ ui.spacing().item_spacing.x;
				let size = vec2(
					(ui.available_width() - reserved).max(0.0),
					ui.spacing().interact_size.y,
				);
				ui.allocate_ui(size, |ui| super::chat::model_budget(ui, &state.ai.settings));
			}
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				let ready = !busy && !state.start.prompt.trim().is_empty();
				let create = egui::Button::new(RichText::new(title).font(font).color(if ready {
					theme::TEXT_ON_ACCENT
				} else {
					theme::TEXT_FAINT
				}))
				.fill(if ready {
					theme::ACCENT
				} else {
					theme::BG_WIDGET
				});
				let clicked = ui
					.add_enabled(ready, create)
					.on_hover_text(tr(
						"A new project, then the producer builds it (one undo step)",
					))
					.clicked();
				if ready && (clicked || enter) {
					let request = std::mem::take(&mut state.start.prompt);
					state.new_project();
					state.view.panels.set(PanelKind::Chat, true);
					state.mix.open = false;
					state.send_ai(request.trim());
				}
			});
		});
	});
}

fn style_card(ui: &mut Ui, state: &mut AppState, width: f32, height: f32) {
	let library = state.library();
	let mut styles: Vec<_> = library
		.items()
		.filter_map(|i| match &i.item {
			Item::Style(s) => Some(s),
			_ => None,
		})
		.collect();
	styles.sort_by(|a, b| a.name.cmp(&b.name));
	card_frame(ui, width, height, |ui| {
		ui.label(
			RichText::new(tr("From a style"))
				.font(theme::semibold(13.5))
				.color(theme::TEXT),
		);
		let shown = if state.start.all_styles {
			styles.len()
		} else {
			STYLES_SHOWN
		};
		let mut chosen = None;
		let row_height = 32.0;
		let gap = 4.0;
		egui::ScrollArea::vertical()
			.id_salt("start-styles")
			.max_height((row_height + gap) * STYLES_SHOWN as f32 - gap)
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = gap;
				for s in styles.iter().take(shown) {
					let (rect, resp) = ui.allocate_exact_size(
						vec2(ui.available_width(), row_height),
						Sense::click(),
					);
					resp.widget_info(|| {
						egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &s.name)
					});
					let p = ui.painter();
					p.rect_filled(
						rect,
						CornerRadius::same(theme::RADIUS),
						if resp.hovered() || resp.has_focus() {
							theme::BG_HOVER
						} else {
							theme::BG_RAISED
						},
					);
					let tempo = p.text(
						pos2(rect.right() - 8.0, rect.center().y),
						Align2::RIGHT_CENTER,
						format!("{:.0}–{:.0} BPM", s.tempo.min, s.tempo.max),
						theme::small(),
						theme::TEXT_FAINT,
					);
					let font = FontId::proportional(12.0);
					let left = rect.left() + 8.0;
					p.text(
						pos2(left, rect.center().y),
						Align2::LEFT_CENTER,
						super::mixer::elide(ui, &s.name, &font, tempo.left() - left - 8.0),
						font,
						theme::TEXT,
					);
					if resp.on_hover_text(&s.summary).clicked() {
						chosen = Some(*s);
					}
				}
			});
		if styles.len() > STYLES_SHOWN {
			let label = if state.start.all_styles {
				tr("Fewer styles").to_owned()
			} else {
				trf("All {styles} styles", &[("styles", &styles.len())])
			};
			if ui.link(RichText::new(label).font(theme::small())).clicked() {
				state.start.all_styles = !state.start.all_styles;
			}
		}
		if let Some(style) = chosen {
			state.new_project();
			match style.forms.first() {
				Some(form) => {
					state.apply_library_form(form, Some(&style.id));
				}
				None => state
					.notices
					.warn(trf("{style} lists no song form", &[("style", &style.name)])),
			}
		}
	});
}

/// A whole-card button with a title, details and an optional shortcut.
fn action_card(
	ui: &mut Ui,
	title: &str,
	details: &[&str],
	key: &str,
	size: egui::Vec2,
) -> egui::Response {
	let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
	resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
	let p = ui.painter();
	let r = CornerRadius::same(theme::RADIUS_LG);
	p.rect_filled(
		rect,
		r,
		if resp.hovered() || resp.has_focus() {
			theme::BG_RAISED
		} else {
			theme::BG_PANEL
		},
	);
	let left = rect.left() + 16.0;
	p.text(
		pos2(left, rect.top() + 24.0),
		Align2::LEFT_CENTER,
		title,
		theme::semibold(13.5),
		theme::TEXT,
	);
	paint_details(
		p,
		pos2(left, rect.top() + 48.0),
		details,
		FontId::proportional(12.0),
	);
	if !key.is_empty() {
		p.text(
			pos2(rect.right() - 16.0, rect.top() + 24.0),
			Align2::RIGHT_CENTER,
			key,
			theme::mono(10.5),
			theme::TEXT_FAINT,
		);
	}
	resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_details(p: &egui::Painter, mut at: Pos2, details: &[&str], font: FontId) -> Pos2 {
	for &detail in details {
		let rect = p.text(
			at,
			Align2::LEFT_CENTER,
			detail,
			font.clone(),
			theme::TEXT_DIM,
		);
		at.x = rect.right() + 12.0;
	}
	at
}

fn recent_list(ui: &mut Ui, state: &mut AppState, recent: &[PathBuf], width: f32) {
	ui.horizontal(|ui| {
		ui.label(
			RichText::new(tr("Recent"))
				.font(theme::semibold(15.0))
				.color(theme::TEXT),
		);
		ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
			let open = egui::Button::new(RichText::new(tr("Open…")).font(theme::medium(12.0)))
				.right_text(
					RichText::new("Ctrl O")
						.font(theme::mono(10.5))
						.color(theme::TEXT_FAINT),
				);
			if ui.add(open).clicked() {
				state.view.start_screen = false;
				state.file_dialog(FileAction::Open);
			}
		});
	});
	ui.add_space(4.0);
	if recent.is_empty() {
		ui.label(
			RichText::new(tr("Projects you open or save show up here."))
				.font(theme::small())
				.color(theme::TEXT_FAINT),
		);
		return;
	}
	let now = SystemTime::now();
	let library = state.library();
	let mut open = None;
	ui.spacing_mut().item_spacing.y = 0.0;
	for path in recent {
		let exists = path.exists();
		let name = cadenza_model::files::project_stem(path);
		let folder = path
			.parent()
			.map(crate::state::files::display_path)
			.unwrap_or_default();
		let (rect, resp) = ui.allocate_exact_size(
			vec2(width, 54.0),
			if exists {
				Sense::click()
			} else {
				Sense::hover()
			},
		);
		resp.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::WidgetType::Button,
				exists,
				format!("{name}, {folder}"),
			)
		});
		let p = ui.painter();
		if (resp.hovered() || resp.has_focus()) && exists {
			p.rect_filled(rect, 0.0, theme::BG_RAISED);
		}
		p.hline(
			rect.x_range(),
			rect.bottom() - 0.5,
			Stroke::new(1.0, theme::BORDER_SUBTLE),
		);
		let info = state.start.info(path).and_then(|r| r.as_ref().ok());
		let thumb = Rect::from_min_size(
			pos2(rect.left() + 16.0, rect.center().y - 18.0),
			vec2(200.0, 36.0),
		);
		paint_thumbnail(p, thumb, info);
		let text_left = thumb.right() + 16.0;
		let tempo_left = rect.left() + width * 0.56;
		let tracks_left = rect.left() + width * 0.79;
		let text_width = tempo_left - text_left - 16.0;
		let dim = if exists { 1.0 } else { 0.5 };
		p.text(
			pos2(text_left, rect.top() + 18.0),
			Align2::LEFT_CENTER,
			super::mixer::elide(ui, &name, &theme::semibold(12.5), text_width),
			theme::semibold(12.5),
			theme::TEXT.gamma_multiply(dim),
		);
		p.text(
			pos2(text_left, rect.top() + 36.0),
			Align2::LEFT_CENTER,
			super::mixer::elide(ui, &folder, &theme::small(), text_width),
			theme::small(),
			theme::TEXT_FAINT,
		);
		let status = pos2(rect.right() - 16.0, rect.center().y);
		if !exists {
			p.text(
				status,
				Align2::RIGHT_CENTER,
				tr("File missing"),
				theme::small(),
				theme::WARNING,
			);
		} else if let Some(info) = info {
			let next = paint_details(
				p,
				pos2(tempo_left, rect.center().y),
				&[&format!("{:.0} BPM", info.bpm), &info.signature],
				theme::small(),
			);
			if let Some(id) = &info.style {
				let style = library.item(id).map_or_else(
					|| short_style(id),
					|item| item.item.common().name.to_owned(),
				);
				p.text(
					next,
					Align2::LEFT_CENTER,
					super::mixer::elide(ui, &style, &theme::small(), tracks_left - next.x - 12.0),
					theme::small(),
					theme::TEXT_DIM,
				);
			}
			p.text(
				pos2(tracks_left, rect.center().y),
				Align2::LEFT_CENTER,
				trn("{n} track", "{n} tracks", info.tracks),
				theme::small(),
				theme::TEXT_DIM,
			);
			if let Some(m) = info.modified {
				p.text(
					status,
					Align2::RIGHT_CENTER,
					when(m, now),
					theme::small(),
					theme::TEXT_FAINT,
				);
			}
		}
		if resp.on_hover_text(path.display().to_string()).clicked() {
			open = Some(path.clone());
		}
	}
	if let Some(path) = open {
		state.open(&path);
	}
}

/// "core/lofi_hip_hop" -> "lofi hip hop".
fn short_style(id: &str) -> String {
	id.rsplit('/').next().unwrap_or(id).replace('_', " ")
}

/// The clips of a project as thin bars, one row per track (a dark well while loading).
fn paint_thumbnail(p: &egui::Painter, rect: Rect, info: Option<&RecentInfo>) {
	let Some(info) = info.filter(|i| i.rows > 0) else {
		p.rect_filled(rect, CornerRadius::same(theme::RADIUS), theme::BG_DEEP);
		return;
	};
	let inner = rect.shrink2(vec2(4.0, 4.0));
	let rows = info.rows.clamp(1, THUMB_ROWS) as f32;
	let row_h = inner.height() / rows;
	let bar = (row_h - 1.0).clamp(1.0, 3.0);
	for c in &info.clips {
		let y = inner.top() + c.row as f32 * row_h + (row_h - bar) / 2.0;
		let x0 = inner.left() + c.start * inner.width();
		let x1 = (inner.left() + c.end * inner.width()).max(x0 + 1.0);
		p.rect_filled(
			Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1 - 1.0, y + bar)),
			0.0,
			theme::track_color(c.color.as_deref()),
		);
	}
}

fn footer(ui: &mut Ui, state: &mut AppState) {
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 16.0;
		let link = |ui: &mut Ui, text: &str| {
			ui.link(
				RichText::new(text)
					.font(theme::small())
					.color(theme::TEXT_FAINT),
			)
		};
		if link(ui, tr("F1 Keyboard shortcuts")).clicked() {
			state.view.help = true;
		}
		if state.jobs.scan.is_some() {
			ui.label(
				RichText::new(tr("Scanning plugins…"))
					.font(theme::small())
					.color(theme::TEXT_FAINT),
			);
		} else {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				let plugins = state.catalog().descriptors().count();
				ui.label(
					RichText::new(format!("{} ({plugins})", tr("Plugins")))
						.font(theme::small())
						.color(theme::TEXT_FAINT),
				);
				if link(ui, tr("Rescan"))
					.on_hover_text(tr("Scan the system plugin folders for CLAP/VST3 plugins"))
					.clicked()
				{
					state.rescan_plugins();
				}
			});
		}
		ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
			ui.label(
				RichText::new(format!("v{}", crate::APP_VERSION))
					.font(theme::small())
					.color(theme::TEXT_FAINT),
			);
			if !super::updates::chip(ui, state) && link(ui, tr("Check for updates…")).clicked() {
				state.check_updates();
			}
		});
	});
}
