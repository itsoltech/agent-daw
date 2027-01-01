//! Production references as they appeared in the recorded tool result.

use super::{Card, readable_with_limit};
use crate::i18n::tr;
use serde_json::Value;

pub(in crate::ui::chat) fn kind(value: &Value) -> Option<&'static str> {
	Some(match value.as_str()? {
		"technique" => tr("Technique"),
		"guide" => tr("Guide"),
		"prompt" => tr("Prompt"),
		"plugin" => tr("Plugin"),
		_ => return None,
	})
}

/// Only public citation codes belong in the row, never arbitrary IDs or paths.
pub(in crate::ui::chat) fn reference(value: &Value) -> Option<&str> {
	let id = value.as_str()?.trim();
	let digits = id.strip_prefix(['T', 'G', 'P', 'V', 't', 'g', 'p', 'v'])?;
	(digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		"knowledge_search" => {
			if let Some(total) = r["total"].as_u64() {
				c.stat(tr("Matches"), total);
			}
			c.text(tr("Search"), &a["query"]);
			if let Some(label) = kind(&a["kind"]) {
				c.field(tr("Kind"), label);
			}
			if let Some(results) = r["results"].as_array() {
				for hit in results.iter().take(3) {
					let mut label = kind(&hit["kind"]).unwrap_or(tr("Title")).to_owned();
					if let Some(id) = reference(&hit["id"]) {
						label.push(' ');
						label.push_str(id);
					}
					c.parts(
						&label,
						["title", "review"]
							.into_iter()
							.filter_map(|key| hit[key].as_str().map(str::to_owned)),
					);
				}
			}
		}
		"knowledge_get" => {
			c.text(tr("Title"), &r["title"]);
			if let Some(label) = kind(&r["kind"]) {
				c.field(tr("Kind"), label);
			}
			c.text(tr("Topic"), &r["area"]);
			if let Some(source) = r["source"].as_str() {
				c.field(tr("Source"), source);
			}
			// A review can end with an important caveat beyond the usual 96 characters.
			if let Some(review) = r["review"]
				.as_str()
				.and_then(|s| readable_with_limit(s, 512))
			{
				c.fields.push((tr("Review notes").into(), vec![review]));
			}
			c.knowledge_body = r["body"]
				.as_str()
				.filter(|text| !text.trim().is_empty())
				.map(str::to_owned);
		}
		_ => return false,
	}
	true
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ui::chat::details::Call;
	use egui_kittest::{Harness, kittest::Queryable};
	use serde_json::json;

	#[test]
	fn search_pairs_titles_and_cautions_and_uses_the_unlimited_total() {
		let mut c = Card::default();
		let result = json!({
			"total": 12,
			"results": [
				{"id":"T001", "kind":"technique", "title":"Kick and bass", "review":"Check release."},
				{"id":"G002", "kind":"guide", "title":"Groove", "review":"Try in context."}
			]
		});
		assert!(c.fill("knowledge_search", &json!({"query":"bass"}), &result));
		assert_eq!(c.stats, [("Matches".into(), "12".into())]);
		assert_eq!(
			c.fields,
			[
				("Search".into(), vec!["bass".into()]),
				(
					"Technique T001".into(),
					vec!["Kick and bass".into(), "Check release.".into()]
				),
				(
					"Guide G002".into(),
					vec!["Groove".into(), "Try in context.".into()]
				),
			]
		);
	}

	#[test]
	fn missing_results_never_imply_zero_matches_or_a_read() {
		let mut c = Card::default();
		assert!(c.fill("knowledge_search", &json!({"kind":"plugin"}), &Value::Null));
		assert_eq!(c.fields, [("Kind".into(), vec!["Plugin".into()])]);
		assert!(c.stats.is_empty());
		let mut c = Card::default();
		assert!(c.fill("knowledge_get", &json!({"id":"T001"}), &Value::Null));
		assert!(c.fields.is_empty() && c.knowledge_body.is_none());
	}

	#[test]
	fn read_shows_the_review_and_source_and_opens_markdown_separately() {
		let review = format!(
			"{}Check release before the next note.",
			"Listen in context. ".repeat(6)
		);
		let result = json!({
			"id":"T001", "kind":"technique", "title":"Kick and bass", "area":"Dynamics",
			"review":review, "source":"Production exercise T001",
			"body":"**Sidechain**\n\nCompare [both versions](https://example.invalid)."
		})
		.to_string();
		let mut h = Harness::builder()
			.with_size(egui::vec2(360., 720.))
			.build_ui(|ui| {
				if crate::theme::needs_apply(ui.ctx()) {
					crate::theme::apply(ui.ctx());
					ui.ctx().request_discard("fonts");
					return;
				}
				Call {
					name: "knowledge_get",
					args: r#"{"id":"T001"}"#,
					targets: &[],
					ok: Some(true),
					summary: "",
					result: Some(&result),
				}
				.show(ui, None);
			});
		h.run_steps(3);
		for text in [
			"Kick and bass",
			"Dynamics",
			"Production exercise T001",
			&review,
		] {
			assert!(h.query_by_label(text).is_some(), "{text}");
		}
		assert!(h.query_by_label("Sidechain").is_none());
		h.get_by_label("Full entry").click();
		h.run_steps(10);
		assert!(h.query_by_label("Sidechain").is_some());
		assert!(
			h.query_by_role_and_label(
				egui::accesskit::Role::Label,
				"Compare both versions (https://example.invalid)."
			)
			.is_some()
		);
		assert!(h.query_by_label("Technical details").is_some());
	}
}
