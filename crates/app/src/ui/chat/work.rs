//! Producer controls. Keep the lists and the memory editor out of the transcript
//! so opening one doesn't move the reader or push the composer off screen.

use std::time::{Duration, SystemTime};

use egui::{
	Button, Frame, Id, Label, Margin, Popup, PopupCloseBehavior, RichText, ScrollArea, Stroke, Ui,
	vec2,
};

use super::composer;
use crate::i18n::{tr, trf};
use crate::state::{AppState, ai::checkpoint::Checkpoint, start};
use crate::theme;

pub(super) fn bar(ui: &mut Ui, state: &mut AppState) {
	let toolbar = Frame::new()
		.inner_margin(Margin::symmetric(super::GUTTER, 0))
		.show(ui, |ui| {
			ui.spacing_mut().item_spacing = vec2(4., 4.);
			ui.spacing_mut().button_padding = vec2(6., 3.);
			// A conversation change must also dismiss any pending restore or editor.
			ui.push_id(("producer-work", state.ai.conversation_id()), |ui| {
				ui.horizontal_wrapped(|ui| controls(ui, state));
				if state.ai.work.paused && !state.ai.busy() {
					paused(ui, state);
				}
				if let Some(notice) = &state.ai.work.notice {
					ui.add(Label::new(super::meta(notice).color(theme::WARNING)).wrap());
				}
			});
		});
	// The composer is laid out first. Only now do we know the space between
	// its plan strip and the controls (including Pause and Stop) above history.
	if !state.ai.work.plan.is_empty()
		&& let Some(strip) = ui.ctx().read_response(plan_id(state))
	{
		plan_popup(&strip, toolbar.response.rect.bottom(), state);
	}
}

fn controls(ui: &mut Ui, state: &mut AppState) {
	popup(ui, "chats", tr("Chats"), |ui, list| {
		conversations(ui, state, list)
	});
	popup(ui, "memory", tr("Memory"), |ui, draft| {
		memory(ui, state, draft)
	});
	popup(ui, "checkpoints", tr("Checkpoints"), |ui, shelf| {
		checkpoints(ui, state, shelf)
	});
	let count = state.ai.work.queue.len();
	if count > 0 {
		let label = trf("Queue {n}", &[("n", &count)]);
		popup(ui, "queue", &label, |ui, ()| queue(ui, state));
	}
}

fn paused(ui: &mut Ui, state: &mut AppState) {
	ui.horizontal(|ui| {
		ui.label(RichText::new(tr("Paused")).color(theme::WARNING));
		ui.add(Label::new(super::meta(&state.ai.work.request)).truncate());
	});
	if state.ai.work.changed {
		ui.label(RichText::new(tr("The project changed since you paused.")).color(theme::WARNING));
	}
	ui.horizontal_wrapped(|ui| {
		if theme::primary_button(ui, tr("Resume")).clicked() {
			state.producer_resume();
		}
		if ui.button(tr("Discard task")).clicked() {
			state.producer_cancel();
		}
	});
}

/// Keep one temporary value for the lifetime of the open popup. Move it out of
/// egui memory while drawing, so disk access and UI calls never hold its lock.
fn popup<T: Default + Clone + Send + Sync + 'static>(
	ui: &mut Ui,
	key: &str,
	label: &str,
	show: impl FnOnce(&mut Ui, &mut T),
) {
	let id = ui.make_persistent_id(key);
	let open = Popup::is_id_open(ui.ctx(), id);
	let button = ui.add(Button::new(label).selected(open));
	ui.ctx()
		.accesskit_node_builder(button.id, |node| node.set_expanded(open));
	if !open && !button.clicked() {
		return;
	}
	let mut value = ui
		.data_mut(|d| d.remove_temp::<T>(id))
		.filter(|_| open)
		.unwrap_or_default();
	let width = (ui.ctx().content_rect().width() - 40.).clamp(0., 320.);
	Popup::from_toggle_button_response(&button)
		.id(id)
		.close_behavior(PopupCloseBehavior::CloseOnClickOutside)
		.frame(Frame::popup(ui.style()).inner_margin(Margin::same(10)))
		.gap(4.)
		.width(width)
		.show(|ui| {
			ui.set_width(width);
			ui.spacing_mut().item_spacing = vec2(6., 6.);
			show(ui, &mut value);
		});
	if Popup::is_id_open(ui.ctx(), id) {
		ui.data_mut(|d| d.insert_temp(id, value));
	}
}

fn scroll(ui: &mut Ui, key: &str, body: impl FnOnce(&mut Ui)) {
	ScrollArea::vertical()
		.id_salt(key)
		.max_height((ui.ctx().content_rect().height() * 0.45).min(320.))
		.auto_shrink([false, true])
		.show(ui, body);
}

fn conversations(ui: &mut Ui, state: &mut AppState, list: &mut Option<Vec<(String, String)>>) {
	let enabled = !state.ai.busy();
	if ui
		.add_enabled(enabled, Button::new(tr("New conversation")))
		.clicked()
	{
		state.ai.clear();
		ui.close();
		return;
	}
	let chats = list.get_or_insert_with(|| state.producer_conversations());
	if chats.is_empty() {
		ui.label(super::meta(tr("No saved conversations.")));
		return;
	}
	ui.separator();
	scroll(ui, "conversations", |ui| {
		for (id, title) in chats.iter() {
			let current = id == &state.ai.work.id;
			let row = Button::selectable(current, title).wrap();
			if ui.add_enabled(enabled, row).clicked() {
				if !current {
					state.switch_producer(id);
				}
				ui.close();
				break;
			}
		}
	});
}

#[derive(Clone, Default)]
struct MemoryEditor {
	draft: Option<String>,
	failed: bool,
}

fn memory(ui: &mut Ui, state: &mut AppState, editor: &mut MemoryEditor) {
	let opening = editor.draft.is_none();
	let value = editor
		.draft
		.get_or_insert_with(|| state.ai.work.memory.clone());
	let label = ui.label(RichText::new(tr("Project memory")).font(theme::heading()));
	ui.label(super::meta(tr(
		"These notes are shared with the producer in this project.",
	)));
	scroll(ui, "notes", |ui| {
		let edit = ui
			.add(
				egui::TextEdit::multiline(value)
					.desired_rows(5)
					.desired_width(f32::INFINITY),
			)
			.labelled_by(label.id);
		if opening {
			edit.request_focus();
		}
		if edit.changed() {
			editor.failed = false;
		}
	});
	ui.horizontal_wrapped(|ui| {
		if ui.button(tr("Cancel")).clicked() {
			ui.close();
		}
		if ui
			.add_enabled(value != &state.ai.work.memory, Button::new(tr("Save")))
			.clicked()
		{
			editor.failed = !state.save_producer_memory(value);
			if !editor.failed {
				ui.close();
			}
		}
	});
	// The popup covers the normal notice at the top of the transcript.
	if editor.failed
		&& let Some(message) = &state.ai.work.notice
	{
		ui.add(Label::new(super::meta(message).color(theme::WARNING)).truncate());
	}
}

fn plan_id(state: &AppState) -> Id {
	Id::new(("producer-plan", state.ai.conversation_id()))
}

pub(super) fn plan_strip(ui: &mut Ui, state: &AppState) {
	let work = &state.ai.work;
	let total = work.plan.len();
	if total == 0 {
		return;
	}
	let done = work.completed.min(total);
	let title = work
		.plan
		.get(done)
		.map(String::as_str)
		.unwrap_or_else(|| tr("All steps complete"));
	let (_, row) = ui.allocate_space(vec2(ui.available_width(), 30.));
	let rect = row.shrink2(vec2((row.width() * 0.2).min(10.), 0.));
	let strip = ui
		.interact(rect, plan_id(state), egui::Sense::click())
		.on_hover_cursor(egui::CursorIcon::PointingHand);
	let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&strip));
	strip.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::WidgetType::Button,
			ui.is_enabled(),
			trf("Plan {done}/{total}", &[("done", &done), ("total", &total)]),
		)
	});
	ui.ctx().accesskit_node_builder(strip.id, |node| {
		node.set_description(title);
		node.set_expanded(open);
	});

	let p = ui.painter().with_clip_rect(rect);
	let selected = open || strip.has_focus();
	let fill = if selected {
		theme::ACCENT_DIM
	} else if strip.hovered() {
		theme::BG_HOVER
	} else {
		theme::BG_WIDGET
	};
	let border = if selected {
		theme::ACCENT
	} else {
		theme::BORDER_STRONG
	};
	// Share the lower edge with the editor stroke.
	p.rect(
		rect.with_max_y(rect.bottom() + 1.),
		egui::CornerRadius {
			nw: theme::RADIUS_XL,
			ne: theme::RADIUS_XL,
			..Default::default()
		},
		fill,
		Stroke::new(1., border),
		egui::StrokeKind::Inside,
	);
	let tip = rect.right_center() - vec2(15., 0.);
	let dy = if open { 2. } else { -2. };
	p.line(
		vec![
			tip + vec2(-4., -dy),
			tip + vec2(0., dy),
			tip + vec2(4., -dy),
		],
		Stroke::new(1.5, theme::TEXT_DIM),
	);
	let count = p.text(
		tip - vec2(14., 0.),
		egui::Align2::RIGHT_CENTER,
		format!("{done}/{total}"),
		theme::mono_medium(11.5),
		if done == total {
			theme::PLAYING
		} else {
			theme::TEXT_DIM
		},
	);
	let center = rect.left_center() + vec2(17., 0.);
	if count.left() > center.x + 12. {
		plan_indicator(&p, center, done, total, work.paused);
	}
	let caption = rect
		.with_min_x(center.x + 15.)
		.with_max_x(count.left() - 10.);
	if caption.width() > 10. {
		composer::text(ui, caption, title, theme::medium(12.5), theme::TEXT);
	}
}

fn plan_indicator(p: &egui::Painter, center: egui::Pos2, done: usize, total: usize, paused: bool) {
	if done == total {
		p.circle_filled(center, 8., theme::PLAYING);
		composer::Icon::Check.paint(p, center, theme::TEXT_ON_COLOR);
		return;
	}
	let color = if paused {
		theme::WARNING
	} else {
		theme::ACCENT
	};
	p.circle_stroke(center, 6., Stroke::new(2., theme::BORDER_STRONG));
	if done == 0 {
		p.circle_filled(center, 2.5, color);
	} else {
		let sweep = std::f32::consts::TAU * done as f32 / total as f32;
		let arc = (0..=24)
			.map(|i| {
				let angle = sweep * i as f32 / 24.;
				center + vec2(angle.sin(), -angle.cos()) * 6.
			})
			.collect();
		p.line(arc, Stroke::new(2., color));
	}
}

fn plan_popup(strip: &egui::Response, controls_bottom: f32, state: &AppState) {
	// Match the padding and stroke on both sides of composer::popup.
	const MARGINS: f32 = 2. * (10. + 1.);
	const GAP: f32 = 6.;
	let work = &state.ai.work;
	let width = strip.rect.width();
	let popup = composer::popup(strip, strip.rect, width);
	if !popup.is_open() && !strip.clicked() {
		return;
	}
	let height = (strip.rect.top() - controls_bottom - MARGINS - 2. * GAP).min(260.);
	if height <= 0. || width <= MARGINS {
		Popup::close_id(&strip.ctx, popup.get_id());
		return;
	}
	popup.show(|ui| {
		ui.set_width(width - MARGINS);
		ui.set_max_height(height);
		ui.spacing_mut().item_spacing.y = 6.;
		ScrollArea::vertical()
			.id_salt("steps")
			.min_scrolled_height(0.)
			.auto_shrink([false, true])
			.show(ui, |ui| {
				for (index, step) in work.plan.iter().enumerate() {
					let number = index + 1;
					let line = if index < work.completed {
						RichText::new(format!("✔ {number}. {step}")).color(theme::TEXT_DIM)
					} else if index == work.completed {
						RichText::new(format!("{number}. {step}")).color(theme::ACCENT_TEXT)
					} else {
						RichText::new(format!("{number}. {step}")).color(theme::TEXT)
					};
					let row = ui.add(Label::new(line).wrap());
					if strip.clicked() && index == work.completed {
						row.scroll_to_me(None);
					}
				}
			});
	});
}

fn queue(ui: &mut Ui, state: &mut AppState) {
	let ready = !state.ai.busy() && !state.ai.work.paused && !state.ai.work.pausing;
	if ui.add_enabled(ready, Button::new(tr("Run next"))).clicked() && state.producer_run_next() {
		ui.close();
		return;
	}
	ui.separator();
	let mut remove = None;
	scroll(ui, "requests", |ui| {
		for (index, item) in state.ai.work.queue.iter().enumerate() {
			ui.push_id((index, &item.text), |ui| {
				ui.horizontal_top(|ui| {
					let label = trf("Remove #{n}", &[("n", &(index + 1))]);
					let button = ui.button(label);
					ui.ctx().accesskit_node_builder(button.id, |node| {
						node.set_description(item.text.as_str())
					});
					if button.clicked() {
						remove = Some(index);
					}
					ui.add(Label::new(&item.text).wrap());
				});
			});
		}
	});
	if let Some(index) = remove {
		state.producer_dequeue(index);
		if state.ai.work.queue.is_empty() {
			ui.close();
		}
	}
}

#[derive(Clone, Default)]
struct Checkpoints {
	list: Option<Vec<Checkpoint>>,
	restore: Option<String>,
	error: Option<&'static str>,
}

fn checkpoints(ui: &mut Ui, state: &mut AppState, shelf: &mut Checkpoints) {
	let can_restore = !state.ai.busy() && !state.is_recording();
	let list = shelf
		.list
		.get_or_insert_with(|| state.producer_checkpoints());
	if let Some(id) = &shelf.restore
		&& let Some((index, entry)) = list.iter().enumerate().find(|(_, c)| c.id == *id)
	{
		ui.label(RichText::new(tr("Restore checkpoint?")).font(theme::heading()));
		scroll(ui, "target", |ui| {
			checkpoint_details(ui, index, entry);
			ui.label(tr(
				"This replaces the project. A checkpoint of the current version will be saved first.",
			));
		});
		let restore = ui
			.horizontal_wrapped(|ui| {
				if ui.button(tr("Cancel")).clicked() {
					shelf.restore = None;
				}
				ui.add_enabled_ui(can_restore, |ui| {
					theme::danger_button(ui, tr("Restore")).clicked()
				})
				.inner
			})
			.inner;
		if restore {
			if state.producer_restore(&entry.id) {
				ui.close();
			} else {
				// Another session can prune a checkpoint while the list is open.
				shelf.list = None;
				shelf.restore = None;
				shelf.error = Some(tr("Could not restore checkpoint."));
			}
		}
		return;
	}
	if ui
		.add_enabled(!state.ai.busy(), Button::new(tr("Create checkpoint")))
		.clicked()
	{
		if state.producer_checkpoint() {
			*list = state.producer_checkpoints();
			shelf.error = None;
		} else {
			shelf.error = Some(tr("Could not create checkpoint."));
		}
	}
	if let Some(error) = shelf.error {
		ui.label(super::meta(error).color(theme::WARNING));
	}
	if list.is_empty() {
		ui.label(super::meta(tr("No checkpoints yet.")));
		return;
	}
	ui.separator();
	scroll(ui, "saved", |ui| {
		for (index, entry) in list.iter().enumerate() {
			ui.horizontal_top(|ui| {
				let button = ui.add_enabled(can_restore, Button::new(tr("Restore…")));
				ui.ctx().accesskit_node_builder(button.id, |node| {
					node.set_description(format!("#{} · {}", index + 1, entry.label));
				});
				if button.clicked() {
					shelf.error = None;
					shelf.restore = Some(entry.id.clone());
				}
				ui.vertical(|ui| checkpoint_details(ui, index, entry));
			});
		}
	});
}

// Several manual checkpoints can share a label and even the same relative time.
// Repeat the list position on confirmation, but always restore by immutable ID.
fn checkpoint_details(ui: &mut Ui, index: usize, entry: &Checkpoint) {
	ui.add(Label::new(RichText::new(&entry.label).color(theme::TEXT)).wrap());
	let mut detail = format!("#{}", index + 1);
	if let Some(at) = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(entry.timestamp)) {
		detail.push_str(" · ");
		detail.push_str(&start::when(at, SystemTime::now()));
	}
	ui.label(super::meta(detail));
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui::{Align, Layout};
	use egui_kittest::{
		Harness,
		kittest::{NodeT, Queryable},
	};

	fn harness() -> Harness<'static, AppState> {
		let mut h = Harness::builder()
			.with_size(vec2(300., 360.))
			.build_ui_state(
				|ui, state: &mut AppState| {
					if theme::needs_apply(ui.ctx()) {
						theme::apply(ui.ctx());
						ui.ctx().request_discard("fonts");
						return;
					}
					ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
						if !state.ai.work.plan.is_empty() {
							ui.add_space(96.); // draft and send controls
							ui.allocate_ui_with_layout(
								vec2(ui.available_width(), 30.),
								Layout::top_down(Align::Min),
								|ui| plan_strip(ui, state),
							);
						}
						ui.vertical(|ui| bar(ui, state));
					});
				},
				AppState::headless(),
			);
		h.run_steps(3);
		h
	}

	fn click(h: &mut Harness<'_, AppState>, label: &str) {
		h.get_by_label(label).click();
		h.run_steps(4);
	}

	#[test]
	fn chats_switches_between_in_memory_drafts() {
		let mut h = harness();
		h.state_mut().ai.input = "Bridge draft".into();
		click(&mut h, "Chats");
		click(&mut h, "New conversation");
		assert!(h.state().ai.input.is_empty());
		h.state_mut().ai.input = "Chorus draft".into();
		for title in ["Bridge draft", "Chorus draft"] {
			click(&mut h, "Chats");
			click(&mut h, title);
			assert_eq!(h.state().ai.input, title);
		}
	}

	#[test]
	fn removing_one_queued_request_preserves_the_others_while_paused() {
		let mut h = harness();
		h.state_mut().ai.work.paused = true;
		for text in ["Add drums", "Try strings"] {
			assert!(h.state_mut().submit_producer(text, "", false));
		}
		h.run_steps(3);
		click(&mut h, "Queue 2");
		assert!(h.get_by_label("Run next").accesskit_node().is_disabled());
		click(&mut h, "Remove #1");
		assert_eq!(h.state().ai.work.queue.len(), 1);
		assert_eq!(h.state().ai.work.queue[0].text, "Try strings");
		h.key_press(egui::Key::Escape);
		h.run_steps(3);
		click(&mut h, "Discard task");
		click(&mut h, "Queue 1");
		assert!(!h.get_by_label("Run next").accesskit_node().is_disabled());
	}

	#[test]
	fn memory_is_only_changed_by_save() {
		let mut h = harness();
		for (notes, action) in [("Discard me", "Cancel"), ("Keep the piano", "Save")] {
			click(&mut h, "Memory");
			h.input_mut().events.push(egui::Event::Text(notes.into()));
			h.run_steps(3);
			assert!(h.query_all_by_value(notes).next().is_some());
			assert!(h.state().ai.work.memory.is_empty());
			click(&mut h, action);
		}
		assert_eq!(h.state().ai.work.memory, "Keep the piano");
	}

	#[test]
	fn paused_plan_fits_the_drawer_and_opens_from_the_keyboard() {
		let mut h = harness();
		let work = &mut h.state_mut().ai.work;
		work.request = "Keep the tempo and add a bridge. ".repeat(100);
		work.plan = vec!["Read the project".into(), "Add a bridge".into()];
		work.completed = 1;
		work.paused = true;
		work.changed = true;
		h.run_steps(3);
		assert!(h.query_by_label_contains("project changed").is_some());
		assert!(h.query_by_label_contains("Read the project").is_none());
		for label in ["Resume", "Discard task"] {
			let rect = h.get_by_label(label).rect();
			assert!(
				rect.right() <= 300. && rect.bottom() < 160.,
				"{label}: {rect:?}"
			);
		}
		let plan = h.get_by_label("Plan 1/2");
		let strip = plan.rect();
		assert_eq!(strip.height(), 30.);
		assert!(strip.top() > 200. && strip.right() <= 300., "{strip:?}");
		assert_eq!(
			plan.accesskit_node().description().as_deref(),
			Some("Add a bridge")
		);
		plan.focus();
		h.run_steps(2);
		h.key_press(egui::Key::Enter);
		h.run_steps(3);
		let controls = h.get_by_label("Discard task").rect();
		for step in ["Read the project", "Add a bridge"] {
			let row = h.get_by_label_contains(step).rect();
			assert!(
				row.top() > controls.bottom() && row.bottom() < strip.top(),
				"{row:?}"
			);
		}
		h.key_press(egui::Key::Escape);
		h.run_steps(3);
		assert!(h.query_by_label_contains("Read the project").is_none());
	}

	#[test]
	fn plan_completion_keeps_the_same_bounds_as_a_long_step() {
		let mut h = harness();
		let step = "Check the balance of the vocal harmonies in the last chorus. ".repeat(10);
		h.state_mut().ai.work.plan = vec![step.clone()];
		h.run_steps(3);
		let active = h.get_by_label("Plan 0/1");
		let strip = active.rect();
		assert_eq!(active.accesskit_node().description(), Some(step));
		h.state_mut().ai.work.completed = 1;
		h.run_steps(3);
		let done = h.get_by_label("Plan 1/1");
		assert_eq!(done.rect(), strip);
		assert_eq!(
			done.accesskit_node().description().as_deref(),
			Some("All steps complete")
		);
	}

	#[test]
	fn restoring_requires_fresh_confirmation_and_keeps_a_backup() {
		let dir = tempfile::tempdir().unwrap();
		let mut h = harness();
		h.state_mut().enable_producer(dir.path().to_owned());
		let original = h.state().project().clone();
		click(&mut h, "Checkpoints");
		click(&mut h, "Create checkpoint");
		h.state_mut().set_tempo_at_playhead(88.);
		let edited = h.state().project().clone();
		assert_ne!(original, edited);
		click(&mut h, "Restore…");
		assert!(h.query_by_label("Manual checkpoint").is_some());
		assert!(h.query_by_label_contains("current version").is_some());
		click(&mut h, "Cancel");
		click(&mut h, "Restore…");
		h.key_press(egui::Key::Escape);
		h.run_steps(3);
		click(&mut h, "Checkpoints");
		assert!(h.query_by_label("Restore").is_none());
		assert_eq!(h.state().project(), &edited);
		assert_eq!(h.state().producer_checkpoints().len(), 1);
		click(&mut h, "Restore…");
		click(&mut h, "Restore");
		assert_eq!(h.state().project(), &original);
		let edited_hash = crate::state::ai::checkpoint::fingerprint(&edited);
		assert!(
			h.state()
				.producer_checkpoints()
				.iter()
				.any(|c| c.fingerprint == edited_hash)
		);
	}
}
