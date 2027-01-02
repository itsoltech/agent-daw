//! Expose Cadenza's detailed editing and query APIs through the same revision
//! boundary. File producers, playback and lifecycle have dedicated CLI commands.
use crate::Context;
use anyhow::{Result, ensure};
use cadenza_mcp::CadenzaServer;
use serde_json::{Value, json};

fn available(name: &str) -> bool {
    matches!(
        name,
        "get_project"
            | "get_clip_notes"
            | "list_devices"
            | "get_device_info"
            | "create_track"
            | "update_track"
            | "set_track_folder"
            | "delete_track"
            | "set_channel"
            | "add_send"
            | "remove_send"
            | "list_presets"
            | "load_preset"
            | "save_preset"
            | "capture_plugin_state"
            | "set_sidechain"
            | "set_midi_input"
            | "set_arpeggiator"
            | "set_modulators"
            | "set_output_routes"
            | "insert_device"
            | "remove_device"
            | "set_device_params"
            | "set_bypass"
            | "set_param"
            | "set_automation"
            | "add_midi_clip"
            | "set_controller_events"
            | "draw_controller_curve"
            | "get_controller_events"
            | "add_notes"
            | "set_note_bend"
            | "set_note_expression"
            | "remove_notes"
            | "transpose_notes"
            | "quantize_notes"
            | "humanize_notes"
            | "move_clip"
            | "resize_clip"
            | "delete_clip"
            | "duplicate_clip"
            | "list_factory_samples"
            | "load_sample"
            | "set_zone"
            | "set_pad"
            | "import_audio"
            | "get_audio_info"
            | "set_clip_fades"
            | "audio_to_midi"
            | "detect_audio_notes"
            | "set_vocal_tune"
            | "move_audio_notes"
            | "analyze_vocal"
            | "analyze_alignment"
            | "analyze_distortion"
            | "locate_peaks"
            | "review_production"
            | "locate_words"
            | "edit_breaths"
            | "map_stress"
            | "analyze_harmony"
            | "print_mix"
            | "analyze_album"
            | "preview_codec"
            | "get_audio_notes"
            | "tune_audio_notes"
            | "edit_audio_notes"
            | "split_audio_note"
            | "merge_audio_notes"
            | "import_midi"
            | "write_chord_progression"
            | "write_drum_pattern"
            | "scale_info"
            | "snap_to_scale"
            | "library_search"
            | "library_get"
            | "knowledge_search"
            | "knowledge_get"
            | "apply_pattern"
            | "apply_form"
            | "set_tempo"
            | "set_time_signature"
            | "remove_time_signature"
            | "add_marker"
            | "remove_marker"
            | "list_missing_files"
            | "relink_plugins"
            | "unfreeze_track"
            | "compare_to_reference"
            | "match_eq"
            | "mix_targets"
            | "apply_mix_moves"
    )
}

// Expand only reference fields in the CLI adapter. Bare UUIDs and the native
// tool schema stay usable. Never rewrite words, transcripts or file paths.
fn production_refs(ctx: &Context, name: &str, payload: &mut Value) -> Result<()> {
    let expand = |v: &mut Value, kind: &str| -> Result<()> {
        if let Some(id) = v.as_str().filter(|s| s.starts_with('@')) {
            *v = match kind {
                "clip" => json!(ctx.refs.clip(id)?),
                "device" => json!(ctx.refs.device(id)?),
                _ => json!(ctx.refs.track(id)?),
            };
        }
        Ok(())
    };
    match name {
        "analyze_alignment" | "analyze_distortion" | "set_arpeggiator" | "set_modulators"
        | "list_presets" | "load_preset" | "save_preset" | "set_device_params" | "set_bypass"
        | "load_sample" | "set_zone" | "set_pad" | "update_track" | "insert_device" => {
            for key in [
                "track_id",
                "reference_track_id",
                "baseline_track_id",
                "sidechain_track_id",
            ] {
                if let Some(v) = payload.get_mut(key) {
                    expand(v, "track")?;
                }
            }
            for key in ["device_id", "replace_device_id"] {
                if let Some(v) = payload.get_mut(key) {
                    expand(v, "device")?;
                }
            }
        }
        "analyze_harmony" | "map_stress" | "locate_words" | "edit_breaths" => {
            if let Some(v) = payload.get_mut("clip_id") {
                expand(v, "clip")?;
            }
            if let Some(ids) = payload.get_mut("clip_ids").and_then(Value::as_array_mut) {
                for id in ids {
                    expand(id, "clip")?;
                }
            }
            if let Some(rows) = payload.get_mut("transcripts").and_then(Value::as_array_mut) {
                for row in rows {
                    if let Some(id) = row.get_mut("clip_id") {
                        expand(id, "clip")?;
                    }
                }
            }
            if name == "map_stress"
                && let Some(clip) = payload["clip_id"].as_str()
            {
                let clip = ctx.refs.clip(clip)?;
                if let Some(notes) = payload.get_mut("note_ids").and_then(Value::as_array_mut) {
                    for note in notes {
                        if let Some(id) = note.as_str() {
                            *note = json!(ctx.refs.note(clip, id)?);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn run(ctx: &mut Context, argv: &[String]) -> Result<Value> {
    let name = argv.get(1).map_or("", String::as_str);
    if argv[0] == "tools" {
        ensure!(argv.len() <= 2, "usage: tools [NAME]");
        let definitions = CadenzaServer::new().tool_definitions();
        if name.is_empty() {
            return Ok(json!(
                definitions
                    .iter()
                    .filter(|d| available(&d.name))
                    .map(|d| &d.name)
                    .collect::<Vec<_>>()
            ));
        }
        if let Some(d) = definitions
            .into_iter()
            .find(|d| available(&d.name) && d.name == name)
        {
            return Ok(
                json!({"name":d.name,"description":d.description,"inputSchema":d.input_schema}),
            );
        }
        anyhow::bail!("unknown tool {name}");
    }
    ensure!(
        available(name) && argv.len() <= 3,
        "usage: tool NAME [JSON], see tools for available names"
    );
    let mut payload: Value = serde_json::from_str(argv.get(2).map_or("{}", String::as_str))?;
    ensure!(payload.is_object(), "tool arguments must be a JSON object");
    production_refs(ctx, name, &mut payload)?;
    let renders_project = matches!(
        name,
        "match_eq"
            | "compare_to_reference"
            | "print_mix"
            | "analyze_alignment"
            | "analyze_distortion"
            | "locate_peaks"
            | "review_production"
    );
    if renders_project {
        crate::export::validate(ctx)?;
    }
    let shared = std::mem::take(&mut ctx.session).into_shared();
    let server = CadenzaServer::with_shared_session(shared.clone());
    let result = server.call_tool_json(name, payload).await;
    ctx.session = std::mem::take(
        &mut *shared
            .lock()
            .map_err(|_| anyhow::anyhow!("session poisoned"))?,
    );
    let value = result.map_err(anyhow::Error::msg)?;
    if renders_project
        && value
            .get("warnings")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
    {
        return Err(crate::error(
            30,
            format!("analysis warnings: {}", value["warnings"]),
        ));
    }
    Ok(value)
}
