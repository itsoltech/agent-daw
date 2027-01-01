//! Headless F10 frame time. Run with `cargo test --release -p cadenza-app --test chat_performance -- --ignored --nocapture`.

use std::time::Instant;

use cadenza_app::state::AppState;
use cadenza_app::state::ai::{ChatItem, settings::ProviderKind};
use cadenza_app::{theme, ui::chat::ChatUi};
use egui::{
	Context, Event, Modifiers, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase, pos2, vec2,
};

#[test]
#[ignore = "manual chat frame benchmark"]
fn chat_frames() {
	for rows in [100, 10_000] {
		let ctx = Context::default();
		theme::apply(&ctx);
		let mut chat = ChatUi::default();
		let mut state = AppState::headless();
		state.ai.settings.provider = ProviderKind::Codex;
		// Both histories end with the same visible messages at the bottom.
		for i in (1..=rows / 4).rev() {
			let detail = " Keep the drums and bass in sync.".repeat(i % 5);
			state.ai.items.extend([
				ChatItem::User(format!("Add track {i}.{detail}")),
				ChatItem::Tool {
					agent: None,
					result: None,
					targets: vec![],
					name: "create_track".into(),
					args: format!(r#"{{"name":"Keys {i}"}}"#),
					ok: Some(true),
					summary: format!("Created track {i}"),
				},
				ChatItem::Assistant {
					text: format!(
						"**Keys {i}** is ready.\n\n- Start at bar `{i}`.\n- Play in C.{detail}"
					),
					streaming: false,
				},
				ChatItem::Footer {
					provider: ProviderKind::Codex,
					status: "done".into(),
					cost_usd: 0.0,
					estimated: false,
					total_usd: 0.0,
					undo_label: Some(format!("Add Keys {i}")),
				},
			]);
		}

		let mut frame = |scroll: bool| {
			let mut input = RawInput {
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(380.0, 800.0))),
				..Default::default()
			};
			if scroll {
				input.events.push(Event::PointerMoved(pos2(200.0, 250.0)));
				input.events.push(Event::MouseWheel {
					unit: MouseWheelUnit::Point,
					delta: vec2(0.0, 120.0),
					phase: TouchPhase::Move,
					modifiers: Modifiers::NONE,
				});
			}
			let start = Instant::now();
			let mut output = ctx.run_ui(input, |ui| chat.show(ui, &mut state));
			let elapsed = start.elapsed();
			output.textures_delta.clear();
			elapsed
		};
		for (mode, scroll) in [("steady", false), ("scrolling", true)] {
			for _ in 0..4 {
				frame(scroll);
			}
			let mut samples = std::array::from_fn::<_, 11, _>(|_| frame(scroll));
			samples.sort_unstable();
			println!(
				"F10 {rows} rows {mode}: median {:.3?}/frame",
				samples[samples.len() / 2]
			);
		}
	}
}
