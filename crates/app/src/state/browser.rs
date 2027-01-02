//! The device list behind the browser panel: built-in devices and scanned plugins.

use cadenza_dsp::{DeviceRole, FactoryPreset};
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
		&[
			"compressor",
			"limiter",
			"transient_shaper",
			"volume_shaper",
			"gain",
		],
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
			"guitar_amp",
			"wah",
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
		// Exact recorded instrument names have a dedicated device row.
		// Still allow searching for a longer preset name on a different synth.
		if self.source == Source::Builtin
			&& cadenza_dsp::factory_presets("sampler").iter().any(|p| {
				matches!(p.category, "Acoustic" | "Guitar") && p.name.eq_ignore_ascii_case(&q)
			}) {
			return false;
		}
		let aliases = match self.id.as_str() {
			"poly_synth" => "synthesizer supersaw wavetable unison edm trance pluck bass lead",
			"volume_shaper" => "sidechain pump ducking rhythm gate edm",
			"drum_designer" => "snare kick ghost kit cymbal percussion hands position rebound",
			"hybrid_synth" => {
				"synthesizer fm additive physical string resonator mono sub piano sympathy action key off palm mute pluck slide"
			}
			"instrument_rack" => "layer split multisample macro velocity",
			"studio_room" => "reverb ambience early reflections shared return",
			"vintage" => "tape vinyl wow flutter lo-fi lofi early sampler",
			"pitch_correct" => "vocal tune auto tune autotune auto-tune pitch correction",
			"guitar_amp" => {
				"gitara gitarowy wzmacniacz kolumna przester distortion overdrive crunch cabinet"
			}
			"wah" => "wah-wah auto-wah autowah guitar gitara kaczka pedał pedal",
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
				|| matches!(self.source, Source::Sampler(c) if instrument_match(c, &self.name, word))
				|| self.source == Source::Builtin
					&& cadenza_dsp::factory_presets(&self.id)
						.iter()
						// Recorded instruments already have dedicated rows.
						.filter(|p| {
							self.id != "sampler" || !matches!(p.category, "Acoustic" | "Guitar")
						})
						.any(|preset| preset.name.to_lowercase().contains(word))
		})
	}
}

/// Family heading and extra search terms shared by Devices and the Sampler presets.
fn instrument_info(name: &str) -> (&'static str, &'static str) {
	match name {
		"Grand Piano" => (mark("Keys"), "fortepian koncertowy yamaha c5"),
		"Upright Piano" => (mark("Keys"), "pianino"),
		"Pipe Organ" => (
			mark("Keys"),
			"organy piszczałkowe piszczalkowe kościelne koscielne",
		),
		"Solo Violin" => (mark("Strings"), "skrzypce solowe smyczkiem"),
		"Chamber Violins" => (mark("Strings"), "skrzypce kameralne"),
		"Chamber Violas" => (mark("Strings"), "altówka altowka altówki altowki kameralne"),
		"Chamber Cellos" => (mark("Strings"), "wiolonczela wiolonczele kameralne"),
		"Bowed Bass" => (mark("Strings"), "kontrabas smyczkiem arco double bass"),
		"Staccato Violins" => (mark("Strings"), "skrzypce krótkie krotkie spiccato"),
		"Staccato Cellos" => (
			mark("Strings"),
			"wiolonczela wiolonczele krótkie krotkie spiccato",
		),
		"Pizzicato Bass" => (mark("Strings"), "kontrabas szarpany double bass"),
		"Pizzicato Violins" => (mark("Strings"), "skrzypce szarpane"),
		"Pizzicato Cellos" => (mark("Strings"), "wiolonczela wiolonczele szarpane"),
		"Piccolo" => (mark("Woodwinds"), "flet piccolo pikolo"),
		"Concert Flute" => (mark("Woodwinds"), "flet poprzeczny koncertowy"),
		"Clarinet" => (mark("Woodwinds"), "klarnet"),
		"Oboe" => (mark("Woodwinds"), "obój oboj"),
		"Bassoon" => (mark("Woodwinds"), "fagot"),
		"Alto Sax" => (mark("Woodwinds"), "saksofon altowy saxophone"),
		"Tenor Sax" => (mark("Woodwinds"), "saksofon tenorowy saxophone"),
		"French Horn" => (mark("Brass"), "waltornia róg rog francuski długa dluga"),
		"Solo Trumpet" => (mark("Brass"), "trąbka trabka solowa"),
		"Tenor Trombone" => (mark("Brass"), "puzon tenorowy"),
		"Tuba" => (mark("Brass"), "tuba basowa"),
		"Staccato Horn" => (mark("Brass"), "waltornia róg rog krótkie krotkie"),
		"Staccato Trumpet" => (mark("Brass"), "trąbka trabka krótkie krotkie"),
		"Timpani" => (mark("Percussion"), "kotły kotly orkiestrowe kettledrums"),
		"Marimba" => (mark("Percussion"), "marimba"),
		"Glockenspiel" => (mark("Percussion"), "dzwonki orkiestrowe"),
		"Xylophone" => (mark("Percussion"), "ksylofon"),
		"Concert Harp" => (mark("Plucked strings"), "harfa koncertowa"),
		"Strumstick" => (mark("Plucked strings"), "strumstick"),
		"Dan Tranh" => (mark("Plucked strings"), "cytra wietnamska đàn tranh zither"),
		"Plucked Psaltery" => (
			mark("Plucked strings"),
			"psalterium psałterium psalterz psałterz",
		),
		"Nylon Guitar" => (mark("Guitar"), "klasyczna nylonowa classical"),
		"Archtop Guitar" => (mark("Guitar"), "akustyczna jazzowa acoustic"),
		"Electric Guitar" => (mark("Guitar"), "elektryczna czysta clean"),
		"Muted Guitar" => (mark("Guitar"), "tłumiona tlumiona palm mute"),
		"Electric Bass" => (mark("Guitar"), "basowa palcami fingered"),
		"Picked Bass" => (mark("Guitar"), "basowa kostką kostka plectrum"),
		_ => ("", ""),
	}
}

pub(crate) fn instrument_family(name: &str) -> &'static str {
	instrument_info(name).0
}

fn instrument_match(category: &str, name: &str, word: &str) -> bool {
	let terms = match category {
		"Acoustic" => "acoustic akustyczne akustyczny akustyczna",
		"Guitar" => "guitar gitara gitary gitarowe",
		_ => return false,
	};
	let (family, aliases) = instrument_info(name);
	let group = match family {
		"Keys" => "keys klawiszowe",
		"Strings" => "strings smyczki smyczkowe",
		"Woodwinds" => "woodwinds dęte dete drewniane",
		"Brass" => "brass dęte dete blaszane",
		"Percussion" => "percussion perkusja perkusyjne",
		"Plucked strings" => "plucked strings strunowe szarpane",
		_ => "",
	};
	terms.contains(word) || aliases.contains(word) || group.contains(word)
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
			("fortepian", "Grand Piano"),
			("organy piszczałkowe", "Pipe Organ"),
			("skrzypce solowe", "Solo Violin"),
			("altowka", "Chamber Violas"),
			("skrzypce spiccato", "Staccato Violins"),
			("wiolonczela staccato", "Staccato Cellos"),
			("wiolonczele pizz", "Pizzicato Cellos"),
			("kontrabas smyczkiem", "Bowed Bass"),
			("flet pikolo", "Piccolo"),
			("fagot", "Bassoon"),
			("puzon", "Tenor Trombone"),
			("tuba", "Tuba"),
			("róg staccato", "Staccato Horn"),
			("trąbka staccato", "Staccato Trumpet"),
			("kotły", "Timpani"),
			("cytra", "Dan Tranh"),
			("strumstick", "Strumstick"),
			("psałterium", "Plucked Psaltery"),
			("skrzypce kameralne", "Chamber Violins"),
			("wiolonczele kameralne", "Chamber Cellos"),
			("kontrabas szarpany", "Pizzicato Bass"),
			("skrzypce pizz", "Pizzicato Violins"),
			("flet poprzeczny", "Concert Flute"),
			("klarnet", "Clarinet"),
			("OBÓJ", "Oboe"),
			("oboj", "Oboe"),
			("róg francuski", "French Horn"),
			("rog francuski", "French Horn"),
			("waltornia długa", "French Horn"),
			("TRĄBKA SOLOWA", "Solo Trumpet"),
			("trabka solowa", "Solo Trumpet"),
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
	fn acoustic_shortcuts_are_contiguous_by_family() {
		let mut families = std::collections::BTreeSet::new();
		let mut previous = "";
		for item in items(None)
			.iter()
			.filter(|i| i.source == Source::Sampler("Acoustic"))
		{
			let family = instrument_family(&item.name);
			assert!(!family.is_empty(), "{}", item.name);
			if family != previous {
				assert!(
					families.insert(family),
					"{family} was split across two headings"
				);
				previous = family;
			}
		}
		assert!(families.contains("Strings") && families.contains("Brass"));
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
		let all: Vec<_> = items(None)
			.into_iter()
			.filter(|i| i.source == Source::Builtin)
			.collect();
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
			("volume_shaper", "Kick Lock"),
			("poly_synth", "Skyline Supersaw"),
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
