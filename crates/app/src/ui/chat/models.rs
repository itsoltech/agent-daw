//! Model and reasoning menus for the active provider. Opening the catalog
//! never touches the chat worker, starts a turn, or changes the provider.
use super::composer::{self, Icon, focus_draft};
use super::meta;
use crate::i18n::tr;
use crate::state::AppState;
use crate::state::ai::settings::{AiSettings, Effort, ProviderKind};
use crate::theme;
use cadenza_agent::codex::{self, ModelInfo};
use egui::{Align, Key, Layout, Modifiers, Popup, Rect, Response, RichText, ScrollArea, Ui, vec2};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const FAVORITE_KEYS: [Key; 9] = [
	Key::Num1,
	Key::Num2,
	Key::Num3,
	Key::Num4,
	Key::Num5,
	Key::Num6,
	Key::Num7,
	Key::Num8,
	Key::Num9,
];

#[derive(Default)]
pub(super) struct Models {
	catalog: Option<Vec<ModelInfo>>,
	loading: Option<Receiver<Option<Vec<ModelInfo>>>>,
	failed: bool,
	search: String,
	highlight: usize,
	favorites: bool,
}

impl Models {
	fn refresh(&mut self, ctx: &egui::Context) {
		if self.loading.is_some() {
			return;
		}
		let (tx, rx) = mpsc::channel();
		let ctx = ctx.clone();
		self.failed = false;
		self.loading = Some(rx);
		if std::thread::Builder::new()
			.name("codex-models".into())
			.spawn(move || {
				let models = tokio::runtime::Builder::new_current_thread()
					.enable_all()
					.build()
					.ok()
					.and_then(|rt| rt.block_on(codex::list_models()).ok());
				let _ = tx.send(models);
				ctx.request_repaint();
			})
			.is_err()
		{
			self.failed = true;
			self.loading = None;
		}
	}

	fn poll(&mut self, s: &mut AiSettings) {
		let Some(rx) = &self.loading else {
			return;
		};
		match rx.try_recv() {
			Ok(Some(models)) => {
				self.catalog = Some(models);
				if self.info(s).is_some() {
					self.model_changed(s);
				}
			}
			Ok(None) | Err(TryRecvError::Disconnected) => self.failed = true,
			Err(TryRecvError::Empty) => return,
		}
		self.loading = None;
	}

	fn info(&self, s: &AiSettings) -> Option<&ModelInfo> {
		if s.provider != ProviderKind::Codex {
			return None;
		}
		// The catalog default can differ from a user's local Codex configuration.
		self.catalog
			.as_ref()?
			.iter()
			.find(|m| m.id == s.current_model())
	}

	fn name<'a>(&'a self, s: &'a AiSettings) -> &'a str {
		if let Some(model) = self.info(s) {
			&model.name
		} else if !s.current_model().is_empty() {
			s.current_model()
		} else if s.provider == ProviderKind::Codex {
			tr("Codex default")
		} else {
			tr("Choose a model")
		}
	}

	pub(super) fn levels(&self, s: &AiSettings) -> Vec<Effort> {
		let Some(model) = self.info(s) else {
			let mut levels = Effort::MANUAL.to_vec();
			// A persisted explicit level must stay visible before discovery completes.
			if s.provider == ProviderKind::Codex && !levels.contains(&s.reasoning) {
				levels.push(s.reasoning);
			}
			return levels;
		};
		std::iter::once(Effort::Off)
			.chain(model.efforts.iter().filter_map(|id| Effort::from_codex(id)))
			.collect()
	}

	pub(super) fn model_changed(&self, s: &mut AiSettings) {
		if self.info(s).is_none() && !Effort::MANUAL.contains(&s.reasoning)
			|| !self.levels(s).contains(&s.reasoning)
		{
			s.reasoning = Effort::Off;
		}
	}

	pub(super) fn controls(&mut self, ui: &mut Ui, state: &mut AppState, anchor: Rect) {
		let s = &mut state.ai.settings;
		let pending = self.loading.is_some();
		self.poll(s);
		let arrived = pending && self.loading.is_none();
		let (model, level) = composer::selectors(ui, self.name(s), s.reasoning, s.provider);
		if !ui.is_enabled() {
			return;
		}
		let codex = s.provider == ProviderKind::Codex;
		if (model.clicked() || level.clicked()) && codex && self.catalog.is_none() && !self.failed {
			self.refresh(ui.ctx());
		}
		let width = anchor.width().min(370.);
		let menu = composer::popup(&model, anchor, width);
		let opening = !Popup::is_id_open(ui.ctx(), Popup::default_response_id(&model));
		let has_history = !state.ai.items.is_empty();
		let mut choose = None;
		let escaped = ui.input(|i| i.key_pressed(Key::Escape));
		if menu
			.show(|ui| {
				ui.set_width(width - 22.);
				choose = self.model_menu(ui, s, opening, has_history, anchor.top());
				if choose.is_some() {
					ui.close();
				}
			})
			.is_some()
			&& (escaped || choose.is_some())
		{
			focus_draft(ui);
		}
		if let Some(id) = choose
			&& id != s.current_model()
		{
			*s.model_mut() = id;
			self.model_changed(s);
		}
		let width = anchor.width().min(270.);
		let opening = !Popup::is_id_open(ui.ctx(), Popup::default_response_id(&level));
		// Dragging from Low to Extra high must not move the rail under the pointer.
		let anchor = anchor.with_min_x(anchor.right() - width);
		if composer::popup(&level, anchor, width)
			.show(|ui| {
				ui.set_width(width - 22.);
				self.effort_menu(ui, s, opening || arrived);
			})
			.is_some()
			&& (escaped || (!opening && ui.input(|i| i.key_pressed(Key::Enter))))
		{
			Popup::close_id(ui.ctx(), Popup::default_response_id(&level));
			focus_draft(ui);
		}
	}

	fn choices(&self, s: &AiSettings) -> Vec<(String, String)> {
		let mut choices = Vec::new();
		let mut seen = std::collections::HashSet::new();
		let mut add = |id: &str, name: &str| {
			if seen.insert(id.to_owned()) {
				choices.push((id.to_owned(), name.to_owned()));
			}
		};
		for (provider, id) in &s.favorite_models {
			if s.provider == *provider {
				let name = self
					.catalog
					.iter()
					.flatten()
					.find(|m| *provider == ProviderKind::Codex && &m.id == id)
					.map_or(id.as_str(), |m| &m.name);
				add(id, name);
			}
		}
		if !self.favorites {
			if s.provider == ProviderKind::Codex {
				add("", tr("Codex default"));
			}
			if !s.current_model().is_empty() {
				add(s.current_model(), self.name(s));
			}
			if s.provider == ProviderKind::Codex {
				for m in self.catalog.iter().flatten() {
					add(&m.id, &m.name);
				}
			}
			for (id, _) in s.presets() {
				add(id, id);
			}
		}
		let query = self.search.trim().to_lowercase();
		choices.retain(|(id, name)| {
			query.is_empty()
				|| id.to_lowercase().contains(&query)
				|| name.to_lowercase().contains(&query)
		});
		choices
	}

	fn model_menu(
		&mut self,
		ui: &mut Ui,
		s: &mut AiSettings,
		opening: bool,
		history: bool,
		top: f32,
	) -> Option<String> {
		let codex = s.provider == ProviderKind::Codex;
		let search_id = ui.make_persistent_id("search-models");
		if opening {
			self.search.clear();
			self.highlight = 0;
			self.favorites = false;
			egui::text_edit::TextEditState::default().store(ui.ctx(), search_id);
		}
		ui.spacing_mut().item_spacing = vec2(4., 6.);
		let mut step = 0;
		let mut accept = false;
		let mut shortcut = None;
		if ui.memory(|m| m.has_focus(search_id)) {
			ui.input_mut(|i| {
				if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
					step = -1;
				}
				if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
					step = 1;
				}
				accept = i.consume_key(Modifiers::NONE, Key::Enter);
				shortcut = FAVORITE_KEYS
					.iter()
					.position(|k| i.consume_key(Modifiers::COMMAND, *k));
			});
		}
		let mut reset = opening;
		ui.horizontal(|ui| {
			ui.visuals_mut().weak_text_color = Some(theme::TEXT_DIM);
			let amount = if codex { 64. } else { 32. };
			let hint = if self.favorites {
				tr("Search models…")
			} else {
				tr("Search or enter a model ID…")
			};
			let r = ui.add_sized(
				vec2((ui.available_width() - amount).max(48.), 28.),
				egui::TextEdit::singleline(&mut self.search)
					.id(search_id)
					.font(egui::FontId::proportional(13.))
					.margin(egui::Margin::symmetric(8, 2))
					.vertical_align(Align::Center)
					.hint_text(hint)
					.char_limit(180),
			);
			ui.ctx().accesskit_node_builder(r.id, |node| {
				node.set_label(tr("Search models…"));
				if !self.favorites {
					node.set_description(hint);
				}
			});
			if opening {
				r.request_focus();
			}
			if r.changed() {
				reset = true;
			}
			if codex && composer::refresh(ui, self.loading.is_some()).clicked() {
				self.refresh(ui.ctx());
				r.request_focus();
			}
			if composer::icon(ui, Icon::Star(self.favorites), tr("Favorites"), 28.)
				.on_hover_text(tr("Favorites"))
				.clicked()
			{
				self.favorites = !self.favorites;
				reset = true;
				r.request_focus();
			}
			if r.has_focus() {
				ui.memory_mut(|m| {
					m.set_focus_lock_filter(
						search_id,
						egui::EventFilter {
							horizontal_arrows: true,
							vertical_arrows: true,
							escape: true,
							..Default::default()
						},
					)
				});
			}
		});
		if let Some(i) = shortcut
			&& let Some((_, id)) = s
				.favorite_models
				.iter()
				.filter(|(p, _)| *p == s.provider)
				.nth(i)
		{
			return Some(id.clone());
		}
		let choices = self.choices(s);
		let query = self.search.trim();
		let custom = !self.favorites
			&& !query.is_empty()
			&& !query.contains(char::is_whitespace)
			&& !choices.iter().any(|(id, _)| id.eq_ignore_ascii_case(query));
		let count = choices.len() + usize::from(custom);
		if reset {
			self.highlight = if opening {
				choices
					.iter()
					.position(|(id, _)| id == s.current_model())
					.unwrap_or_default()
			} else {
				0
			};
		}
		if count > 0 {
			self.highlight = (self.highlight as isize + step).rem_euclid(count as isize) as usize;
		}
		let mut selected = None;
		// Keep the search and star controls anchored when filtering the results.
		let rows = if codex {
			6
		} else {
			(s.presets().len() + 1).clamp(2, 6)
		};
		let available = top - ui.ctx().content_rect().top() - 176.;
		let list_height = (available / 32.).floor().clamp(2., rows as f32) * 32.;
		// Keep errors visible even if the cached list is scrolled. Reserve their
		// height inside the results area so a retry doesn't move the search field.
		let error = (codex && self.failed).then(|| {
			ui.painter().layout(
				tr("Could not load Codex models. Enter a model ID or refresh.").into(),
				theme::small(),
				theme::WARNING,
				ui.available_width(),
			)
		});
		let error_height = error
			.as_ref()
			.map_or(0., |g| g.size().y + ui.spacing().item_spacing.y);
		let mut scroll = ScrollArea::vertical()
			.id_salt("model-list")
			.max_height((list_height - error_height).max(32.))
			.min_scrolled_height(0.)
			.auto_shrink([false, false])
			.animated(false);
		if reset {
			scroll = scroll.vertical_scroll_offset(0.);
		}
		scroll.show(ui, |ui| {
			ui.spacing_mut().item_spacing.y = 2.;
			if count == 0 && (!codex || self.loading.is_none() && !self.failed) {
				if self.favorites && query.is_empty() {
					ui.label(meta(tr("No favorites yet. Star a model in the full list.")));
				} else if !query.is_empty() {
					ui.label(meta(tr("No matches")));
				}
			}
			for (i, (id, name)) in choices.iter().enumerate() {
				let favorite = s
					.favorite_models
					.iter()
					.filter(|(p, _)| *p == s.provider)
					.position(|(_, v)| v == id);
				let active = id == s.current_model();
				let highlight = i == self.highlight;
				ui.push_id(id, |ui| {
					ui.horizontal(|ui| {
						let row = model_row(ui, name, active, highlight, favorite, !id.is_empty());
						if row.clicked() || highlight && accept {
							selected = Some(id.clone());
						}
						if highlight && (opening || step != 0) {
							row.scroll_to_me(None);
						}
						if name != id && !id.is_empty() {
							row.on_hover_text(id);
						}
						if !id.is_empty() {
							let action = if favorite.is_some() {
								tr("Remove from favorites")
							} else {
								tr("Add to favorites")
							};
							let star =
								composer::icon(ui, Icon::Star(favorite.is_some()), action, 28.);
							ui.ctx().accesskit_node_builder(star.id, |node| {
								node.set_description(name.as_str())
							});
							if star.on_hover_text(action).clicked() {
								if favorite.is_some() {
									s.favorite_models
										.retain(|(p, v)| *p != s.provider || v != id);
								} else {
									s.favorite_models.push((s.provider, id.clone()));
								}
								ui.memory_mut(|m| m.request_focus(search_id));
							}
						}
					});
				});
			}
			if custom {
				let action = tr("Use model ID");
				let highlight = self.highlight == choices.len();
				let row = model_row(ui, action, false, highlight, None, false).on_hover_text(query);
				ui.ctx().accesskit_node_builder(row.id, |node| {
					node.set_label(format!("{action} · {query}"));
				});
				if row.clicked() || accept && highlight {
					selected = Some(query.to_owned());
				}
				if highlight && step != 0 {
					row.scroll_to_me(None);
				}
			}
			if codex && self.loading.is_some() && self.catalog.is_none() {
				ui.label(meta(tr("Loading models…")));
			}
		});
		if let Some(error) = error {
			ui.label(error);
		}
		if codex && history {
			ui.separator();
			ui.label(meta(tr("Switching models starts a new Codex thread.")));
		}
		selected
	}

	fn effort_menu(&self, ui: &mut Ui, s: &mut AiSettings, opening: bool) {
		let levels = self.levels(s);
		ui.spacing_mut().item_spacing = vec2(4., 4.);
		ui.spacing_mut().interact_size.y = 28.;
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 8.;
			ui.label(RichText::new(tr("Reasoning")).font(theme::medium(13.)));
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				if composer::icon(ui, Icon::Refresh, tr("Reset reasoning"), 28.)
					.on_hover_text(tr("Reset reasoning"))
					.clicked()
				{
					s.reasoning = Effort::Off;
				}
				let value = composer::effort_label(s.reasoning, s.provider);
				ui.add(
					egui::Label::new(
						RichText::new(value)
							.font(theme::medium(13.))
							.color(theme::ACCENT_TEXT),
					)
					.truncate(),
				);
			});
		});
		if s.provider == ProviderKind::Codex
			&& !s.current_model().is_empty()
			&& self.catalog.is_none()
			&& self.loading.is_some()
		{
			ui.horizontal(|ui| {
				ui.spinner();
				ui.label(meta(tr("Loading models…")));
			});
			return;
		}
		if levels.len() < 2 {
			return;
		}
		ui.add_space(4.);
		let mut index = levels
			.iter()
			.position(|v| *v == s.reasoning)
			.unwrap_or_default();
		let max = levels.len() - 1;
		ui.spacing_mut().slider_width = ui.available_width();
		ui.spacing_mut().interact_size.y = 24.;
		ui.spacing_mut().slider_rail_height = 10.;
		let v = ui.visuals_mut();
		v.selection.bg_fill = theme::ACCENT;
		v.widgets.inactive.bg_fill = theme::BG_PRESSED;
		for look in [
			&mut v.widgets.inactive,
			&mut v.widgets.hovered,
			&mut v.widgets.active,
		] {
			look.fg_stroke = egui::Stroke::new(1.5, theme::TEXT);
		}
		let r = ui.add(
			egui::Slider::new(&mut index, 0..=max)
				.handle_shape(egui::style::HandleShape::Circle)
				.step_by(1.)
				.show_value(false)
				.trailing_fill(true),
		);
		if r.changed() {
			s.reasoning = levels[index];
		}
		if opening || r.dragged() {
			r.request_focus();
		}
		if r.has_focus() {
			ui.memory_mut(|m| {
				m.set_focus_lock_filter(
					r.id,
					egui::EventFilter {
						horizontal_arrows: true,
						escape: true,
						..Default::default()
					},
				)
			});
		}
		ui.ctx().accesskit_node_builder(r.id, |node| {
			node.set_label(tr("Reasoning"));
			node.set_value(composer::effort_label(s.reasoning, s.provider));
		});
		let rail = r.rect.shrink2(vec2(r.rect.height() / 2.5, 0.));
		for i in 0..=max {
			let c = rail.left_center() + vec2(rail.width() * i as f32 / max as f32, 0.);
			if i == index {
				ui.painter().circle_filled(c, 8., theme::TEXT);
			} else {
				ui.painter().circle_filled(
					c,
					1.8,
					if i < index {
						theme::ACCENT_DIM
					} else {
						theme::TEXT_DIM
					},
				);
			}
		}
		if let Some(default) = self
			.info(s)
			.and_then(|m| m.default_effort.as_deref())
			.and_then(Effort::from_codex)
		{
			let hint = format!("{}  {}", tr("Model default"), default.label(s.provider));
			ui.ctx()
				.accesskit_node_builder(r.id, |node| node.set_description(hint.as_str()));
			r.on_hover_text(hint);
		}
		ui.horizontal(|ui| {
			ui.label(meta(composer::effort_label(levels[0], s.provider)));
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				ui.label(meta(levels[max].label(s.provider)));
			});
		});
	}
}

fn model_row(
	ui: &mut Ui,
	name: &str,
	active: bool,
	highlight: bool,
	favorite: Option<usize>,
	star: bool,
) -> Response {
	let width = ui.available_width() - if star { 32. } else { 0. };
	let (rect, r) = ui.allocate_exact_size(vec2(width, 30.), egui::Sense::click());
	r.widget_info(|| {
		egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, name)
	});
	if ui.is_rect_visible(rect) {
		let p = ui.painter();
		if r.hovered() || r.has_focus() || highlight || active {
			let fill = if active {
				theme::ACCENT_DIM
			} else {
				theme::BG_HOVER
			};
			p.rect_filled(rect, theme::RADIUS_MD, fill);
		}
		if active {
			Icon::Check.paint(p, rect.left_center() + vec2(15., 0.), theme::ACCENT_TEXT);
		}
		let mut title = rect;
		title.min.x += 30.;
		title.max.x -= 6.;
		if let Some(&key) = favorite.and_then(|i| FAVORITE_KEYS.get(i)) {
			let key = ui
				.ctx()
				.format_shortcut(&egui::KeyboardShortcut::new(Modifiers::COMMAND, key));
			let size = p.text(
				title.right_center(),
				egui::Align2::RIGHT_CENTER,
				key,
				theme::small(),
				theme::TEXT_DIM,
			);
			title.max.x -= size.width() + 8.;
		}
		composer::text(
			ui,
			title,
			name,
			theme::medium(13.),
			if active {
				theme::ACCENT_TEXT
			} else {
				theme::TEXT
			},
		);
	}
	r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests;
