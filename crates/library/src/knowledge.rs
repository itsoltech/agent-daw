//! Read-only music production research, separate from the playable style packs.
//! Only the reviewed snapshot is embedded. No scanning user directories, resolving
//! source links, reading the project, or interpreting examples as commands.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use crate::library::words;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(
	Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
	Technique,
	Guide,
	Prompt,
	Plugin,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchArgs {
	/// Short English musical goal, symptom or exact ID. Omit to browse by kind.
	#[serde(default)]
	pub query: String,
	/// Technique, decision guide, creative prompt or plugin listening test.
	pub kind: Option<Kind>,
	/// Number of short matches, 1..=10 (default 5).
	pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetArgs {
	/// One exact ID returned by the search (e.g. T001).
	pub id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
	entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
	id: String,
	kind: Kind,
	title: String,
	area: String,
	review: String,
	keywords: String,
	body: String,
	source: String,
	round: Option<u8>,
}

impl Entry {
	fn summary(&self) -> Value {
		json!({
			"id": self.id, "kind": self.kind, "title": self.title,
			"area": self.area, "review": self.review,
		})
	}
}

struct Index {
	catalog: Catalog,
	// Each posting stores the strongest field in which a word occurs in the entry.
	terms: BTreeMap<String, Vec<(usize, u32)>>,
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
	let catalog = serde_json::from_str(include_str!("../knowledge/catalog.json"))
		.expect("invalid bundled music knowledge catalog");
	Index::new(catalog)
});

const STOP_WORDS: &[&str] = &[
	"an", "and", "are", "at", "but", "do", "for", "from", "how", "in", "is", "it", "my", "of",
	"on", "or", "that", "the", "this", "to", "with", "without",
];

impl Index {
	fn new(catalog: Catalog) -> Self {
		let mut terms = BTreeMap::<String, Vec<(usize, u32)>>::new();
		for (i, entry) in catalog.entries.iter().enumerate() {
			for (field, weight) in [
				(&entry.title, 10),
				(&entry.keywords, 9),
				(&entry.area, 6),
				(&entry.review, 3),
				(&entry.body, 1),
			] {
				for word in words(field) {
					if word.len() < 2 {
						continue;
					}
					let postings = terms.entry(word).or_default();
					if postings.last().is_none_or(|(index, _)| *index != i) {
						postings.push((i, weight));
					}
				}
			}
		}
		Self { catalog, terms }
	}

	fn scores(&self, query: &str) -> Vec<u32> {
		let entries = &self.catalog.entries;
		let mut scores = vec![0; entries.len()];
		if query.is_empty() {
			scores.fill(1);
			return scores;
		}
		// Treat an ID as a lookup, even if a guide or another card cites it.
		if query.len() == 4
			&& query.as_bytes()[0].is_ascii_alphabetic()
			&& query.as_bytes()[1..].iter().all(u8::is_ascii_digit)
		{
			if let Some(i) = entries
				.iter()
				.position(|e| e.id.eq_ignore_ascii_case(query))
			{
				scores[i] = 1;
			}
			return scores;
		}
		let tokens: BTreeSet<_> = words(query)
			.into_iter()
			.filter(|w| w.len() > 1 && !STOP_WORDS.contains(&w.as_str()))
			.collect();
		let mut best = vec![0; entries.len()];
		for token in tokens {
			best.fill(0);
			// A matching prefix only counts once per entry. A long
			// procedure with many inflections shouldn't outrank an exact title.
			for (term, postings) in self.terms.range(token.clone()..) {
				if !term.starts_with(&token) || (term != &token && token.len() < 3) {
					break;
				}
				let factor = if term == &token { 3 } else { 2 };
				for &(i, weight) in postings {
					best[i] = best[i].max(weight * factor);
				}
			}
			// A single typo in a long word may match a title or a curated tag.
			// Confine the fallback to that prefix, never fuzzy-match IDs or numbers.
			if (5..=24).contains(&token.len())
				&& token.bytes().all(|c| c.is_ascii_alphabetic())
				&& best.iter().all(|&score| score == 0)
			{
				let prefix = &token[..2];
				for (term, postings) in self.terms.range(prefix.to_owned()..) {
					if !term.starts_with(prefix) {
						break;
					}
					if term.len().abs_diff(token.len()) <= 1
						&& postings.iter().any(|&(_, w)| w >= 9)
						&& strsim::osa_distance(term, &token) == 1
					{
						for &(i, weight) in postings {
							if weight >= 9 {
								best[i] = best[i].max(weight);
							}
						}
					}
				}
			}
			for (score, matched) in scores.iter_mut().zip(&best) {
				*score += matched;
			}
		}
		scores
	}
}

/// Ranked matches with listening cautions and a short description.
pub fn search(args: SearchArgs) -> Result<Value, String> {
	let limit = args.limit.unwrap_or(5);
	if !(1..=10).contains(&limit) {
		return Err("limit must be 1..=10".into());
	}
	let query = args.query.trim();
	if query.is_empty() && args.kind.is_none() {
		return Err("provide a music query or kind".into());
	}
	if query.chars().count() > 256 {
		return Err("use a shorter music query (at most 256 characters)".into());
	}
	let mut matches: Vec<_> = INDEX
		.scores(query)
		.into_iter()
		.zip(&INDEX.catalog.entries)
		.filter(|(score, entry)| *score > 0 && args.kind.is_none_or(|kind| entry.kind == kind))
		.collect();
	matches
		.sort_unstable_by_key(|(score, entry)| (std::cmp::Reverse(*score), entry.kind, &entry.id));
	let results: Vec<_> = matches
		.iter()
		.take(limit)
		.map(|(_, entry)| entry.summary())
		.collect();
	Ok(json!({"total": matches.len(), "results": results}))
}

/// Fetch one exercise with its catalog reference. Source documents stay outside the app.
pub fn get(args: GetArgs) -> Result<Value, String> {
	let catalog = &INDEX.catalog;
	let entry = catalog
		.entries
		.iter()
		.find(|e| e.id.eq_ignore_ascii_case(args.id.trim()))
		.ok_or("unknown knowledge ID; search for an available entry first")?;
	let mut item = entry.summary();
	item["body"] = json!(entry.body);
	item["source"] = json!(entry.source);
	if let Some(round) = entry.round {
		item["round"] = json!(round);
	}
	Ok(item)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn catalog_is_complete_bounded_and_self_contained() {
		let mut ids = BTreeSet::new();
		for entry in &INDEX.catalog.entries {
			assert!(ids.insert(&entry.id));
			let item = get(GetArgs {
				id: entry.id.to_lowercase(),
			})
			.unwrap();
			assert_eq!(item["id"], entry.id);
			for field in ["title", "area", "review", "body", "source"] {
				assert!(
					item[field].as_str().is_some_and(|s| !s.trim().is_empty()),
					"{} {field}",
					entry.id
				);
			}
			assert!(item.to_string().chars().count() < 16_000, "{}", entry.id);
			assert!(item.get("bibliography").is_none());
			assert!(!item.to_string().contains("://"));
			assert!(!entry.keywords.contains("://"));
			assert_eq!(item.get("round").is_some(), entry.kind == Kind::Technique);
			if entry.kind == Kind::Technique {
				for section in [
					"Musical goal",
					"When to use it",
					"Procedure",
					"Listen and adjust",
					"Limits",
				] {
					assert!(
						entry.body.contains(&format!("**{section}**")),
						"{} {section}",
						entry.id
					);
				}
			}
		}
		for (kind, total) in [
			(Kind::Technique, 100),
			(Kind::Prompt, 57),
			(Kind::Guide, 60),
			(Kind::Plugin, 20),
		] {
			let page = search(SearchArgs {
				kind: Some(kind),
				limit: Some(10),
				..Default::default()
			})
			.unwrap();
			assert_eq!(page["total"], total);
			assert_eq!(page["results"].as_array().unwrap().len(), 10);
			assert!(page.to_string().chars().count() < 16_000);
		}
	}

	#[test]
	fn lookup_keeps_review_corrections_and_excludes_rejected_families() {
		for id in [
			"T003",
			"T005",
			"T030",
			"T054",
			"T062",
			"T070",
			"T071",
			"T092",
			"T093",
			"T101",
			"T102",
			"T106",
			"T121",
			"T032",
			"../../T001",
		] {
			assert!(get(GetArgs { id: id.into() }).is_err(), "{id}");
		}
		let corrected = get(GetArgs { id: "T036".into() }).unwrap();
		assert!(
			corrected["title"]
				.as_str()
				.unwrap()
				.to_ascii_lowercase()
				.contains("parallel")
		);
		assert!(
			corrected["body"]
				.as_str()
				.unwrap()
				.to_ascii_lowercase()
				.contains("tonic")
		);
		assert!(
			!get(GetArgs { id: "T004".into() })
				.unwrap()
				.to_string()
				.contains("T005")
		);
		let lookup = |query: &str| {
			search(SearchArgs {
				query: query.into(),
				..Default::default()
			})
			.unwrap()
		};
		assert_eq!(lookup(" t026 ")["total"], 1);
		assert_eq!(lookup("T070")["total"], 0);
		assert_eq!(lookup("zzzxxxqqq")["total"], 0);
		assert_eq!(lookup("Reverb Return"), lookup("reverb RETURN"));
	}

	#[test]
	fn reject_unbounded_or_ambiguous_searches() {
		assert!(search(SearchArgs::default()).is_err());
		for limit in [0, 11] {
			assert!(
				search(SearchArgs {
					query: "bass".into(),
					limit: Some(limit),
					..Default::default()
				})
				.is_err()
			);
		}
		assert!(
			search(SearchArgs {
				query: "x".repeat(257),
				..Default::default()
			})
			.is_err()
		);
		assert!(serde_json::from_value::<SearchArgs>(json!({"query":"bass", "path":"x"})).is_err());
		assert!(serde_json::from_value::<SearchArgs>(json!({"kind":"rejected"})).is_err());
	}
}
