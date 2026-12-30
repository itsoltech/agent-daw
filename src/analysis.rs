//! One detailed offline render feeds all channel views, recommendations and comparisons.
mod bars;
mod cache;
mod master;
mod plans;
#[cfg(test)]
mod tests;

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_analysis::{
    LevelStats,
    detail::Detail,
    issues::{Issue, Severity},
    masking::MaskingPair,
    roles::Role,
    spectrum::{OCTAVE_HZ, Spectrum, Stereo, THIRD_OCTAVE_HZ, Timeline},
    targets::MixTargets,
};
use cadenza_core::{ParamTarget, TrackId};
use cadenza_engine::RenderOptions;
use cadenza_mcp::tools::mix;
use cadenza_model::{Command, Document, Project, TrackKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Context, args::Args, error, export};
use cache::Stamp;

// The timeline is only needed to compute masking. Keep all detected pairs,
// spectral bands and recommendations without persisting an FFT per hop.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Detail")]
struct Signal {
    stats: LevelStats,
    stereo: Stereo,
    spectrum: Spectrum,
    #[serde(skip)]
    timeline: Timeline,
}

#[derive(Serialize, Deserialize)]
struct Track {
    id: TrackId,
    name: String,
    role: Role,
    kind: TrackKind,
    fader_db: f32,
    pan: f32,
    high_pass_hz: Option<f32>,
    #[serde(with = "Signal")]
    detail: Detail,
}

#[derive(Serialize, Deserialize)]
struct Report {
    stamp: Stamp,
    duration_seconds: f64,
    latency_samples: u32,
    targets: MixTargets,
    #[serde(with = "Signal")]
    master: Detail,
    tracks: Vec<Track>,
    masking: Vec<MaskingPair>,
    issues: Vec<Issue>,
}

impl Report {
    fn new(stamp: Stamp, a: mix::MixAnalysis) -> Result<Self> {
        export::check_report(&a.report)?;
        ensure!(
            a.report.duration_seconds > 0.0,
            error(20, "nothing to analyze")
        );
        let tracks = a
            .channels
            .into_iter()
            .map(|c| Track {
                id: c.track_id,
                name: c.name,
                kind: c.kind,
                role: c.role,
                fader_db: c.volume_db,
                pan: c.pan,
                high_pass_hz: c.high_pass_hz,
                detail: c.detail,
            })
            .collect();
        Ok(Self {
            stamp,
            duration_seconds: a.report.duration_seconds,
            latency_samples: a.report.latency_samples,
            targets: a.targets,
            master: a.master,
            tracks,
            masking: a.masking,
            issues: a.issues,
        })
    }

    fn counts(&self) -> Value {
        json!({
            "issues": self.issues.len(),
            "high": self.issues.iter().filter(|i| i.severity == Severity::High).count(),
            "masking": self.masking.len(),
        })
    }

    fn pairs(&self, ctx: &Context, ids: &[TrackId], limit: usize) -> Vec<Value> {
        self.masking
            .iter()
            .filter_map(|pair| {
                let a = self.tracks.get(pair.a)?.id;
                let b = self.tracks.get(pair.b)?.id;
                let cut = self.tracks.get(pair.cut)?.id;
                ids.iter().all(|id| *id == a || *id == b).then(|| {
                    json!({
                        "a": ctx.refs.id(a), "b": ctx.refs.id(b), "cut": ctx.refs.id(cut),
                        "hz": pair.band_hz, "overlap_pct": round(pair.overlap * 100.0),
                        "level_diff_db": round(pair.level_diff_db), "score": round(pair.score)
                    })
                })
            })
            .take(limit)
            .collect()
    }
}

fn round(value: f32) -> f64 {
    (f64::from(value) * 1000.0).round() / 1000.0
}

fn levels(s: &LevelStats) -> Value {
    json!({
        "lufs_integrated": round(s.lufs_integrated),
        "lufs_short_term_max": round(s.lufs_short_term_max),
        "true_peak_db": round(s.true_peak_db),
        "peak_db": round(s.peak_db),
        "rms_db": round(s.rms_db),
        "crest_factor_db": round(s.crest_factor_db),
        "correlation": round(s.stereo_correlation),
        "clipped_samples": s.clipped_samples,
    })
}

fn detail(signal: &Detail) -> Value {
    let mut out = levels(&signal.stats);
    out["silent"] = json!(signal.is_silent());
    out["width_pct"] = json!(round(signal.stereo.width * 100.0));
    out["low_end_correlation"] = json!(round(signal.stereo.low_correlation));
    out["low_side_db"] = json!(round(signal.stereo.low_side_db));
    let b = signal.stats.band_energy_db;
    out["band_energy_db"] = json!({
        "low":round(b.low),"low_mid":round(b.low_mid),"mid":round(b.mid),
        "high_mid":round(b.high_mid),"high":round(b.high)
    });
    out
}

fn display_levels(s: &LevelStats) -> String {
    format!(
        "{:.2} LUFS  {:.2} dBTP  {:.2} dB RMS  clips={}",
        s.lufs_integrated, s.true_peak_db, s.rms_db, s.clipped_samples
    )
}

// Replace only typed identifiers. A user-supplied track name can itself be a UUID.
fn short_ids(ctx: &Context, mut value: Value) -> Value {
    fn visit(ctx: &Context, v: &mut Value) {
        match v {
            Value::Object(map) => {
                for (k, v) in map {
                    if matches!(k.as_str(), "track_id" | "bus_id")
                        && let Some(id) = v.as_str()
                    {
                        *v = json!(ctx.refs.id(id));
                    } else {
                        visit(ctx, v)
                    }
                }
            }
            Value::Array(values) => values.iter_mut().for_each(|v| visit(ctx, v)),
            _ => {}
        }
    }
    visit(ctx, &mut value);
    value
}

fn issue_text(ctx: &Context, i: &Issue, compact: bool) -> String {
    let who = i
        .track_id
        .map_or_else(|| "master".to_owned(), |id| ctx.refs.id(id));
    if compact {
        format!("{:?} {:?} {who}", i.severity, i.kind)
    } else {
        format!("{} {:?} {who}  {}", i.id, i.severity, i.message)
    }
}

fn sample_rate(args: &Args<'_>) -> Result<u32> {
    let rate = args
        .get("--sample-rate")
        .unwrap_or("48000")
        .parse()
        .context("invalid sample rate")?;
    ensure!(
        (8_000..=384_000).contains(&rate),
        "sample rate must be 8000..384000 Hz"
    );
    Ok(rate)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Target {
    lufs: f32,
    true_peak_db: f32,
}

impl Target {
    fn parse(args: &Args<'_>) -> Result<Self> {
        let lufs = args.get("--target-lufs").unwrap_or("-14").parse()?;
        let true_peak_db = args.get("--true-peak").unwrap_or("-1").parse()?;
        ensure!(
            (-40.0..=0.0).contains(&lufs),
            "--target-lufs must be -40..0 LUFS"
        );
        ensure!(
            (-12.0..=0.0).contains(&true_peak_db),
            "--true-peak must be -12..0 dBTP"
        );
        Ok(Self { lufs, true_peak_db })
    }

    fn met(self, stats: &LevelStats) -> bool {
        (stats.lufs_integrated - self.lufs).abs() <= 0.2
            && stats.true_peak_db <= self.true_peak_db
            && stats.clipped_samples == 0
    }
}

fn check_master(project: &Project) -> Result<()> {
    ensure!(
        !project
            .automation
            .iter()
            .any(|lane| lane.address.track.is_none() && lane.address.target == ParamTarget::Volume),
        "master volume is automated, a static gain change would be overridden"
    );
    Ok(())
}

fn audible(stats: &LevelStats) -> Result<()> {
    ensure!(
        stats.lufs_integrated.is_finite() && stats.lufs_integrated > -70.0,
        error(20, "master is silent or below the integrated loudness gate")
    );
    Ok(())
}

// Evaluate the actual command, including latency compensation, on a private document.
fn preview(project: &Project, options: &RenderOptions, command: Command) -> Result<LevelStats> {
    let mut doc = Document::new(project.clone());
    if !matches!(&command,Command::Batch {commands,..} if commands.is_empty()) {
        doc.execute(command)?;
    }
    let report = cadenza_engine::analyze_mix(doc.project(), options)
        .map_err(|e| error(30, format!("preview failed: {e}")))?;
    export::check_report(&report)?;
    audible(&report.master)?;
    Ok(report.master)
}

struct Reading {
    id: String,
    cache_hit: bool,
    report: Report,
}

async fn current(ctx: &mut Context, rate: u32, reuse: bool) -> Result<Reading> {
    if reuse
        && let Ok(stamp) = Stamp::current(ctx, rate)
        && let Some((id, report)) = cache::latest(ctx, &stamp)
    {
        return Ok(Reading {
            id,
            cache_hit: true,
            report,
        });
    }
    export::validate(ctx)?;
    // Preflight can create a rendered copy of an audio clip with edited notes.
    let stamp = Stamp::current(ctx, rate)?;
    let options = export::options(ctx, rate);
    let project = ctx.project().clone();
    let library = ctx.session.library();
    let targets = mix::resolve_targets(&project, &library, &Default::default());
    let report = tokio::task::spawn_blocking(move || {
        let analysis = mix::run_analysis(&project, &library, &options, targets, &mut |_| true)
            .map_err(|e| error(30, format!("analysis failed: {e}")))?;
        Report::new(stamp, analysis)
    })
    .await??;
    report.stamp.verify(ctx)?;
    let id = cache::publish(ctx, &report)?;
    Ok(Reading {
        id,
        cache_hit: false,
        report,
    })
}

async fn reading(ctx: &mut Context, args: &Args<'_>) -> Result<Reading> {
    ensure!(
        !(args.has("--from") && args.has("--from-analysis")),
        "provide only one report"
    );
    if let Some(name) = args.get("--from").or_else(|| args.get("--from-analysis")) {
        let report = cache::historical(ctx, name)?;
        report.stamp.verify(ctx)?;
        ensure!(
            !args.has("--sample-rate") || sample_rate(args)? == report.stamp.sample_rate,
            "report sample rate differs"
        );
        Ok(Reading {
            id: name.to_owned(),
            cache_hit: true,
            report,
        })
    } else {
        current(ctx, sample_rate(args)?, true).await
    }
}

async fn analyze_mix(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(
        0,
        &["--cache", "--compact", "--max-issues", "--sample-rate"],
    )?;
    let limit: usize = args.get("--max-issues").unwrap_or("8").parse()?;
    let Reading {
        id,
        cache_hit,
        report: r,
    } = current(ctx, sample_rate(args)?, args.has("--cache")).await?;
    let tracks: Vec<Value> = r
        .tracks
        .iter()
        .map(|t| {
            json!({
                "id": ctx.refs.id(t.id), "name": t.name, "kind": t.kind, "role": t.role,
                "silent": t.detail.is_silent(),
                "lufs_integrated": round(t.detail.stats.lufs_integrated),
                "true_peak_db": round(t.detail.stats.true_peak_db),
                "peak_db": round(t.detail.stats.peak_db),
            })
        })
        .collect();
    let issues = &r.issues[..limit.min(r.issues.len())];
    let mut master = detail(&r.master);
    master["octaves_db"] = json!(
        r.master
            .spectrum
            .octave_db
            .iter()
            .copied()
            .map(round)
            .collect::<Vec<_>>()
    );
    let mut text = format!(
        "{id}  {}  correlation={:.2}  issues={}  masking={}  cache={}",
        display_levels(&r.master.stats),
        r.master.stats.stereo_correlation,
        r.issues.len(),
        r.masking.len(),
        if cache_hit { "hit" } else { "miss" }
    );
    for issue in issues {
        text.push('\n');
        text.push_str(&issue_text(ctx, issue, args.has("--compact")));
    }
    Ok(json!({
        "id": id, "cache_hit": cache_hit, "sample_rate": r.stamp.sample_rate, "source_rev": r.stamp.rev,
        "duration_seconds": r.duration_seconds, "latency_samples": r.latency_samples,
        "master": master, "tracks": tracks, "targets": r.targets, "counts": r.counts(),
        "issues": short_ids(ctx, json!(issues)), "more_issues": r.issues.len()-issues.len(),
        "masking": r.pairs(ctx, &[], 5), "text": text
    }))
}

async fn track(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(
        1,
        &["--from", "--from-analysis", "--sample-rate", "--bands"],
    )?;
    let bands = args.get("--bands").unwrap_or("31");
    ensure!(matches!(bands, "10" | "31"), "use --bands 10 or 31");
    let id = ctx.refs.track(args.pos(0)?)?;
    let Reading {
        id: analysis,
        cache_hit,
        report: r,
    } = reading(ctx, args).await?;
    let t = r
        .tracks
        .iter()
        .find(|t| t.id == id)
        .context("track has no audio channel")?;
    let issues: Vec<_> = r
        .issues
        .iter()
        .filter(|i| i.track_id == Some(id) || i.moves.iter().any(|m| m.track() == Some(id)))
        .collect();
    let short = ctx.refs.id(id);
    let mut out = detail(&t.detail);
    let mut metadata = json!({
        "id": short, "name": t.name, "analysis": analysis, "cache_hit": cache_hit,
        "sample_rate": r.stamp.sample_rate, "role": t.role, "kind": t.kind,
        "fader_db": round(t.fader_db), "pan": round(t.pan), "high_pass_hz": t.high_pass_hz,
        "masking": r.pairs(ctx, &[id], usize::MAX), "issues": short_ids(ctx, json!(issues)),
        "text": format!("{analysis} {short} {}  {}  correlation={:.2}  issues={}",
            t.name,display_levels(&t.detail.stats),t.detail.stats.stereo_correlation,issues.len())
    });
    if bands == "31" {
        metadata["bands_hz"] = json!(THIRD_OCTAVE_HZ);
        metadata["third_octave_db"] = json!(
            t.detail
                .spectrum
                .third_octave_db
                .iter()
                .copied()
                .map(round)
                .collect::<Vec<_>>()
        );
    } else {
        metadata["bands_hz"] = json!(OCTAVE_HZ);
        metadata["octaves_db"] = json!(
            t.detail
                .spectrum
                .octave_db
                .iter()
                .copied()
                .map(round)
                .collect::<Vec<_>>()
        );
    }
    out.as_object_mut()
        .unwrap()
        .append(metadata.as_object_mut().unwrap());
    Ok(out)
}

async fn masking(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(2, &["--from", "--sample-rate"])?;
    let ids = (0..2)
        .filter_map(|n| args.optional(n))
        .map(|name| ctx.refs.track(name))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        ids.len() < 2 || ids[0] != ids[1],
        "choose two different tracks"
    );
    let reading = reading(ctx, args).await?;
    Ok(json!({"analysis":reading.id,"cache_hit":reading.cache_hit,
        "masking":reading.report.pairs(ctx,&ids,usize::MAX)}))
}

async fn issues(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(
        0,
        &["--from", "--sample-rate", "--severity", "--resolution"],
    )?;
    let severity: Option<Severity> = args
        .get("--severity")
        .map(|s| serde_json::from_value(json!(s)))
        .transpose()?;
    if let Some(resolution) = args.get("--resolution") {
        ensure!(
            resolution == "bar",
            "use --resolution bar for per-bar measurements"
        );
        ensure!(
            !args.has("--from"),
            "per-bar issues need a fresh master render, omit --from"
        );
        return bars::run(ctx, sample_rate(args)?, severity).await;
    }
    let reading = reading(ctx, args).await?;
    let issues: Vec<_> = reading
        .report
        .issues
        .iter()
        .filter(|i| severity.is_none_or(|s| i.severity == s))
        .collect();
    Ok(json!({"analysis":reading.id,"cache_hit":reading.cache_hit,
        "issues":short_ids(ctx,json!(issues)), "counts":reading.report.counts()}))
}

async fn reference(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(1, &["--from", "--sample-rate", "--metrics"])?;
    let metrics: std::collections::BTreeSet<_> = args
        .get("--metrics")
        .unwrap_or("loudness,spectrum,dynamics,stereo")
        .split(',')
        .collect();
    ensure!(
        metrics
            .iter()
            .all(|m| matches!(*m, "loudness" | "spectrum" | "dynamics" | "stereo")),
        "use --metrics loudness,spectrum,dynamics,stereo"
    );
    let file = std::path::PathBuf::from(args.pos(0)?);
    let reference = tokio::task::spawn_blocking(move || mix::analyze_reference(&file, None, None))
        .await?
        .map_err(|e| error(20, e.to_string()))?;
    ensure!(!reference.is_silent(), error(20, "silent reference"));
    let reading = reading(ctx, args).await?;
    ensure!(
        !reading.report.master.is_silent(),
        error(20, "silent master")
    );
    let result = mix::reference_output(&reading.report.master, &reference);
    let c = result.comparison;
    let mut out = json!({"analysis":reading.id,"cache_hit":reading.cache_hit,"comparison":{}});
    for (name, signal) in [("mix", result.mix), ("reference", result.reference)] {
        let mut values = json!({});
        if metrics.contains("loudness") {
            values["lufs_integrated"] = json!(signal.lufs_integrated);
            values["true_peak_db"] = json!(signal.true_peak_db);
        }
        if metrics.contains("dynamics") {
            values["crest_factor_db"] = json!(signal.crest_factor_db);
        }
        if metrics.contains("stereo") {
            values["width_pct"] = json!(signal.width_pct);
        }
        out[name] = values;
    }
    if metrics.contains("loudness") {
        out["comparison"]["lufs_delta"] = json!(round(c.lufs_delta));
        out["comparison"]["true_peak_delta_db"] = json!(round(c.true_peak_delta_db));
    }
    if metrics.contains("dynamics") {
        out["comparison"]["crest_delta_db"] = json!(round(c.crest_delta_db));
    }
    if metrics.contains("stereo") {
        out["comparison"]["width_delta_pct"] = json!(round(c.width_delta_pct));
    }
    if metrics.contains("spectrum") {
        out["octave_hz"] = json!(OCTAVE_HZ);
        out["comparison"]["octave_delta_db"] = json!(
            c.octave_delta_db
                .iter()
                .copied()
                .map(round)
                .collect::<Vec<_>>()
        );
        out["comparison"]["moves"] = json!(c.moves);
    }
    if metrics.len() == 4 {
        out["comparison"]["findings"] = json!(c.findings);
    }
    Ok(out)
}

async fn compare(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(0, &["--before", "--after"])?;
    let before = args.get("--before").context("provide --before @rN")?;
    let after = args.get("--after").unwrap_or("current");
    let a = cache::historical(ctx, before)?;
    let (after, b) = if after == "current" {
        let reading = current(ctx, a.stamp.sample_rate, true).await?;
        (reading.id, reading.report)
    } else {
        (after.to_owned(), cache::historical(ctx, after)?)
    };
    ensure!(
        a.stamp.sample_rate == b.stamp.sample_rate,
        "compare reports at the same sample rate"
    );
    let (old, new) = (&a.master.stats, &b.master.stats);
    let side = |id: &str, r: &Report| {
        json!({"id":id, "rev":r.stamp.rev,
        "master":detail(&r.master), "counts":r.counts(), "duration_seconds":r.duration_seconds})
    };
    let text = format!(
        "{before}  {}\n{after}  {}\nissues {} -> {}  masking {} -> {}",
        display_levels(old),
        display_levels(new),
        a.issues.len(),
        b.issues.len(),
        a.masking.len(),
        b.masking.len()
    );
    Ok(
        json!({"before":side(before,&a),"after":side(&after,&b),"sample_rate":a.stamp.sample_rate,
        "delta":{
            "lufs_integrated":round(new.lufs_integrated - old.lufs_integrated),
            "true_peak_db":round(new.true_peak_db - old.true_peak_db),
            "rms_db":round(new.rms_db - old.rms_db),
            "crest_factor_db":round(new.crest_factor_db - old.crest_factor_db),
            "correlation":round(new.stereo_correlation - old.stereo_correlation),
            "clipped_samples":i128::from(new.clipped_samples) - i128::from(old.clipped_samples),
            "issues": b.issues.len() as i64 - a.issues.len() as i64,
            "masking": b.masking.len() as i64 - a.masking.len() as i64,
        }, "text":text}),
    )
}

pub async fn run(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let (group, rest) = args.split_first().context("missing command")?;
    if group == "master" {
        return master::run(ctx, &Args::parse(rest, &["--dry-run"])?).await;
    }
    let (action, rest) = rest.split_first().context("missing analysis action")?;
    let args = Args::parse(rest, &["--cache", "--compact", "--atomic"])?;
    match (group.as_str(), action.as_str()) {
        ("analyze", "mix") => analyze_mix(ctx, &args).await,
        ("analyze", "track") => track(ctx, &args).await,
        ("analyze", "masking") => masking(ctx, &args).await,
        ("analyze", "issues") => issues(ctx, &args).await,
        ("analyze", "reference") => reference(ctx, &args).await,
        ("analyze", "compare") => compare(ctx, &args).await,
        ("mix", "suggest") => plans::suggest(ctx, &args).await,
        ("mix", "apply") => plans::apply(ctx, &args).await,
        _ => bail!("unknown command {group} {action}"),
    }
}
