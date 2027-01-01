//! Metadata for the excerpts sent to Codex. Audio bytes do not enter chat history.
use super::{Card, num};
use crate::i18n::tr;
use cadenza_agent::listen;
use serde_json::Value;

pub(in crate::ui::chat) fn range(v: &Value) -> Option<String> {
	let start = v["start_beat"].as_f64()?;
	let end = v["end_beat"].as_f64()?;
	(start >= 0. && start < end && end < 1e8)
		.then(|| format!("{}–{}{}", num(start), num(end), tr(" beats")))
}

pub(super) fn fill(c: &mut Card, name: &str, a: &Value, r: &Value) -> bool {
	match name {
		listen::NAME => c.field(tr("Source"), tr("Master")),
		listen::TRACK => target(c, tr("Track"), r),
		listen::CLIP => target(c, tr("Clip"), r),
		listen::BUS => target(c, tr("Bus"), r),
		listen::SELECTION => {
			if let Some(n) = r["clip_count"].as_u64() {
				c.field(tr("Selected clips"), n);
			} else if r["label"] == "Loop" {
				c.parts(tr("Source"), [tr("Master").into(), tr("Loop").into()]);
			}
		}
		listen::REFERENCE => {
			// A user-selected reference doesn't require a path in the call.
			if let Some(file) = r["label"]
				.as_str()
				.and_then(|s| s.strip_prefix("Reference · "))
			{
				c.field(
					tr("File"),
					file.rsplit(['/', '\\']).next().unwrap_or_default(),
				);
			} else {
				c.file(tr("File"), &a["path"]);
			}
		}
		listen::COMPARE => comparison(c, r),
		_ => return false,
	}
	if name != listen::COMPARE {
		duration(c, tr("Duration"), r);
	}
	if let Some(span) = range(r).or_else(|| range(a)) {
		c.field(tr("Range"), span);
	}
	c.text(tr("Format"), &r["format"]);
	c.text(tr("Model"), &r["model"]);
	true
}

// Prefer the full name captured at dispatch. If the project was locked at
// that point, the renderer also returns a short name in the consent label.
fn target(c: &mut Card, kind: &str, r: &Value) {
	if !c.fields.iter().any(|(label, _)| label == kind)
		&& let Some((_, name)) = r["label"].as_str().and_then(|s| s.split_once(" · "))
		&& !name.contains(['/', '\\'])
	{
		c.field(kind, name);
	}
}

fn duration(c: &mut Card, label: &str, excerpt: &Value) {
	if let Some(t) = excerpt["seconds"].as_f64().filter(|s| *s > 0.) {
		c.stat(label, format!("{} s", num(t)));
	}
}

fn comparison(c: &mut Card, r: &Value) {
	c.field(tr("Source"), tr("Master"));
	// A tempo edit can change the duration even for the same beat range.
	duration(c, &format!("A · {}", tr("Before")), &r["a"]);
	duration(c, &format!("B · {}", tr("After")), &r["b"]);
	if let Some(method @ ("LUFS" | "RMS")) = r["loudness_match"].as_str() {
		c.field(tr("Loudness matching"), method);
		c.parts(
			tr("Matching gain"),
			[("A", &r["a"]), ("B", &r["b"])]
				.into_iter()
				.filter_map(|(side, excerpt)| {
					let gain = excerpt["gain_db"].as_f64()?;
					Some(format!("{side} {} dB", num(gain)))
				}),
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ui::chat::{ChatDisplay, details::Call};
	use egui::cache::ComputerMut;
	use serde_json::json;

	#[test]
	fn reference_shows_only_the_file_name() {
		for path in ["/private/audio/ref.wav", r"C:\private\ref.wav"] {
			let mut c = Card::default();
			assert!(fill(
				&mut c,
				listen::REFERENCE,
				&json!({"path": path}),
				&Value::Null
			));
			assert_eq!(c.fields, [("File".into(), vec!["ref.wav".into()])]);
		}
		let mut c = Card::default();
		fill(
			&mut c,
			listen::REFERENCE,
			&json!({}),
			&json!({"label":"Reference · First Light.wav"}),
		);
		assert_eq!(c.fields, [("File".into(), vec!["First Light.wav".into()])]);
	}

	#[test]
	fn selection_uses_resolved_beats_and_distinguishes_the_master_loop() {
		let mut c = Card::default();
		fill(
			&mut c,
			listen::SELECTION,
			&json!({}),
			&json!({
				"source": "selection", "clip_count": 3, "start_beat": 8, "end_beat": 14
			}),
		);
		assert_eq!(
			c.fields,
			[
				("Selected clips".into(), vec!["3".into()]),
				("Range".into(), vec!["8–14 beats".into()]),
			]
		);
		let mut c = Card::default();
		fill(
			&mut c,
			listen::SELECTION,
			&json!({}),
			&json!({"label":"Loop"}),
		);
		assert_eq!(
			c.fields,
			[("Source".into(), vec!["Master".into(), "Loop".into()])]
		);
	}

	#[test]
	fn comparison_shows_separate_durations_and_applied_gains() {
		let args = json!({"start_beat": 0, "end_beat": 16});
		for method in ["LUFS", "RMS"] {
			let mut c = Card::default();
			assert!(fill(
				&mut c,
				listen::COMPARE,
				&args,
				&json!({
					"source":"comparison", "seconds": 6.4, "loudness_match":method,
					"a":{"label":"A · Before","seconds":8,"gain_db":0},
					"b":{"label":"B · After","seconds":6.4,"gain_db":-2.75}
				})
			));
			assert_eq!(
				c.stats,
				[
					("A · Before".into(), "8 s".into()),
					("B · After".into(), "6.4 s".into()),
				]
			);
			assert!(
				c.fields
					.contains(&("Loudness matching".into(), vec![method.into()]))
			);
			assert!(c.fields.contains(&(
				"Matching gain".into(),
				vec!["A 0 dB".into(), "B -2.75 dB".into()]
			)));
		}
		let mut denied = Card::default();
		fill(&mut denied, listen::COMPARE, &args, &Value::Null);
		assert!(denied.stats.is_empty());
		assert_eq!(denied.fields.len(), 2);
	}

	#[test]
	fn names_can_fall_back_to_the_rendered_label_without_leaking_paths() {
		for (tool, kind) in [
			(listen::TRACK, "Track"),
			(listen::CLIP, "Clip"),
			(listen::BUS, "Bus"),
		] {
			let mut c = Card::default();
			let label = |name| json!({"label": format!("{kind} · {name}")});
			fill(&mut c, tool, &Value::Null, &label("Vocal /private/studio"));
			assert!(c.fields.is_empty());
			fill(&mut c, tool, &Value::Null, &label("Blue · Green"));
			assert_eq!(c.fields, [(kind.into(), vec!["Blue · Green".into()])]);
		}
	}

	#[test]
	fn excerpt_uses_captured_names_and_only_hides_a_visible_range() {
		let args = json!({"start_beat": 4.5, "end_beat": 12, "track_id": "internal"}).to_string();
		let result = json!({"model":"Astra", "seconds":3.75, "format":"WAV"}).to_string();
		let call = Call {
			name: "listen_to_track",
			args: &args,
			targets: &[("Track".into(), "Vocal".into())],
			ok: Some(true),
			summary: "Audio sent to Codex",
			result: Some(&result),
		};
		let card = |call: Call<'_>, context: Option<&str>| {
			ChatDisplay.compute((call, crate::i18n::current(), context))
		};
		let short = card(call, Some("4.5–12 beats"));
		assert_eq!(short.stats, [("Duration".into(), "3.75 s".into())]);
		assert_eq!(
			short.fields,
			[
				("Track".into(), vec!["Vocal".into()]),
				("Format".into(), vec!["WAV".into()]),
				("Model".into(), vec!["Astra".into()]),
			]
		);
		let full = card(call, None);
		assert!(
			full.fields
				.contains(&("Range".into(), vec!["4.5–12 beats".into()]))
		);
		for ok in [None, Some(false)] {
			let card = card(Call { ok, ..call }, None);
			assert!(card.stats.is_empty());
			assert_eq!(card.fields.len(), 2);
		}
	}
}
