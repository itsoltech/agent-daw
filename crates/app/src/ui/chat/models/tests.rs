use super::super::{ChatUi, INPUT_ID};
use super::*;
use crate::state::ai::ChatItem;
use egui::{Event, Id};
use egui_kittest::{Harness, kittest::Queryable};

type Drawer = Harness<'static, (ChatUi, AppState)>;
const DRAFT: &str = "W refrenie ścisz drugi głos o 3 dB i zostaw oddechy.";

fn panel(render: bool) -> Drawer {
	let mut app = AppState::headless();
	app.ai.input = DRAFT.into();
	app.ai.items=vec![
		ChatItem::User("Co poprawić w refrenie?".into()),
		ChatItem::Assistant{text:"Drugi głos zagłusza główny wokal. Zacznij od ich proporcji, potem sprawdź refren w mono.".into(),streaming:false}
	];
	let mut chat = ChatUi::default();
	if !render {
		chat.models.catalog = Some(vec![
			ModelInfo {
				id: "test-large".into(),
				name: "Studio Large".into(),
				is_default: true,
				efforts: vec!["low".into(), "high".into(), "xhigh".into()],
				default_effort: Some("high".into()),
			},
			ModelInfo {
				id: "test-small".into(),
				name: "Studio Small".into(),
				is_default: false,
				efforts: vec!["medium".into()],
				default_effort: Some("medium".into()),
			},
		]);
	}
	let builder = Harness::builder().with_size(vec2(380., 660.));
	let builder = if render { builder.wgpu() } else { builder };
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
		(chat, app),
	);
	h.run_steps(3);
	h.ctx.memory_mut(|m| m.request_focus(Id::new(INPUT_ID)));
	h.run_steps(2);
	h
}

fn click(h: &mut Drawer, label: &str) {
	h.get_by_label(label).click();
	h.run_steps(5);
}

fn key(h: &mut Drawer, key: Key) {
	h.key_press(key);
	h.run_steps(4);
}

fn draft_intact(h: &Drawer) {
	let ai = &h.state().1.ai;
	assert_eq!(ai.input, DRAFT);
	assert!(!ai.busy());
	assert_eq!(ai.items.len(), 2);
	assert!(h.ctx.memory(|m| m.has_focus(Id::new(INPUT_ID))));
}

#[test]
fn search_caret_is_centered_before_and_after_typing() {
	let mut h = panel(false);
	for size in [vec2(375., 520.), vec2(640., 700.)] {
		h.set_size(size);
		h.run_steps(3);
		click(&mut h, "Choose a model");
		let field = h.get_by_label("Search models…").rect();
		for text in ["", "Studio", " Small"] {
			if !text.is_empty() {
				h.event(Event::Text(text.into()));
				h.run_steps(3);
			}
			let caret = h.output().platform_output.ime.as_ref().unwrap().cursor_rect;
			assert_eq!(h.get_by_label("Search models…").rect(), field);
			assert!(
				(caret.center().y - field.center().y).abs() <= 1.,
				"{field:?} {caret:?}"
			);
			for label in ["Favorites", "Refresh"] {
				assert_eq!(h.get_by_label(label).rect().center().y, field.center().y);
			}
		}
		key(&mut h, Key::Escape);
		draft_intact(&h);
	}
}

#[test]
fn search_with_arrows_enter_and_escape_keeps_the_unsent_draft() {
	let mut h = panel(false);
	let send = h.get_by_label("Send").rect();
	click(&mut h, "Choose a model");
	h.event(Event::Text("Studio".into()));
	h.run_steps(3);
	assert!(h.query_by_label("Codex default").is_none());
	h.get_by_label("Studio Large");
	key(&mut h, Key::ArrowDown);
	key(&mut h, Key::Enter);
	assert_eq!(h.state().1.ai.settings.current_model(), "test-small");
	draft_intact(&h);
	click(&mut h, "Choose a model");
	h.event(Event::Text("test-large".into()));
	h.run_steps(3);
	key(&mut h, Key::Escape);
	assert_eq!(h.state().1.ai.settings.current_model(), "test-small");
	assert_eq!(h.get_by_label("Send").rect(), send);
	draft_intact(&h);
}

#[test]
fn keyboard_effort_and_reset_only_use_the_selected_models_levels() {
	let mut h = panel(false);
	h.state_mut().1.ai.settings.codex_model = "test-large".into();
	h.run_steps(2);
	click(&mut h, "Reasoning");
	for effort in [
		Effort::Low,
		Effort::High,
		Effort::ExtraHigh,
		Effort::ExtraHigh,
	] {
		key(&mut h, Key::ArrowRight);
		assert_eq!(h.state().1.ai.settings.reasoning, effort);
	}
	key(&mut h, Key::Enter);
	draft_intact(&h);
	click(&mut h, "Choose a model");
	click(&mut h, "Studio Small");
	assert_eq!(h.state().1.ai.settings.reasoning, Effort::Off);
	click(&mut h, "Reasoning");
	key(&mut h, Key::ArrowRight);
	assert_eq!(h.state().1.ai.settings.reasoning, Effort::Medium);
	click(&mut h, "Reset reasoning");
	assert_eq!(h.state().1.ai.settings.reasoning, Effort::Off);
	key(&mut h, Key::Escape);
	draft_intact(&h);
}

#[test]
fn favorite_shortcuts_are_local_to_the_menu_and_the_provider() {
	let mut h = panel(false);
	click(&mut h, "Choose a model");
	h.get_all_by_label("Add to favorites")
		.next()
		.unwrap()
		.click();
	h.run_steps(4);
	click(&mut h, "Favorites");
	h.get_by_label("Studio Large");
	assert!(h.query_by_label("Studio Small").is_none());
	h.key_press_modifiers(Modifiers::COMMAND, Key::Num1);
	h.run_steps(4);
	assert_eq!(h.state().1.ai.settings.current_model(), "test-large");
	draft_intact(&h);
	let saved = serde_json::to_string(&h.state().1.ai.settings).unwrap();
	let mut settings: AiSettings = serde_json::from_str(&saved).unwrap();
	settings.provider = ProviderKind::OpenRouter;
	h.state_mut().1.ai.settings = settings;
	h.run_steps(3);
	click(&mut h, "Choose a model");
	assert!(h.query_by_label("Studio Large").is_none());
	click(&mut h, "Favorites");
	h.get_by_label_contains("No favorites yet");
	h.event(Event::Text("Studio".into()));
	h.run_steps(3);
	h.get_by_label("No matches");
	key(&mut h, Key::Escape);
	draft_intact(&h);
}

#[test]
fn refreshing_keeps_cached_rows_and_search_in_place() {
	let mut h = panel(false);
	click(&mut h, "Choose a model");
	let field = h.get_by_label("Search models…").rect();
	let row = h.get_by_label("Studio Large").rect();
	let (tx, rx) = mpsc::channel();
	h.state_mut().0.models.loading = Some(rx);
	h.run_steps(3);
	assert_eq!(h.get_by_label("Studio Large").rect(), row);
	click(&mut h, "Favorites");
	assert!(h.query_by_label("No matches").is_none());
	assert!(h.query_by_label_contains("No favorites yet").is_none());
	click(&mut h, "Favorites");
	tx.send(None).unwrap();
	h.run_steps(3);
	h.get_by_label_contains("Could not load Codex models");
	assert_eq!(h.get_by_label("Search models…").rect(), field);
	assert_eq!(h.get_by_label("Studio Large").rect(), row);
	click(&mut h, "Studio Large");
	draft_intact(&h);
}

#[test]
fn failed_discovery_still_accepts_a_manual_model_id() {
	let mut h = panel(false);
	let models = &mut h.state_mut().0.models;
	models.catalog = None;
	let (tx, rx) = mpsc::channel();
	models.loading = Some(rx);
	click(&mut h, "Choose a model");
	h.get_by_label("Loading models…");
	tx.send(None).unwrap();
	h.run_steps(4);
	h.get_by_label_contains("Could not load Codex models");
	h.event(Event::Text("custom/studio-2".into()));
	h.run_steps(4);
	click(&mut h, "Use model ID · custom/studio-2");
	assert_eq!(h.state().1.ai.settings.current_model(), "custom/studio-2");
	draft_intact(&h);
}

#[test]
fn refreshed_capabilities_reset_an_invalid_effort_and_leave_a_custom_model_alone() {
	let mut h = panel(false);
	for (model, expected) in [
		("test-small", Effort::Off),
		("private-router", Effort::ExtraHigh),
	] {
		let (chat, app) = h.state_mut();
		app.ai.settings.codex_model = model.into();
		app.ai.settings.reasoning = Effort::ExtraHigh;
		let (tx, rx) = mpsc::channel();
		chat.models.loading = Some(rx);
		tx.send(chat.models.catalog.clone()).unwrap();
		h.run_steps(3);
		assert_eq!(h.state().1.ai.settings.reasoning, expected);
		draft_intact(&h);
	}
}

#[test]
fn model_search_and_effort_drag_targets_stay_put() {
	let mut h = panel(false);
	h.set_size(vec2(450., 640.));
	h.state_mut().1.ai.settings.codex_model = "test-large".into();
	h.run_steps(3);
	click(&mut h, "Choose a model");
	let search = h.get_by_label("Search models…").rect();
	h.event(Event::Text("small".into()));
	h.run_steps(4);
	assert_eq!(h.get_by_label("Search models…").rect(), search);
	key(&mut h, Key::Escape);
	h.get_by_label("Reasoning").focus();
	h.run_steps(2);
	key(&mut h, Key::Enter);
	let reset = h.get_by_label("Reset reasoning").rect();
	for _ in 0..3 {
		key(&mut h, Key::ArrowRight);
		assert_eq!(h.get_by_label("Reset reasoning").rect(), reset);
	}
	assert_eq!(h.state().1.ai.settings.reasoning, Effort::ExtraHigh);
	key(&mut h, Key::Escape);
	draft_intact(&h);
}

#[test]
fn permissions_are_reachable_in_the_composer() {
	let mut h = panel(false);
	click(&mut h, "Audio sharing · Ask");
	h.get_by_label_contains("15 seconds");
	click(&mut h, "Block");
	h.get_by_label("Audio sharing · Block");
	assert_eq!(
		h.state().1.ai.settings.audio_permission,
		cadenza_agent::listen::AudioPermission::Block
	);
	draft_intact(&h);
}

/// Opt-in screenshot run against an installed CLI. Only model/list, never a turn.
#[test]
#[ignore]
fn render_local_model_catalog() {
	let Some(dir) = std::env::var_os("CADENZA_SCREENSHOT_DIR").map(std::path::PathBuf::from) else {
		return;
	};
	std::fs::create_dir_all(&dir).unwrap();
	let shot = |h: &mut Drawer, name: &str| {
		h.remove_cursor();
		h.run_steps(12);
		h.render()
			.unwrap()
			.save(dir.join(format!("composer_{name}.png")))
			.unwrap();
	};
	let mut h = panel(true);
	click(&mut h, "Choose a model");
	let deadline = std::time::Instant::now() + std::time::Duration::from_secs(14);
	while h.state().0.models.loading.is_some() {
		assert!(std::time::Instant::now() < deadline);
		std::thread::sleep(std::time::Duration::from_millis(10));
		h.run_steps(2);
	}
	let models = h.state().0.models.catalog.as_ref().unwrap();
	println!("Visible models: {}", models.len());
	render_desktop_picker(&dir, models);
	let pick = models
		.iter()
		.find(|m| m.id == "gpt-6.3-astra")
		.unwrap_or(&models[0])
		.name
		.clone();
	h.run_steps(5);
	click(&mut h, "Favorites");
	shot(&mut h, "empty");
	click(&mut h, "Favorites");
	h.get_all_by_label("Add to favorites")
		.next()
		.unwrap()
		.click();
	h.run_steps(5);
	click(&mut h, &pick);
	click(&mut h, "Choose a model");
	shot(&mut h, "models");
	h.event(Event::Text(pick.clone()));
	h.run_steps(3);
	shot(&mut h, "filtered");
	key(&mut h, Key::Escape);
	click(&mut h, "Reasoning");
	shot(&mut h, "auto");
	for _ in 0..3 {
		key(&mut h, Key::ArrowRight);
	}
	shot(&mut h, "effort");
	key(&mut h, Key::Enter);
	draft_intact(&h);
	shot(&mut h, "draft");
	click(&mut h, "Audio sharing · Ask");
	shot(&mut h, "permissions");
	click(&mut h, "Block");
	h.set_size(vec2(375., 520.));
	h.state_mut().1.ai.input.clear();
	shot(&mut h, "narrow");
	click(&mut h, "Choose a model");
	shot(&mut h, "narrow_models");
	click(&mut h, "Favorites");
	h.event(Event::Text("missing".into()));
	h.run_steps(3);
	shot(&mut h, "no_matches");
	key(&mut h, Key::Escape);
	h.state_mut().1.ai.settings.audio_permission = cadenza_agent::listen::AudioPermission::AllowAll;
	crate::i18n::set_thread(Some(crate::i18n::Language::French));
	h.run_steps(3);
	click(&mut h, tr("Reasoning"));
	shot(&mut h, "localized");
	key(&mut h, Key::Escape);
	click(&mut h, tr("Choose a model"));
	shot(&mut h, "localized_models");
	key(&mut h, Key::Escape);
	crate::i18n::set_thread(None);
	h.set_size(vec2(640., 700.));
	h.state_mut().1.ai.input = DRAFT.into();
	shot(&mut h, "wide");

	// Inject the outcome of an unavailable CLI without a destructive change to PATH.
	h.set_size(vec2(375., 520.));
	let (tx, rx) = mpsc::channel();
	let picker = &mut h.state_mut().0.models;
	picker.catalog = None;
	picker.loading = Some(rx);
	h.run_steps(3);
	click(&mut h, "Choose a model");
	shot(&mut h, "loading");
	click(&mut h, "Favorites");
	h.event(Event::Text("missing".into()));
	h.run_steps(3);
	shot(&mut h, "loading_filter");
	key(&mut h, Key::Escape);
	click(&mut h, "Choose a model");
	tx.send(None).unwrap();
	h.run_steps(3);
	h.event(Event::Text("custom/studio-2".into()));
	h.run_steps(3);
	shot(&mut h, "offline");
	click(&mut h, "Use model ID · custom/studio-2");
	draft_intact(&h);
	for (provider, name) in [
		(ProviderKind::OpenRouter, "presets"),
		(ProviderKind::OpenAiCompatible, "manual"),
	] {
		h.state_mut().1.ai.settings.provider = provider;
		h.run_steps(3);
		click(&mut h, "Choose a model");
		shot(&mut h, name);
		key(&mut h, Key::Escape);
		draft_intact(&h);
	}
}

fn render_desktop_picker(dir: &std::path::Path, models: &[ModelInfo]) {
	use crate::CadenzaApp;
	let mut state = AppState::headless();
	let project =
		std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/first_light.cdz");
	assert!(state.open(&project));
	let mut app = CadenzaApp::with_state(state);
	let (tx, rx) = mpsc::channel();
	app.chat.models.loading = Some(rx);
	let mut h = Harness::builder()
		.with_size(vec2(1440., 800.))
		.wgpu()
		.build_ui_state(
			|ui, app: &mut CadenzaApp| {
				app.logic(ui.ctx());
				app.ui(ui);
			},
			app,
		);
	let shot = |h: &mut Harness<'_, CadenzaApp>, name: &str| {
		h.remove_cursor();
		h.run_steps(8);
		h.render()
			.unwrap()
			.save(dir.join(format!("desktop_{name}.png")))
			.unwrap();
	};
	h.run_steps(3);
	h.key_press(Key::F10);
	h.run_steps(3);
	h.get_by_label("Choose a model").click();
	shot(&mut h, "loading");
	tx.send(Some(models.to_vec())).unwrap();
	shot(&mut h, "models");
	h.get_by_label("Favorites").click();
	shot(&mut h, "empty");
}
