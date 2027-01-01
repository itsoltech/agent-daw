//! Exercise the producer panel without an audio device, provider or GPU.

use cadenza_app::state::{AppState, ai::ChatItem};
use cadenza_app::{theme, ui::chat::ChatUi};
use egui::{
	Context, Event, Modifiers, MouseWheelUnit, RawInput, Rect, Shape, TouchPhase, pos2, vec2,
};

fn panel() -> impl FnMut(&mut AppState, f32, f32) -> String {
	let ctx = Context::default();
	ctx.enable_accesskit();
	theme::apply(&ctx);
	let mut chat = ChatUi::default();
	move |state, width, wheel| {
		let mut input = RawInput {
			screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 740.0))),
			..Default::default()
		};
		if wheel != 0.0 {
			input.events.push(Event::PointerMoved(pos2(200.0, 250.0)));
			input.events.push(Event::MouseWheel {
				unit: MouseWheelUnit::Point,
				delta: vec2(0.0, wheel),
				phase: TouchPhase::Move,
				modifiers: Modifiers::NONE,
			});
		}
		// Let egui apply its smoothed wheel delta over successive frames.
		let mut output = egui::FullOutput::default();
		let frames = if wheel == 0.0 { 5 } else { 32 };
		for _ in 0..frames {
			output = ctx.run_ui(input.take(), |ui| chat.show(ui, state));
			output.textures_delta.clear();
			// AccessKit includes laid-out labels even when egui clips their paint.
			// Check every frame, including the very first one with a full history.
			let tree = output.platform_output.accesskit_update.as_ref().unwrap();
			let labels = tree
				.nodes
				.iter()
				.filter(|(_, n)| n.role() == egui::accesskit::Role::Label)
				.count();
			assert!(
				(1..512).contains(&labels),
				"laid out {labels} labels in a single frame"
			);
		}
		output
			.shapes
			.iter()
			.filter_map(|s| match &s.shape {
				Shape::Text(t) if s.clip_rect.contains(t.visual_bounding_rect().center()) => {
					Some(t.galley.text())
				}
				_ => None,
			})
			.collect::<Vec<_>>()
			.join("\n")
	}
}

fn stream(state: &mut AppState, ending: &str) {
	let Some(ChatItem::Assistant { text, .. }) = state.ai.items.last_mut() else {
		unreachable!()
	};
	text.push_str(&"\n- Added another bar.".repeat(30));
	text.push_str(ending);
}

#[test]
fn long_chat_keeps_the_reading_position_and_resumes_following_at_the_bottom() {
	let mut state = AppState::headless();
	for i in 1..=500 {
		state.ai.items.extend([
			ChatItem::User(format!(
				"Add bass part {i} and keep the original drum track in sync."
			)),
			ChatItem::Tool {
				agent: None,
				result: None,
				targets: vec![],
				name: "create_track".into(),
				args: format!(r#"{{"name":"Bass {i}"}}"#),
				ok: Some(true),
				summary: "Track created".into(),
			},
			ChatItem::Assistant {
				text: format!(
					"**Part {i}** is ready.{}",
					"\n- Doubled the kick.".repeat(i % 5)
				),
				streaming: false,
			},
		]);
	}

	let mut show = panel();
	let bottom = show(&mut state, 360.0, 0.0);
	assert!(bottom.contains("Part 500 is ready."));
	let reading = show(&mut state, 360.0, 1800.0);
	let anchor = reading
		.lines()
		.find(|line| line.contains("Bass "))
		.expect("a tool row in the earlier conversation");
	assert!(!reading.contains("Part 500 is ready."));
	// Reflow the text in the visible area without jumping to the newest turn.
	let wide = show(&mut state, 640.0, 0.0);
	assert!(wide.lines().any(|line| line == anchor));
	assert!(
		show(&mut state, 360.0, 0.0)
			.lines()
			.any(|line| line == anchor)
	);

	state.ai.items.extend([
		ChatItem::User("Write the outro".into()),
		ChatItem::Assistant {
			text: "Planning the outro.".into(),
			streaming: true,
		},
	]);
	assert!(
		show(&mut state, 360.0, 0.0)
			.lines()
			.any(|line| line == anchor)
	);
	stream(&mut state, "\n\nOutro recorded.");
	assert!(
		show(&mut state, 360.0, 0.0)
			.lines()
			.any(|line| line == anchor)
	);
	assert!(show(&mut state, 360.0, -5000.0).contains("Outro recorded."));
	stream(&mut state, "\n\nFade complete.");
	assert!(show(&mut state, 360.0, 0.0).contains("Fade complete."));
	assert!(show(&mut state, 640.0, 0.0).contains("Fade complete."));
	assert!(show(&mut state, 640.0, 200_000.0).contains("Add bass part 1 and"));

	state.ai.clear();
	let empty = show(&mut state, 360.0, 0.0);
	assert!(empty.contains("Add a bridge after the second chorus"));
	assert!(!empty.contains("Fade complete."));
	state
		.ai
		.items
		.push(ChatItem::User("Try a new melody".into()));
	assert!(show(&mut state, 360.0, 0.0).contains("Try a new melody"));
}
