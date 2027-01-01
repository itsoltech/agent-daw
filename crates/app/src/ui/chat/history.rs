//! Variable-height chat rows. Unseen rows only contribute an estimated height.
//! Visible rows are measured every pass, including streaming text and open tools.

use egui::{Margin, Rect, ScrollArea, Ui, vec2};

use super::{GUTTER, item_ui};
use crate::state::AppState;
use crate::state::ai::ChatItem;

const PAD: i8 = 10;
const GAP: f32 = 8.0;
const OVERSCAN: f32 = 120.0;

#[derive(Default)]
pub(super) struct History {
	conversation: Option<u64>,
	heights: Heights,
	pinned: bool,
}

impl History {
	pub(super) fn show(&mut self, ui: &mut Ui, state: &mut AppState) {
		let id = state.ai.conversation_id();
		if self.conversation != Some(id) {
			self.conversation = Some(id);
			self.heights = Heights::default();
			self.pinned = true;
		}
		let items = &state.ai.items;
		self.heights.sync(items);
		let mut area = ScrollArea::vertical()
			.id_salt(("ai-conversation", id))
			.content_margin(Margin::symmetric(GUTTER, PAD))
			.min_scrolled_height(0.)
			.auto_shrink([false, false])
			.animated(false)
			.stick_to_bottom(true);
		if self.pinned && !items.is_empty() {
			// Start at the most recent messages, even after reopening a long thread.
			let height = self.heights.offset(items.len()) - GAP + 2.0 * f32::from(PAD);
			area = area.vertical_scroll_offset((height - ui.available_height()).max(0.0));
		}
		let out = area.show_viewport(ui, |ui, viewport| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing = vec2(GAP, GAP);
			if items.is_empty() {
				super::empty(ui, state.ai.settings.provider);
			} else {
				state.ai.settings_open |= self.rows(ui, id, items, viewport);
			}
			viewport.top()
		});
		let end = (out.content_size.y - out.inner_rect.height()).max(0.0);
		self.pinned = out.state.offset.y >= end;
		// egui applies stick-to-bottom and scroll corrections after layout. Paint
		// the corrected viewport immediately when the measured heights changed.
		if self.pinned && (out.state.offset.y - out.inner).abs() > 1.0 {
			ui.ctx().request_discard("chat bottom moved");
			// Very tall rows can need another measurement after the last pass.
			if !ui.ctx().will_discard() {
				ui.request_repaint();
			}
		}
	}

	fn rows(&mut self, ui: &mut Ui, id: u64, items: &[ChatItem], viewport: Rect) -> bool {
		let top = (viewport.top() - f32::from(PAD)).max(0.0);
		let first = self.heights.row_at(top - OVERSCAN).min(items.len() - 1);
		let anchor = self.heights.row_at(top).min(items.len() - 1);
		let anchor_y = self.heights.offset(anchor);
		let origin = ui.cursor().top();
		ui.add_space(self.heights.offset(first));
		ui.skip_ahead_auto_ids(first);
		// Notices between a request and its first response keep the producer header.
		let mut after_user = matches!(
			items[..first]
				.iter()
				.rev()
				.find(|item| !matches!(item, ChatItem::Notice(_))),
			Some(ChatItem::User(_))
		);
		let mut open_settings = false;
		for (i, item) in items.iter().enumerate().skip(first) {
			let y = ui.cursor().top();
			if i > anchor && y - origin > viewport.bottom() + OVERSCAN {
				break;
			}
			open_settings |= ui
				.push_id((id, i), |ui| item_ui(ui, item, after_user))
				.inner;
			self.heights.measure(i, ui.cursor().top() - y);
			if !matches!(item, ChatItem::Notice(_)) {
				after_user = matches!(item, ChatItem::User(_));
			}
		}
		ui.expand_to_include_y(origin + self.heights.offset(items.len()) - GAP);
		// Earlier estimates can change as we scroll up, resize or switch language.
		// Preserve the reader's position within the first visible message.
		let correction = self.heights.offset(anchor) - anchor_y;
		if !self.pinned && correction.abs() > 0.5 {
			ui.scroll_with_delta(vec2(0.0, -correction));
			ui.ctx()
				.request_discard("chat row above viewport changed height");
		}
		open_settings
	}
}

/// Fenwick tree of row heights including the following gap. Measuring a row
/// doesn't have to rewrite the positions of all subsequent messages.
#[derive(Default)]
struct Heights(Vec<Row>);

struct Row {
	height: f32,
	sum: f32,
}

impl Heights {
	fn sync(&mut self, items: &[ChatItem]) {
		self.0.truncate(items.len());
		for item in &items[self.0.len()..] {
			let estimate = match item {
				ChatItem::User(_) => 60.0,
				ChatItem::Assistant { .. } | ChatItem::Footer { .. } => 96.0,
				_ => 30.0,
			};
			self.push(estimate);
		}
	}

	fn push(&mut self, height: f32) {
		let i = self.0.len();
		let start = i & (i + 1);
		let sum = self.offset(i) - self.offset(start) + height;
		self.0.push(Row { height, sum });
	}

	fn measure(&mut self, mut i: usize, height: f32) {
		let delta = height - self.0[i].height;
		if delta == 0.0 {
			return;
		}
		self.0[i].height = height;
		while i < self.0.len() {
			self.0[i].sum += delta;
			i |= i + 1;
		}
	}

	fn offset(&self, mut end: usize) -> f32 {
		let mut y = 0.0;
		while end > 0 {
			y += self.0[end - 1].sum;
			end &= end - 1;
		}
		y
	}

	/// Number of complete rows above y, or len at the end of the document.
	fn row_at(&self, mut y: f32) -> usize {
		let mut i = 0;
		let mut step = self.0.len().next_power_of_two();
		while step > 0 {
			if let Some(row) = self.0.get(i + step - 1)
				&& y >= row.sum
			{
				y -= row.sum;
				i += step;
			}
			step >>= 1;
		}
		i
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn offsets_survive_measurement_append_and_truncate() {
		let mut heights = Heights::default();
		let mut expected = Vec::new();
		for i in 0..257 {
			heights.push(30.0);
			expected.push(30.0);
			let changed = i / 2;
			expected[changed] = 15.0 + (i % 17) as f32 * 4.0;
			heights.measure(changed, expected[changed]);
			assert_eq!(heights.offset(i + 1), expected.iter().sum::<f32>());
		}
		heights.0.truncate(127);
		expected.truncate(127);
		heights.push(95.0);
		expected.push(95.0);
		let mut y = 0.0;
		assert_eq!(heights.row_at(-1.0), 0);
		for (i, height) in expected.iter().enumerate() {
			assert_eq!(heights.row_at(y), i);
			assert_eq!(heights.offset(i), y);
			y += height;
			assert_eq!(heights.row_at(y - 0.5), i);
		}
		assert_eq!(heights.row_at(y), expected.len());
	}
}
