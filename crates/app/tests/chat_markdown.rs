//! Markdown in a real F10 drawer, with a completed reply and no provider connection.

use std::path::PathBuf;

use cadenza_app::state::AppState;
use cadenza_app::state::ai::{ChatItem, settings::ProviderKind};
use cadenza_app::{theme, ui::chat::ChatUi};
use egui::{CursorIcon, accesskit::Role, vec2};
use egui_kittest::{Harness, kittest::Queryable};

const REPLY: &str = "**Full mix and mastering completed for First Light.**

- Balanced all instruments and cleaned up the low end.
- Improved drum punch and lead clarity.
- Refined stereo width, reverb and delay.
- Automated EQ and panning across sections.
- Applied master EQ, compression and limiting.

| Measurement | Before | After |
|---|---:|---:|
| Loudness | −15.2 LUFS | **−14.1 LUFS** |
| True peak | −2.1 dBTP | **−1.7 dBTP** |
| Mix issues | 7 | **2 minor** |
| Masking warnings | 3 | **2** |

The master meets the streaming loudness target within 0.1 LU, with safe peak headroom. The arrangement remains unchanged.";

fn drawer(width: f32, render: bool) -> Harness<'static, (ChatUi, AppState)> {
	let mut state = AppState::headless();
	state.ai.settings.provider = ProviderKind::Codex;
	state.ai.items.push(ChatItem::Assistant {
		text: REPLY.into(),
		streaming: false,
	});
	let builder = Harness::builder().with_size(vec2(width, 944.));
	let builder = if render {
		builder.with_pixels_per_point(2.).wgpu()
	} else {
		builder
	};
	let mut h = builder.build_ui_state(
		|ui, (chat, state): &mut (ChatUi, AppState)| {
			if theme::needs_apply(ui.ctx()) {
				theme::apply(ui.ctx());
				ui.ctx().request_discard("fonts");
				return;
			}
			ui.painter()
				.rect_filled(ui.ctx().content_rect(), 0., theme::BG_PANEL);
			chat.show(ui, state);
		},
		(ChatUi::default(), state),
	);
	h.remove_cursor();
	h.run_steps(12);
	h
}

fn check_table(width: f32) {
	let mut h = drawer(width, false);
	let cells = [
		["Measurement", "Before", "After"],
		["Loudness", "−15.2 LUFS", "−14.1 LUFS"],
		["True peak", "−2.1 dBTP", "−1.7 dBTP"],
		["Mix issues", "7", "2 minor"],
		["Masking warnings", "3", "2"],
	];
	let rows = cells.map(|row| {
		row.map(|text| {
			let rect = h.get_by_role_and_label(Role::Label, text).rect();
			assert!(rect.is_positive(), "{text} has no visible area");
			// Selectable egui labels expose a text cursor over their hit area.
			h.hover_at(rect.center());
			h.step();
			assert_eq!(
				h.output().platform_output.cursor_icon,
				CursorIcon::Text,
				"{text}"
			);
			rect
		})
	});
	assert!(h.query_by_label_contains("|---").is_none());
	let mut bottom = h.get_by_label_contains("Applied master EQ").rect().bottom();
	let [measurement, before_header, after_header] = rows[0];
	for [name, before, after] in rows {
		let bounds = name.union(before).union(after);
		assert!(bounds.left() >= 0. && bounds.right() <= width, "{bounds:?}");
		assert!(bounds.top() >= bottom, "Overlapping rows: {rows:?}");
		bottom = bounds.bottom();
		// Wrapped labels may be taller, but all cells must share a horizontal band.
		let band = name
			.y_range()
			.intersection(before.y_range())
			.intersection(after.y_range());
		assert!(band.span() > 0., "Split row: {rows:?}");
		assert!(
			name.right() <= before.left() && before.right() <= after.left(),
			"Overlapping columns: {rows:?}"
		);
		assert!(
			(name.left() - measurement.left()).abs() <= 1.,
			"Measurement: {rows:?}"
		);
		assert!(
			(before.right() - before_header.right()).abs() <= 1.,
			"Before: {rows:?}"
		);
		assert!(
			(after.right() - after_header.right()).abs() <= 1.,
			"After: {rows:?}"
		);
	}
	assert!(bottom <= h.get_by_label_contains("The master meets").rect().top());
}

#[test]
fn markdown_table_in_producer_drawer() {
	check_table(400.);
}

#[test]
fn markdown_table_in_narrow_producer_drawer() {
	check_table(320.);
}

#[test]
fn wide_table_scrolls_inside_the_message_and_keeps_prose_in_place() {
	let mut h = drawer(320., false);
	h.state_mut().1.ai.items[0] = ChatItem::Assistant {
		text: "Track | Gain | Pan | Compressor | Equalizer | Delay | Reverb | Last column\n\
			---|---:|:---:|---|---|---|---|---\n\
			LongTrackNameWithoutSpacesToWrap | −1 dB | C | Bus | High shelf | Off | Room | Final value\n\n\
			All tracks checked."
			.into(),
		streaming: false,
	};
	h.run_steps(4);
	let paragraph = h.get_by_label("All tracks checked.").rect();
	let track = h.get_by_label("LongTrackNameWithoutSpacesToWrap").rect();
	assert!(track.height() > 19. && track.bottom() < paragraph.top());
	assert!(h.query_by_label("Last column").is_none());
	h.hover_at(track.center());
	h.step();
	h.event(egui::Event::MouseWheel {
		unit: egui::MouseWheelUnit::Point,
		delta: vec2(-1000., 0.),
		phase: egui::TouchPhase::Move,
		modifiers: egui::Modifiers::NONE,
	});
	h.run_steps(24);
	let last = h.get_by_label("Final value").rect();
	assert!(last.left() >= 0. && last.right() <= 320.);
	assert_eq!(paragraph, h.get_by_label("All tracks checked.").rect());
}

#[test]
#[ignore = "manual F10 Markdown screenshots"]
fn render_chat_markdown() {
	let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(PathBuf::from) else {
		return;
	};
	std::fs::create_dir_all(&dir).unwrap();
	for width in [400, 320] {
		let mut h = drawer(width as f32, true);
		let path = dir.join(format!("chat_markdown_{width}.png"));
		h.render().unwrap().save(&path).unwrap();
		println!("{}", path.display());
	}
}
