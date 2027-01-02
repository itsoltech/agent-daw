//! Short, localized activity labels for the AI producer's tool calls.

use crate::i18n::{decimal, tr, tr_str, trn};
use cadenza_agent::listen;
use cadenza_model::validate::{MAX_BPM, MIN_BPM};
use serde::de::IgnoredAny;
use serde_json::Value;

#[derive(Clone)]
pub(super) struct Headline {
	action: &'static str,
	pub context: Option<String>,
}

pub(super) fn headline(name: &str, args: &str) -> Headline {
	Headline {
		action: action(name),
		context: detail(name, args),
	}
}

impl Headline {
	pub fn append(&self, job: &mut egui::text::LayoutJob) {
		use crate::theme;
		use egui::{FontId, TextFormat};
		job.append(
			self.action,
			0.,
			TextFormat::simple(theme::medium(12.5), theme::TEXT),
		);
		if let Some(context) = &self.context {
			// Keep a word boundary in the accessible name, with a visual gap between spans.
			job.append(
				&format!(" {context}"),
				6.,
				TextFormat::simple(FontId::proportional(12.5), theme::TEXT_DIM),
			);
		}
	}
}
pub(super) fn action(name: &str) -> &'static str {
	match name {
		cadenza_agent::session::RUN_SUBAGENTS => tr("Producer working"),
		listen::NAME => tr("Listen to mix"),
		listen::TRACK => tr("Listen to track"),
		listen::CLIP => tr("Listen to clip"),
		listen::BUS => tr("Listen to bus"),
		listen::SELECTION => tr("Listen to selection"),
		listen::REFERENCE => tr("Listen to reference"),
		listen::COMPARE => tr("Compare audio (A/B)"),
		"new_project" => tr("Create project"),
		"open_project" => tr("Open project"),
		"save_project" => tr("Save project"),
		"get_project" => tr("Review project"),
		"get_clip_notes" => tr("Read clip notes"),
		"undo" => tr("Undo"),
		"redo" => tr("Redo"),
		"history" => tr("Review edit history"),

		"list_devices" => tr("Browse devices"),
		"get_device_info" => tr("Check device details"),
		"scan_plugins" => tr("Scan for plugins"),
		"create_track" => tr("Create track"),
		"update_track" => tr("Edit track"),
		"set_track_folder" => tr("Change track folder"),
		"delete_track" => tr("Delete track"),
		"set_channel" => tr("Adjust mixer channel"),
		"add_send" => tr("Add send"),
		"remove_send" => tr("Remove send"),
		"list_presets" => tr("Browse presets"),
		"load_preset" => tr("Load preset"),
		"save_preset" => tr("Save preset"),
		"capture_plugin_state" => tr("Capture plugin settings"),
		"set_sidechain" => tr("Set sidechain input"),
		"set_midi_input" => tr("Set MIDI input"),
		"set_arpeggiator" => tr("Arpeggiator"),
		"set_modulators" => tr("Set modulation"),
		"set_output_routes" => tr("Route instrument outputs"),
		"insert_device" => tr("Add effect"),
		"remove_device" => tr("Remove effect"),
		"set_device_params" => tr("Adjust device settings"),
		"set_bypass" => tr("Set device bypass"),
		"set_param" => tr("Adjust parameter"),
		"set_automation" => tr("Edit automation"),

		"add_midi_clip" => tr("Add MIDI clip"),
		"set_controller_events" => tr("Edit MIDI controller events"),
		"draw_controller_curve" => tr("Draw MIDI controller curve"),
		"get_controller_events" => tr("Read MIDI controller events"),
		"add_notes" => tr("Add notes"),
		"set_note_bend" => tr("Edit pitch bend"),
		"set_note_expression" => tr("Edit note expression"),
		"remove_notes" => tr("Remove notes"),
		"transpose_notes" => tr("Transpose notes"),
		"quantize_notes" => tr("Quantize notes"),
		"humanize_notes" => tr("Humanize notes"),
		"move_clip" => tr("Move clip"),
		"resize_clip" => tr("Resize clip"),
		"delete_clip" => tr("Delete clip"),
		"duplicate_clip" => tr("Duplicate clip"),

		"list_factory_samples" => tr("Browse factory samples"),
		"load_sample" => tr("Load sample"),
		"set_zone" => tr("Edit sampler zone"),
		"set_pad" => tr("Edit drum pad"),
		"import_audio" => tr("Import audio"),
		"get_audio_info" => tr("Check audio details"),
		"set_clip_fades" => tr("Adjust clip fades"),
		"audio_to_midi" => tr("Convert audio to MIDI"),
		"detect_audio_notes" => tr("Detect notes"),
		"analyze_vocal" => tr("Analyze vocals"),
		"get_audio_notes" => tr("Read detected notes"),
		"tune_audio_notes" => tr("Tune audio notes"),
		"move_audio_notes" => tr("Move audio notes"),
		"set_vocal_tune" => tr("Set Vocal Tune"),
		"edit_audio_notes" => tr("Edit audio notes"),
		"split_audio_note" => tr("Split audio note"),
		"merge_audio_notes" => tr("Merge audio notes"),
		"import_midi" => tr("Import MIDI file"),
		"export_midi" => tr("Export MIDI file"),

		"write_chord_progression" => tr("Write chord progression"),
		"write_drum_pattern" => tr("Write drum pattern"),
		"scale_info" => tr("Look up scale"),
		"snap_to_scale" => tr("Snap notes to scale"),
		"library_search" => tr("Search library"),
		"library_get" => tr("Read library entries"),
		"knowledge_search" => tr("Search knowledge base"),
		"knowledge_get" => tr("Read knowledge base entry"),
		"apply_pattern" => tr("Apply pattern"),
		"apply_form" => tr("Apply song form"),
		"set_tempo" => tr("Set tempo"),
		"set_time_signature" => tr("Set time signature"),
		"remove_time_signature" => tr("Remove time signature change"),
		"add_marker" => tr("Add marker"),
		"remove_marker" => tr("Remove marker"),

		"collect_files" => tr("Collect files"),
		"list_missing_files" => tr("Find missing files"),
		"relink_files" => tr("Relink files"),
		"relink_plugins" => tr("Relink plugins"),
		"pack_project" => tr("Export project archive"),
		"freeze_track" => tr("Freeze track"),
		"unfreeze_track" => tr("Unfreeze track"),
		"render" => tr("Render mix"),
		"export_stems" => tr("Export stems"),
		"analyze_mix" => tr("Analyze mix"),
		"review_production" => tr("Review production"),
		"analyze_track" => tr("Analyze track"),
		"analyze_alignment" => tr("Check track alignment"),
		"analyze_distortion" => tr("Analyze distortion"),
		"locate_peaks" => tr("Locate mix peaks"),
		"locate_words" => tr("Find vocal words"),
		"edit_breaths" => tr("Edit vocal breaths"),
		"map_stress" => tr("Map syllable stress"),
		"analyze_harmony" => tr("Analyze harmony"),
		"print_mix" => tr("Print mix to track"),
		"analyze_album" => tr("Measure album"),
		"preview_codec" => tr("Compare codecs"),
		"compare_to_reference" => tr("Compare mix to reference"),
		"match_eq" => tr("Match EQ"),
		"mix_targets" => tr("Check mix targets"),
		"apply_mix_moves" => tr("Apply mix changes"),
		"play" => tr("Play"),
		"stop" => tr("Stop"),
		"transport_status" => tr("Check playback"),
		"restart_plugins" => tr("Restart plugins"),
		_ => tr("Run tool"),
	}
}

/// Only read display fields specific to this tool. In particular, never fall back
/// to showing the first string in the arguments, which is often an internal ID.
fn detail(name: &str, args: &str) -> Option<String> {
	if !args.trim_start().starts_with('{') {
		return None;
	}
	// MIDI clips can be large. Skip each note's contents when drawing the row.
	if matches!(
		name,
		"add_notes" | "add_midi_clip" | "tune_audio_notes" | "move_audio_notes"
	) {
		#[derive(serde::Deserialize)]
		struct Notes {
			name: Option<String>,
			notes: Option<Vec<IgnoredAny>>,
		}
		let clip: Notes = serde_json::from_str(args).ok()?;
		if name == "add_midi_clip"
			&& let Some(title) = clip.name.as_deref().and_then(brief)
		{
			return Some(title);
		}
		return note_count(clip.notes?.len());
	}

	let v: Value = serde_json::from_str(args).ok()?;
	let text = |field: &str| brief(v.get(field)?.as_str()?);
	let file = |field: &str| brief(v.get(field)?.as_str()?.rsplit(['/', '\\']).next()?);
	let tempo = |field: &str| {
		let bpm = v.get(field)?.as_f64()?;
		(MIN_BPM..=MAX_BPM)
			.contains(&bpm)
			.then(|| decimal(format!("{bpm} BPM")))
	};
	let device = |spec: &Value| {
		cadenza_dsp::device_info(spec.get("device")?.as_str()?).map(|d| d.name.to_owned())
	};
	match name {
		name if name == "review_production" || listen::is_listen(name) => {
			super::details::listen_range(&v)
		}
		"create_track" => text("name").or_else(|| device(v.get("instrument")?)),
		"update_track" | "add_marker" | "new_project" | "load_preset" | "save_preset"
		| "export_stems" | "print_mix" => text("name"),
		"get_device_info" | "insert_device" => device(&v),
		"list_devices" | "list_presets" | "list_factory_samples" => text("query"),
		"library_search" => text("query").or_else(|| text("genre")),
		"knowledge_search" => {
			text("query").or_else(|| super::details::knowledge_kind(&v["kind"]).map(str::to_owned))
		}
		"knowledge_get" => super::details::knowledge_reference(&v["id"]).map(str::to_owned),
		"write_chord_progression" => text("progression"),
		"scale_info" | "snap_to_scale" => text("scale"),
		"apply_pattern" | "audio_to_midi" | "analyze_vocal" | "get_audio_notes"
		| "analyze_harmony" => text("key"),
		"apply_mix_moves" => text("label"),
		"set_tempo" => tempo("bpm"),
		"apply_form" => tempo("tempo"),
		"set_time_signature" => {
			let top = v.get("numerator")?.as_u64()?;
			let bottom = v.get("denominator")?.as_u64()?;
			((1..=32).contains(&top) && bottom <= 32 && bottom.is_power_of_two())
				.then(|| format!("{top}/{bottom}"))
		}
		"remove_notes" | "transpose_notes" => note_count(v.get("note_ids")?.as_array()?.len()),
		"edit_audio_notes" => note_count(v.get("edits")?.as_array()?.len()),
		"set_vocal_tune" => text("style").or_else(|| text("key")),
		"set_controller_events" | "get_controller_events" | "draw_controller_curve" => {
			let lane = v
				.get("controller")?
				.as_str()?
				.parse::<cadenza_model::Controller>()
				.ok()?;
			Some(tr_str(&lane.label()).to_owned())
		}
		"set_pad" => text("pad"),
		"load_sample" => text("pad").or_else(|| file("path")),
		"import_audio" => text("name").or_else(|| file("path")),
		"open_project" | "save_project" | "pack_project" | "get_audio_info" | "import_midi"
		| "export_midi" | "render" | "preview_codec" => file("path"),
		"compare_to_reference" => file("file"),
		"match_eq" => file("reference_file"),
		_ => None,
	}
}

fn note_count(count: usize) -> Option<String> {
	(count > 0).then(|| trn("{n} note", "{n} notes", count))
}

/// Keep names and search terms on a single short line, even for malformed calls.
fn brief(raw: &str) -> Option<String> {
	if raw.contains(['/', '\\', ':', '{', '}', '[', ']']) {
		return None;
	}
	let mut text = raw
		.replace('_', " ")
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ");
	// All project IDs are UUIDs, including those embedded in generated filenames.
	let has_id = text
		.split(|c: char| !c.is_ascii_hexdigit() && c != '-')
		.any(|word| {
			word.len() >= 32
				&& word
					.trim_matches('-')
					.parse::<cadenza_core::TrackId>()
					.is_ok()
		});
	if text.is_empty() || text.chars().any(char::is_control) || has_id {
		return None;
	}
	if let Some((end, _)) = text.char_indices().nth(36) {
		text.truncate(end);
		text.push('…');
	}
	Some(super::display_accidentals(text))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::i18n::{Language, set_thread};

	fn headline(name: &str, args: &str) -> String {
		let mut job = egui::text::LayoutJob::default();
		super::headline(name, args).append(&mut job);
		job.text
	}

	#[test]
	fn every_server_tool_has_a_specific_action() {
		for tool in cadenza_mcp::CadenzaServer::new().tool_definitions() {
			let label = action(&tool.name);
			assert_ne!(label, action(""), "missing label for {}", tool.name);
			assert_eq!(headline(&tool.name, "{}"), label);
		}
	}

	#[test]
	fn listening_and_review_use_the_musical_range_and_never_raw_identifiers() {
		for (tool, action) in [
			("review_production", "Review production"),
			("listen_to_mix", "Listen to mix"),
			("listen_to_track", "Listen to track"),
			("listen_to_clip", "Listen to clip"),
			("listen_to_bus", "Listen to bus"),
			("listen_to_selection", "Listen to selection"),
			("listen_to_reference", "Listen to reference"),
			("compare_audio", "Compare audio (A/B)"),
		] {
			assert_eq!(
				headline(
					tool,
					r#"{"start_beat":4.5,"end_beat":12,"track_id":"private"}"#
				),
				format!("{action} 4.5–12 beats")
			);
			assert_eq!(
				headline(tool, r#"{"clip_id":"private","end_beat":1}"#),
				action
			);
			assert_eq!(headline(tool, r#"{"start_beat":4,"end_beat":2}"#), action);
		}
	}

	#[test]
	fn names_and_musical_context() {
		for (tool, args, expected) in [
			(
				"create_track",
				r#"{"name":"Celesta","instrument":{"device":"poly_synth"}}"#,
				"Create track Celesta",
			),
			(
				"add_marker",
				r#"{"name":"Wejście celesty","beat":8}"#,
				"Add marker Wejście celesty",
			),
			("set_tempo", r#"{"bpm":120.0}"#, "Set tempo 120 BPM"),
			(
				"write_chord_progression",
				r#"{"progression":"F\u266f | B\u266dm"}"#,
				"Write chord progression F# | Bbm",
			),
			(
				"set_time_signature",
				r#"{"numerator":7,"denominator":8}"#,
				"Set time signature 7/8",
			),
			(
				"get_device_info",
				r#"{"device":"electric_piano"}"#,
				"Check device details Electric Piano",
			),
			(
				"insert_device",
				r#"{"device":"eq"}"#,
				"Add effect Parametric EQ",
			),
			("add_notes", r#"{"notes":[{},{}]}"#, "Add notes 2 notes"),
			(
				"add_midi_clip",
				r#"{"notes":[{"pitch":"C3"}]}"#,
				"Add MIDI clip 1 note",
			),
			(
				"add_midi_clip",
				r#"{"name":"Verse","notes":[{}]}"#,
				"Add MIDI clip Verse",
			),
			(
				"remove_notes",
				r#"{"note_ids":["first","second"]}"#,
				"Remove notes 2 notes",
			),
		] {
			assert_eq!(headline(tool, args), expected);
		}
	}

	#[test]
	fn knowledge_lookups_show_the_search_or_public_reference() {
		assert_eq!(
			headline(
				"knowledge_search",
				r#"{"query":"kick bass","kind":"technique"}"#
			),
			"Search knowledge base kick bass"
		);
		assert_eq!(
			headline("knowledge_get", r#"{"id":"T001"}"#),
			"Read knowledge base entry T001"
		);
		assert_eq!(
			headline("knowledge_get", r#"{"id":"/private/path"}"#),
			"Read knowledge base entry"
		);
	}

	#[test]
	fn details_follow_the_ui_language() {
		set_thread(Some(Language::German));
		assert!(headline("set_tempo", r#"{"bpm":96.5}"#).ends_with(" 96,5 BPM"));
		assert!(headline("add_notes", r#"{"notes":[{},{}]}"#).ends_with(" 2 Noten"));
		assert_eq!(
			headline("review_production", r#"{"start_beat":0.5,"end_beat":8}"#),
			"Produktion prüfen 0,5–8 Schläge"
		);
		assert_eq!(
			headline("knowledge_search", r#"{"query":"","kind":"guide"}"#),
			"Wissensdatenbank durchsuchen Anleitung"
		);
		set_thread(None);
	}

	#[test]
	fn technical_or_malformed_arguments_leave_just_the_action() {
		assert_eq!(headline("unknown_tool", r#"{"name":"raw_id"}"#), "Run tool");
		for args in [
			"",
			"{",
			"null",
			"[]",
			r#"{"name":{}}"#,
			r#"{"name":"   "}"#,
			r#"{"name":"[1,2]"}"#,
		] {
			assert_eq!(headline("create_track", args), "Create track");
		}
		assert_eq!(headline("add_notes", r#"{"notes":42}"#), "Add notes");
		assert_eq!(headline("add_notes", r#"{"notes":[{}"#), "Add notes");
		assert_eq!(
			headline("insert_device", r#"{"device":"clap:com.example.delay"}"#),
			"Add effect"
		);
		assert_eq!(
			headline("delete_clip", r#"{"clip_id":"123"}"#),
			"Delete clip"
		);
		assert_eq!(
			headline(
				"render",
				r#"{"path":"audio/mix-d8a550e9-388c-42d2-8d70-9851cd704201.wav"}"#
			),
			"Render mix"
		);
	}

	#[test]
	fn user_text_is_short_and_single_line() {
		for path in [
			"/private/studio/Piano_take.wav",
			r"C:\studio\Piano_take.wav",
		] {
			let args = serde_json::json!({"path": path}).to_string();
			assert_eq!(
				headline("import_audio", &args),
				"Import audio Piano take.wav"
			);
		}
		let args = serde_json::json!({"name": format!("  Wstęp\n\t{}", "♫".repeat(90))});
		let label = headline("add_marker", &args.to_string());
		assert!(label.starts_with("Add marker Wstęp ♫"));
		assert!(label.ends_with('…'));
		assert!(label.chars().count() < 60);
	}
}
