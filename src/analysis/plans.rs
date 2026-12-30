//! Gain matching is deliberately linear. Masking cuts require an explicit limit.
use std::collections::BTreeSet;

use anyhow::{Result, ensure};
use cadenza_analysis::{
    LevelStats,
    issues::IssueKind,
    moves::{EqKind, MixMove},
};
use cadenza_mcp::tools::mix;
use cadenza_model::{Command, Project};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Report, Stamp, Target, audible, cache, check_master, levels, preview, reading, round, short_ids,
};
use crate::{Context, args::Args, error, export};

#[derive(Serialize, Deserialize)]
struct Plan {
    stamp: Stamp,
    analysis: String,
    target: Target,
    moves: Vec<MixMove>,
    measured: Option<LevelStats>,
}

// Plug-ins may have random oscillator phases or state that only exists in
// the process. A gain prediction cannot detect those differences by itself.
fn verify_preview(
    stats: &LevelStats,
    target: Target,
    expected_peak: f32,
    previous_lufs: Option<f32>,
) -> Result<()> {
    let variable = (stats.true_peak_db - expected_peak).abs() > 0.1
        || previous_lufs.is_some_and(|last| (stats.lufs_integrated - last).abs() > 0.2);
    ensure!(
        !variable && stats.clipped_samples == 0 && stats.true_peak_db <= target.true_peak_db,
        error(
            30,
            format!(
                "unsafe or inconsistent plug-in preview ({:.2} dBTP, expected {:.2}, {} clipped samples). No edits applied. Enable oscillator retrigger, freeze the variable source, or use master --dry-run to preview limiting.",
                stats.true_peak_db, expected_peak, stats.clipped_samples
            )
        )
    );
    Ok(())
}

#[test]
fn variable_plugin_or_unsafe_peak_invalidates_pure_gain_prediction() {
    let target = Target {
        lufs: -14.0,
        true_peak_db: -1.0,
    };
    let mut stats = cadenza_analysis::Analyzer::new(48000).finish();
    stats.true_peak_db = -1.02;
    stats.lufs_integrated = -14.64;
    assert!(verify_preview(&stats, target, -1.02, None).is_ok());
    assert!(verify_preview(&stats, target, -1.02, Some(-14.0)).is_err());
    assert!(verify_preview(&stats, target, -4.0, None).is_err());
    stats.true_peak_db = -0.99;
    assert!(verify_preview(&stats, target, -1.02, None).is_err());
    stats.true_peak_db = 2.89;
    stats.clipped_samples = 191;
    assert!(verify_preview(&stats, target, -1.02, None).is_err());
}

async fn measure(ctx: &mut Context, rate: u32, command: Command) -> Result<LevelStats> {
    let options = export::options(ctx, rate);
    let p = ctx.project().clone();
    tokio::task::spawn_blocking(move || preview(&p, &options, command)).await?
}

fn masking_cuts(project: &Project, report: &Report, limit: f32) -> Vec<MixMove> {
    let mut tracks = BTreeSet::new();
    let mut moves = Vec::new();
    if limit <= 0.0 {
        return moves;
    }
    for issue in report
        .issues
        .iter()
        .filter(|i| i.kind == IssueKind::Masking)
    {
        for correction in &issue.moves {
            if let MixMove::Eq {
                track_id: Some(id),
                kind: EqKind::Bell,
                freq_hz,
                gain_db,
                q,
            } = *correction
                && gain_db < 0.0
                && let Some(track) = project.track(id)
                && track.freeze.is_none()
                && !track
                    .channel
                    .inserts
                    .iter()
                    .any(|d| d.builtin_id() == Some("eq"))
                && tracks.insert(id)
            {
                moves.push(MixMove::Eq {
                    track_id: Some(id),
                    kind: EqKind::Bell,
                    freq_hz,
                    gain_db: gain_db.max(-limit),
                    q,
                });
            }
        }
    }
    moves
}

pub(super) async fn suggest(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(
        0,
        &[
            "--from",
            "--target-lufs",
            "--true-peak",
            "--max-eq-change",
            "--sample-rate",
        ],
    )?;
    let target = Target::parse(args)?;
    let limit: f32 = args.get("--max-eq-change").unwrap_or("0").parse()?;
    ensure!(
        (0.0..=6.0).contains(&limit),
        "--max-eq-change must be 0..6 dB"
    );
    check_master(ctx.project())?;
    let input = reading(ctx, args).await?;
    let r = input.report;
    audible(&r.master.stats)?;
    let mut moves = masking_cuts(ctx.project(), &r, limit);
    let plugins = cadenza_mcp::session::uses_plugins(ctx.project());
    if input.cache_hit && (plugins || !moves.is_empty()) {
        export::validate(ctx)?;
    }
    // EQ can change both integrated loudness and peak. Measure it before sizing the fader.
    let stats = if moves.is_empty() {
        r.master.stats
    } else {
        let cmd = mix::mix_pass_command(ctx.project(), &moves, "Preview masking cuts")?;
        measure(ctx, r.stamp.sample_rate, cmd).await?
    };
    let old = ctx.project().master.volume_db;
    let wanted = target.lufs - stats.lufs_integrated;
    let headroom = target.true_peak_db - stats.true_peak_db - 0.02;
    let gain = (old + wanted.min(headroom)).clamp(-96.0, 12.0);
    let delta = gain - old;
    ensure!(
        stats.true_peak_db + delta <= target.true_peak_db,
        "master fader cannot meet the true-peak ceiling"
    );
    if delta.abs() > 0.0001 {
        moves.push(MixMove::Gain {
            track_id: None,
            delta_db: None,
            db: Some(gain),
        });
    }
    let measured = if plugins {
        let command = mix::mix_pass_command(ctx.project(), &moves, "Preview mix")?;
        let measured = measure(ctx, r.stamp.sample_rate, command).await?;
        verify_preview(&measured, target, stats.true_peak_db + delta, None)?;
        Some(measured)
    } else {
        None
    };
    let recommendation = if wanted - delta > 0.2 {
        "Gain limited by headroom or fader range. Preview master --dry-run for limiting."
    } else {
        "Check the result with analyze compare after applying."
    };
    let names = |id: Option<cadenza_core::TrackId>| {
        id.map_or_else(|| "master".to_owned(), |id| ctx.refs.id(id))
    };
    let changes = moves
        .iter()
        .map(|m| m.describe(&names))
        .collect::<Vec<_>>()
        .join(", ");
    let plan = Plan {
        stamp: r.stamp,
        analysis: input.id,
        target,
        moves,
        measured,
    };
    plan.stamp.verify(ctx)?;
    let id = cache::save(ctx, "plan", &plan)?;
    let changes = if changes.is_empty() {
        "no changes"
    } else {
        &changes
    };
    Ok(json!({
        "id":id, "analysis":plan.analysis, "cache_hit":input.cache_hit,
        "source_rev":plan.stamp.rev, "target_lufs":target.lufs, "true_peak_db":target.true_peak_db,
        "moves":short_ids(ctx,json!(plan.moves)), "recommendation":recommendation,
        "preview": measured.as_ref().map(levels),
        "estimated":{"lufs_integrated":round(stats.lufs_integrated+delta),
            "true_peak_db":round(stats.true_peak_db+delta)},
        "text":format!("{id} from {}  {changes}\n{recommendation}",plan.analysis)
    }))
}

pub(super) async fn apply(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(1, &["--atomic"])?;
    let id = args.pos(0)?;
    let plan: Plan = cache::load(ctx, "plan", id)?;
    plan.stamp.verify(ctx)?;
    let mut measured = None;
    if !plan.moves.is_empty() {
        export::validate(ctx)?;
        let command = mix::mix_pass_command(ctx.project(), &plan.moves, &format!("Mix {id}"))?;
        if cadenza_mcp::session::uses_plugins(ctx.project()) {
            let previous = plan
                .measured
                .ok_or_else(|| cache::stale("no plug-in preview"))?;
            let stats = measure(ctx, plan.stamp.sample_rate, command.clone()).await?;
            verify_preview(
                &stats,
                plan.target,
                previous.true_peak_db,
                Some(previous.lufs_integrated),
            )?;
            measured = Some(levels(&stats));
        }
        plan.stamp.verify(ctx)?;
        ctx.session.document_mut().execute(command)?;
    }
    let applied: Vec<_> = plan
        .moves
        .iter()
        .map(|m| m.describe(&|id| id.map_or_else(|| "master".to_owned(), |id| ctx.refs.id(id))))
        .collect();
    Ok(
        json!({"id":id,"analysis":plan.analysis,"applied":applied,"preview":measured,
        "text":format!("{id}  {} moves",applied.len())}),
    )
}
