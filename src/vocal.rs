//! Clip references for the existing vocal note tools. Track-level tuning lives in the mixer.
use crate::{Context, advanced};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};

const USAGE: &str = "usage: vocal detect|analyze|notes|correct|edit|split|merge|move @c1 [JSON] \
                     or vocal tune @t1 [options]";

pub async fn run(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let [_, action, clip, rest @ ..] = args else {
        bail!(USAGE);
    };
    let tool = match action.as_str() {
        "detect" => "detect_audio_notes",
        "analyze" => "analyze_vocal",
        "notes" => "get_audio_notes",
        "correct" => "tune_audio_notes",
        "edit" => "edit_audio_notes",
        "split" => "split_audio_note",
        "merge" => "merge_audio_notes",
        "move" => "move_audio_notes",
        _ => bail!(USAGE),
    };
    ensure!(rest.len() <= 1, "pass the JSON object as one argument");
    let mut payload: Value = serde_json::from_str(rest.first().map_or("{}", String::as_str))
        .with_context(|| format!("invalid JSON for vocal {action} (see tools {tool})"))?;
    ensure!(payload.is_object(), "vocal {action} expects a JSON object");
    ensure!(
        payload.get("clip_id").is_none(),
        "omit clip_id from the JSON object because {clip} already selects the clip"
    );
    payload["clip_id"] = json!(ctx.refs.clip(clip)?);
    if let Some(Value::String(reference)) = payload.get_mut("reference_clip_id") {
        *reference = ctx.refs.clip(reference)?.to_string();
    }
    advanced::run(ctx, &["tool".into(), tool.into(), payload.to_string()]).await
}
