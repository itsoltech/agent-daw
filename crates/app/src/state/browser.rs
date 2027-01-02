//! The device list behind the browser panel: built-in devices and scanned plugins.

use cadenza_dsp::DeviceRole;
use cadenza_plugin_host::PluginCatalog;

use crate::i18n::{mark, tr_str};

/// Display order in the browser. Device roles still determine insertion and drops.
pub const CATEGORIES: &[(&str, &[&str])] = &[
	(
		mark("Keys & synths"),
		&["hybrid_synth", "poly_synth", "electric_piano"],
	),
	(
		mark("Drums"),
		&["drum_designer", "drum_machine", "drum_sampler"],
	),
	(mark("Racks & samplers"), &["instrument_rack", "sampler"]),
	(
		mark("Dynamics & gain"),
		&["compressor", "limiter", "transient_shaper", "gain"],
	),
	(mark("EQ & pitch"), &["eq", "pitch_correct"]),
	(
		mark("Space & modulation"),
		&["reverb", "studio_room", "delay", "chorus"],
	),
	(
		mark("Saturation & texture"),
		&[
			"saturator",
			"multiband_saturator",
			"resonant_saturator",
			"amp_cab",
			"rate_reducer",
			"vintage",
		],
	),
];
pub const PLUGINS: &str = mark("Plugins");

/// Where a device comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
	Builtin,
	Plugin,
}

/// One insertable device. `id` is the id the command API (and MCP `insert_device`) uses:
/// a built-in id (`"reverb"`) or `clap:<id>` / `vst3:<class id>`.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserItem {
	pub id: String,
	pub name: String,
	pub role: DeviceRole,
	pub source: Source,
	/// Vendor and format for plugins (`"u-he · CLAP"`), empty for built-ins.
	pub detail: String,
	pub description: String,
}

impl BrowserItem {
	pub fn category(&self) -> &'static str {
		if self.source == Source::Plugin {
			return PLUGINS;
		}
		CATEGORIES
			.iter()
			.find(|(_, ids)| ids.contains(&self.id.as_str()))
			.map_or("", |(name, _)| name)
	}

	pub fn matches(&self, query: &str) -> bool {
		let q = query.trim().to_lowercase();
		if q.is_empty() {
			return true;
		}
		let aliases = match self.id.as_str() {
			"drum_designer" => "snare kick ghost kit cymbal percussion hands position rebound",
			"hybrid_synth" => {
				"synthesizer fm additive physical string resonator mono sub piano sympathy action key off palm mute pluck slide"
			}
			"instrument_rack" => "layer split multisample macro velocity",
			"studio_room" => "reverb ambience early reflections shared return",
			"vintage" => "tape vinyl wow flutter lo-fi lofi early sampler",
			"pitch_correct" => "vocal tune auto tune autotune auto-tune pitch correction",
			_ => "",
		};
		let category = self.category();
		let text = format!(
			"{} {} {} {} {} {aliases}",
			self.name,
			self.detail,
			self.id,
			category,
			tr_str(category)
		)
		.to_lowercase();
		q.split_whitespace().all(|word| {
			text.contains(word)
				|| self.source == Source::Builtin
					&& cadenza_dsp::factory_presets(&self.id)
						.iter()
						.any(|preset| preset.name.to_lowercase().contains(word))
		})
	}
}

/// Every device, built-ins first, each group sorted by name.
pub fn items(catalog: Option<&PluginCatalog>) -> Vec<BrowserItem> {
	let mut builtin: Vec<BrowserItem> = cadenza_dsp::registry()
		.iter()
		.map(|d| BrowserItem {
			id: d.id.to_owned(),
			name: d.name.to_owned(),
			role: d.role,
			source: Source::Builtin,
			detail: String::new(),
			description: d.description.to_owned(),
		})
		.collect();
	builtin.sort_by(|a, b| a.name.cmp(&b.name));
	let mut plugins: Vec<BrowserItem> = catalog
		.into_iter()
		.flat_map(PluginCatalog::descriptors)
		.map(|d| BrowserItem {
			id: cadenza_mcp::convert::plugin_device_id(d),
			name: d.name.clone(),
			role: d.role.into(),
			source: Source::Plugin,
			detail: format!("{} · {}", d.vendor, d.format.as_str().to_uppercase()),
			description: d.description.clone(),
		})
		.collect();
	plugins.sort_by_key(|a| a.name.to_lowercase());
	builtin.extend(plugins);
	builtin
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn builtins_are_listed_and_searchable() {
		let all = items(None);
		assert!(
			all.iter()
				.any(|i| i.id == "poly_synth" && i.role == DeviceRole::Instrument)
		);
		assert!(
			all.iter()
				.any(|i| i.id == "reverb" && i.role == DeviceRole::Effect)
		);
		let found: Vec<_> = all
			.iter()
			.filter(|i| i.matches("REVERB"))
			.map(|i| i.id.as_str())
			.collect();
		assert_eq!(found, ["reverb", "studio_room"]);
		assert!(all.iter().all(|i| i.matches("  ")));
		assert!(!all.iter().any(|i| i.matches("zzz")));
		for query in ["auto tune", "Auto-Tune", "autotune", "vocal tune"] {
			assert!(
				all.iter()
					.any(|i| i.id == "pitch_correct" && i.matches(query))
			);
		}
	}

	#[test]
	fn categories_cover_every_builtin_once() {
		let all = items(None);
		assert_eq!(
			all.len(),
			CATEGORIES.iter().map(|(_, ids)| ids.len()).sum::<usize>()
		);
		for item in &all {
			assert!(!item.category().is_empty(), "{}", item.id);
			assert!(item.matches(item.category()));
		}
		for (id, name) in [
			("hybrid_synth", "Felt Upright"),
			("hybrid_synth", "Finger Bass"),
			("drum_designer", "Live Pocket"),
			("instrument_rack", "Room Keys"),
			("instrument_rack", "Organic Drums"),
			("studio_room", "Intimate Studio"),
		] {
			assert!(
				all.iter().any(|item| item.id == id && item.matches(name)),
				"{name}"
			);
		}
	}
}
