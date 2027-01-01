//! The producer's @ completion stays attached to the multiline editor. Only
//! entries picked by the user have an identity, and those are checked again
//! against the current project on submission.

use std::ops::Range;

use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::text_edit::TextEditOutput;
use egui::{Align, Event, Frame, Id, Key, Margin, Modifiers, Rect, Stroke, TextBuffer, Ui, vec2};

use super::INPUT_ID;
use super::composer::{self, Icon};
use crate::i18n::tr;
use crate::state::AppState;
use crate::state::ai::assets::{self, Asset, Assets};
use crate::theme;

const IMPORTS: &str = "ai-open-imports";

fn copy_hint() -> &'static str {
	tr("Copy the file to Audio/Imports, then select it with @.")
}

/// History rows borrow the transcript immutably. Defer the command until the
/// visible rows have been drawn. Never use a path from the model or the error.
pub(super) fn imports_hint(ui: &mut Ui, message: &str) {
	if message.contains("outside the session folder")
		|| message.contains("outside the project")
		|| message.contains("Audio/Imports")
	{
		ui.label(super::meta(copy_hint()));
		if ui.button(tr("Open folder")).clicked() {
			ui.data_mut(|d| d.insert_temp(Id::new(IMPORTS), true));
		}
	}
}

#[derive(Default)]
pub(super) struct Mentions {
	conversation: Option<u64>,
	assets: Assets,
	selected: Vec<(String, Asset)>,
	picker: Option<Picker>,
	error: Option<String>,
}

struct Picker {
	/// Byte range starting at @ and ending at the caret, never the entire draft.
	range: Range<usize>,
	/// Keep keyboard navigation on the same asset when a disk scan finishes.
	highlight: Option<String>,
	reset_scroll: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
	Move(isize),
	Accept,
	Dismiss,
	Submit { steer: bool },
}

impl Mentions {
	/// Bind persisted IDs to this instance of the conversation before painting
	/// the draft or handling a key. Never reuse the previous editor's undo stack.
	fn restore(&mut self, ui: &Ui, state: &AppState) {
		let id = state.ai.conversation_id();
		if self.conversation == Some(id) {
			return;
		}
		if self.conversation.is_some() {
			egui::text_edit::TextEditState::default().store(ui.ctx(), Id::new(INPUT_ID));
		}
		*self = Self {
			conversation: Some(id),
			..Self::default()
		};
		if let Some(rows) = state.ai.work.draft_targets.as_array() {
			for row in rows {
				match Asset::restore(state, row) {
					Ok(asset) => self.selected.push((asset.mention(), asset)),
					Err(error) => self.error = Some(error),
				}
			}
		}
	}

	fn save_selection(&self, state: &mut AppState) {
		state.ai.work.draft_targets = if self.selected.is_empty() {
			serde_json::Value::Null
		} else {
			serde_json::Value::Array(self.selected.iter().map(|(_, a)| a.snapshot()).collect())
		};
	}

	fn prune_selection(&mut self, state: &mut AppState) {
		if self.selected.is_empty() {
			return;
		}
		let text = &state.ai.input;
		let present = self
			.bindings(text)
			.map(|(range, _)| &text[range])
			.collect::<std::collections::HashSet<_>>();
		let old_len = self.selected.len();
		self.selected
			.retain(|(token, _)| present.contains(token.as_str()));
		if self.selected.len() != old_len {
			self.save_selection(state);
		}
	}

	pub(super) fn handle_imports(&mut self, ui: &Ui, state: &mut AppState) {
		if ui
			.data_mut(|d| d.remove_temp::<bool>(Id::new(IMPORTS)))
			.is_some()
		{
			assets::open_imports(state);
			self.assets.refresh();
		}
	}

	pub(super) fn tools(&mut self, ui: &mut Ui, state: &mut AppState, output: &TextEditOutput) {
		if composer::icon(ui, Icon::Mention, "@", 28.)
			.on_hover_text(tr("Mention a file, track, clip or section"))
			.clicked()
		{
			let text = &mut state.ai.input;
			let caret = output
				.state
				.cursor
				.range(&output.galley)
				.map_or(text.len(), |r| {
					text.byte_index_from_char_index(r.primary.index).0
				});
			if self.picker.is_none() {
				let prefix = &text[..caret];
				let addition = if prefix.ends_with('@') && boundary(&prefix[..caret - 1]) {
					""
				} else if boundary(prefix) {
					"@"
				} else {
					" @"
				};
				text.insert_str(caret, addition);
				let end = caret + addition.len();
				self.open(end - 1..end);
				focus_at(ui, &text[..end]);
			} else {
				output.response.request_focus();
			}
		}
		if composer::icon(ui, Icon::Folder, tr("Open folder"), 28.)
			.on_hover_text(copy_hint())
			.clicked()
		{
			assets::open_imports(state);
			self.assets.refresh();
			output.response.request_focus();
		}
	}

	pub(super) fn error(&self, ui: &mut Ui) {
		if let Some(error) = &self.error {
			ui.add(egui::Label::new(super::meta(error).color(theme::ERROR)).wrap());
		}
	}

	/// Use exact modifiers. egui's consume_key(NONE, Enter) also matches
	/// Shift+Enter, and the application's Ctrl+Enter maximizes a panel.
	pub(super) fn keyboard(&mut self, ui: &Ui, state: &AppState) -> Option<Command> {
		self.restore(ui, state);
		if !ui.memory(|m| m.has_focus(Id::new(INPUT_ID)))
			|| state.ai.settings_open
			|| state.ai.listening.pending().is_some()
		{
			return None;
		}
		let mut action = None;
		let open = self.picker.is_some();
		ui.input_mut(|input| {
			input.events.retain(|event| {
				let Event::Key {
					key,
					pressed: true,
					modifiers,
					repeat,
					..
				} = event
				else {
					return true;
				};
				let next = match (*key, *modifiers) {
					(Key::Escape, Modifiers::NONE) if open => Command::Dismiss,
					(Key::ArrowDown, Modifiers::NONE) if open => Command::Move(1),
					(Key::ArrowUp, Modifiers::NONE) if open => Command::Move(-1),
					(Key::Enter | Key::Tab, Modifiers::NONE) if open => Command::Accept,
					(Key::Enter, Modifiers::NONE) => Command::Submit { steer: false },
					(Key::Enter, Modifiers::ALT) if !open && super::can_steer(state) => {
						Command::Submit { steer: true }
					}
					_ => return true,
				};
				if !repeat || matches!(next, Command::Move(_)) {
					action = Some(next);
				}
				false
			})
		});
		action
	}

	fn open(&mut self, range: Range<usize>) {
		if self.picker.is_none() {
			self.assets.refresh();
		}
		self.picker = Some(Picker {
			range,
			highlight: None,
			reset_scroll: true,
		});
		self.error = None;
	}

	pub(super) fn finish(
		&mut self,
		ui: &mut Ui,
		state: &mut AppState,
		output: TextEditOutput,
		rect: Rect,
		key: Option<Command>,
		clicked: Option<bool>,
	) {
		self.prune_selection(state);
		if output.response.changed() || state.ai.input.is_empty() {
			self.error = None;
		}
		if state.ai.input.is_empty() {
			state.ai.work.draft_targets = serde_json::Value::Null;
		}
		if state.ai.settings_open
			|| state.ai.listening.pending().is_some()
			|| key == Some(Command::Dismiss)
		{
			self.picker = None;
			return;
		}
		if let Some(steer) = clicked {
			self.submit(ui, state, steer);
			return;
		}
		let text = &state.ai.input;
		// Once dismissed, an old @ in prose must not reopen on every edit.
		// Toolbar inserts have their own caret. For native edits always use the
		// new cursor, even when egui still paints the hint on the first keystroke.
		if output.response.has_focus()
			&& (output.response.changed() || output.galley.text() == text)
			&& let Some(cursor) = output.cursor_range
		{
			let inserted_at = ui.input(|i| {
				i.events
					.iter()
					.any(|e| matches!(e, Event::Text(s) | Event::Paste(s) if s.contains('@')))
			});
			if self.picker.is_some() || inserted_at || output.response.gained_focus() {
				let range = cursor
					.single()
					.and_then(|c| query_range(text, text.byte_index_from_char_index(c.index).0))
					.filter(|r| {
						self.picker
							.as_ref()
							.is_some_and(|p| p.range.start == r.start)
							|| !self
								.bindings(text)
								.any(|(known, _)| known.contains(&r.start))
					});
				if let Some(range) = range {
					if self.picker.as_ref().is_none_or(|p| p.range != range)
						|| output.response.changed()
					{
						self.open(range);
					}
				} else {
					self.picker = None;
				}
			}
		}
		if let Some(picker) = &mut self.picker {
			let Some(query) = text
				.get(picker.range.clone())
				.and_then(|s| s.strip_prefix('@'))
			else {
				self.picker = None;
				return;
			};
			let results = self.assets.search(state, query);
			let picked = picker.show(ui, rect, &results, key, &mut self.assets);
			if let Some(asset) = picked {
				let range = picker.range.clone();
				self.insert(ui, &mut state.ai.input, range, asset);
				self.save_selection(state);
			} else if output.response.has_focus() {
				// The panel shortcut handler runs before TextEdit. Reserve Esc and Tab
				// now so the next key cannot close the drawer or leave the input.
				ui.memory_mut(|m| {
					m.set_focus_lock_filter(
						Id::new(INPUT_ID),
						egui::EventFilter {
							horizontal_arrows: true,
							vertical_arrows: true,
							tab: true,
							escape: true,
						},
					)
				});
			} else {
				self.picker = None;
			}
		} else if let Some(Command::Submit { steer }) = key {
			self.submit(ui, state, steer);
		}
	}

	fn insert(&mut self, ui: &Ui, text: &mut String, range: Range<usize>, asset: Asset) {
		let token = asset.mention();
		let start = range.start;
		text.replace_range(range, &token);
		let mut end = start + token.len();
		if text[end..].starts_with(' ') {
			end += 1;
		} else if end == text.len() || !token_end(&text[end..]) {
			text.insert(end, ' ');
			end += 1;
		}
		focus_at(ui, &text[..end]);
		self.selected.retain(|(old, _)| old != &token);
		self.selected.push((token, asset));
		self.picker = None;
		self.error = None;
	}

	/// Resolve only complete, explicitly picked tokens still in the draft.
	/// Longest match wins if names share a prefix or contain spaces.
	fn bindings<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (Range<usize>, &'a Asset)> {
		let mut end = 0;
		text.match_indices('@').filter_map(move |(start, _)| {
			if start < end || !boundary(&text[..start]) {
				return None;
			}
			let (token, asset) = self
				.selected
				.iter()
				.filter(|(token, _)| text[start..].strip_prefix(token).is_some_and(token_end))
				.max_by_key(|(token, _)| token.len())?;
			end = start + token.len();
			Some((start..end, asset))
		})
	}

	pub(super) fn draft(&self, text: &str) -> LayoutJob {
		if self.selected.is_empty() {
			return super::body(text, theme::TEXT);
		}
		let mut job = LayoutJob::default();
		let normal = super::body_format(theme::TEXT);
		let mut highlight = normal.clone();
		highlight.color = theme::ACCENT_TEXT;
		let mut end = 0;
		for (range, _) in self.bindings(text) {
			job.append(&text[end..range.start], 0., normal.clone());
			end = range.end;
			job.append(&text[range], 0., highlight.clone());
		}
		job.append(&text[end..], 0., normal);
		job
	}

	fn context(&self, state: &AppState) -> Result<String, String> {
		let mut rows = Vec::new();
		for (_, asset) in self.bindings(&state.ai.input) {
			let row = asset.context(state)?;
			if !rows.contains(&row) {
				rows.push(row);
			}
		}
		Ok(rows.join("\n"))
	}

	fn submit(&mut self, ui: &Ui, state: &mut AppState, steer: bool) {
		self.picker = None;
		if state.ai.input.trim().is_empty() || self.error.is_some() {
			return;
		}
		match self.context(state) {
			Err(error) => self.error = Some(error),
			Ok(context) => {
				let text = std::mem::take(&mut state.ai.input);
				let targets = state.ai.work.draft_targets.take();
				if state.submit_producer(&text, &context, steer) {
					self.selected.clear();
					self.error = None;
				} else {
					state.ai.input = text;
					state.ai.work.draft_targets = targets;
				}
			}
		}
		ui.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
		ui.request_repaint();
	}
}

impl Picker {
	fn show(
		&mut self,
		ui: &Ui,
		rect: Rect,
		results: &[Asset],
		key: Option<Command>,
		assets: &mut Assets,
	) -> Option<Asset> {
		let mut index = self
			.highlight
			.as_ref()
			.and_then(|selected| results.iter().position(|a| a.mention() == *selected))
			.unwrap_or_default();
		if let Some(Command::Move(direction)) = key
			&& !results.is_empty()
		{
			index = (index as isize + direction).rem_euclid(results.len() as isize) as usize;
			self.highlight = Some(results[index].mention());
		}
		if !results.is_empty() && matches!(key, Some(Command::Accept | Command::Submit { .. })) {
			return results.get(index).cloned();
		}

		let max_height = (rect.top() - ui.ctx().content_rect().top() - 70.).clamp(44., 216.);
		let mut picked = None;
		let popup = egui::Popup::new(
			Id::new("ai-mentions"),
			ui.ctx().clone(),
			rect,
			ui.layer_id(),
		)
		.align(egui::RectAlign::TOP_START)
		.align_alternatives(&[])
		.gap(4.)
		.width(rect.width())
		.frame(
			Frame::new()
				.inner_margin(Margin::same(6))
				.fill(theme::BG_RAISED)
				.stroke(Stroke::new(1., theme::BORDER_STRONG))
				.corner_radius(theme::RADIUS_LG)
				.shadow(theme::FLOATING_SHADOW),
		)
		.show(|ui| {
			ui.set_width((rect.width() - 14.).max(0.));
			ui.spacing_mut().item_spacing.y = 3.;
			ui.horizontal(|ui| {
				ui.label(super::meta("↑ ↓     Enter / Tab     Esc"));
				ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
					if ui.small_button(tr("Refresh")).clicked() {
						assets.refresh();
						ui.request_repaint();
					}
				});
			});
			if results.is_empty() {
				ui.label(tr("No matches"));
				ui.label(super::meta(copy_hint()));
				return;
			}
			let mut scroll = egui::ScrollArea::vertical()
				.id_salt("ai-mention-results")
				.max_height(max_height)
				.animated(false);
			if std::mem::take(&mut self.reset_scroll) {
				scroll = scroll.vertical_scroll_offset(0.);
			}
			scroll.show(ui, |ui| {
				for (i, asset) in results.iter().enumerate() {
					let row = ui
						.push_id(asset.mention(), |ui| result_row(ui, asset, i == index))
						.inner;
					if row.clicked() {
						picked = Some(asset.clone());
					}
					if i == index && matches!(key, Some(Command::Move(_))) {
						row.scroll_to_me(None);
					}
				}
			});
		});
		if let Some(popup) = popup
			&& ui.input(|i| {
				(i.pointer.any_down() || i.pointer.any_click())
					&& i.pointer
						.interact_pos()
						.is_some_and(|p| popup.response.rect.contains(p))
			}) {
			ui.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
		}
		picked
	}
}

fn result_row(ui: &mut Ui, asset: &Asset, active: bool) -> egui::Response {
	let (rect, response) =
		ui.allocate_exact_size(vec2(ui.available_width(), 40.), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::WidgetType::SelectableLabel,
			true,
			active,
			format!("{} · {} · {}", asset.label, asset.kind, asset.detail),
		)
	});
	if ui.is_rect_visible(rect) {
		let p = ui.painter();
		if active || response.hovered() {
			p.rect_filled(
				rect,
				theme::RADIUS_MD,
				if active {
					theme::ACCENT_DIM
				} else {
					theme::BG_HOVER
				},
			);
		}
		let (glyph, color) = if asset.kind == tr("Track") {
			("☰", theme::ACCENT_TEXT)
		} else if asset.kind == tr("Section") {
			("◆", theme::MARKER)
		} else if asset.kind == tr("Clip") {
			("▤", theme::PATTERN)
		} else if asset.kind == tr("Master") {
			("M", theme::TEXT_DIM)
		} else {
			("♪", theme::PLAYING)
		};
		p.text(
			rect.left_center() + vec2(14., 0.),
			egui::Align2::CENTER_CENTER,
			glyph,
			theme::medium(14.),
			color,
		);
		let detail = format!("{} · {}", asset.kind, asset.detail);
		let mut elided = false;
		for (y, text, font, color) in [
			(11., &asset.label, theme::medium(13.), theme::TEXT),
			(28., &detail, theme::small(), theme::TEXT_DIM),
		] {
			let mut job = LayoutJob::simple_singleline(text.clone(), font, color);
			job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 34.).max(0.));
			let line = p.layout_job(job);
			elided |= line.elided;
			p.galley(rect.min + vec2(28., y - line.size().y / 2.), line, color);
		}
		if elided {
			return response.on_hover_text(format!("{}\n{detail}", asset.label));
		}
	}
	response
}

fn boundary(before: &str) -> bool {
	before.is_empty()
		|| before.ends_with(char::is_whitespace)
		|| before.ends_with(['(', '[', '{', '"'])
}

fn token_end(tail: &str) -> bool {
	// A full stop can finish a sentence or start a file extension.
	let tail = tail.strip_prefix('.').unwrap_or(tail);
	tail.is_empty()
		|| tail.starts_with(char::is_whitespace)
		|| tail.starts_with([',', ';', ':', '!', '?', ')', ']', '}', '"'])
}

fn query_range(text: &str, caret: usize) -> Option<Range<usize>> {
	let prefix = text.get(..caret)?;
	let start = prefix.rfind('@')?;
	(boundary(&prefix[..start]) && !prefix[start..].contains(['\r', '\n', '\t']))
		.then_some(start..caret)
}

fn focus_at(ui: &Ui, prefix: &str) {
	let id = Id::new(INPUT_ID);
	let mut edit = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
	edit.cursor
		.set_char_range(Some(CCursorRange::one(CCursor::new(
			prefix.chars().count(),
		))));
	edit.store(ui.ctx(), id);
	ui.memory_mut(|m| m.request_focus(id));
	ui.request_repaint();
}

#[cfg(test)]
mod tests {
	use super::super::ChatUi;
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{Command as Edit, Document, Marker, Project, Track, TrackKind};
	use egui_kittest::{Harness, kittest::Queryable};

	fn panel() -> Harness<'static, (ChatUi, AppState)> {
		let mut song = Project::new("Studio");
		song.tracks
			.push(Track::new("Lead Guitar", TrackKind::Audio));
		song.tracks.push(Track::new("Lead Vocal", TrackKind::Audio));
		song.markers
			.push(Marker::new(Tick::from_beats(16.), "Chorus"));
		let mut state = AppState::headless();
		state.load_document(Document::new(song), None);
		let mut h = Harness::builder()
			.with_size(vec2(360., 680.))
			.build_ui_state(
				|ui, (chat, state): &mut (ChatUi, AppState)| {
					if theme::needs_apply(ui.ctx()) {
						theme::apply(ui.ctx());
						ui.ctx().request_discard("fonts");
						return;
					}
					chat.show(ui, state);
				},
				(ChatUi::default(), state),
			);
		h.run_steps(3);
		h.ctx.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
		h.run_steps(2);
		h
	}

	#[test]
	#[cfg(target_os = "linux")]
	fn open_folder_uses_the_project_imports_directory() {
		use std::fs;
		use std::os::unix::fs::PermissionsExt;
		use std::time::{Duration, Instant};

		// Isolate PATH without mutating the environment of other tests.
		const CHILD: &str = "CADENZA_TEST_OPEN_IMPORTS";
		if std::env::var_os(CHILD).is_none() {
			let bin = tempfile::tempdir().unwrap();
			let output = std::process::Command::new(std::env::current_exe().unwrap())
				.args([
					"--exact",
					"ui::chat::mentions::tests::open_folder_uses_the_project_imports_directory",
				])
				.env("PATH", bin.path())
				.env(CHILD, bin.path())
				.output()
				.unwrap();
			assert!(output.status.success(), "{output:?}");
			assert!(bin.path().join("opened").is_file());
			return;
		}

		let bin = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
		let song = bin.join("Blue Hour");
		fs::create_dir(&song).unwrap();
		let expected = song.join("Audio/Imports");
		let mut h = panel();
		h.state_mut().1.load_document(
			Document::new(Project::new("Studio")),
			Some(song.join("Studio.cdz")),
		);
		h.run_steps(3);
		h.get_by_label("Open folder").click();
		h.run_steps(3);
		assert!(expected.is_dir());
		let path = expected.canonicalize().unwrap();
		assert!(
			h.state()
				.1
				.notices
				.last()
				.unwrap()
				.text
				.contains(path.to_str().unwrap())
		);

		let opener = bin.join("xdg-open");
		fs::write(
			&opener,
			r#"#!/bin/sh
[ "$#" -eq 1 ] && [ -d "$1" ] && printf '%s' "$1" > "$CADENZA_TEST_OPEN_IMPORTS/opened"
"#,
		)
		.unwrap();
		fs::set_permissions(opener, fs::Permissions::from_mode(0o700)).unwrap();
		h.get_by_label("Open folder").click();
		h.run_steps(3);
		let start = Instant::now();
		while fs::read_to_string(bin.join("opened")).unwrap_or_default() != path.to_str().unwrap() {
			assert!(start.elapsed() < Duration::from_secs(5));
			std::thread::sleep(Duration::from_millis(5));
		}
	}

	#[test]
	fn draft_edits_keep_the_footer_in_place_on_every_frame() {
		use crate::i18n::{Language, set_thread};
		use crate::state::ai::Running;

		let mut h = panel();
		h.state_mut().1.ai.settings.codex_model = "gpt-6.3-astra".into();
		for language in Language::ALL {
			set_thread(Some(language));
			for (running, paused) in [(false, false), (true, false), (false, true)] {
				let ai = &mut h.state_mut().1.ai;
				ai.work.paused = paused;
				ai.running = running.then(|| Running {
					provider: ai.settings.provider,
					request: "Mix".into(),
					started: std::time::Instant::now(),
					cost_usd: 0.,
					estimated: false,
					stopping: false,
				});
				h.set_size(if language == Language::English {
					vec2(440., 800.)
				} else {
					vec2(360., 520.)
				});
				h.run_steps(3);
				h.ctx.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
				h.step();
				let mut buttons = vec![
					"@",
					tr("Open folder"),
					tr("Codex settings…"),
					tr("Choose a model"),
					tr("Reasoning"),
				];
				if running {
					buttons.extend([tr("Pause"), tr("Stop")]);
				}
				if running || paused {
					buttons.extend([
						tr("Queue"),
						if paused {
							tr("Steer & resume")
						} else {
							tr("Steer")
						},
					]);
				} else {
					buttons.push(tr("Send"));
				}
				let rects = |h: &Harness<'_, (ChatUi, AppState)>| {
					buttons
						.iter()
						.map(|name| h.get_by_label(name).rect())
						.collect::<Vec<_>>()
				};
				let before = rects(&h);
				for (i, &rect) in before.iter().enumerate() {
					assert!(
						h.ctx.content_rect().contains_rect(rect),
						"{language:?}: {rect:?}"
					);
					assert!(
						before[..i].iter().all(|other| !other.intersects(rect)),
						"{language:?}: {buttons:?} {before:?}"
					);
				}
				h.event(Event::Paste(
					"Podnieś poziom wokalu w refrenie. ".repeat(20),
				));
				for frame in 0..8 {
					h.step();
					assert_eq!(rects(&h), before, "{language:?} after paste, frame {frame}");
				}
				assert!(!h.state().1.ai.input.is_empty(), "{language:?} {buttons:?}");
				let editor = h.ctx.read_response(Id::new(INPUT_ID)).unwrap();
				assert!(editor.rect.height() > editor.interact_rect.height());
				assert_eq!(
					editor.interact_rect.height(),
					6. * super::super::LINE_HEIGHT
				);
				h.key_press_modifiers(Modifiers::COMMAND, Key::A);
				h.step();
				h.key_press(Key::Backspace);
				for frame in 0..4 {
					h.step();
					assert_eq!(rects(&h), before, "{language:?} after clear, frame {frame}");
				}
				assert!(h.state().1.ai.input.is_empty());
			}
		}
		set_thread(None);
	}

	#[test]
	fn long_model_names_leave_room_for_the_conversation() {
		use crate::state::ai::{ChatItem, settings::ProviderKind};

		let mut h = panel();
		h.set_size(vec2(360., 520.));
		let state = &mut h.state_mut().1;
		state.ai.settings.provider = ProviderKind::OpenRouter;
		state.ai.settings.model = "organization/model-".repeat(25);
		state.ai.items.push(ChatItem::User("Last message".into()));
		state.ai.input = "Another verse. ".repeat(60);
		h.run_steps(5);
		let message = h.get_by_label("Last message").rect();
		let draft = h
			.ctx
			.read_response(Id::new(INPUT_ID))
			.unwrap()
			.interact_rect;
		let budget = h.get_by_label_contains("/request").rect();
		assert!(message.bottom() < draft.top());
		assert!(budget.bottom() < 520.);
	}

	#[test]
	fn typed_and_clicked_mentions_keep_focus_and_bind_live_targets() {
		let mut h = panel();
		assert!(h.query_by_label("Open folder").is_some());
		h.event(Event::Text("Zmień @Lead".into()));
		h.run_steps(3);
		h.get_by_label_contains("Lead Vocal · Track");
		h.key_press(Key::ArrowDown);
		h.run_steps(2);
		h.key_press(Key::Tab);
		h.run_steps(2);
		assert_eq!(h.state().1.ai.input, "Zmień @Lead Vocal ");
		h.event(Event::Text("w @cho".into()));
		h.run_steps(3);
		h.get_by_label_contains("Chorus · Section").click();
		h.run_steps(3);
		assert!(h.ctx.memory(|m| m.has_focus(Id::new(INPUT_ID))));
		let draft = "Zmień @Lead Vocal w @Chorus ";
		let (chat, state) = h.state();
		assert_eq!(state.ai.input, draft);
		let context = chat.mentions.context(state).unwrap();
		let track = state.project().tracks[1].id;
		assert_eq!(context.lines().count(), 2);
		assert!(context.contains(&track.to_string()));
		assert!(context.contains(r#""beat":16"#));
		assert!(h.state_mut().1.apply(Edit::RemoveTrack { track }));
		let send = h.get_by_label("Send").rect();
		h.key_press(Key::Enter);
		h.run_steps(3);
		assert_eq!(h.state().1.ai.input, draft);
		assert!(h.state().0.mentions.error.is_some());
		assert_eq!(h.get_by_label("Send").rect(), send);
		assert!(!h.state().1.ai.busy());

		let (chat, state) = h.state_mut();
		state.ai.input = "@Chorus, @Chorus and @Lead Vocalist".into();
		let context = chat.mentions.context(state).unwrap();
		assert_eq!(context.lines().count(), 1);
		assert!(!context.contains("track_id"));
	}

	#[test]
	fn file_mentions_survive_a_chat_switch_and_restart_but_reject_replaced_audio() {
		use std::time::{Duration, Instant};

		let dir = tempfile::tempdir().unwrap();
		let imports = dir.path().join("Audio/Imports");
		std::fs::create_dir_all(&imports).unwrap();
		let file = imports.join("Vocal take.wav");
		std::fs::write(&file, b"fixture").unwrap();
		let reopen = || {
			let mut h = panel();
			let state = &mut h.state_mut().1;
			state.load_document(
				Document::new(Project::new("Studio")),
				Some(dir.path().join("Studio.cdz")),
			);
			state.enable_producer(dir.path().join("history"));
			h.run_steps(3);
			h
		};
		let mut h = reopen();
		h.event(Event::Text("@vocal ta".into()));
		let start = Instant::now();
		loop {
			h.run_steps(2);
			if h.query_by_label_contains("Vocal take.wav · File").is_some() {
				break;
			}
			assert!(start.elapsed() < Duration::from_secs(5));
			std::thread::sleep(Duration::from_millis(2));
		}
		h.key_press(Key::Enter);
		h.run_steps(2);
		let (chat, state) = h.state();
		assert_eq!(state.ai.input, "@Vocal take.wav ");
		let context = chat.mentions.context(state).unwrap();
		let target: serde_json::Value = serde_json::from_str(&context).unwrap();
		assert_eq!(target["path"], "Audio/Imports/Vocal take.wav");
		let id = state.ai.work.id.clone();
		assert!(state.ai.work.draft_targets.is_array());
		h.state_mut().1.ai.clear();
		h.run_steps(2);
		assert!(h.state().0.mentions.selected.is_empty());
		assert!(h.state().1.ai.work.draft_targets.is_null());
		assert!(h.state_mut().1.switch_producer(&id));
		h.run_steps(2);
		let (chat, state) = h.state();
		assert_eq!(chat.mentions.context(state).unwrap(), context);
		drop(h);

		std::fs::write(&file, b"different fixture").unwrap();
		let mut h = reopen();
		assert_eq!(h.state().1.ai.work.id, id);
		assert_eq!(h.state().0.mentions.selected.len(), 1);
		h.key_press(Key::Enter);
		h.run_steps(2);
		assert!(h.state().0.mentions.error.is_some());
		assert_eq!(h.state().1.ai.input, "@Vocal take.wav ");
		assert!(!h.state().1.ai.busy());
		h.key_press_modifiers(Modifiers::COMMAND, Key::A);
		h.run_steps(2);
		h.key_press(Key::Backspace);
		h.run_steps(2);
		assert!(h.state().1.ai.work.draft_targets.is_null());
	}

	#[test]
	fn no_match_and_escape_do_not_submit_or_steal_enter_from_the_draft() {
		let mut h = panel();
		h.event(Event::Text("artist@example.test".into()));
		h.run_steps(2);
		assert!(h.state().0.mentions.picker.is_none());
		h.get_by_label("@").click();
		h.run_steps(3);
		h.event(Event::Text("missing file".into()));
		h.run_steps(3);
		assert!(h.query_by_label("No matches").is_some());
		h.key_press(Key::Enter);
		h.run_steps(2);
		assert!(!h.state().1.ai.busy());
		h.key_press(Key::Escape);
		h.run_steps(3);
		assert!(h.state().0.mentions.picker.is_none());
		assert!(h.ctx.memory(|m| m.has_focus(Id::new(INPUT_ID))));
		h.event(Event::Text(" on disk".into()));
		h.run_steps(2);
		assert!(h.state().0.mentions.picker.is_none());
		h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
		h.run_steps(2);
		assert_eq!(
			h.state().1.ai.input,
			"artist@example.test @missing file on disk\n"
		);
	}

	#[test]
	fn enter_accepts_a_search_in_the_middle_of_a_unicode_draft() {
		let mut h = panel();
		h.event(Event::Text("Zagraj później".into()));
		h.run_steps(2);
		h.key_press(Key::Home);
		h.run_steps(2);
		h.event(Event::Text("Ścisz @Lead G".into()));
		h.run_steps(2);
		h.key_press(Key::Enter);
		h.run_steps(2);
		h.event(Event::Text("teraz. ".into()));
		h.run_steps(2);
		assert_eq!(
			h.state().1.ai.input,
			"Ścisz @Lead Guitar teraz. Zagraj później"
		);
		assert!(!h.state().1.ai.busy());
	}

	#[test]
	fn enter_queues_while_paused_and_alt_enter_steers_a_running_task() {
		use crate::state::ai::Running;

		let mut h = panel();
		h.state_mut().1.ai.work.paused = true;
		h.event(Event::Text("Mix @Lead V".into()));
		h.run_steps(3);
		h.key_press(Key::Tab);
		h.run_steps(3);
		assert!(h.state().1.ai.work.draft_targets.is_array());
		assert!(h.query_by_label("Send").is_none());
		assert!(h.query_by_label("Steer & resume").is_some());
		assert!(h.query_by_label("Queue").is_some());
		h.key_press(Key::Enter);
		h.run_steps(2);
		let ai = &mut h.state_mut().1.ai;
		assert!(ai.work.paused && ai.input.is_empty());
		assert!(ai.work.draft_targets.is_null());
		assert_eq!(ai.work.queue[0].text, "Mix @Lead Vocal");
		ai.work.paused = false;
		ai.running = Some(Running {
			provider: ai.settings.provider,
			request: "Mix".into(),
			started: std::time::Instant::now(),
			cost_usd: 0.,
			estimated: false,
			stopping: false,
		});
		h.event(Event::Text("Then master".into()));
		h.run_steps(3);
		h.get_by_label("Queue").click();
		h.run_steps(3);
		assert_eq!(h.state().1.ai.work.queue[1].text, "Then master");
		h.event(Event::Text("Keep the dynamics".into()));
		h.run_steps(2);
		h.key_press_modifiers(Modifiers::ALT, Key::Enter);
		h.run_steps(3);
		let ai = &h.state().1.ai;
		assert!(ai.input.is_empty());
		assert!(ai.work.pausing);
		assert_eq!(ai.work.queue.len(), 2);
	}
}
