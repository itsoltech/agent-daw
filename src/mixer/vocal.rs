use anyhow::{Context as _, Result, ensure};
use cadenza_dsp::effects::pitch_correct::INFO;
use cadenza_mcp::tools::vocal::{SetVocalTuneArgs, set_vocal_tune};
use serde_json::{Value, json};

use super::{Args, Context, channel, params, toggle};

pub(super) fn tune(ctx: &mut Context, a: &Args) -> Result<Value> {
    let target = a.pos(0)?;
    let track_id = channel(ctx, target)?.context("vocal tune requires an audio track")?;
    let flags = [
        "--style",
        "--key",
        "--scale",
        "--live",
        "--tolerance",
        "--formant",
        "--retune",
        "--amount",
        "--humanize",
    ];
    a.check(1, &flags)?;
    for flag in flags {
        ensure!(a.all(flag).len() <= 1, "duplicate {flag}");
    }
    let number = |flag: &'static str| {
        let Some(raw) = a.get(flag) else {
            return Ok(None);
        };
        let id = &flag[2..];
        let param = INFO
            .param(id)
            .with_context(|| format!("unknown parameter {id}"))?;
        params::number(raw, param.unit).map(Some).context(flag)
    };
    let args = SetVocalTuneArgs {
        track_id,
        style: a.get("--style").map(str::to_owned),
        key: a.get("--key").map(str::to_owned),
        scale: a.get("--scale").map(str::to_owned),
        live: a
            .get("--live")
            .map(|raw| toggle(Some(raw)))
            .transpose()
            .context("--live")?,
        retune_ms: number("--retune")?,
        amount_pct: number("--amount")?,
        humanize_pct: number("--humanize")?,
        tolerance_cents: number("--tolerance")?,
        formant_semitones: number("--formant")?,
    };
    let effect = set_vocal_tune(&mut ctx.session, args)?;
    if effect.inserted {
        ctx.refresh();
    }
    let device = ctx.refs.id(effect.device_id);
    let status = if effect.bypass { " (bypassed)" } else { "" };
    Ok(json!({
        "track": target, "device": device, "inserted": effect.inserted,
        "params": effect.params, "bypass": effect.bypass,
        "text": format!("{target} Pitch Correct {device}{status}")
    }))
}
