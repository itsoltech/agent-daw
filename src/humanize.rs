//! Profile-based performances. Comparison never edits the session. The response
//! includes a ready-to-submit MCP apply request pinned to the auditioned revision.
mod audio;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_core::{NoteId, Tick};
use cadenza_mcp::tools::clips::{bend_shape, value_shape};
use cadenza_model::{
    Clip,
    humanize::{Plan, Profile, Settings, frozen_track, plan},
};
use serde_json::{Value, json};

use crate::{Context, args::Args, error};

const CONTROLS: &[&str] = &[
    "--profile",
    "--seed",
    "--amount",
    "--timing-ms",
    "--velocity",
    "--bias-ms",
    "--swing",
    "--accents",
    "--anchor",
    "--preserve",
    "--phrase",
    "--expression",
    "--length-pct",
    "--strum-ms",
    "--snare-ms",
    "--group-chords",
    "--protect-downbeat",
];
const FILTERS: &[&str] = &["--id", "--pitch", "--from", "--to"];
const PAGING: &[&str] = &["--offset", "--limit"];
const COMPARE: &[&str] = &["--out", "--start", "--end"];

fn option<T: FromStr>(args: &Args, flag: &str) -> Result<Option<T>> {
    args.get(flag)
        .map(|value| {
            value
                .parse()
                .map_err(|_| error(2, format!("invalid {flag}: {value}")))
        })
        .transpose()
}

fn beat(args: &Args, flag: &str) -> Result<Option<f64>> {
    let v = option::<f64>(args, flag)?;
    ensure!(
        v.is_none_or(|b| (0.0..=1e12).contains(&b)),
        "invalid beat for {flag}"
    );
    Ok(v)
}

fn page(args: &Args, default_limit: usize) -> Result<(usize, usize)> {
    let offset = option(args, "--offset")?.unwrap_or(0);
    let limit = option(args, "--limit")?.unwrap_or(default_limit);
    ensure!((1..=1024).contains(&limit), "limit must be 1..=1024");
    Ok((offset, limit))
}

fn profiles(args: &Args) -> Result<Value> {
    args.check(0, PAGING)?;
    for flag in PAGING {
        ensure!(args.all(flag).len() <= 1, "duplicate {flag}");
    }
    let total = Profile::ALL.len();
    let (offset, limit) = page(args, total)?;
    let end = offset.saturating_add(limit).min(total);
    let page = &Profile::ALL[offset.min(end)..end];
    let profiles = page
        .iter()
        .copied()
        .map(Settings::preset)
        .collect::<Vec<_>>();
    let text = page
        .iter()
        .copied()
        .map(Profile::id)
        .collect::<Vec<_>>()
        .join(", ");
    Ok(json!({
        "profiles":profiles, "text":text, "total":total, "offset":offset,
        "limit":limit, "next_offset":(end < total).then_some(end)
    }))
}

fn preset(name: &str) -> Result<Settings> {
    let p = Profile::ALL
        .into_iter()
        .find(|p| p.id() == name)
        .with_context(|| format!("unknown profile '{name}', use humanize profiles"))?;
    Ok(Settings::preset(p))
}

fn settings(args: &Args, base: Option<Settings>) -> Result<Settings> {
    // With no named preset B starts at A's resolved controls. Explicitly
    // choosing a preset starts fresh, without A's instrument-specific overrides.
    let prefix = if base.is_some() { "--b-" } else { "--" };
    let mut s = match args.get(&format!("{prefix}profile")) {
        Some(name) => preset(name)?,
        None => base.unwrap_or_default(),
    };
    if let Some(a) = base {
        s.seed = a.seed.wrapping_add(1);
    }
    macro_rules! controls {
        ($($field:ident),+) => {$(
            let flag = format!("{prefix}{}", stringify!($field).replace('_', "-"));
            if let Some(value) = option(args, &flag)? {
                s.$field = value;
            }
        )+};
    }
    controls!(
        seed,
        amount,
        timing_ms,
        velocity,
        bias_ms,
        swing,
        accents,
        anchor,
        preserve,
        phrase,
        expression,
        length_pct,
        strum_ms,
        snare_ms,
        group_chords,
        protect_downbeat
    );
    ensure!(
        s.profile.is_drums() || s.snare_ms == 0.0,
        "--snare-ms requires boom_bap, pocket_drums or club_drums"
    );
    ensure!(
        s.profile.is_drums() || s.profile == Profile::SubBass || !s.protect_downbeat,
        "--protect-downbeat requires boom_bap, pocket_drums, club_drums or sub_bass"
    );
    Ok(s)
}

/// All filters are intersected on the unchanged source. An empty set in the
/// model means "all notes", so never pass on an empty explicit selection.
fn selection(ctx: &Context, clip: &Clip, args: &Args) -> Result<BTreeSet<NoteId>> {
    let ids = args
        .all("--id")
        .into_iter()
        .map(|v| ctx.refs.note(clip.id, v))
        .collect::<Result<BTreeSet<_>>>()?;
    let pitch = option::<u8>(args, "--pitch")?;
    ensure!(pitch.is_none_or(|v| v < 128), "expected MIDI pitch 0..127");
    let from = beat(args, "--from")?
        .map(Tick::from_beats)
        .unwrap_or(Tick::ZERO);
    let to = beat(args, "--to")?
        .map(Tick::from_beats)
        .unwrap_or(clip.length);
    ensure!(from < to, "expected --from < --to (local quarter notes)");
    let selected: BTreeSet<_> = clip
        .notes()
        .iter()
        .filter(|n| n.start < clip.length && (from..to).contains(&n.start))
        .filter(|n| pitch.is_none_or(|p| n.pitch == p))
        .filter(|n| ids.is_empty() || ids.contains(&n.id))
        .map(|n| n.id)
        .collect();
    ensure!(
        !selected.is_empty(),
        "no visible MIDI notes match this selection"
    );
    Ok(selected)
}

struct Scope<'a> {
    clip: &'a Clip,
    ids: BTreeSet<NoteId>,
    offset: usize,
    limit: usize,
    filters: Value,
}

impl<'a> Scope<'a> {
    fn new(ctx: &'a Context, args: &Args) -> Result<Self> {
        let id = ctx.refs.clip(args.pos(0)?)?;
        let (_, clip) = ctx.project().find_clip(id).context("unknown clip")?;
        ensure!(clip.is_midi(), "humanize requires a MIDI clip");
        if let Some(track) = frozen_track(ctx.project(), clip) {
            bail!(
                "unfreeze '{}' to humanize this clip and its linked copies",
                track.name
            );
        }
        let ids = selection(ctx, clip, args)?;
        let (offset, limit) = page(args, 32)?;
        let mut filters = json!({});
        if args.has("--id") {
            filters["ids"] = json!(args.all("--id"));
        }
        if let Some(p) = option::<u8>(args, "--pitch")? {
            filters["pitch"] = p.into();
        }
        for (flag, name) in [("--from", "from"), ("--to", "to")] {
            if let Some(b) = beat(args, flag)? {
                filters[name] = b.into();
            }
        }
        Ok(Self {
            clip,
            ids,
            offset,
            limit,
            filters,
        })
    }

    fn take(&self, ctx: &Context, settings: Settings) -> Result<(Plan, Value)> {
        let clip = self.clip;
        let plan = plan(ctx.project(), clip.id, &self.ids, &settings).map_err(|e| error(2, e))?;
        let patch_by_id: BTreeMap<_, _> = plan
            .patches
            .iter()
            .skip(self.offset)
            .take(self.limit)
            .map(|p| (p.id, p))
            .collect();
        let mut changes = Vec::with_capacity(patch_by_id.len());
        let tempo = &ctx.project().tempo;
        for n in clip.notes() {
            let Some(p) = patch_by_id.get(&n.id) else {
                continue;
            };
            let start = p.start.unwrap_or(n.start);
            let ms = (tempo.tick_to_seconds(clip.start + start)
                - tempo.tick_to_seconds(clip.start + n.start))
                * 1000.0;
            let velocity = |v: f32| (v * 127.0).round() as u8;
            let mut change = json!({
                "id":ctx.refs.note_id(clip.id,n.id), "pitch":n.pitch, "shift_ms":ms,
                "velocity_delta": (f64::from(p.velocity.unwrap_or(n.velocity)) - f64::from(n.velocity)) * 127.0,
                "before":{"start":n.start.beats(), "length":n.length.beats(), "velocity":velocity(n.velocity)},
                "after":{"start":start.beats(), "length":p.length.unwrap_or(n.length).beats(), "velocity":velocity(p.velocity.unwrap_or(n.velocity))}
            });
            // Same compact, note-relative shapes as midi notes list. Only include
            // lanes the patch edits so a performance can be paged economically.
            if let Some(bend) = &p.bend {
                change["before"]["bend"] = json!(bend_shape(&n.bend));
                change["after"]["bend"] = json!(bend_shape(bend));
            }
            if let Some(pressure) = &p.pressure {
                change["before"]["pressure"] = json!(value_shape(&n.pressure));
                change["after"]["pressure"] = json!(value_shape(pressure));
            }
            if let Some(timbre) = &p.timbre {
                change["before"]["timbre"] = json!(value_shape(&n.timbre));
                change["after"]["timbre"] = json!(value_shape(timbre));
            }
            changes.push(change);
        }
        let next = self.offset.saturating_add(changes.len());
        let linked: Vec<_> = ctx
            .project()
            .link_siblings(clip.id)
            .into_iter()
            .filter(|&id| id != clip.id)
            .map(|id| ctx.refs.id(id))
            .collect();
        let stats = &plan.stats;
        let mut text = format!(
            "{} · {} / {} changed · RMS {:.2} ms · velocity {:.2} · {} constrained · {} linked copies",
            settings.profile.id(),
            stats.changed,
            stats.selected,
            stats.rms_shift_ms,
            stats.rms_velocity,
            stats.constrained,
            linked.len()
        );
        if settings.expression > 0.0 {
            text.push_str(&format!(
                " · notes with new expression {}",
                stats.expression_changed
            ));
        }
        let mut apply = json!(settings);
        apply
            .as_object_mut()
            .unwrap()
            .extend(self.filters.as_object().unwrap().clone());
        apply["action"] = json!("apply");
        apply["clip"] = json!(ctx.refs.id(clip.id));
        apply["epoch"] = json!(ctx.epoch);
        apply["rev"] = json!(ctx.rev);
        let data = json!({
            "clip":ctx.refs.id(clip.id), "settings":settings, "stats":stats, "changes":changes,
            "offset":self.offset, "limit":self.limit, "total":plan.patches.len(),
            "next_offset":(next < plan.patches.len()).then_some(next),
            "linked_clips":linked, "text":text, "apply":apply
        });
        Ok((plan, data))
    }
}

pub async fn run(ctx: &mut Context, argv: &[String]) -> Result<Value> {
    let [_, action, rest @ ..] = argv else {
        bail!("usage: humanize profiles | preview | compare | apply");
    };
    if action == "profiles" {
        return profiles(&Args::parse(rest, &[])?);
    }
    ensure!(
        matches!(action.as_str(), "preview" | "compare" | "apply"),
        "expected humanize profiles, preview, compare or apply"
    );
    let args = Args::parse(rest, &[])?;
    let mut flags = CONTROLS.to_vec();
    flags.extend_from_slice(FILTERS);
    flags.extend_from_slice(PAGING);
    let b_flags: Vec<_>;
    if action == "compare" {
        b_flags = CONTROLS
            .iter()
            .map(|name| name.replacen("--", "--b-", 1))
            .collect();
        flags.extend(b_flags.iter().map(String::as_str));
        flags.extend_from_slice(COMPARE);
    }
    args.check(1, &flags)?;
    for flag in flags {
        ensure!(
            flag == "--id" || args.all(flag).len() <= 1,
            "duplicate {flag}"
        );
    }
    let scope = Scope::new(ctx, &args)?;
    let clip = scope.clip.id;
    let first = settings(&args, None)?;
    let (a, mut data) = scope.take(ctx, first)?;
    match action.as_str() {
        "compare" => {
            ensure!(
                args.has("--out") || !(args.has("--start") || args.has("--end")),
                "--start and --end specify an audio render range and require --out"
            );
            let other = settings(&args, Some(first))?;
            let (b, second) = scope.take(ctx, other)?;
            let mut text = format!(
                "A  {}\nB  {}",
                data["text"].as_str().unwrap(),
                second["text"].as_str().unwrap()
            );
            let mut result = json!({"clip":ctx.refs.id(clip),"a":data,"b":second});
            if let Some(dest) = args.get("--out") {
                result["audio"] = audio::render(
                    ctx,
                    clip,
                    &a,
                    &b,
                    Path::new(dest),
                    beat(&args, "--start")?,
                    beat(&args, "--end")?,
                )
                .await?;
                text.push_str(&format!("\n{dest}  original.wav  a.wav  b.wav"));
            }
            result["text"] = text.into();
            Ok(result)
        }
        "apply" => {
            data.as_object_mut().unwrap().remove("apply");
            if let Some(command) = a.command(clip) {
                ctx.session.document_mut().execute(command)?;
            }
            Ok(data)
        }
        _ => Ok(data),
    }
}
