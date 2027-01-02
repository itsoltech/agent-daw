//! The SQLite commit publishes the project, references, history and reply together.
//! Each command starts with an isolated Document. No mutable Session survives rollback.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use cadenza_mcp::Session;
use cadenza_model::{Document, Project};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Context,
    args::{Args, Request},
    error,
    refs::Refs,
};

#[derive(Default, Serialize, Deserialize)]
struct Head {
    epoch: u64,
    rev: u64,
    path: Option<PathBuf>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    refs: Refs,
}

#[derive(Serialize, Deserialize)]
struct Step {
    rev: u64,
    label: String,
}

fn connect(home: &Path) -> Result<Connection> {
    std::fs::create_dir_all(home)?;
    let conn = Connection::open(home.join("studio.sqlite3"))?;
    conn.busy_timeout(Duration::from_secs(8))?;
    conn.execute_batch("PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS sessions(epoch INTEGER PRIMARY KEY, name TEXT NOT NULL, head TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS revisions(epoch INTEGER,rev INTEGER,project TEXT NOT NULL,PRIMARY KEY(epoch,rev));
        CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY, request TEXT NOT NULL, reply TEXT NOT NULL);")?;
    Ok(conn)
}

fn load_head(db: &Connection) -> Result<Head> {
    let s: Option<String> = db
        .query_row(
            "SELECT head FROM sessions ORDER BY epoch DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match s {
        Some(s) => serde_json::from_str(&s)?,
        None => Head::default(),
    })
}

fn load_project(db: &Connection, epoch: u64, rev: u64) -> Result<Project> {
    let s: String = db
        .query_row(
            "SELECT project FROM revisions WHERE epoch=? AND rev=?",
            params![i64::try_from(epoch)?, i64::try_from(rev)?],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| error(11, format!("revision {epoch}:{rev} does not exist")))?;
    let p: Project = serde_json::from_str(&s)?;
    p.validate()?;
    Ok(p)
}

fn restore(db: &Connection, head: &mut Head, ctx: &mut Context, redo: bool) -> Result<Value> {
    let (source, dest) = if redo {
        (&mut head.redo, &mut head.undo)
    } else {
        (&mut head.undo, &mut head.redo)
    };
    let step = source.pop().context(if redo {
        "nothing to redo"
    } else {
        "nothing to undo"
    })?;
    let project = load_project(db, head.epoch, step.rev)?;
    ctx.session.reset(Document::new(project), head.path.clone());
    let data = json!({"label":step.label,"restored":step.rev});
    dest.push(Step {
        rev: head.rev,
        label: step.label,
    });
    Ok(data)
}

fn sessions(db: &Connection) -> Result<Value> {
    let mut list=db.prepare("SELECT epoch,name,json_extract(head,'$.rev'),json_extract(head,'$.path') FROM sessions WHERE epoch>0 ORDER BY epoch DESC")?;
    let entries = list
        .query_map([], |r| {
            Ok(
                json!({"epoch":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,
        "rev":r.get::<_,i64>(2)?,"path":r.get::<_,Option<String>>(3)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"sessions":entries}))
}

fn session(home: &Path) -> Session {
    let mut s = Session::with_plugin_cache(home.join("cache/cadenza/plugins.json"));
    s.set_plugin_hosting(cadenza_engine::PluginHosting::sandboxed());
    s
}

fn receipt(db: &Connection, id: &str, key: &str) -> Result<Option<Value>> {
    let existing: Option<(String, String)> = db
        .query_row("SELECT request,reply FROM receipts WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    if let Some((request, reply)) = existing {
        if key != request {
            return Err(error(
                12,
                "request ID was already used with other arguments",
            ));
        }
        return Ok(Some(serde_json::from_str(&reply)?));
    }
    Ok(None)
}

pub async fn execute(home: &Path, r: &Request, position: &mut (u64, u64)) -> Result<Value> {
    let args = &r.args;
    let cmd = args.first().context("missing command")?.as_str();
    let sub = args.get(1).map_or("", String::as_str);
    let knowledge_lookup = cmd == "tool" && matches!(sub, "knowledge_search" | "knowledge_get");
    let device_lookup = cmd == "tool" && matches!(sub, "list_devices" | "get_device_info");
    let review = cmd == "tool" && sub == "review_production";
    let delivery = cmd == "tool" && matches!(sub, "analyze_album" | "preview_codec");
    let mut conn = connect(home)?;
    // Take the writer slot BEFORE reading a revision to edit. Pure queries can
    // still observe the last committed version while a render/record is running.
    let reader = r.id.is_none()
        && (matches!(cmd, "snapshot" | "diff" | "history" | "tools")
            || knowledge_lookup
            || device_lookup
            || review
            || (cmd == "humanize" && matches!(sub, "preview" | "compare" | "profiles"))
            || (cmd == "project" && sub == "list"));
    let tx = conn.transaction_with_behavior(if reader {
        TransactionBehavior::Deferred
    } else {
        TransactionBehavior::Immediate
    })?;
    let mut head = load_head(&tx)?;
    *position = (head.epoch, head.rev);
    let request_key = if let Some(id) = &r.id {
        // Relative media paths have different meanings in different directories.
        // Do not require a UTF-8 parent directory to replay a terminal request.
        let cwd = std::env::current_dir()?;
        let dir = match cwd.to_str() {
            Some(s) => json!(s),
            None => json!(cwd.as_os_str().as_encoded_bytes()),
        };
        let key = serde_json::to_string(&(args, r.epoch, r.rev, dir))?;
        if let Some(reply) = receipt(&tx, id, &key)? {
            return Ok(reply);
        }
        Some((id, key))
    } else {
        None
    };
    if r.epoch.is_some_and(|e| e != head.epoch) {
        return Err(error(11, format!("stale epoch, current={}", head.epoch)));
    }
    if r.rev.is_some_and(|rev| rev != head.rev) {
        return Err(error(
            12,
            format!("revision conflict, current={}", head.rev),
        ));
    }
    let fresh = cmd == "project" && matches!(sub, "new" | "open" | "restore");
    let available_without_project = matches!(cmd, "devices" | "tools")
        || knowledge_lookup
        || device_lookup
        || delivery
        || (cmd == "plugin" && matches!(sub, "scan" | "list"))
        || (cmd == "project" && sub == "list")
        || (cmd == "humanize" && sub == "profiles");
    if head.epoch == 0 && !fresh && !available_without_project {
        return Err(error(
            10,
            "no project. Use project new NAME or project open FILE.cdz",
        ));
    }
    let was_head = serde_json::to_string(&head)?;
    let mut session = session(home);
    if fresh {
        // A catalog can be browsed before the very first project is created.
        // Its @d references belong to that incoming project.
        let refs = if head.epoch == 0 {
            head.refs
        } else {
            Refs::default()
        };
        head = Head {
            epoch: head.epoch + 1,
            refs,
            ..Head::default()
        };
    } else if head.epoch != 0 {
        session.reset(
            Document::new(load_project(&tx, head.epoch, head.rev)?),
            head.path.clone(),
        );
    }
    let mut ctx = Context {
        session,
        home: home.to_owned(),
        refs: std::mem::take(&mut head.refs),
        epoch: head.epoch,
        rev: head.rev,
    };
    ctx.refresh();
    let old_key = ctx.session.change_key();
    if reader && (review || (cmd == "humanize" && sub == "compare")) {
        // Keep the isolated snapshot's epoch and revision. Let other clients
        // commit while the offline render is running.
        tx.commit()?;
        let data = crate::dispatch(&mut ctx, args).await?;
        return Ok(json!({
            "ok":true, "epoch":head.epoch, "rev":head.rev, "changed":false, "data":data
        }));
    }
    let data = match (cmd, sub) {
        ("project", "list") => {
            ensure!(args.len() == 2, "usage: project list");
            sessions(&tx)?
        }
        ("project", "restore") => {
            let a = Args::parse(&args[2..], &[])?;
            a.check(1, &["--at-rev"])?;
            let epoch = a.pos(0)?.parse::<u64>()?;
            let archived: String = tx
                .query_row(
                    "SELECT head FROM sessions WHERE epoch=?",
                    [i64::try_from(epoch)?],
                    |row| row.get(0),
                )
                .optional()?
                .context("session not found")?;
            let prior: Head = serde_json::from_str(&archived)?;
            let rev = a
                .get("--at-rev")
                .map(str::parse)
                .transpose()?
                .unwrap_or(prior.rev);
            let project = load_project(&tx, epoch, rev)?;
            ctx.refs = prior.refs;
            ctx.session.reset(Document::new(project), None);
            json!({"name":ctx.project().name,"from_epoch":epoch,"from_rev":rev})
        }
        ("undo" | "redo", _) => {
            ensure!(args.len() == 1, "unexpected undo/redo argument");
            restore(&tx, &mut head, &mut ctx, cmd == "redo")?
        }
        ("history", _) => {
            ensure!(args.len() == 1, "unexpected history argument");
            json!({"undo":head.undo,"redo":head.redo.iter().rev().collect::<Vec<_>>()})
        }
        ("diff", _) => {
            let a = Args::parse(&args[1..], &[])?;
            a.check(0, &["--since"])?;
            let since = a
                .get("--since")
                .context("diff requires --since REV")?
                .parse()?;
            let before = load_project(&tx, head.epoch, since)?;
            crate::refs::diff(&ctx.refs, &before, ctx.project())
        }
        ("apply", _) => crate::apply(&mut ctx, args).await?,
        _ => crate::dispatch(&mut ctx, args).await?,
    };
    let changed = fresh || ctx.session.change_key() != old_key;
    if changed {
        ctx.project().validate()?;
        if !fresh {
            if !matches!(cmd, "undo" | "redo") {
                let label = if cmd == "apply" {
                    "atomic edit".to_string()
                } else {
                    shell_words::join(args.iter().take(5))
                        .chars()
                        .take(120)
                        .collect()
                };
                head.undo.push(Step {
                    rev: head.rev,
                    label,
                });
                head.redo.clear();
            }
            head.rev += 1;
        }
        ctx.refresh();
        tx.execute(
            "INSERT INTO revisions VALUES(?,?,?)",
            params![
                i64::try_from(head.epoch)?,
                i64::try_from(head.rev)?,
                serde_json::to_string(ctx.project())?
            ],
        )?;
    }
    head.path = ctx.session.path().map(Path::to_owned);
    head.refs = std::mem::take(&mut ctx.refs);
    let metadata = serde_json::to_string(&head)?;
    if !reader && metadata != was_head && (head.epoch > 0 || (cmd == "plugin" && sub == "list")) {
        tx.execute("INSERT INTO sessions VALUES(?,?,?) ON CONFLICT(epoch) DO UPDATE SET head=excluded.head,name=excluded.name",
            params![i64::try_from(head.epoch)?,ctx.project().name,metadata])?;
    }
    let mut reply =
        json!({"ok":true,"epoch":head.epoch,"rev":head.rev,"changed":changed,"data":data});
    if changed && !fresh {
        reply["undo"] = json!(format!("@u{}", head.rev))
    }
    if let Some((id, key)) = request_key {
        tx.execute(
            "INSERT INTO receipts VALUES(?,?,?)",
            params![id, key, serde_json::to_string(&reply)?],
        )?;
    }
    tx.commit()
        .map_err(|e| error(41, format!("could not confirm commit: {e}")))?;
    Ok(reply)
}

#[cfg(feature = "desktop")]
pub fn desktop_copy(home: &Path) -> Result<Option<(PathBuf, u64, u64)>> {
    let conn = connect(home)?;
    let h = load_head(&conn)?;
    if h.epoch == 0 {
        return Ok(None);
    }
    let project = load_project(&conn, h.epoch, h.rev)?;
    let path = home
        .join("edits")
        .join(uuid::Uuid::new_v4().to_string())
        .join("Studio.cdz");
    project.save_json(&path)?;
    Ok(Some((path, h.epoch, h.rev)))
}
