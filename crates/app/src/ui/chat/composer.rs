//! Fixed-height controls for the F10 editor. Labels can shrink without changing
//! the size of the hit targets or moving the send action.
use super::{INPUT_ID, budget, meta, permission};
use crate::i18n::tr;
use crate::state::AppState;
use crate::state::ai::settings::{Effort, ProviderKind};
use crate::theme;
use cadenza_agent::listen::AudioPermission;
use egui::{
	Align, Align2, Color32, CursorIcon, FontId, Frame, Id, Layout, Margin, Painter, Popup,
	PopupCloseBehavior, Pos2, Rect, RectAlign, Response, Sense, Shape, Stroke, Ui, WidgetInfo,
	WidgetType, pos2, vec2,
};

pub(super) const HEIGHT: f32 = 32.;

#[derive(Clone, Copy)]
pub(super) enum Icon {
	Mention,
	Folder,
	Levels,
	Settings,
	Audio,
	Star(bool),
	Refresh,
	Check,
	Up,
	Chats,
	Notebook,
	History,
	Queue,
	Pin,
	More,
	Pause,
	Stop,
	Resume,
	Discard,
}

impl Icon {
	pub(super) fn paint(self, p: &Painter, c: Pos2, color: Color32) {
		let s = Stroke::new(1.5, color);
		let at = |x, y| c + vec2(x, y);
		let path = |points: &[(f32, f32)]| {
			p.add(Shape::line(
				points.iter().map(|&(x, y)| at(x, y)).collect(),
				s,
			));
		};
		match self {
			Self::Chats => path(&[
				(-7., -4.),
				(-5., -6.),
				(5., -6.),
				(7., -4.),
				(7., 2.),
				(5., 4.),
				(-1., 4.),
				(-5., 7.),
				(-5., 4.),
				(-7., 2.),
				(-7., -4.),
			]),
			Self::Notebook => {
				p.rect_stroke(
					Rect::from_center_size(c, vec2(11., 14.)),
					2.,
					s,
					egui::StrokeKind::Middle,
				);
				for y in [-4., 0., 4.] {
					path(&[(-7., y), (-4., y)]);
				}
				path(&[(-1., -3.), (3., -3.)]);
			}
			Self::History => {
				p.line(
					(0..=30)
						.map(|i| c + egui::Vec2::angled(-2.87 + i as f32 * 0.18) * 6.7)
						.collect(),
					s,
				);
				path(&[(-7., -6.), (-7., -1.), (-2., -1.)]);
				path(&[(0., -4.), (0., 0.), (3., 2.)]);
			}
			Self::Queue => {
				for y in [-4.5, 0., 4.5] {
					p.circle_filled(at(-6., y), 1., color);
					path(&[(-3., y), (7., y)]);
				}
			}
			Self::Pin => {
				path(&[(1., -7.), (7., -1.)]);
				path(&[
					(2., -6.),
					(-2., -2.),
					(-5., -2.),
					(2., 5.),
					(2., 2.),
					(6., -2.),
				]);
				path(&[(-1.5, 1.5), (-6.5, 6.5)]);
			}
			Self::More => {
				for x in [-5., 0., 5.] {
					p.circle_filled(at(x, 0.), 1.4, color);
				}
			}
			Self::Pause => {
				for x in [-3., 3.] {
					p.rect_filled(Rect::from_center_size(at(x, 0.), vec2(3., 12.)), 1., color);
				}
			}
			Self::Stop => {
				p.rect_filled(Rect::from_center_size(c, vec2(11., 11.)), 2., color);
			}
			Self::Resume => {
				p.add(Shape::convex_polygon(
					vec![at(-4., -6.), at(6., 0.), at(-4., 6.)],
					color,
					Stroke::NONE,
				));
			}
			Self::Discard => {
				path(&[(-5., -5.), (5., 5.)]);
				path(&[(-5., 5.), (5., -5.)]);
			}
			Self::Mention => {
				p.text(c, Align2::CENTER_CENTER, "@", theme::medium(17.), color);
			}
			Self::Folder => {
				path(&[
					(-7., -4.),
					(-7., -5.),
					(-6., -6.),
					(-2., -6.),
					(0., -4.),
					(6., -4.),
					(7., -3.),
					(7., 5.),
					(6., 6.),
					(-6., 6.),
					(-7., 5.),
					(-7., -4.),
				]);
				path(&[(-7., -1.), (7., -1.)]);
			}
			Self::Levels => {
				for (x, h) in [(-5., 3.), (-1., 6.), (3., 10.), (7., 14.)] {
					p.rect_filled(
						Rect::from_min_size(at(x - 2., 7. - h), vec2(2.5, h)),
						1.,
						color,
					);
				}
			}
			Self::Audio => {
				for (x, h) in [(-6., 2.), (-3., 4.), (0., 7.), (3., 3.), (6., 1.5)] {
					p.line_segment([at(x, -h), at(x, h)], s);
				}
			}
			Self::Settings => {
				for (x, y) in [(2.5, -3.), (-2.5, 3.)] {
					p.line_segment([at(-7., y), at(x - 2., y)], s);
					p.circle_stroke(at(x, y), 2., s);
					p.line_segment([at(x + 2., y), at(7., y)], s);
				}
			}
			Self::Star(on) => {
				let points: Vec<_> = (0..10)
					.map(|i| {
						c + egui::Vec2::angled((i as f32 * 0.2 - 0.5) * std::f32::consts::PI)
							* if i % 2 == 0 { 7.5 } else { 3.8 }
					})
					.collect();
				if on {
					let mut mesh = egui::Mesh::default();
					mesh.colored_vertex(c, color);
					for &point in &points {
						mesh.colored_vertex(point, color);
					}
					for i in 0..10 {
						mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
					}
					p.add(mesh);
				}
				p.add(Shape::closed_line(points, s));
			}
			Self::Refresh => {
				p.add(Shape::line(
					(0..=24)
						.map(|i| c + egui::Vec2::angled(0.45 + i as f32 * 0.23) * 6.)
						.collect(),
					s,
				));
				path(&[(1., -2.), (6., -2.), (6., -7.)]);
			}
			Self::Check => path(&[(-5., 0.), (-1., 4.), (6., -4.)]),
			Self::Up => {
				let stroke = Stroke::new(2., color);
				p.line_segment([at(0., 7.), at(0., -6.)], stroke);
				p.line(vec![at(-6., -1.), at(0., -7.), at(6., -1.)], stroke);
			}
		}
	}
}

pub(super) fn target(ui: &mut Ui, width: f32, height: f32, name: &str) -> Response {
	let (_, r) = ui.allocate_exact_size(vec2(width, height), Sense::click());
	r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name));
	r.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn surface(ui: &Ui, r: &Response, open: bool) -> Color32 {
	if open || r.hovered() || r.has_focus() {
		ui.painter().rect_filled(
			r.rect,
			theme::RADIUS_LG,
			if open || r.has_focus() {
				theme::ACCENT_DIM
			} else {
				theme::BG_HOVER
			},
		);
		if open || r.has_focus() {
			theme::ACCENT_TEXT
		} else {
			theme::TEXT
		}
	} else {
		theme::TEXT_DIM
	}
}

pub(super) fn icon(ui: &mut Ui, icon: Icon, name: &str, size: f32) -> Response {
	let r = target(ui, size, size, name);
	let color = surface(ui, &r, false);
	icon.paint(
		ui.painter(),
		r.rect.center(),
		if matches!(icon, Icon::Star(true)) {
			theme::SOLO
		} else {
			color
		},
	);
	r
}

pub(super) fn refresh(ui: &mut Ui, loading: bool) -> Response {
	ui.add_enabled(!loading, |ui: &mut Ui| {
		if !loading {
			return icon(ui, Icon::Refresh, tr("Refresh"), 28.);
		}
		let r = target(ui, 28., 28., tr("Refresh"));
		egui::Spinner::new().paint_at(ui, r.rect.shrink(5.));
		r
	})
	.on_hover_text(tr("Refresh"))
	.on_disabled_hover_text(tr("Loading models…"))
}

pub(super) fn send(ui: &mut Ui, enabled: bool) -> bool {
	let r = ui.add_enabled(enabled, |ui: &mut Ui| {
		let r = target(ui, HEIGHT, HEIGHT, tr("Send"));
		let c = r.rect.center();
		let bg = if !enabled {
			theme::BG_PRESSED
		} else if r.is_pointer_button_down_on() {
			theme::ACCENT_PRESS
		} else if r.hovered() || r.has_focus() {
			theme::ACCENT_HOVER
		} else {
			theme::ACCENT
		};
		ui.painter().circle_filled(c, HEIGHT / 2., bg);
		Icon::Up.paint(
			ui.painter(),
			c,
			if enabled {
				theme::TEXT_ON_ACCENT
			} else {
				theme::TEXT
			},
		);
		r
	});
	r.on_hover_text(tr("Send (Enter)"))
		.on_disabled_hover_text(tr("Enter sends, Shift+Enter new line"))
		.clicked()
}

pub(super) fn text(ui: &Ui, rect: Rect, value: &str, font: FontId, color: Color32) {
	let mut job = egui::text::LayoutJob::simple_singleline(value.into(), font, color);
	job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.));
	let galley = ui.painter().layout_job(job);
	ui.painter().with_clip_rect(rect).galley(
		pos2(rect.left(), rect.center().y - galley.size().y / 2.),
		galley,
		color,
	);
}

pub(super) fn width(ui: &Ui, text: &str, font: FontId) -> f32 {
	ui.painter()
		.layout_no_wrap(text.into(), font, theme::TEXT)
		.size()
		.x
		.ceil()
}

fn dropdown(ui: &mut Ui, label: &str, value: &str, size: f32, symbol: Option<Icon>) -> Response {
	let r = target(ui, size, HEIGHT, label);
	let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&r));
	ui.ctx().accesskit_node_builder(r.id, |node| {
		node.set_expanded(open);
		node.set_description(value);
	});
	let color = surface(ui, &r, open);
	let mut rect = r.rect.shrink2(vec2(7., 0.));
	let tip = rect.right_center() - vec2(4., 0.);
	let d = if open { -2. } else { 2. };
	ui.painter().add(Shape::line(
		vec![tip + vec2(-4., -d), tip + vec2(0., d), tip + vec2(4., -d)],
		Stroke::new(1.5, color),
	));
	rect.max.x -= 14.;
	if let Some(icon) = symbol {
		icon.paint(ui.painter(), rect.left_center() + vec2(7., 0.), color);
		rect.min.x += 20.;
	}
	if rect.width() > 10. {
		text(
			ui,
			rect,
			value,
			theme::medium(12.5),
			if symbol.is_none() && !open {
				theme::TEXT
			} else {
				color
			},
		);
	}
	r.on_hover_text(format!("{label}\n{value}"))
}

pub(super) fn effort_label(effort: Effort, provider: ProviderKind) -> &'static str {
	if provider == ProviderKind::Codex && effort == Effort::Off {
		tr("Auto")
	} else {
		effort.label(provider)
	}
}

pub(super) fn selectors(
	ui: &mut Ui,
	model: &str,
	effort: Effort,
	provider: ProviderKind,
) -> (Response, Response) {
	let effort = effort_label(effort, provider);
	let available = ui.available_width() - ui.spacing().item_spacing.x;
	let effort_width = width(ui, effort, theme::medium(12.5)) + 50.;
	let effort_width = if available - effort_width >= 88. {
		effort_width
	} else {
		44.
	};
	let model_width = (available - effort_width)
		.min(width(ui, model, theme::medium(12.5)) + 30.)
		.max(32.);
	let model = dropdown(ui, tr("Choose a model"), model, model_width, None);
	let levels = dropdown(
		ui,
		tr("Reasoning"),
		effort,
		effort_width,
		Some(Icon::Levels),
	);
	(model, levels)
}

pub(super) fn popup(button: &Response, anchor: Rect, width: f32) -> Popup<'static> {
	Popup::from_toggle_button_response(button)
		.anchor(anchor)
		.align(RectAlign::TOP_START)
		.align_alternatives(&[])
		.close_behavior(PopupCloseBehavior::CloseOnClickOutside)
		.gap(6.)
		.width(width)
		.frame(
			Frame::new()
				.fill(theme::BG_RAISED)
				.stroke(Stroke::new(1., theme::BORDER_STRONG))
				.corner_radius(theme::RADIUS_XL)
				.inner_margin(Margin::same(10))
				.shadow(theme::FLOATING_SHADOW),
		)
}

pub(super) fn focus_draft(ui: &Ui) {
	ui.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
	ui.request_repaint();
}

/// Keep the provider, budget and consent policy visible outside the editable text.
pub(super) fn status(ui: &mut Ui, state: &mut AppState, anchor: Rect) {
	let codex = state.ai.settings.provider == ProviderKind::Codex;
	let name = state.ai.settings.provider.name();
	let label = if codex {
		tr("Codex settings…")
	} else {
		tr("AI settings…")
	};
	ui.allocate_ui_with_layout(
		vec2(ui.available_width(), 24.),
		Layout::left_to_right(Align::Center),
		|ui| {
			let r = target(
				ui,
				(width(ui, name, theme::small()) + 34.).min(ui.available_width() * 0.48),
				24.,
				label,
			);
			let color = surface(ui, &r, false);
			Icon::Settings.paint(ui.painter(), r.rect.left_center() + vec2(12., 0.), color);
			let mut rect = r.rect;
			rect.min.x += 26.;
			text(ui, rect, name, theme::small(), color);
			if r.on_hover_text(label).clicked() {
				state.ai.settings_open = true;
			}
			ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
				let s = &state.ai.settings;
				if !codex {
					ui.add(egui::Label::new(meta(budget(s))).truncate());
					return;
				}
				let mode = match s.audio_permission {
					AudioPermission::Ask => tr("Ask"),
					AudioPermission::Block => tr("Block"),
					AudioPermission::AllowAll => tr("Allow all"),
				};
				let label = tr("Audio sharing");
				let caption = format!("{label} · {mode}");
				let mode_width = width(ui, mode, theme::medium(11.5));
				let button = target(
					ui,
					(width(ui, label, theme::small()) + 8. + mode_width + 44.)
						.min(ui.available_width()),
					24.,
					&caption,
				);
				let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&button));
				let color = surface(ui, &button, open);
				let color = if s.audio_permission == AudioPermission::AllowAll {
					theme::WARNING
				} else {
					color
				};
				let mut rect = button.rect;
				Icon::Audio.paint(ui.painter(), rect.left_center() + vec2(13., 0.), color);
				rect.min.x += 26.;
				rect.max.x -= 18.;
				// Preserve the actual policy even when a translated label is long.
				let split = (rect.right() - mode_width).max(rect.left());
				if split - rect.left() > 20. {
					text(
						ui,
						rect.with_max_x(split - 8.),
						label,
						theme::small(),
						color,
					);
				}
				text(ui, rect.with_min_x(split), mode, theme::medium(11.5), color);
				let c = button.rect.right_center() - vec2(10., 0.);
				ui.painter().add(Shape::line(
					vec![c + vec2(-3.5, -1.5), c + vec2(0., 2.), c + vec2(3.5, -1.5)],
					Stroke::new(1.3, color),
				));
				ui.ctx()
					.accesskit_node_builder(button.id, |node| node.set_expanded(open));
				let width = anchor.width().min(380.);
				let anchor = anchor.with_min_x(anchor.right() - width);
				let button = button.on_hover_text(&caption);
				let prev = state.ai.settings.audio_permission;
				let shown = popup(&button, anchor, width).show(|ui| {
					ui.set_width(width - 22.);
					ui.spacing_mut().item_spacing.y = 6.;
					let height = (anchor.top() - ui.ctx().content_rect().top() - 45.).max(60.);
					egui::ScrollArea::vertical()
						.max_height(height)
						.auto_shrink([false, true])
						.show(ui, |ui| {
							permission::settings(
								ui,
								&mut state.ai.settings.audio_permission,
								&state.ai.listening,
							);
						});
					if prev != state.ai.settings.audio_permission {
						ui.close();
					}
				});
				if shown.is_some()
					&& (prev != state.ai.settings.audio_permission
						|| ui.input(|i| i.key_pressed(egui::Key::Escape)))
				{
					focus_draft(ui);
				}
			});
		},
	);
}
