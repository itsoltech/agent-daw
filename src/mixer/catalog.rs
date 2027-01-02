//! Device discovery never loads native plugin code into the CLI.

use std::{collections::HashSet, fmt::Write, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_dsp::DeviceRole;
use cadenza_mcp::{
    McpError,
    convert::{self, DeviceRef, DeviceSpec},
};
use cadenza_plugin_host::{self as host, PluginCatalog, PluginRole};
use serde_json::{Value, json};

use super::{Args, Context, error, locate, params};

pub(super) fn device_error(err: McpError) -> anyhow::Error {
    match err {
        McpError::UnknownDevice { id, .. } | McpError::UnknownPlugin { id } => error(
            21,
            format!("unknown device {id}. Run plugin scan and plugin list"),
        ),
        _ => err.into(),
    }
}

/// Always store the format in a catalog ref. Two formats can share a plugin name.
pub(super) fn key(device: DeviceRef<'_>) -> String {
    match device {
        DeviceRef::Builtin(d) => format!("builtin:{}", d.id),
        DeviceRef::Plugin(d) => convert::plugin_device_id(d),
    }
}

fn name(device: DeviceRef<'_>) -> &str {
    match device {
        DeviceRef::Builtin(d) => d.name,
        DeviceRef::Plugin(d) => &d.name,
    }
}

fn role(device: DeviceRef<'_>) -> &'static str {
    match device.role() {
        DeviceRole::Instrument => "instrument",
        DeviceRole::Effect => "effect",
    }
}

fn format_name(device: DeviceRef<'_>) -> &'static str {
    match device {
        DeviceRef::Builtin(_) => "builtin",
        DeviceRef::Plugin(p) => match p.format {
            host::PluginFormat::Clap => "clap",
            host::PluginFormat::Vst3 => "vst3",
        },
    }
}

fn spec_id(ctx: &Context, value: &str) -> Result<String> {
    let id = if value.starts_with('@') {
        ensure!(
            value.starts_with("@d"),
            error(11, format!("expected a catalog reference, got {value}"))
        );
        ctx.refs.resolve(value)?
    } else {
        value.to_owned()
    };
    if let Some(builtin) = id.strip_prefix("builtin:") {
        ensure!(
            cadenza_dsp::device_info(builtin).is_some(),
            error(21, format!("unknown built-in {builtin}"))
        );
        return Ok(builtin.to_owned());
    }
    Ok(id)
}

pub(super) fn spec(ctx: &mut Context, value: &str, a: &Args) -> Result<DeviceSpec> {
    let id = spec_id(ctx, value)?;
    if convert::needs_catalog(&id) {
        let catalog = ctx.session.plugins();
        let device = resolve(&id, Some(&catalog))?;
        if let DeviceRef::Plugin(p) = device {
            ensure!(
                p.path.exists(),
                error(21, format!("{} missing. Run plugin scan", p.path.display()))
            );
        }
    }
    let mut spec = DeviceSpec::new(id);
    spec.preset = a.get("--preset").map(str::to_owned);
    Ok(spec)
}

fn resolve<'a>(id: &str, catalog: Option<&'a PluginCatalog>) -> Result<DeviceRef<'a>> {
    match convert::resolve_device(id, DeviceRole::Effect, catalog) {
        Err(McpError::WrongDeviceRole { .. }) => {
            convert::resolve_device(id, DeviceRole::Instrument, catalog)
        }
        value => value,
    }
    .map_err(device_error)
}

pub(super) async fn plugin(ctx: &mut Context, action: &str, args: &[String]) -> Result<Value> {
    if action == "relink" {
        use cadenza_mcp::tools::portable::{RelinkPluginsArgs, relink_plugins};
        let a = Args::parse(args, &["--apply"])?;
        a.check(0, &["--apply"])?;
        let result = relink_plugins(
            &mut ctx.session,
            RelinkPluginsArgs {
                dry_run: Some(!a.has("--apply")),
            },
        )?;
        let mut data = serde_json::to_value(&result)?;
        data["text"] = json!(result.summary());
        return Ok(data);
    }
    let a = Args::parse(args, &[])?;
    let format = a.get("--format").unwrap_or("all").to_ascii_lowercase();
    match action {
        "list" => list(ctx, &a, &format),
        "scan" => {
            a.check(0, &["--path", "--format"])?;
            ensure!(
                matches!(format.as_str(), "all" | "clap" | "vst3"),
                "expected --format clap|vst3|all"
            );
            let mut paths = Vec::new();
            for path in a.all("--path") {
                ensure!(!path.is_empty(), "empty scan path");
                let path = std::path::absolute(path)?;
                ensure!(
                    path.exists(),
                    error(21, format!("missing scan path {}", path.display()))
                );
                paths.push(path);
            }
            if paths.is_empty() {
                paths = host::default_search_paths()
                    .into_iter()
                    .map(std::path::absolute)
                    .collect::<std::io::Result<_>>()?;
            }
            let cache = ctx.session.plugin_cache_path().to_owned();
            let (catalog, result) =
                tokio::task::spawn_blocking(move || scan(cache, paths, &format)).await??;
            ctx.session.set_plugins(Arc::new(catalog));
            Ok(result)
        }
        _ => bail!("expected plugin scan|list"),
    }
}

fn scan(cache: PathBuf, paths: Vec<PathBuf>, format: &str) -> Result<(PluginCatalog, Value)> {
    let roots = match format {
        "clap" => host::find_clap_files(&paths),
        "vst3" => host::find_vst3_files(&paths),
        _ => paths,
    };
    let mut catalog = PluginCatalog::load_or_default(cache);
    let report = catalog
        .scan(&roots, &std::env::current_exe()?)
        .map_err(|e| error(22, e.to_string()))?;
    catalog.save()?;
    let total = catalog.descriptors().count();
    let instruments = catalog
        .descriptors()
        .filter(|d| d.role == PluginRole::Instrument)
        .count();
    let blocked = catalog
        .blocked()
        .map(|b| json!({"path": b.path, "reason": b.reason}))
        .collect::<Vec<_>>();
    let value = json!({
        "files_found":report.files_found, "files_scanned":report.files_scanned,
        "added":report.added.len(), "updated":report.updated.len(), "removed":report.removed.len(),
        "total_plugins":total, "instruments":instruments, "effects":total - instruments,
        "blocked":blocked, "blocked_total":blocked.len(),
        "text":format!("plugins={total} instruments={instruments} scanned={} blocked={}", report.files_scanned, blocked.len())
    });
    Ok((catalog, value))
}

fn page(a: &Args) -> Result<(usize, usize)> {
    let offset = a
        .get("--offset")
        .unwrap_or("0")
        .parse()
        .context("expected --offset >= 0")?;
    let limit = a
        .get("--limit")
        .unwrap_or("50")
        .parse()
        .context("expected --limit 1..500")?;
    ensure!((1..=500).contains(&limit), "expected --limit 1..500");
    Ok((offset, limit))
}

fn matches(query: &str, text: &str) -> bool {
    let haystack = text.to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

fn list(ctx: &mut Context, a: &Args, format: &str) -> Result<Value> {
    a.check(0, &["--format", "--role", "--query", "--limit", "--offset"])?;
    ensure!(
        matches!(format, "all" | "builtin" | "clap" | "vst3"),
        "expected --format builtin|clap|vst3|all"
    );
    let (offset, limit) = page(a)?;
    let query = a.get("--query").unwrap_or("").trim().to_lowercase();
    let filter = a.get("--role");
    ensure!(
        matches!(filter, None | Some("instrument" | "effect")),
        "expected --role instrument|effect"
    );
    let catalog = (format != "builtin").then(|| ctx.session.plugins());
    let plugins = catalog
        .iter()
        .flat_map(|cat| cat.descriptors())
        .map(DeviceRef::Plugin);
    // Match the host's first-file choice when two installations expose the same key.
    let mut seen = HashSet::new();
    let mut found = cadenza_dsp::registry()
        .iter()
        .copied()
        .map(DeviceRef::Builtin)
        .chain(plugins)
        .filter(|&d| format == "all" || format == format_name(d))
        .filter(|&d| seen.insert(key(d)))
        .filter(|&d| filter.is_none_or(|f| f == role(d)))
        .filter(|&d| {
            query.is_empty()
                || matches(
                    &query,
                    &match d {
                        DeviceRef::Builtin(info) => {
                            format!("{} {} {}", key(d), info.name, info.description)
                        }
                        DeviceRef::Plugin(p) => format!(
                            "{} {} {} {} {}",
                            key(d),
                            p.name,
                            p.vendor,
                            p.description,
                            p.features.join(" ")
                        ),
                    },
                )
        })
        .collect::<Vec<_>>();
    // Vendor descriptions often contain generic words like "stereo". Show
    // "Compressor Stereo" before a differently named compressor with stereo I/O.
    found.sort_by_cached_key(|&d| {
        let name = name(d).to_lowercase();
        let exact = !query.is_empty() && name == query;
        (!exact, !name.contains(&query), name, key(d))
    });
    let total = found.len();
    let mut devices = Vec::new();
    let mut text = String::new();
    for d in found.into_iter().skip(offset).take(limit) {
        let key = key(d);
        let id = ctx.refs.register("d", &key);
        let (name, role, format) = (name(d), role(d), format_name(d));
        writeln!(text, "{id} {format} {role} {name}")?;
        devices.push(json!({"id":id, "name":name, "format":format, "role":role, "key":key}));
    }
    let end = offset + devices.len();
    if end < total {
        write!(text, "next_offset={end}")?;
    }
    if devices.is_empty() {
        write!(text, "no devices on this page (total={total})")?;
    }
    Ok(
        json!({"total":total,"offset":offset,"next_offset":(end < total).then_some(end),
        "devices":devices,"text":text.trim_end()}),
    )
}

pub(super) fn inspect(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let a = Args::parse(args, &["--params", "--all", "--presets"])?;
    a.check(
        2,
        &[
            "--params",
            "--query",
            "--filter",
            "--limit",
            "--offset",
            "--all",
            "--presets",
        ],
    )?;
    let target = a.pos(0)?;
    let filters = [a.optional(1), a.get("--query"), a.get("--filter")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    ensure!(filters.len() <= 1, "provide just one parameter filter");
    ensure!(
        a.optional(1).is_none() || a.has("--params"),
        "expected --params FILTER"
    );
    let query = filters.first().copied().unwrap_or("").to_lowercase();
    let (offset, limit) = page(&a)?;
    let instance = target.starts_with("@i")
        || target.starts_with("@f")
        || uuid::Uuid::parse_str(target).is_ok();
    let (id, current) = if instance {
        let (track, d) = locate(ctx, target)?;
        let id = match &d.kind {
            cadenza_model::DeviceKind::Builtin { id } => id.to_owned(),
            cadenza_model::DeviceKind::Clap { plugin_id, .. } => format!("clap:{plugin_id}"),
            cadenza_model::DeviceKind::Vst3 { class_id, .. } => format!("vst3:{class_id}"),
        };
        (id, Some((track, d.id)))
    } else {
        (spec_id(ctx, target)?, None)
    };
    let catalog = convert::needs_catalog(&id).then(|| ctx.session.plugins());
    let descriptor = match current {
        Some((track, device)) => {
            convert::device_ref_for(ctx.project(), track, device, catalog.as_deref())
                .ok_or_else(|| error(21, format!("{id} unavailable. Run plugin scan")))?
        }
        None => resolve(&id, catalog.as_deref())?,
    };
    let key = key(descriptor);
    let d = current.and_then(|(track, id)| ctx.session.document().project().device(track, id));
    let mut result = json!({
        "id":target, "key":key, "name":name(descriptor), "role":role(descriptor),
        "format":format_name(descriptor),
    });
    let mut text = format!("{target} {} {}", format_name(descriptor), name(descriptor));
    if let (Some((track, _)), Some(device)) = (current, d) {
        result["track"] = json!(track.map_or_else(|| "master".to_owned(), |id| ctx.refs.id(id)));
        result["bypass"] = json!(device.bypass);
        result["has_state"] = json!(device.state.is_some());
        if let Some(source) = device.sidechain {
            result["sidechain"] =
                json!({"track":ctx.refs.id(source.track), "pre_fader":source.pre_fader});
        }
        if device.bypass {
            text.push_str(" bypass");
        }
    }
    match descriptor {
        DeviceRef::Builtin(info) => {
            result["sidechain_input"] =
                json!(cadenza_dsp::create(info.id).is_some_and(|p| p.has_sidechain()));
            if a.has("--presets") {
                let presets = cadenza_dsp::factory_presets(info.id)
                    .iter()
                    .map(|p| p.name)
                    .collect::<Vec<_>>();
                write!(text, "\npresets {}", presets.join(", "))?;
                result["presets"] = json!(presets);
            }
        }
        DeviceRef::Plugin(p) => {
            ensure!(!a.has("--presets"), "--presets is for built-ins");
            result["vendor"] = json!(p.vendor);
            result["version"] = json!(p.version);
            result["latency_samples"] = json!(p.latency_samples);
            result["sidechain_input"] = json!(p.sidechain_channels > 0);
        }
    }
    let mut count = 0;
    let mut matched = 0;
    let mut params = Vec::new();
    // Built-in state can hold a wavetable. Only an opaque plugin state
    // can supply control values that differ from the declared defaults.
    let opaque = d.is_some_and(|device| device.is_plugin() && device.state.is_some());
    let show_params = a.has("--params")
        || !filters.is_empty()
        || a.has("--limit")
        || a.has("--offset")
        || a.has("--all");
    for p in params::parameters(descriptor) {
        if !p.automatable && !a.has("--all") {
            continue;
        }
        count += 1;
        if !show_params
            || (!query.is_empty() && !matches(&query, &format!("{} {}/{}", p.id, p.module, p.name)))
        {
            continue;
        }
        matched += 1;
        if matched <= offset || params.len() == limit {
            continue;
        }
        let id = ctx.refs.register("param", format!("{key}/{}", p.id));
        let explicit = d.and_then(|device| device.params.get(p.id).copied());
        let value = explicit.or((!opaque).then_some(p.default));
        let display = value.map_or_else(|| "state".to_owned(), |v| v.to_string());
        let group = if p.module.is_empty() {
            String::new()
        } else {
            format!("{}/", p.module)
        };
        write!(
            text,
            "\n{id} {group}{}={display} {} [{}..{}]",
            p.name, p.unit, p.min, p.max
        )?;
        let mut row = json!({"id":id, "key":p.id, "name":p.name, "unit":p.unit, "value":value,
            "min":p.min, "max":p.max, "default":p.default,"automatable":p.automatable, "stepped":p.stepped});
        if key == "builtin:instrument_rack"
            && let Some(code) = cadenza_mcp::tools::devices::macro_target_code(p.id)
        {
            row["macro_target_code"] = json!(code);
            write!(text, " macro_target_code={code}")?;
        }
        if !p.module.is_empty() {
            row["module"] = json!(p.module);
        }
        if p.unit == "amplitude" {
            row["value_db"] = json!(value.filter(|v| *v > 0.0).map(|v| 20.0 * v.log10()));
        }
        params.push(row);
    }
    result["param_count"] = json!(count);
    if show_params {
        let end = offset + params.len();
        result["matched"] = json!(matched);
        result["offset"] = json!(offset);
        result["next_offset"] = json!((end < matched).then_some(end));
        if end < matched {
            write!(text, "\nnext_offset={end}")?;
        }
        result["params"] = Value::Array(params);
    } else {
        write!(text, " params={count}")?;
    }
    result["text"] = json!(text);
    Ok(result)
}

#[test]
fn inspect_reports_synth_defaults_alongside_an_embedded_table() -> Result<()> {
    use cadenza_model::{Command, Device, Track, TrackKind};

    let dir = tempfile::tempdir()?;
    let mut ctx = Context {
        session: cadenza_mcp::Session::with_plugin_cache(dir.path().join("plugins.json")),
        refs: Default::default(),
        home: dir.path().into(),
        epoch: 1,
        rev: 0,
    };
    let mut device = Device::builtin("poly_synth", "Synth")
        .with_param("osc1_wave", 4.0)
        .with_param("osc1_table", 16.0);
    // Inspection only needs to know whether the slot exists.
    device.state = Some("embedded".into());
    ctx.session.document_mut().execute(Command::AddTrack {
        track: Track::new("Keys", TrackKind::Instrument).with_instrument(device),
        index: None,
    })?;
    ctx.refresh();
    let out = inspect(&mut ctx, &["@i1".into(), "--params".into(), "table".into()])?;
    assert_eq!(out["has_state"], true);
    assert_eq!(out["params"][0]["key"], "osc1_table");
    assert_eq!(out["params"][0]["value"], 16.0);
    assert_eq!(out["params"][1]["key"], "osc2_table");
    assert_eq!(out["params"][1]["value"], 0.0);
    Ok(())
}
