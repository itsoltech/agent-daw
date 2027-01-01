//! The device list behind the browser panel: built-in devices and scanned plugins.

use cadenza_dsp::{DeviceRole, FactoryPreset};
use cadenza_plugin_host::PluginCatalog;

/// Where a device comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
	Builtin,
	/// A shortcut to a factory instrument on the built-in Sampler.
	Sampler(&'static str),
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
	/// Shortcuts share their device id with the plain Sampler.
	pub fn preset_name(&self) -> Option<&str> {
		matches!(self.source, Source::Sampler(_)).then_some(self.name.as_str())
	}

	pub fn matches(&self, query: &str) -> bool {
		let q = query.trim().to_lowercase();
		q.is_empty()
			|| q.split_whitespace().all(|word| {
				self.name.to_lowercase().contains(word)
					|| self.detail.to_lowercase().contains(word)
					|| self.id.to_lowercase().contains(word)
					|| match self.source {
						Source::Sampler(category) => instrument_match(category, &self.name, word),
						Source::Builtin => match self.id.as_str() {
							"pitch_correct" => {
								"vocal tune auto tune autotune auto-tune pitch correction"
							}
							"guitar_amp" => {
								"gitara gitarowy wzmacniacz kolumna przester distortion overdrive crunch cabinet"
							}
							"wah" => "wah-wah auto-wah autowah guitar gitara kaczka pedał pedal",
							_ => "",
						}
						.contains(word),
						Source::Plugin => false,
					}
			})
	}
}

/// Polish search terms shared by the device shortcuts and the Sampler's preset list.
fn instrument_match(category: &str, name: &str, word: &str) -> bool {
	let family = match category {
		"Acoustic" => "acoustic akustyczne akustyczny akustyczna",
		"Guitar" => "guitar gitara gitary gitarowe",
		_ => return false,
	};
	let aliases = match name {
		"Upright Piano" => "pianino fortepian",
		"Chamber Violins" => "skrzypce kameralne smyczki",
		"Chamber Cellos" => "wiolonczela wiolonczele kameralne smyczki",
		"Pizzicato Bass" => "kontrabas szarpany smyczki",
		"Pizzicato Violins" => "skrzypce szarpane smyczki",
		"Concert Flute" => "flet poprzeczny koncertowy dęte dete drewniane",
		"Clarinet" => "klarnet dęte dete drewniane",
		"Oboe" => "obój oboj dęte dete drewniane",
		"French Horn" => "waltornia róg rog francuski dęte dete blaszane",
		"Solo Trumpet" => "trąbka trabka solowa dęte dete blaszane",
		"Concert Harp" => "harfa koncertowa",
		"Marimba" => "perkusyjne",
		"Glockenspiel" => "dzwonki orkiestrowe perkusyjne",
		"Xylophone" => "ksylofon perkusyjne",
		"Alto Sax" => "saksofon altowy saxophone dęte dete drewniane",
		"Tenor Sax" => "saksofon tenorowy saxophone dęte dete drewniane",
		"Nylon Guitar" => "klasyczna nylonowa classical",
		"Archtop Guitar" => "akustyczna jazzowa acoustic",
		"Electric Guitar" => "elektryczna czysta clean",
		"Muted Guitar" => "tłumiona tlumiona palm mute",
		"Electric Bass" => "basowa palcami fingered",
		"Picked Bass" => "basowa kostką kostka plectrum",
		_ => "",
	};
	family.contains(word) || aliases.contains(word)
}

pub(crate) fn preset_matches(device: &str, preset: &FactoryPreset, words: &[String]) -> bool {
	if words.is_empty() {
		return true;
	}
	let text = format!("{} {} {}", preset.name, preset.category, preset.description).to_lowercase();
	words.iter().all(|word| {
		text.contains(word.as_str())
			|| device == "sampler" && instrument_match(preset.category, preset.name, word)
			|| preset.category == "Guitar" && "gitara gitarowe gitary".contains(word)
	})
}

/// Every device, built-ins first, then recorded instruments in factory order and plugins.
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
	builtin.extend(
		cadenza_dsp::factory_presets("sampler")
			.iter()
			.filter(|p| matches!(p.category, "Acoustic" | "Guitar"))
			.map(|p| BrowserItem {
				id: "sampler".to_owned(),
				name: p.name.to_owned(),
				role: DeviceRole::Instrument,
				source: Source::Sampler(p.category),
				detail: String::new(),
				description: p.description.to_owned(),
			}),
	);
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
	fn recorded_instrument_search_agrees_in_devices_and_sampler_presets() {
		let all = items(None);
		let sampler = all.iter().find(|i| i.id == "sampler").unwrap();
		assert_eq!(sampler.preset_name(), None);
		let presets = cadenza_dsp::factory_presets("sampler");
		for (query, expected) in [
			("pianino akustyczne", "Upright Piano"),
			("fortepian", "Upright Piano"),
			("skrzypce kameralne", "Chamber Violins"),
			("wiolonczela", "Chamber Cellos"),
			("kontrabas", "Pizzicato Bass"),
			("skrzypce pizz", "Pizzicato Violins"),
			("flet", "Concert Flute"),
			("klarnet", "Clarinet"),
			("OBÓJ", "Oboe"),
			("oboj", "Oboe"),
			("róg francuski", "French Horn"),
			("rog", "French Horn"),
			("waltornia", "French Horn"),
			("TRĄBKA", "Solo Trumpet"),
			("trabka", "Solo Trumpet"),
			("harfa", "Concert Harp"),
			("marimba", "Marimba"),
			("dzwonki", "Glockenspiel"),
			("ksylofon", "Xylophone"),
			("saksofon altowy", "Alto Sax"),
			("saksofon tenorowy", "Tenor Sax"),
			("gitara klasyczna", "Nylon Guitar"),
			("gitara akustyczna", "Archtop Guitar"),
			("gitara elektryczna", "Electric Guitar"),
			("gitara tlumiona", "Muted Guitar"),
			("gitara basowa palcami", "Electric Bass"),
			("bas kostką", "Picked Bass"),
		] {
			let matches: Vec<_> = all.iter().filter(|i| i.matches(query)).collect();
			assert_eq!(matches.len(), 1, "{query}");
			assert_eq!(matches[0].preset_name(), Some(expected));
			let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
			let shown: Vec<_> = presets
				.iter()
				.filter(|p| preset_matches("sampler", p, &words))
				.map(|p| p.name)
				.collect();
			assert_eq!(shown, [expected], "{query}");
		}
	}

	#[test]
	fn builtins_are_listed_and_searchable() {
		let all = items(None);
		for (q, id) in [
			("kaczka", "wah"),
			("wzmacniacz gitarowy", "guitar_amp"),
			("przester", "guitar_amp"),
		] {
			assert!(all.iter().any(|i| i.id == id && i.matches(q)));
		}
		assert!(
			all.iter()
				.any(|i| i.id == "poly_synth" && i.role == DeviceRole::Instrument)
		);
		assert!(
			all.iter()
				.any(|i| i.id == "reverb" && i.role == DeviceRole::Effect)
		);
		let found: Vec<_> = all.iter().filter(|i| i.matches("REV")).collect();
		assert_eq!(found.len(), 1);
		assert!(all.iter().all(|i| i.matches("  ")));
		assert!(!all.iter().any(|i| i.matches("zzz")));
		for query in ["auto tune", "Auto-Tune", "autotune", "vocal tune"] {
			assert!(
				all.iter()
					.any(|i| i.id == "pitch_correct" && i.matches(query))
			);
		}
	}
}
