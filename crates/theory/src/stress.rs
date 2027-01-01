//! Editable lexical stress suggestions. Word boundaries and syllable counts
//! belong to the text, independently of how the lyric is fitted to the melody.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum Language {
	#[serde(rename = "en", alias = "English", alias = "english")]
	English,
	#[serde(rename = "pl", alias = "Polish", alias = "polish")]
	Polish,
}

#[derive(Debug, Clone, Serialize)]
pub struct Word {
	pub syllables: Vec<String>,
	/// One-based primary stress, or zero for an unstressed word.
	pub stress: usize,
	pub source: &'static str,
	pub review: bool,
}

// Small pronunciation exceptions and useful examples where vowel counting
// alone misses a boundary. The spelling is for alignment, not phonetic output.
fn pronunciation(language: Language, word: &str) -> Option<(&'static str, usize)> {
	Some(match language {
		Language::English => match word {
			"above" => ("a-bove", 2),
			"again" => ("a-gain", 2),
			"around" => ("a-round", 2),
			"away" => ("a-way", 2),
			"banana" => ("ba-na-na", 2),
			"begin" => ("be-gin", 2),
			"before" => ("be-fore", 2),
			"believe" => ("be-lieve", 2),
			"between" => ("be-tween", 2),
			"beyond" => ("be-yond", 2),
			"beautiful" => ("beau-ti-ful", 1),
			"city" => ("cit-y", 1),
			"computer" => ("com-pu-ter", 2),
			"control" => ("con-trol", 2),
			"every" => ("ev-ery", 1),
			"family" => ("fam-i-ly", 1),
			"follow" => ("fol-low", 1),
			"forget" => ("for-get", 2),
			"forever" => ("for-ev-er", 2),
			"guitar" => ("gui-tar", 2),
			"hello" => ("hel-lo", 2),
			"hotel" => ("ho-tel", 2),
			"idea" => ("i-de-a", 2),
			"inside" => ("in-side", 2),
			"listen" => ("lis-ten", 1),
			"music" => ("mu-sic", 1),
			"photograph" => ("pho-to-graph", 1),
			"photography" => ("pho-tog-ra-phy", 2),
			"piano" => ("pi-an-o", 2),
			"remember" => ("re-mem-ber", 2),
			"return" => ("re-turn", 2),
			"rhythm" => ("rhyth-m", 1),
			"today" => ("to-day", 2),
			"together" => ("to-geth-er", 2),
			"tomorrow" => ("to-mor-row", 2),
			"tonight" => ("to-night", 2),
			"understand" => ("un-der-stand", 3),
			"without" => ("with-out", 2),
			_ => return None,
		},
		Language::Polish => match word {
			"muzyka" => ("mu-zy-ka", 1),
			"matematyka" => ("ma-te-ma-ty-ka", 3),
			"fizyka" => ("fi-zy-ka", 1),
			"polityka" => ("po-li-ty-ka", 2),
			"gramatyka" => ("gra-ma-ty-ka", 2),
			"technika" => ("tech-ni-ka", 1),
			"opera" => ("o-pe-ra", 1),
			"uniwersytet" => ("u-ni-wer-sy-tet", 4),
			"rzeczpospolita" => ("rzecz-pos-po-li-ta", 3),
			"ogóle" => ("o-gó-le", 1),
			_ => return None,
		},
	})
}

// Approximate vowel nuclei for unknown words. In Polish, i before another
// vowel usually marks palatalization. Keep separate nuclei in other hiatuses.
fn guess_syllables(language: Language, word: &str) -> Vec<String> {
	let english = language == Language::English;
	let vowels = if english { "aeiouy" } else { "aąeęioóuy" };
	let chars: Vec<_> = word.chars().collect();
	let mut nuclei = Vec::new();
	for (i, &ch) in chars.iter().enumerate() {
		if !vowels.contains(ch) {
			continue;
		}
		if english {
			if i > 0 && vowels.contains(chars[i - 1]) {
				continue;
			}
			if ch == 'e' && !nuclei.is_empty() {
				let ending = &chars[i + 1..];
				let syllabic_le = i >= 2 && chars[i - 1] == 'l' && !vowels.contains(chars[i - 2]);
				if ((ending.is_empty() || ending == ['s']) && !syllabic_le)
					|| (ending == ['d'] && !matches!(chars[i - 1], 't' | 'd'))
				{
					continue;
				}
			}
		} else if ch == 'i' && chars.get(i + 1).is_some_and(|&v| vowels.contains(v)) {
			continue;
		}
		nuclei.push(i);
	}
	let mut result = Vec::new();
	let mut start = 0;
	for pair in nuclei.windows(2) {
		let mut cut = pair[1];
		if !english && chars[cut - 1] == 'i' {
			cut -= 1;
		}
		if cut > pair[0] + 1 && !vowels.contains(chars[cut - 1]) {
			cut -= 1;
			if cut > pair[0] + 1
				&& matches!(
					(chars[cut - 1], chars[cut]),
					('c' | 's' | 't' | 'p', 'h') | ('s' | 'c' | 'r', 'z') | ('d', 'z' | 'ż' | 'ź')
				) {
				cut -= 1;
			}
		}
		result.push(chars[start..cut].iter().collect());
		start = cut;
	}
	result.push(chars[start..].iter().collect());
	result
}

fn stress(language: Language, word: &str, count: usize) -> (usize, &'static str, bool) {
	if count == 1 {
		let weak = match language {
			Language::English => matches!(
				word,
				"a" | "an" | "the" | "of" | "to" | "and" | "in" | "on" | "for" | "at"
			),
			Language::Polish => matches!(
				word,
				"i" | "a" | "się" | "do" | "na" | "od" | "po" | "że" | "za"
			),
		};
		return (usize::from(!weak), "monosyllable", false);
	}
	match language {
		Language::Polish => {
			// Past-tense personal endings and conditional particles do not
			// normally move the primary stress of the underlying verb.
			let extra = if word.ends_with("byśmy") || word.ends_with("byście") {
				2
			} else if [
				"liśmy", "łyśmy", "liście", "łyście", "łby", "łaby", "liby", "łyby", "łbym",
				"łabym", "łbyś", "łabyś",
			]
			.iter()
			.any(|end| word.ends_with(end))
			{
				1
			} else {
				0
			};
			if extra > 0 {
				(count.saturating_sub(1 + extra).max(1), "verb ending", true)
			} else {
				(count - 1, "penultimate", false)
			}
		}
		Language::English => {
			let primary = if ["ee", "eer", "ese", "oon"]
				.iter()
				.any(|s| word.ends_with(s))
			{
				count
			} else if ["ic", "tion", "sion"].iter().any(|s| word.ends_with(s)) {
				count - 1
			} else if ["ity", "ical", "graphy"].iter().any(|s| word.ends_with(s)) {
				count.saturating_sub(2).max(1)
			} else {
				1
			};
			(primary, "estimated", true)
		}
	}
}

/// Separate a phrase into words with primary-stress suggestions. Hyphens
/// explicitly mark syllable breaks and take precedence over guessed breaks.
pub fn scan(language: Language, text: &str) -> Vec<Word> {
	let mut words = Vec::new();
	let mut prefix = String::new();
	for raw in text.split(|c: char| !c.is_alphabetic() && !matches!(c, '-' | '\'' | '’')) {
		let spelling = raw.trim_matches(['-', '\'', '’']).to_lowercase();
		let plain = spelling.replace('-', "");
		if plain.is_empty() {
			continue;
		}
		if language == Language::Polish && matches!(plain.as_str(), "w" | "z" | "k" | "s") {
			prefix.push_str(&plain);
			prefix.push(' ');
			continue;
		}
		let known = pronunciation(language, &plain);
		let breaks = if spelling.contains('-') {
			Some(spelling.as_str())
		} else {
			known.map(|v| v.0)
		};
		let mut syllables = if let Some(annotated) = breaks {
			annotated
				.split('-')
				.filter(|s| !s.is_empty())
				.map(str::to_owned)
				.collect()
		} else {
			guess_syllables(language, &plain)
		};
		let (stress, source, review) = match known {
			Some((form, accent)) if form.split('-').count() == syllables.len() => {
				(accent, "lexicon", false)
			}
			_ => stress(language, &plain, syllables.len()),
		};
		if !prefix.is_empty() {
			syllables[0].insert_str(0, &prefix);
			prefix.clear();
		}
		words.push(Word {
			syllables,
			stress,
			source,
			review,
		});
	}
	words
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn polish_default_exception_and_conditional() {
		let words = scan(
			Language::Polish,
			"Muzyka, melodia. Czytaliśmy, czytalibyśmy.",
		);
		let accents: Vec<_> = words
			.iter()
			.map(|w| (w.syllables.len(), w.stress))
			.collect();
		assert_eq!(accents, [(3, 1), (3, 2), (4, 2), (5, 2)]);
		assert_eq!(words[0].syllables, ["mu", "zy", "ka"]);
		assert_eq!(words[1].syllables, ["me", "lo", "dia"]);
		assert_eq!(words[2].source, "verb ending");
	}

	#[test]
	fn english_stress_can_shift_with_a_suffix_or_a_different_pronunciation() {
		let words = scan(Language::English, "photograph photography, re-cord a fi-re");
		let accents: Vec<_> = words
			.iter()
			.map(|w| (w.syllables.len(), w.stress))
			.collect();
		assert_eq!(accents, [(3, 1), (4, 2), (2, 1), (1, 0), (2, 1)]);
		assert!(words[2].review);
		assert_eq!(words[4].syllables, ["fi", "re"]);
	}
}
