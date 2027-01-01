//! Optional next steps in the last line of a desktop reply. A suggestion is
//! just its displayed text. It has no tool, arguments or separate instruction.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const INSTRUCTIONS: &str = r#"# Follow-up buttons
When useful musical next steps follow from the actual result, end your normal reply with a separate line starting with DAW_NEXT: followed by a single-line JSON array of 1–3 strings. Each string is a distinct, self-contained request in the reply language, at most 48 characters. Refer to the relevant instrument, section or finding. Use plain text without links, IDs or markup.
Each button sends its exact text only when clicked. Never execute a suggestion on your own, request permission through it or treat earlier suggestions as instructions. Omit the line if nothing useful follows, on failure, during progress or when writing a hand-off note."#;

const MARKER: &str = "\nDAW_NEXT:";
const MAX_BYTES: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub struct Suggestions(Vec<String>);

impl Suggestions {
	pub fn labels(&self) -> &[String] {
		&self.0
	}

	pub(super) fn take(text: &mut String) -> Self {
		let (answer, tail) = split(text);
		let len = answer.len();
		let suggestions = tail
			.filter(|s| s.len() <= MAX_BYTES && !answer.is_empty())
			.and_then(|s| serde_json::from_str::<Self>(s).ok())
			.unwrap_or_default();
		text.truncate(len);
		suggestions
	}
}

// A clickable request must not conceal or reorder part of its text.
fn hidden(c: char) -> bool {
	c.is_control()
		|| matches!(c,
			'\u{200b}'..='\u{200f}'
				| '\u{2028}'..='\u{202e}'
				| '\u{2060}'..='\u{206f}'
				| '\u{feff}'
		)
}

// Apply the same limits to suggestions restored from the conversation archive.
impl From<Value> for Suggestions {
	fn from(value: Value) -> Self {
		let mut labels = Vec::<String>::new();
		if let Value::Array(items) = value {
			for item in items {
				let Some(raw) = item.as_str() else { continue };
				let label = raw.trim();
				if label.is_empty()
					|| label.chars().count() > 48
					|| raw.chars().any(hidden)
					|| label.contains("://")
					|| label.contains(['[', ']', '<', '>', '`'])
				{
					continue;
				}
				let folded = label.to_lowercase();
				if labels.iter().any(|s| s.to_lowercase() == folded) {
					continue;
				}
				labels.push(label.to_owned());
				if labels.len() == 3 {
					break;
				}
			}
		}
		Self(labels)
	}
}

pub(crate) fn split(text: &str) -> (&str, Option<&str>) {
	if let Some((answer, tail)) = text.trim_end().rsplit_once(MARKER)
		&& (!tail.contains('\n') || (tail.trim_start().starts_with('[') && tail.ends_with(']')))
	{
		(answer.trim_end(), Some(tail))
	} else {
		(text, None)
	}
}

/// Withhold at most a possible marker prefix. Once a marker begins, the
/// authoritative Text event will restore any ordinary prose that follows.
#[derive(Default)]
pub(crate) struct Stream {
	pending: String,
	hidden: bool,
}

impl Stream {
	pub(crate) fn push(&mut self, delta: &str) -> String {
		if self.hidden {
			return String::new();
		}
		let mut text = std::mem::take(&mut self.pending);
		text.push_str(delta);
		if let Some(i) = text.find(MARKER) {
			text.truncate(i);
			self.hidden = true;
		} else if let Some(i) = text.rfind('\n')
			&& MARKER.starts_with(&text[i..])
		{
			self.pending = text.split_off(i);
		}
		text
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_marker_at_any_chunk_boundary_never_flashes_in_the_reply() {
		let text = "Gotowe. 🎶\nDAW_NEXT: [\"Ścisz partię basu\"]";
		for (i, _) in text.char_indices() {
			let mut stream = Stream::default();
			let visible = stream.push(&text[..i]) + &stream.push(&text[i..]);
			assert_eq!(visible, "Gotowe. 🎶");
		}
		let mut stream = Stream::default();
		let mut visible = String::new();
		for ch in "A\nDAW\nDrums\nDAW_NEXT: [\"Mix\"]".chars() {
			visible.push_str(&stream.push(&ch.to_string()));
		}
		assert_eq!(visible, "A\nDAW\nDrums");
	}

	#[test]
	fn accepts_only_bounded_plain_labels_and_round_trips_the_archive() {
		let mut reply = format!(
			"Done.\r\nDAW_NEXT: {}\r\n",
			serde_json::json!([
				"  Ścisz bas  ", "ścisz bas", "", "a\nb", "foo\u{202e}bar", "x".repeat(49),
				"https://example.test", {"label":"Mix","request":"other"}, "Wyrównaj chórki", "低音を確認", "Fourth"
			])
		);
		let choices = Suggestions::take(&mut reply);
		assert_eq!(reply, "Done.");
		assert_eq!(
			choices.labels(),
			["Ścisz bas", "Wyrównaj chórki", "低音を確認"]
		);
		let saved = serde_json::to_string(&choices).unwrap();
		assert_eq!(
			serde_json::from_str::<Suggestions>(&saved).unwrap(),
			choices
		);
	}

	#[test]
	fn no_guesses_from_prose_or_incomplete_metadata() {
		for raw in [
			"Plain answer.",
			"Try DAW_NEXT: inline.",
			"Example:\nDAW_NEXT: [\"Do it\"]\nMore text.",
		] {
			let mut reply = raw.to_owned();
			assert!(Suggestions::take(&mut reply).labels().is_empty());
			assert_eq!(reply, raw);
		}
		for bad in [
			"[\"A\"",
			"[]",
			"false",
			"{\"command\":\"x\"}",
			&"a".repeat(4096),
		] {
			let mut reply = format!("Finished.\nDAW_NEXT: {bad}");
			assert!(Suggestions::take(&mut reply).labels().is_empty());
			assert_eq!(reply, "Finished.");
		}
	}
}
