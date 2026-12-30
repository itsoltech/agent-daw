//! Localization requires the continuous output signal. Rendering each bar
//! separately would lose ringing tails, held notes and compressor envelopes.
use anyhow::{Context as _, Result, ensure};
use cadenza_analysis::{
    detail::DetailAnalyzer,
    issues::{IssueKind, MasterInput, Severity, find_issues},
    targets::MixTargets,
};
use cadenza_engine::RenderOptions;
use cadenza_model::Project;
use serde_json::{Value, json};

use super::{Stamp, levels};
use crate::{Context, error, export};

fn inspect(
    project: &Project,
    opts: &RenderOptions,
    targets: &MixTargets,
    severity: Option<Severity>,
) -> Result<Value> {
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("master.wav");
    let report = cadenza_engine::render_to_wav(project, opts, &file)
        .map_err(|e| error(30, format!("bar analysis failed: {e}")))?;
    export::check_report(&report)?;
    let mut wav = hound::WavReader::open(file)?;
    let frames = u64::from(wav.duration());
    ensure!(frames > 0, error(20, "nothing to analyze"));
    let mut audio = wav.samples::<f32>();
    let mut read = || {
        audio
            .next()
            .transpose()
            .context("invalid master render")?
            .context("short master render")
    };
    let meter = project.meter();
    let rate = f64::from(opts.sample_rate);
    let mut issues = Vec::new();
    let (mut left, mut right) = ([0.0; 4096], [0.0; 4096]);
    let mut frame = 0;
    let mut bar = 0;
    while frame < frames {
        bar += 1;
        let start = frame;
        let end = project
            .tempo
            .tick_to_sample(meter.bar_start(bar), rate)
            .min(frames);
        ensure!(end > start, "empty bar {bar}");
        let mut analyzer = DetailAnalyzer::new(opts.sample_rate);
        while frame < end {
            let n = (end - frame).min(4096) as usize;
            for i in 0..n {
                left[i] = read()?;
                right[i] = read()?;
            }
            analyzer.push(&left[..n], &right[..n]);
            frame += n as u64;
        }
        let detail = analyzer.finish();
        let master = MasterInput {
            detail: &detail,
            limiter: None,
        };
        for issue in find_issues(&master, &[], targets, &[], &[]) {
            // The song-wide LUFS target does not apply to a single bar.
            if issue.kind == IssueKind::Loudness || severity.is_some_and(|s| s != issue.severity) {
                continue;
            }
            issues.push(json!({"bar":bar,"start_seconds":start as f64/rate,
                "end_seconds":end as f64/rate, "kind":issue.kind,"severity":issue.severity,
                "message":issue.message, "master":levels(&detail.stats)}));
        }
    }
    Ok(
        json!({"resolution":"bar","sample_rate":opts.sample_rate,"bars":bar,
        "master":levels(&report.master),"issues":issues}),
    )
}

pub(super) async fn run(ctx: &mut Context, rate: u32, severity: Option<Severity>) -> Result<Value> {
    export::validate(ctx)?;
    let stamp = Stamp::current(ctx, rate)?;
    let options = export::options(ctx, rate);
    let p = ctx.project().clone();
    let targets =
        cadenza_mcp::tools::mix::resolve_targets(&p, &ctx.session.library(), &Default::default());
    let result =
        tokio::task::spawn_blocking(move || inspect(&p, &options, &targets, severity)).await??;
    stamp.verify(ctx)?;
    Ok(result)
}
