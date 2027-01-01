//! Musical views of the arguments and results captured at call time.
//! No live project lookup: an undo or a rename must not rewrite history.
mod audio;
mod devices;
mod display;
mod knowledge;
mod listen;
mod midi;
mod mix;
mod production;
mod project;

use crate::i18n::{self, tr, tr_str};
use egui::cache::{ComputerMut, FrameCache};
use serde_json::Value;
use std::sync::Arc;

pub(super) use knowledge::{kind as knowledge_kind, reference as knowledge_reference};
pub(super) use listen::range as listen_range;

#[derive(Clone, Copy, Hash)]
pub(super) struct Call<'a> {
	pub name: &'a str,
	pub args: &'a str,
	pub targets: &'a [(String, String)],
	pub ok: Option<bool>,
	pub summary: &'a str,
	pub result: Option<&'a str>,
}

impl Call<'_> {
	pub fn show(self, ui: &mut egui::Ui, context: Option<&str>) {
		let card = ui.memory_mut(|mem| {
			mem.caches
				.cache::<FrameCache<Arc<Card>, super::ChatDisplay>>()
				.get((self, i18n::current(), context))
				.clone()
		});
		display::show(ui, &card, self);
	}
}

impl ComputerMut<(Call<'_>, i18n::Language, Option<&str>), Arc<Card>> for super::ChatDisplay {
	fn compute(
		&mut self,
		(call, _, context): (Call<'_>, i18n::Language, Option<&str>),
	) -> Arc<Card> {
		let args = serde_json::from_str(call.args).unwrap_or_default();
		let result = if call.ok == Some(true) {
			serde_json::from_str(call.result.unwrap_or(call.summary)).unwrap_or_default()
		} else {
			Value::Null
		};
		let mut c = Card::default();
		for (label, text) in call.targets {
			c.field(tr_str(label), text);
		}
		c.fill(call.name, &args, &result);
		if let Some(context) = context {
			c.fields.retain(|(label, value)| {
				value.len() != 1
					|| value[0] != context
					|| ![
						tr("Name"),
						tr("File"),
						tr("Search"),
						tr("Kind"),
						tr("Scale"),
						tr("Range"),
					]
					.contains(&label.as_str())
			});
		}
		Arc::new(c)
	}
}

#[derive(Default, Debug)]
struct Card {
	fields: Vec<(String, Vec<String>)>,
	stats: Vec<(String, String)>,
	tags: Vec<String>,
	roll: Vec<Note>,
	line: Vec<(f32, f32)>,
	knowledge_body: Option<String>,
}

#[derive(Debug)]
struct Note {
	pitch: u8,
	start: f32,
	end: f32,
	velocity: f32,
}

impl Note {
	fn read(n: &Value) -> Option<Self> {
		if n["pitch"].as_str().is_some_and(|s| s.trim().len() > 8) {
			return None;
		}
		let pitch = serde_json::from_value::<cadenza_mcp::convert::PitchInput>(n["pitch"].clone())
			.ok()?
			.0;
		let start = n.get("start").or_else(|| n.get("start_beats"))?.as_f64()? as f32;
		let length = n
			.get("length")
			.or_else(|| n.get("length_beats"))
			.or_else(|| n.get("duration"))?
			.as_f64()? as f32;
		let end = start + length;
		if !(start >= 0. && end > start && end.is_finite()) {
			return None;
		}
		let velocity = n["velocity"].as_f64().unwrap_or(0.8).clamp(0., 1.) as f32;
		Some(Self {
			pitch,
			start,
			end,
			velocity,
		})
	}
}

pub(super) fn num(n: f64) -> String {
	let formatted = format!("{n:.3}");
	let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
	if trimmed == "-0" {
		"0".into()
	} else {
		i18n::decimal(trimmed.to_owned())
	}
}

/// Keep internal identifiers, absolute paths and structured output in the
/// technical disclosure. User-entered names can also contain them.
fn readable(raw: &str) -> Option<String> {
	readable_with_limit(raw, 96)
}

fn readable_with_limit(raw: &str, limit: usize) -> Option<String> {
	let s = raw.trim();
	if s.is_empty()
		|| s.starts_with('/')
		|| s.contains(['\\', '{', '}'])
		|| s.contains(":/")
		|| s.starts_with('[')
		|| s.contains("../")
		|| s.chars().any(|c| c.is_control() && !c.is_whitespace())
		|| s.split(|c: char| !c.is_ascii_hexdigit() && c != '-')
			.any(|p| p.len() >= 32 && p.trim_matches('-').parse::<cadenza_core::TrackId>().is_ok())
	{
		return None;
	}
	let mut short = s.split_whitespace().collect::<Vec<_>>().join(" ");
	if let Some((end, _)) = short.char_indices().nth(limit) {
		short.truncate(end);
		short.push('…');
	}
	Some(super::display_accidentals(short))
}

impl Card {
	fn fill(&mut self, name: &str, a: &Value, r: &Value) -> bool {
		listen::fill(self, name, a, r)
			|| knowledge::fill(self, name, a, r)
			|| devices::fill(self, name, a, r)
			|| midi::fill(self, name, a, r)
			|| audio::fill(self, name, a, r)
			|| mix::fill(self, name, a, r)
			|| production::fill(self, name, a, r)
			|| project::fill(self, name, a, r)
	}

	fn field(&mut self, label: &str, value: impl ToString) {
		self.parts(label, [value.to_string()]);
	}

	fn parts(&mut self, label: &str, values: impl IntoIterator<Item = String>) {
		let parts: Vec<_> = values.into_iter().filter_map(|s| readable(&s)).collect();
		if !parts.is_empty() && !self.fields.iter().any(|(l, v)| l == label && v == &parts) {
			self.fields.push((label.into(), parts));
		}
	}

	fn stat(&mut self, label: &str, value: impl ToString) {
		if self.stats.len() >= 3 {
			self.field(label, value);
		} else if let Some(value) = readable(&value.to_string()) {
			self.stats.push((label.into(), value));
		}
	}
	fn text(&mut self, label: &str, v: &Value) {
		if let Some(s) = v.as_str() {
			self.field(label, s.replace('_', " "));
		}
	}
	fn file(&mut self, label: &str, v: &Value) {
		if let Some(s) = v.as_str().and_then(|s| s.rsplit(['/', '\\']).next()) {
			self.field(label, s);
		}
	}
	fn device(&mut self, label: &str, v: &Value) {
		if let Some(d) = v.as_str().and_then(|s| cadenza_dsp::device_info(s.trim())) {
			self.field(label, d.name);
		}
	}
	fn number(&mut self, label: &str, v: &Value, suffix: &str) {
		if let Some(n) = v.as_f64() {
			self.field(label, format!("{}{suffix}", num(n)));
		}
	}
	fn toggle(&mut self, label: &str, v: &Value) {
		if let Some(on) = v.as_bool() {
			self.field(label, if on { tr("On") } else { tr("Off") });
		}
	}
	fn chips(&mut self, values: &[String]) {
		self.tags
			.extend(values.iter().filter_map(|s| readable(s)).take(12));
	}
	fn notes(&mut self, notes: &Value) {
		if let Some(notes) = notes.as_array() {
			self.roll = notes.iter().filter_map(Note::read).take(512).collect();
		}
	}
	fn curve(&mut self, points: &[(f32, f32)]) {
		self.line = points
			.iter()
			.copied()
			.filter(|(x, y)| x.is_finite() && y.is_finite())
			.take(512)
			.collect();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	#[test]
	fn all_tools_have_dedicated_views_even_with_missing_results() {
		for tool in cadenza_mcp::CadenzaServer::new().tool_definitions() {
			let mut c = Card::default();
			assert!(
				c.fill(&tool.name, &json!({}), &Value::Null),
				"Missing view for {}",
				tool.name
			);
		}
		for name in [
			"listen_to_mix",
			"listen_to_track",
			"listen_to_clip",
			"listen_to_bus",
			"listen_to_selection",
			"listen_to_reference",
			"compare_audio",
		] {
			assert!(
				Card::default().fill(name, &json!({}), &Value::Null),
				"{name}"
			);
		}
		assert!(!Card::default().fill("unknown", &json!({}), &Value::Null));
	}
	#[test]
	fn note_preview_accepts_both_directions_of_the_protocol() {
		let mut c = Card::default();
		c.notes(&json!([{"pitch":"C4","start":1,"length":1},{"pitch":62,"start_beats":2,"length_beats":0.5},{"pitch":"invalid"}]));
		assert_eq!(c.roll.len(), 2);
		assert_eq!(c.roll[0].pitch, 60);
		assert_eq!(c.roll[1].end, 2.5);
	}
}
