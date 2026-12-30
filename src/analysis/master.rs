//! Calibrate a final true-peak limiter on a scratch copy. The engine fader
//! runs *after* inserts, so its original gain must move in front of the limiter.
use anyhow::{Result, ensure};
use cadenza_analysis::LevelStats;
use cadenza_core::{DeviceId, ParamAddress, ParamTarget};
use cadenza_engine::RenderOptions;
use cadenza_model::{ChannelPatch, Command, Device, Project};
use serde_json::{Value, json};

use super::{
    Target, audible, check_master, current, display_levels, levels, preview, round, sample_rate,
};
use crate::{Context, args::Args, error, export};

const TRIM: &str = "Agent DAW master trim";
const PASSES: usize = 8;

// Keep ownership across save/open without claiming an unrelated Gain insert
// that happens to have the same display name. Each limiter has its own trim.
fn trim_id(limiter: DeviceId) -> DeviceId {
    DeviceId(super::cache::key(
        format!("agent-daw:master-trim:{limiter}").as_bytes(),
    ))
}

struct Chain<'a> {
    project: &'a Project,
    trim: Option<&'a Device>,
    limiter: Option<&'a Device>,
}

impl<'a> Chain<'a> {
    fn new(project: &'a Project) -> Result<Self> {
        check_master(project)?;
        let inserts = &project.master.inserts;
        let mut active = inserts
            .iter()
            .filter(|d| d.builtin_id() == Some("limiter") && !d.bypass);
        let limiter = active.next();
        ensure!(
            limiter.is_none() || (limiter == inserts.last() && active.next().is_none()),
            "place a single active built-in limiter last on the master, or bypass it first"
        );
        let trim = limiter.and_then(|l| project.device(None, trim_id(l.id)));
        if let Some(trim) = trim {
            ensure!(
                Some(trim) == inserts.iter().rev().nth(1)
                    && trim.builtin_id() == Some("gain")
                    && !trim.bypass,
                "restore the active master trim directly before its limiter, or remove the trim"
            );
        }
        for d in limiter.into_iter().chain(trim) {
            let automated = project.automation.iter().any(|lane| {
                matches!(
                    lane.address.target, ParamTarget::Device{device,..} if device == d.id
                )
            });
            ensure!(
                !automated && d.modulators.is_empty(),
                "master device '{}' uses automation or modulation",
                d.name
            );
        }
        Ok(Self {
            project,
            trim,
            limiter,
        })
    }

    fn gain(&self) -> f32 {
        self.project.master.volume_db
            + self
                .limiter
                .and_then(|d| d.params.get("input_gain"))
                .copied()
                .unwrap_or_default()
            + self
                .trim
                .and_then(|d| d.params.get("gain"))
                .copied()
                .unwrap_or_default()
    }

    fn command(&self, settings: &Settings) -> Command {
        let mut commands = Vec::new();
        if self.project.master.volume_db != 0.0 {
            commands.push(Command::SetChannel {
                track: None,
                patch: ChannelPatch {
                    volume_db: Some(0.0),
                    ..Default::default()
                },
            });
        }
        // Never repurpose the user's other utility inserts. A trim is only
        // needed for levels outside the limiter's 0..24 dB drive range.
        let mut limiter = self
            .limiter
            .cloned()
            .unwrap_or_else(|| Device::builtin("limiter", "Limiter"));
        if let Some(trim) = self.trim {
            set(&mut commands, trim, "gain", settings.trim);
        } else if settings.trim != 0.0 {
            let mut device = Device::builtin("gain", TRIM).with_param("gain", settings.trim);
            device.id = trim_id(limiter.id);
            commands.push(Command::InsertDevice {
                track: None,
                device,
                index: self.limiter.map(|_| self.project.master.inserts.len() - 1),
            });
        }
        let params = [
            ("input_gain", settings.drive),
            ("ceiling", settings.ceiling),
            ("oversample", 2.0),
        ];
        if let Some(limiter) = self.limiter {
            for (param, value) in params {
                set(&mut commands, limiter, param, value);
            }
        } else {
            for (param, value) in params {
                limiter = limiter.with_param(param, value);
            }
            commands.push(Command::InsertDevice {
                track: None,
                device: limiter,
                index: None,
            });
        }
        Command::Batch {
            label: "Master loudness and true peak".into(),
            commands,
        }
    }
}

#[test]
fn trim_is_owned_by_id_even_if_a_user_insert_has_the_same_name() {
    let mut p = Project::new("Custom master");
    let user = Device::builtin("gain", TRIM).with_param("gain", -4.0);
    let limiter = Device::builtin("limiter", "Limiter");
    p.master.inserts = vec![user.clone(), limiter.clone()];
    let chain = Chain::new(&p).unwrap();
    assert!(chain.trim.is_none());
    let cmd = chain.command(&Settings {
        trim: -3.0,
        drive: 0.0,
        ceiling: -1.0,
    });
    let mut doc = cadenza_model::Document::new(p);
    doc.execute(cmd).unwrap();
    let mut p = doc.project().clone();
    assert_eq!(p.master.inserts[0], user);
    assert_eq!(p.master.inserts[1].id, trim_id(limiter.id));
    p.master.inserts[1].name = "Edited name".into();
    assert_eq!(Chain::new(&p).unwrap().gain(), -3.0);
    p.master.inserts.swap(0, 1);
    assert!(Chain::new(&p).is_err());
}

fn set(commands: &mut Vec<Command>, device: &Device, name: &str, value: f32) {
    if device
        .params
        .get(name)
        .is_none_or(|v| (*v - value).abs() > 0.0001)
    {
        commands.push(Command::SetParam {
            address: ParamAddress::device(None, device.id, name),
            value,
        });
    }
}

struct Settings {
    trim: f32,
    drive: f32,
    ceiling: f32,
}

struct Candidate {
    command: Command,
    settings: Settings,
    stats: LevelStats,
    passes: usize,
}

fn calibrate(
    project: &Project,
    options: &RenderOptions,
    target: Target,
    before: LevelStats,
) -> Result<Candidate> {
    let chain = Chain::new(project)?;
    let gap = target.lufs - before.lufs_integrated;
    let mut gain = chain.gain() + if target.met(&before) { 0.0 } else { gap };
    let mut ceiling = target.true_peak_db;
    let mut previous: Option<(f32, f32)> = None;
    for pass in 1..=PASSES {
        gain = gain.clamp(-60.0, 48.0);
        let drive = gain.clamp(0.0, 24.0);
        let settings = Settings {
            trim: gain - drive,
            drive,
            ceiling,
        };
        let command = chain.command(&settings);
        let stats = preview(project, options, command.clone())?;
        if target.met(&stats) || pass == PASSES {
            return Ok(Candidate {
                command,
                settings,
                stats,
                passes: pass,
            });
        }
        if stats.true_peak_db > target.true_peak_db || stats.clipped_samples > 0 {
            ceiling =
                (ceiling - (stats.true_peak_db - target.true_peak_db).max(0.0) - 0.05).max(-24.0);
            previous = None;
        } else {
            // Limiting and loudness gating make this nonlinear. Estimate the
            // local slope, then bound the correction near a limiter plateau.
            let measured = stats.lufs_integrated;
            let slope = previous
                .filter(|(g, _)| (gain - g).abs() > 0.01)
                .map_or(1.0, |(g, l)| ((measured - l) / (gain - g)).clamp(0.25, 1.0));
            let next =
                (gain + ((target.lufs - measured) / slope).clamp(-8.0, 8.0)).clamp(-60.0, 48.0);
            if (next - gain).abs() < 0.0001 {
                return Ok(Candidate {
                    command,
                    settings,
                    stats,
                    passes: pass,
                });
            }
            previous = Some((gain, measured));
            gain = next;
        }
    }
    unreachable!()
}

pub(super) async fn run(ctx: &mut Context, args: &Args<'_>) -> Result<Value> {
    args.check(
        0,
        &["--target-lufs", "--true-peak", "--sample-rate", "--dry-run"],
    )?;
    let target = Target::parse(args)?;
    let rate = sample_rate(args)?;
    let dry = args.has("--dry-run");
    Chain::new(ctx.project())?;
    let input = current(ctx, rate, true).await?;
    if input.cache_hit {
        export::validate(ctx)?;
    }
    let before = input.report.master.stats;
    audible(&before)?;
    let p = ctx.project().clone();
    let options = export::options(ctx, rate);
    let Candidate {
        command,
        stats,
        settings,
        passes,
    } = tokio::task::spawn_blocking(move || calibrate(&p, &options, target, before)).await??;
    input.report.stamp.verify(ctx)?;
    let met = target.met(&stats);
    let text = format!(
        "{}{} -> {}  target={} LUFS  ceiling={} dBTP  {}",
        if dry { "preview  " } else { "" },
        display_levels(&before),
        display_levels(&stats),
        target.lufs,
        target.true_peak_db,
        if met {
            "within target"
        } else {
            "target missed"
        }
    );
    ensure!(dry || met, error(30, format!("{text}, no edits applied")));
    let changed = !matches!(&command,Command::Batch{commands,..} if commands.is_empty());
    if !dry && changed {
        ctx.session.document_mut().execute(command)?;
    }
    Ok(json!({
        "analysis":input.id, "before":levels(&before), "after":levels(&stats),
        "sample_rate":rate, "target_lufs":target.lufs, "true_peak_db":target.true_peak_db,
        "target_met":met, "passes":passes, "dry_run":dry, "applied":!dry && changed,
        "fader_db":0.0,"trim_db":round(settings.trim),
        "limiter":{"ceiling_db":round(settings.ceiling),"input_gain_db":round(settings.drive),"oversample":4},
        "text":text
    }))
}
