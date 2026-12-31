use crate::{Context, args::Args, error};
use anyhow::{Context as _, Result, bail, ensure};
use cadenza_core::{Tick, TimeSignature};
use cadenza_mcp::tools::{arrange, portable, presets, project};
use cadenza_model::Command;
use serde_json::{Value, json};
use std::path::PathBuf;

fn meter(value: &str) -> Result<TimeSignature> {
    let (n, d) = value.split_once('/').context("expected meter N/D")?;
    Ok(TimeSignature {
        numerator: n.parse()?,
        denominator: d.parse()?,
    })
}

fn beat(a: &Args) -> Result<f64> {
    let n = a.get("--at").unwrap_or("0").parse()?;
    ensure!((0.0..=1.0e12).contains(&n), "expected a nonnegative beat");
    Ok(n)
}

pub fn run(ctx: &mut Context, argv: &[String]) -> Result<Value> {
    let [group, sub, rest @ ..] = argv else {
        bail!("missing project or marker operation")
    };
    let a = Args::parse(
        rest,
        &[
            "--dry-run",
            "--factory",
            "--force",
            "--preserve-plugin-state",
        ],
    )?;
    if group == "marker" {
        match sub.as_str() {
            "list" => {
                a.check(0, &[])?;
                return Ok(json!(
                    ctx.project()
                        .markers
                        .iter()
                        .map(|m| json!({"name":m.name,"beat":m.tick.beats()}))
                        .collect::<Vec<_>>()
                ));
            }
            "add" => {
                a.check(1, &["--at"])?;
                arrange::add_marker(
                    &mut ctx.session,
                    arrange::AddMarkerArgs {
                        beat: beat(&a)?,
                        name: a.pos(0)?.into(),
                    },
                )?
            }
            "remove" => {
                a.check(0, &["--at"])?;
                ensure!(a.has("--at"), "use --at BEAT");
                arrange::remove_marker(
                    &mut ctx.session,
                    arrange::RemoveMarkerArgs { beat: beat(&a)? },
                )?
            }
            _ => bail!("expected marker add|list|remove"),
        }
        return Ok(json!({"at":beat(&a)?}));
    }
    match sub.as_str() {
        "new" => {
            a.check(1, &["--tempo", "--meter"])?;
            let name = a.pos(0)?.trim();
            ensure!(!name.is_empty(), "empty project name");
            project::new_project(
                &mut ctx.session,
                project::NewProjectArgs {
                    name: name.into(),
                    bpm: a.get("--tempo").map(str::parse).transpose()?,
                    time_signature: a.get("--meter").map(meter).transpose()?,
                },
            )?;
        }
        "open" | "replace" => {
            a.check(1, &[])?;
            let path = cadenza_core::paths::real_path(a.pos(0)?).context("cannot open project")?;
            let (document, missing) = portable::open_document(&path)?;
            if sub == "replace" {
                if document.project() != ctx.project() {
                    ctx.session
                        .reset(document, ctx.session.path().map(PathBuf::from));
                }
            } else {
                ctx.session.reset(document, Some(path));
            }
            return Ok(
                json!({"project":"@p1","name":ctx.project().name,"path":ctx.session.path(),
                "missing":missing.iter().map(|r|&r.path).collect::<Vec<_>>()}),
            );
        }
        "save" => {
            a.check(1, &["--force", "--preserve-plugin-state"])?;
            let path = match a.optional(0) {
                Some(path) => std::path::absolute(path)?,
                None => ctx
                    .session
                    .path()
                    .context("project save PATH.cdz")?
                    .to_owned(),
            };
            ensure!(
                a.has("--force")
                    || !path.try_exists()?
                    || ctx.session.path() == Some(path.as_path()),
                "destination exists. To replace it and keep a .bak use --force"
            );
            let mut warnings = vec![];
            if !a.has("--preserve-plugin-state")
                && cadenza_mcp::session::uses_plugins(ctx.project())
            {
                let captured = presets::capture_all(&mut ctx.session)?;
                for w in captured.warnings {
                    if w.contains("does not save state") {
                        warnings.push(w)
                    } else {
                        return Err(error(22, w));
                    }
                }
            }
            ctx.project().save_json(&path)?;
            ctx.session.set_path(path.clone());
            ctx.session.mark_clean();
            return Ok(json!({"path":path,"warnings":warnings}));
        }
        "tempo" => {
            a.check(1, &["--at"])?;
            let tick = Tick::from_beats(beat(&a)?);
            let cmd = if a.pos(0)? == "remove" {
                Command::RemoveTempoPoint { tick }
            } else {
                Command::SetTempo {
                    tick,
                    bpm: a.pos(0)?.parse()?,
                }
            };
            ctx.session.document_mut().execute(cmd)?;
            return Ok(json!(ctx.project().tempo.points()));
        }
        "meter" => {
            a.check(1, &["--bar"])?;
            let at_bar = a.get("--bar").map(str::parse).transpose()?;
            if a.pos(0)? == "remove" {
                arrange::remove_time_signature(
                    &mut ctx.session,
                    arrange::RemoveTimeSignatureArgs {
                        bar: at_bar.context("--bar required")?,
                    },
                )?;
            } else {
                arrange::set_time_signature(
                    &mut ctx.session,
                    arrange::SetTimeSignatureArgs {
                        time_signature: meter(a.pos(0)?)?,
                        at_bar,
                    },
                )?;
            }
            return Ok(
                json!({"initial":ctx.project().time_signature,"changes":ctx.project().time_signature_changes}),
            );
        }
        "collect" => {
            a.check(0, &["--factory", "--dry-run"])?;
            return Ok(json!(portable::collect_files(
                &mut ctx.session,
                portable::CollectFilesArgs {
                    include_factory: Some(a.has("--factory")),
                    dry_run: Some(a.has("--dry-run"))
                }
            )?));
        }
        "missing" => {
            a.check(0, &[])?;
            return Ok(json!(portable::list_missing_files(&ctx.session)));
        }
        "relink" => {
            a.check(1, &["--dry-run"])?;
            return Ok(json!(portable::relink_files(
                &mut ctx.session,
                portable::RelinkFilesArgs {
                    search_folder: cadenza_core::paths::real_path(a.pos(0)?)?
                        .display()
                        .to_string(),
                    dry_run: Some(a.has("--dry-run"))
                }
            )?));
        }
        _ => bail!("unknown project command {sub}"),
    }
    let p = ctx.project();
    Ok(
        json!({"project":"@p1","name":p.name,"tempo":p.tempo.bpm_at(Tick::ZERO),
        "meter":format!("{}/{}",p.time_signature.numerator,p.time_signature.denominator)}),
    )
}
