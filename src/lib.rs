mod advanced;
mod analysis;
mod args;
mod edit;
mod export;
mod humanize;
mod knowledge;
mod live;
mod mcp;
mod mixer;
mod project;
mod refs;
mod store;
mod update;
mod vocal;

use anyhow::{Context as _, Result, bail, ensure};
use args::{Args, Request};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

pub const HELP: &str = include_str!("help.txt");

pub struct Context {
    pub session: cadenza_mcp::Session,
    pub refs: refs::Refs,
    pub home: PathBuf,
    pub epoch: u64,
    pub rev: u64,
}
impl Context {
    pub fn project(&self) -> &cadenza_model::Project {
        self.session.document().project()
    }
    pub fn refresh(&mut self) {
        self.refs.refresh(self.session.document().project())
    }
}

#[derive(Debug)]
struct Failure(u8, String);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Failure {}
pub fn error(code: u8, message: impl Into<String>) -> anyhow::Error {
    Failure(code, message.into()).into()
}

fn failure(e: anyhow::Error, (epoch, rev): (u64, u64)) -> Value {
    let code = if let Some(f) = e.downcast_ref::<Failure>() {
        f.0
    } else if let Some(sql) = e.downcast_ref::<rusqlite::Error>() {
        if matches!(
            sql.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ) {
            40
        } else {
            41
        }
    } else {
        2
    };
    let mut reply =
        json!({"ok":false,"epoch":epoch,"rev":rev,"code":code,"error":format!("{e:#}")});
    if code != 41 {
        reply["changed"] = json!(false)
    }
    reply
}

async fn dispatch(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let cmd = args.first().context("missing command")?.as_str();
    let sub = args.get(1).map_or("", String::as_str);
    match (cmd, sub) {
        ("project", "validate") | ("render", _) | ("export", "stems") => {
            export::run(ctx, args).await
        }
        ("project" | "marker", _) => project::run(ctx, args),
        ("humanize", _) => humanize::run(ctx, args).await,
        ("snapshot", _) => refs::run(ctx, args).await,
        ("inspect", id)
            if !["@i", "@f", "@d", "builtin:", "clap:", "vst3:"]
                .iter()
                .any(|p| id.starts_with(p)) =>
        {
            refs::run(ctx, args).await
        }
        ("midi" | "clip" | "compose" | "audio", _) | ("export", "midi") => {
            edit::run(ctx, args).await
        }
        ("mix", "suggest" | "apply") | ("analyze" | "master", _) => analysis::run(ctx, args).await,
        ("vocal", "tune") | ("track" | "mix" | "fx" | "automation" | "plugin" | "inspect", _) => {
            mixer::run(ctx, args).await
        }
        ("vocal", _) => vocal::run(ctx, args).await,
        ("devices" | "play" | "record", _) => live::run(ctx, args).await,
        ("tool" | "tools", _) => advanced::run(ctx, args).await,
        _ => bail!("unknown command {cmd} {sub}. See agent-daw help"),
    }
}

async fn apply(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let a = Args::parse(&args[1..], &["--atomic"])?;
    a.check(0, &["--atomic", "--op"])?;
    let operations = a.all("--op");
    ensure!(
        a.has("--atomic") && !operations.is_empty(),
        "apply --atomic --op 'COMMAND' [--op ...]"
    );
    let mut results = Vec::with_capacity(operations.len());
    for (i, op) in operations.into_iter().enumerate() {
        let result = async {
            let mut words = shell_words::split(op)?;
            let cmd = words.first().context("empty operation")?.as_str();
            let sub = words.get(1).map_or("", String::as_str);
            // Never run external writers, saved mix analysis or session replacement
            // inside an atomic edit. Undo can only reverse document mutations.
            match (cmd, sub) {
                ("gain" | "pan" | "send" | "mute" | "solo" | "route", _) => {
                    words.insert(0, "mix".into())
                }
                ("mix", "suggest" | "apply")
                | ("midi", "export")
                | ("tool", "print_mix" | "preview_codec" | "analyze_album" | "save_preset") => {
                    bail!("operation cannot be batched")
                }
                (
                    "track" | "mix" | "fx" | "automation" | "clip" | "midi" | "compose" | "marker"
                    | "tool",
                    _,
                )
                | ("project", "tempo" | "meter")
                | ("vocal", _)
                | ("humanize", "apply")
                | ("audio", "import" | "info") => {}
                _ => bail!("{cmd} {sub} cannot be batched"),
            }
            dispatch(ctx, &words).await
        }
        .await
        .with_context(|| format!("op={}", i + 1))?;
        ctx.refresh();
        results.push(result)
    }
    Ok(json!({"text":format!("{} operations",results.len()),"results":results}))
}

async fn request(home: &Path, r: Request) -> Value {
    let mut position = (0, 0);
    if matches!(
        r.args.first().map(String::as_str),
        Some("help" | "--help" | "-h") | None
    ) {
        return json!({"ok":true,"data":{"text":HELP}});
    }
    store::execute(home, &r, &mut position)
        .await
        .unwrap_or_else(|e| failure(e, position))
}

fn show(reply: Value, json: bool) -> ExitCode {
    let code = reply.get("code").and_then(Value::as_u64).unwrap_or(0) as u8;
    if json {
        println!("{reply}")
    } else if code != 0 {
        eprintln!(
            "ERR {code} {} (epoch={} rev={})",
            reply["error"].as_str().unwrap_or("unknown"),
            reply["epoch"],
            reply["rev"]
        )
    } else {
        let data = &reply["data"];
        let text = data["text"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| data.to_string());
        if reply["changed"] == true {
            let undo = reply["undo"]
                .as_str()
                .map(|s| format!(" undo={s}"))
                .unwrap_or_default();
            println!("OK rev={} {text}{undo}", reply["rev"]);
        } else {
            println!("{text}")
        }
    }
    code.into()
}

fn default_home() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("AGENT_DAW_HOME").filter(|p| !p.is_empty()) {
        return Ok(path.into());
    }
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(dir).join("agent-daw"));
    }
    let home = cadenza_core::paths::home_dir();
    let legacy = home.as_ref().map(|d| d.join(".local/state/agent-daw"));
    if let Some(dir) = &legacy
        && dir.join("studio.sqlite3").is_file()
    {
        return Ok(dir.clone());
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|d| d.join("AppData/Local")))
            .map(|dir| dir.join("agent-daw"))
            .context("set AGENT_DAW_HOME or LOCALAPPDATA");
    }
    if cfg!(target_os = "macos") {
        return Ok(home
            .context("set AGENT_DAW_HOME")?
            .join("Library/Application Support/agent-daw"));
    }
    legacy.context("set AGENT_DAW_HOME")
}

/// Cadenza invokes the scanner with exactly PLUGIN --output RESULT. The same
/// executable doubles as the scanner and the separate sandbox process.
fn scan_child(plugin: &Path, path: &Path) -> Result<ExitCode> {
    use cadenza_plugin_host::{PluginFormat, clap, discovery::plugin_format, vst3};
    let devices = match plugin_format(plugin).context("unknown plugin format")? {
        PluginFormat::Clap => clap::scan_file(plugin)?,
        PluginFormat::Vst3 => vst3::scan_file(plugin)?,
    };
    let mut out = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    serde_json::to_writer(&mut out, &devices)?;
    std::process::exit(0)
}

#[cfg(feature = "desktop")]
fn desktop(home: &Path, r: &Request, launcher: bool) -> Result<ExitCode> {
    ensure!(r.args.len() <= 2, "gui [PATH.cdz]");
    if let Some(path) = r.args.get(1) {
        cadenza_app::run(Some(cadenza_core::paths::real_path(path)?))?;
        return Ok(ExitCode::SUCCESS);
    }
    let Some((path, epoch, rev)) = store::desktop_copy(home)? else {
        cadenza_app::run(None)?;
        return Ok(ExitCode::SUCCESS);
    };
    let original = std::fs::read(&path)?;
    eprintln!(
        "Desktop working copy: {}. Save here before closing to merge into the session.",
        path.display()
    );
    let folder = home.join("edits").join(format!("studio-epoch-{epoch}"));
    std::fs::create_dir_all(&folder)?;
    let update =
        cadenza_app::run_deferred_for_session(Some(path.clone()), Some(folder.join("Studio.cdz")))?;
    if std::fs::read(&path)? == original {
        if let Some(update) = update {
            update.apply(Some(&path))?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let reply = merge_desktop(home, &path, epoch, rev)?;
    if reply["ok"] == true
        && let Some(update) = update
    {
        update.apply(Some(&path))?;
    }
    if launcher && let Some(message) = reply["error"].as_str() {
        cadenza_app::show_launch_error(message);
    }
    Ok(show(reply, r.json))
}

#[cfg(feature = "desktop")]
fn merge_desktop(home: &Path, path: &Path, epoch: u64, rev: u64) -> Result<Value> {
    let merge = Request {
        args: vec![
            "project".into(),
            "replace".into(),
            path.display().to_string(),
        ],
        epoch: Some(epoch),
        rev: Some(rev),
        ..Default::default()
    };
    let mut reply = runtime()?.block_on(request(home, merge));
    if let Some(message) = reply["error"].as_str() {
        reply["error"] = json!(format!(
            "{message}\nOpen the saved working copy to recover your edits.\n{}",
            path.display()
        ));
        reply["working_copy"] = json!(path);
    }
    Ok(reply)
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

fn run(mut r: Request, _launcher: bool) -> Result<ExitCode> {
    if let Some(mut reply) = knowledge::command(&r.args) {
        if !r.json && reply["ok"] == true {
            reply["data"]["text"] = knowledge::text(&reply["data"]).into();
        }
        return Ok(show(reply, r.json));
    }
    // Updates never open a session and are unavailable to MCP and atomic edits.
    if r.args.first().is_some_and(|s| s == "update") {
        let data = update::run(&r.args[1..])?;
        return Ok(show(json!({"ok":true,"data":data}), r.json));
    }
    let home = std::path::absolute(match r.home.take() {
        Some(p) => p,
        None => default_home()?,
    })?;
    let exe = std::env::current_exe()?;
    // SAFETY: this is single-threaded startup, before any runtime or plugin is started.
    unsafe {
        std::env::set_var(cadenza_plugin_host::SCANNER_ENV, &exe);
        std::env::set_var(cadenza_plugin_host::SANDBOX_ENV, &exe);
        std::env::set_var(cadenza_engine::HOSTING_ENV, "sandboxed");
        std::env::set_var("XDG_CACHE_HOME", home.join("cache"));
    }
    let json = r.json;
    match r.args.first().map(String::as_str) {
        Some("mcp") => {
            ensure!(r.args.len() == 1, "usage: agent-daw mcp");
            runtime()?.block_on(mcp::serve(home))?;
            Ok(ExitCode::SUCCESS)
        }
        #[cfg(feature = "desktop")]
        Some("gui") => desktop(&home, &r, _launcher),
        #[cfg(not(feature = "desktop"))]
        Some("gui") => bail!("build desktop support with cargo build --features desktop"),
        Some("--version" | "-V") => {
            println!("agent-daw {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        _ => Ok(show(runtime()?.block_on(request(&home, r)), json)),
    }
}

/// Shared bootstrap. Both binaries must handle the private scanner and sandbox
/// invocations before initializing any UI or starting the async runtime.
pub fn entry(gui: bool) -> ExitCode {
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    if argv.first().is_some_and(|a| a == "--shm") {
        return cadenza_plugin_host::sandbox::run_sandbox_child();
    }
    if let [plugin, out, path] = argv.as_slice()
        && out == "--output"
        && cadenza_plugin_host::discovery::plugin_format(Path::new(plugin)).is_some()
    {
        return scan_child(Path::new(plugin), Path::new(path)).unwrap_or_else(|e| {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        });
    }
    let json = argv.iter().any(|a| a == "--json");
    argv.into_iter()
        .map(|s| {
            s.into_string()
                .map_err(|_| anyhow::anyhow!("arguments must be UTF-8"))
        })
        .collect::<Result<_>>()
        .and_then(|argv: Vec<String>| {
            if gui
                && !matches!(
                    argv.first().map(String::as_str),
                    Some("--version" | "-V" | "--help" | "-h")
                )
            {
                let mut args = vec!["gui".into()];
                args.extend(argv);
                Ok(Request {
                    args,
                    ..Default::default()
                })
            } else {
                Request::parse(argv)
            }
        })
        .and_then(|r| run(r, gui))
        .unwrap_or_else(|e| {
            #[cfg(feature = "desktop")]
            if gui {
                cadenza_app::show_launch_error(&format!("{e:#}"));
            }
            show(failure(e, (0, 0)), json)
        })
}

#[cfg(all(test, feature = "desktop"))]
#[test]
fn desktop_merge_conflict_reports_the_preserved_working_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path();
    let rt = runtime()?;
    let send = |op: &[&str]| {
        rt.block_on(request(
            home,
            Request {
                args: op.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
        ))
    };
    assert_eq!(send(&["project", "new", "Etude"])["ok"], true);
    let (path, epoch, rev) = store::desktop_copy(home)?.unwrap();
    let saved = std::fs::read(&path)?;
    assert_eq!(send(&["project", "tempo", "82"])["ok"], true);
    let conflict = merge_desktop(home, &path, epoch, rev)?;
    assert_eq!(conflict["code"], 12);
    assert_eq!(conflict["working_copy"], json!(path));
    assert!(
        conflict["error"]
            .as_str()
            .unwrap()
            .contains(path.to_str().unwrap())
    );
    assert_eq!(std::fs::read(path)?, saved);
    Ok(())
}
