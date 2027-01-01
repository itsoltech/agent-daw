//! Non-secret AI settings, persisted with the user's preferences (eframe storage). API
//! keys never live here: see [`super::secrets`].

use crate::i18n::tr;
use cadenza_agent::budget::Price;
use cadenza_agent::codex::CodexConfig;
use cadenza_agent::config::{
	DEFAULT_MODEL, MODEL_PRESETS, OPENAI_KEY_ENV, OPENROUTER_KEY_ENV, ProviderConfig,
};
use cadenza_agent::openrouter::OPENAI_BASE_URL;
use cadenza_agent::session::DEFAULT_SESSION_MAX_COST_USD;
use cadenza_agent::{OpenRouterConfig, SessionConfig};
use serde::{Deserialize, Serialize};

/// Which backend answers the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ProviderKind {
	/// Local Codex CLI app-server, authenticated by Codex.
	#[default]
	Codex,
	OpenRouter,
	/// Any OpenAI-compatible endpoint: OpenAI, Ollama, LM Studio, vLLM...
	OpenAiCompatible,
}

impl ProviderKind {
	pub const ALL: [ProviderKind; 3] = [Self::Codex, Self::OpenRouter, Self::OpenAiCompatible];

	pub fn name(self) -> &'static str {
		match self {
			ProviderKind::Codex => tr("Codex"),
			ProviderKind::OpenRouter => tr("OpenRouter"),
			ProviderKind::OpenAiCompatible => tr("OpenAI-compatible"),
		}
	}

	/// Environment variable (or `.env` entry) checked first for app-managed keys.
	pub fn key_env(self) -> Option<&'static str> {
		match self {
			ProviderKind::Codex => None,
			ProviderKind::OpenRouter => Some(OPENROUTER_KEY_ENV),
			ProviderKind::OpenAiCompatible => Some(OPENAI_KEY_ENV),
		}
	}

	/// Account name of the key in the secret store.
	pub fn account(self) -> Option<&'static str> {
		match self {
			ProviderKind::Codex => None,
			ProviderKind::OpenRouter => Some("openrouter-api-key"),
			ProviderKind::OpenAiCompatible => Some("openai-compatible-api-key"),
		}
	}

	/// Whether requests fail without a key (local OpenAI-compatible servers need none).
	pub fn needs_key(self) -> bool {
		self == ProviderKind::OpenRouter
	}
}

/// Language the AI producer replies in. Tool arguments, ids and code always stay English
/// (see `prompt::SESSION_SYSTEM_PROMPT`); this only steers the prose.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ReplyLanguage {
	/// Follows the app's UI language (View > Language), whatever it resolves to.
	#[default]
	UiLanguage,
	English,
	/// Any language, typed by the user ("Italiano", "Catalan", "Haitian Creole").
	Other(String),
}

impl ReplyLanguage {
	/// The name to pass to the agent (`AppContext::reply_language`); `None` = English, no
	/// hint needed.
	pub fn resolve_name(&self, ui_language: crate::i18n::Language) -> Option<String> {
		match self {
			ReplyLanguage::UiLanguage => (ui_language != crate::i18n::Language::English)
				.then(|| ui_language.native_name().to_owned()),
			ReplyLanguage::English => None,
			ReplyLanguage::Other(s) => {
				let s = s.trim();
				(!s.is_empty()).then(|| s.to_owned())
			}
		}
	}

	/// The picker label.
	pub fn label(&self) -> String {
		match self {
			ReplyLanguage::UiLanguage => tr("UI language").to_owned(),
			ReplyLanguage::English => tr("English").to_owned(),
			ReplyLanguage::Other(s) if s.trim().is_empty() => tr("Other…").to_owned(),
			ReplyLanguage::Other(s) => s.clone(),
		}
	}
}

/// Reasoning effort requested from the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effort {
	/// Do not override the provider's configured effort.
	Off,
	None,
	Minimal,
	Low,
	Medium,
	High,
	ExtraHigh,
	Max,
	Ultra,
	Persistent,
}

impl Effort {
	/// The original manual choices for a custom endpoint or unknown model.
	pub const MANUAL: [Self; 4] = [Self::Off, Self::Low, Self::Medium, Self::High];

	pub fn from_codex(id: &str) -> Option<Self> {
		[
			Self::None,
			Self::Minimal,
			Self::Low,
			Self::Medium,
			Self::High,
			Self::ExtraHigh,
			Self::Max,
			Self::Ultra,
			Self::Persistent,
		]
		.into_iter()
		.find(|value| value.name() == id)
	}

	pub fn name(self) -> &'static str {
		match self {
			Effort::Off => "off",
			Effort::None => "none",
			Effort::Minimal => "minimal",
			Effort::ExtraHigh => "xhigh",
			Effort::Max => "max",
			Effort::Ultra => "ultra",
			Effort::Persistent => "persistent",
			Effort::Low => "low",
			Effort::Medium => "medium",
			Effort::High => "high",
		}
	}

	pub fn label(self, provider: ProviderKind) -> &'static str {
		match self {
			Effort::Off if provider == ProviderKind::Codex => tr("Codex default"),
			Effort::Off => tr("Off"),
			Effort::None => tr("None"),
			Effort::Minimal => tr("Minimal"),
			Effort::ExtraHigh => tr("Extra high"),
			Effort::Max => tr("Max"),
			Effort::Ultra => tr("Ultra"),
			Effort::Persistent => tr("Persistent"),
			Effort::Low => tr("Low"),
			Effort::Medium => tr("Medium"),
			Effort::High => tr("High"),
		}
	}

	fn wire(self) -> Option<String> {
		(self != Effort::Off).then(|| self.name().to_owned())
	}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
	pub provider: ProviderKind,
	/// Optional model override. Leave empty to use the Codex default.
	pub codex_model: String,
	/// Pinned IDs stay with the provider. They never select a different backend.
	pub favorite_models: Vec<(ProviderKind, String)>,
	/// Per-excerpt consent is the default, including for existing preferences.
	pub audio_permission: cadenza_agent::listen::AudioPermission,
	/// OpenRouter model id (presets: `cadenza_agent::config::MODEL_PRESETS`).
	pub model: String,
	/// Endpoint of the OpenAI-compatible provider (up to `/v1`).
	pub base_url: String,
	/// Model id at the OpenAI-compatible endpoint.
	pub compatible_model: String,
	pub reasoning: Effort,
	/// Spending cap per request, in USD.
	pub max_cost_usd: f64,
	/// USD per million input/output tokens for cost estimates when the endpoint reports
	/// no cost (`None`: Cadenza's price table, unknown models priced high).
	pub custom_price: Option<(f64, f64)>,
	/// Let the AI use installed third-party plugins.
	pub allow_plugins: bool,
	/// Language the AI producer answers in.
	pub reply_language: ReplyLanguage,
}

impl Default for AiSettings {
	fn default() -> Self {
		Self {
			provider: ProviderKind::default(),
			codex_model: String::new(),
			favorite_models: Vec::new(),
			audio_permission: Default::default(),
			model: DEFAULT_MODEL.into(),
			base_url: OPENAI_BASE_URL.into(),
			compatible_model: "gpt-5-mini".into(),
			reasoning: Effort::Off,
			max_cost_usd: DEFAULT_SESSION_MAX_COST_USD,
			custom_price: None,
			allow_plugins: false,
			reply_language: ReplyLanguage::UiLanguage,
		}
	}
}

impl AiSettings {
	/// Model presets offered next to the free-text model field.
	pub fn presets(&self) -> &'static [(&'static str, &'static str)] {
		match self.provider {
			ProviderKind::OpenRouter => MODEL_PRESETS,
			ProviderKind::Codex | ProviderKind::OpenAiCompatible => &[],
		}
	}

	/// The selected model id, empty for the default Codex model.
	pub fn current_model(&self) -> &str {
		match self.provider {
			ProviderKind::Codex => self.codex_model.trim(),
			ProviderKind::OpenRouter => &self.model,
			ProviderKind::OpenAiCompatible => &self.compatible_model,
		}
	}

	pub fn model_mut(&mut self) -> &mut String {
		match self.provider {
			ProviderKind::Codex => &mut self.codex_model,
			ProviderKind::OpenRouter => &mut self.model,
			ProviderKind::OpenAiCompatible => &mut self.compatible_model,
		}
	}

	/// Values clamped to something usable (old or hand-edited prefs).
	pub fn sanitized(mut self) -> Self {
		if !self.max_cost_usd.is_finite() || self.max_cost_usd <= 0.0 {
			self.max_cost_usd = DEFAULT_SESSION_MAX_COST_USD;
		}
		self.max_cost_usd = self.max_cost_usd.min(50.0);
		if self.model.trim().is_empty() {
			self.model = DEFAULT_MODEL.into();
		}
		if self.base_url.trim().is_empty() {
			self.base_url = OPENAI_BASE_URL.into();
		}
		self
	}

	fn manual_effort(&self) -> Option<String> {
		if Effort::MANUAL.contains(&self.reasoning) {
			self.reasoning.wire()
		} else {
			None
		}
	}

	/// The provider settings with `api_key`.
	pub fn provider_config(&self, api_key: Option<String>) -> ProviderConfig {
		match self.provider {
			ProviderKind::Codex => ProviderConfig::Codex(CodexConfig {
				model: self.codex_model.trim().to_owned(),
				effort: self.reasoning.wire(),
			}),
			ProviderKind::OpenRouter => {
				let mut c = OpenRouterConfig::new(self.model.trim(), api_key);
				c.reasoning_effort = self.manual_effort();
				ProviderConfig::OpenRouter(c)
			}
			ProviderKind::OpenAiCompatible => {
				let mut c = OpenRouterConfig::openai_compatible(
					self.base_url.trim(),
					self.compatible_model.trim(),
					api_key,
				);
				c.reasoning_effort = self.manual_effort();
				ProviderConfig::OpenAiCompatible(c)
			}
		}
	}

	/// The agent's session settings for these choices.
	pub fn session_config(
		&self,
		api_key: Option<String>,
		transcript: std::path::PathBuf,
	) -> SessionConfig {
		let mut config = SessionConfig::new(self.provider_config(api_key), transcript);
		config.suggestions = true;
		// Codex handles usage itself and may only use the built-in tools.
		if self.provider != ProviderKind::Codex {
			config.max_cost_usd = self.max_cost_usd;
			config.allow_plugins = self.allow_plugins;
			config.price = self
				.custom_price
				.map(|(input, output)| Price { input, output });
		}
		config
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extended_levels_roundtrip_only_on_codex() {
		for id in ["none", "minimal", "xhigh", "max", "ultra", "persistent"] {
			let mut settings = AiSettings {
				reasoning: Effort::from_codex(id).unwrap(),
				..Default::default()
			};
			let ProviderConfig::Codex(config) = settings.provider_config(None) else {
				unreachable!()
			};
			assert_eq!(config.effort.as_deref(), Some(id));
			settings.provider = ProviderKind::OpenRouter;
			let ProviderConfig::OpenRouter(config) = settings.provider_config(None) else {
				unreachable!()
			};
			assert!(config.reasoning_effort.is_none());
		}
		assert!(Effort::from_codex("unrecognized").is_none());
	}

	#[test]
	fn new_settings_defer_to_codex_and_preserve_other_providers_options() {
		let mut s = AiSettings::default();
		assert_eq!(s.provider, ProviderKind::Codex);
		assert!(s.presets().is_empty());
		let ProviderConfig::Codex(defaults) = s.provider_config(None) else {
			panic!("wrong provider")
		};
		assert!(defaults.model.is_empty());
		assert_eq!(defaults.effort, None);

		s.codex_model = "  custom-model  ".into();
		s.reasoning = Effort::High;
		s.allow_plugins = true;
		s.custom_price = Some((1.0, 3.0));
		let mut back: AiSettings =
			serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
		assert_eq!(back, s);
		assert_eq!(back.current_model(), "custom-model");
		let config = back.session_config(Some("ignored".into()), "t.jsonl".into());
		let ProviderConfig::Codex(c) = config.provider else {
			panic!("wrong provider")
		};
		assert_eq!(c.model, "custom-model");
		assert_eq!(c.effort.as_deref(), Some("high"));
		assert!(!config.allow_plugins);
		assert!(config.price.is_none());

		back.provider = ProviderKind::OpenAiCompatible;
		let other = back.session_config(None, "t.jsonl".into());
		assert!(other.allow_plugins);
		assert_eq!(other.price.unwrap().output, 3.0);
	}

	#[test]
	fn saved_providers_and_models_survive_the_new_default() {
		for (prefs, provider) in [
			(
				r#"{"provider":"OpenRouter","model":"my-model","reasoning":"Low"}"#,
				ProviderKind::OpenRouter,
			),
			(
				r#"{"provider":"OpenAiCompatible","compatible_model":"my-model","reasoning":"Low"}"#,
				ProviderKind::OpenAiCompatible,
			),
		] {
			let s = serde_json::from_str::<AiSettings>(prefs)
				.unwrap()
				.sanitized();
			assert_eq!(s.provider, provider);
			assert_eq!(s.current_model(), "my-model");
			assert_eq!(s.reasoning, Effort::Low);
			assert!(s.codex_model.is_empty());
		}
	}

	#[test]
	fn settings_round_trip_and_map_to_providers() {
		let mut s = AiSettings {
			provider: ProviderKind::OpenAiCompatible,
			base_url: "http://localhost:11434/v1".into(),
			compatible_model: "llama3".into(),
			reasoning: Effort::Off,
			custom_price: Some((0.0, 0.0)),
			..AiSettings::default()
		};
		let back: AiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
		assert_eq!(back, s);
		let config = s.session_config(None, "/tmp/t.jsonl".into());
		let ProviderConfig::OpenAiCompatible(c) = &config.provider else {
			panic!("wrong provider")
		};
		assert_eq!(c.base_url, "http://localhost:11434/v1");
		assert_eq!(c.reasoning_effort, None);
		assert_eq!(config.price.unwrap().input, 0.0);
		s.provider = ProviderKind::OpenRouter;
		assert_eq!(s.current_model(), DEFAULT_MODEL);
		assert!(!s.presets().is_empty());
		// Old prefs without the field, nonsense values.
		let partial: AiSettings = serde_json::from_str("{\"max_cost_usd\": -3}").unwrap();
		assert_eq!(partial.reply_language, ReplyLanguage::UiLanguage);
		assert_eq!(
			partial.sanitized().max_cost_usd,
			DEFAULT_SESSION_MAX_COST_USD
		);
	}

	#[test]
	fn reply_language_resolves_to_a_hint_or_none() {
		use crate::i18n::Language;
		assert_eq!(
			ReplyLanguage::UiLanguage.resolve_name(Language::English),
			None
		);
		assert_eq!(
			ReplyLanguage::UiLanguage.resolve_name(Language::Spanish),
			Some("Español".to_owned())
		);
		assert_eq!(ReplyLanguage::English.resolve_name(Language::Spanish), None);
		assert_eq!(
			ReplyLanguage::Other("Italiano".into()).resolve_name(Language::English),
			Some("Italiano".to_owned())
		);
		assert_eq!(
			ReplyLanguage::Other("   ".into()).resolve_name(Language::English),
			None
		);
		let json = serde_json::to_string(&ReplyLanguage::Other("Català".into())).unwrap();
		assert_eq!(
			serde_json::from_str::<ReplyLanguage>(&json).unwrap(),
			ReplyLanguage::Other("Català".into())
		);
	}
}
