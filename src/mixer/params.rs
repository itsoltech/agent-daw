//! Project values are always plain Cadenza parameter values. Convert units before
//! passing them to the host for both static edits and automation.

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_core::{DeviceId, ParamAddress, ParamTarget, TrackId};
use cadenza_mcp::convert::{self, DeviceRef};
use cadenza_model::{PointShape, TrackKind};
use cadenza_plugin_host::{PluginDescriptor, PluginFormat, PluginParam};
use serde_json::{Value, json};

use super::{Args, Context, Output, catalog, channel, error, locate, output, send_id, tracks};

pub(super) struct Param<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub module: &'a str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: &'static str,
    pub automatable: bool,
    pub stepped: bool,
}

// PluginParam does not expose a unit. LSP's VST3 ports have stable numeric IDs.
// Check the vendor, class, ID and range before translating a dB value into a
// linear amplitude (LSP metadata U_GAIN_AMP). Never assume all gains use dB.
fn plugin_unit(device: &PluginDescriptor, p: &PluginParam) -> &'static str {
    if device.format != PluginFormat::Vst3
        || device.vendor != "LSP VST3"
        || !device.id.starts_with("64737020")
        || p.stepped
    {
        return "plain";
    }
    let compressor = matches!(
        device.id.as_str(),
        "647370206B31732020202020756E7363"
            | "647370206B316D202020202062677379"
            | "6473702073636B317320202035787A69"
            | "6473702073636B316D2020206C796A71"
    );
    match (p.id.as_str(), p.name.as_str()) {
        ("409613204", "Output gain" | "Output Gain")
        | ("536350147", "Input gain" | "Input Gain")
            if p.min == 0.0 && p.default == 1.0 && p.max > 1.0 =>
        {
            "amplitude"
        }
        ("420714220", "Attack threshold")
            if compressor
                && (p.min - 0.001).abs() < 1e-6
                && p.max == 1.0
                && (p.default - 0.25119).abs() < 1e-5 =>
        {
            "amplitude"
        }
        ("471548843", "Makeup gain")
        | ("115625514", "Release threshold")
        | ("501657454", "Dry gain")
        | ("589675440", "Wet gain")
        | ("588966958", "Sidechain preamp")
        | ("463178862", "Knee")
        | ("32721316", "Boost threshold")
        | ("27832189", "Boost signal amount")
            if compressor && p.min >= 0.0 && p.max > p.min =>
        {
            "amplitude"
        }
        ("421003508", "Attack time")
        | ("493070452", "Release time")
        | ("28332920", "Hold time")
            if compressor =>
        {
            "ms"
        }
        ("776109806", "High-pass filter frequency")
        | ("998473455", "Low-pass filter frequency")
            if compressor =>
        {
            "Hz"
        }
        ("501843539", "Dry/Wet balance") if compressor => "%",
        ("429409650", "Ratio") if compressor => "ratio",
        _ => "plain",
    }
}

pub(super) fn parameters(device: DeviceRef<'_>) -> impl Iterator<Item = Param<'_>> {
    let (builtins, plugins) = match device {
        DeviceRef::Builtin(b) => (Some(b), None),
        DeviceRef::Plugin(p) => (None, Some(p)),
    };
    builtins
        .into_iter()
        .flat_map(|d| {
            d.params.iter().map(move |p| Param {
                id: p.id,
                name: p.name,
                module: "",
                min: p.min,
                max: p.max,
                default: p.default,
                unit: if p.unit.is_empty() { "plain" } else { p.unit },
                automatable: d.can_automate(p.id),
                stepped: cadenza_mcp::tools::devices::stepped(d.id, p.id),
            })
        })
        .chain(plugins.into_iter().flat_map(|d| {
            d.params.iter().map(move |p| Param {
                id: &p.id,
                name: &p.name,
                module: convert::module_path(p),
                min: p.min as f32,
                max: p.max as f32,
                default: p.default as f32,
                unit: plugin_unit(d, p),
                automatable: p.automatable,
                stepped: p.stepped,
            })
        }))
}

pub(super) fn number(raw: &str, native: &str) -> Result<f32> {
    convert_number(raw, None, native)
}

fn convert_number(raw: &str, unit: Option<&str>, native: &str) -> Result<f32> {
    let s = raw.trim();
    let split = s
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, '+' | '-' | '.' | 'e' | 'E'))
        .unwrap_or(s.len());
    let (value, suffix) = s.split_at(split);
    let value = value
        .parse::<f32>()
        .with_context(|| format!("invalid number '{raw}'"))?;
    let suffix = suffix.trim();
    ensure!(
        unit.is_none_or(|u| !u.is_empty() && (suffix.is_empty() || suffix.eq_ignore_ascii_case(u))),
        "conflicting or empty units"
    );
    let unit = unit.unwrap_or(suffix);
    let plain = if unit.is_empty()
        || unit.eq_ignore_ascii_case("plain")
        || unit.eq_ignore_ascii_case(native)
    {
        value
    } else {
        match (unit.to_ascii_lowercase().as_str(), native) {
            ("db", "amplitude") => 10.0_f32.powf(value / 20.0),
            ("khz", "Hz") => value * 1000.0,
            ("s", "ms") => value * 1000.0,
            ("ms", "s") => value / 1000.0,
            _ => bail!(
                "unsupported unit '{unit}'. Use plain values or the unit shown by inspect --params"
            ),
        }
    };
    ensure!(
        value.is_finite() && plain.is_finite(),
        "expected a finite value"
    );
    Ok(plain)
}

struct Control {
    address: ParamAddress,
    unit: &'static str,
    stepped: bool,
}

impl Control {
    fn parse(&self, raw: &str, unit: Option<&str>) -> Result<f32> {
        let value = convert_number(raw, unit, self.unit)?;
        ensure!(
            !self.stepped || value.fract() == 0.0,
            "stepped control requires an integer"
        );
        Ok(value)
    }
}

fn device_control(
    ctx: &mut Context,
    track: Option<TrackId>,
    device: DeviceId,
    key: &str,
    automation: bool,
) -> Result<Control> {
    let catalog =
        convert::is_plugin_device(ctx.project(), track, device).then(|| ctx.session.plugins());
    let d = convert::device_ref_for(ctx.project(), track, device, catalog.as_deref())
        .ok_or_else(|| error(21, "device unavailable. Run plugin scan"))?;
    let resolved;
    let key = if key.starts_with('@') {
        ensure!(
            key.starts_with("@param"),
            error(11, "expected @param reference")
        );
        resolved = ctx.refs.resolve(key)?;
        resolved
            .strip_prefix(&format!("{}/", catalog::key(d)))
            .ok_or_else(|| error(11, format!("{key} belongs to another device type")))?
    } else {
        key
    };
    let id = match d {
        DeviceRef::Plugin(plugin) => convert::resolve_plugin_param(plugin, key)?.id.as_str(),
        DeviceRef::Builtin(builtin) => {
            if let Some(p) = builtin.param(key) {
                p.id
            } else {
                let mut matching = builtin
                    .params
                    .iter()
                    .filter(|p| p.name.eq_ignore_ascii_case(key));
                let p = matching
                    .next()
                    .with_context(|| format!("unknown parameter {key}, use inspect --params"))?;
                ensure!(
                    matching.next().is_none(),
                    "ambiguous parameter {key}, use its key"
                );
                p.id
            }
        }
    };
    let param = parameters(d)
        .find(|p| p.id == id)
        .context("missing parameter")?;
    ensure!(
        !automation || param.automatable,
        "{} cannot be automated",
        param.name
    );
    Ok(Control {
        address: ParamAddress::device(track, device, id),
        unit: param.unit,
        stepped: param.stepped,
    })
}

pub(super) fn edit(
    ctx: &mut Context,
    track: Option<TrackId>,
    device: DeviceId,
    action: &str,
    a: &Args,
) -> Result<Value> {
    if action == "set" {
        a.check(3, &["--unit"])?;
    } else {
        a.check(2, &[])?;
    }
    let target = a.pos(0)?;
    let key = a.pos(1)?;
    let control = device_control(ctx, track, device, key, false)?;
    if action == "reset" {
        let ParamTarget::Device { param, .. } = &control.address.target else {
            bail!("expected a device control")
        };
        let catalog =
            convert::is_plugin_device(ctx.project(), track, device).then(|| ctx.session.plugins());
        let d = ctx
            .project()
            .device(track, device)
            .context("device unavailable")?;
        let reset = cadenza_mcp::tools::modulation::reset_param_command(
            d,
            track,
            param,
            catalog.as_deref(),
        )?;
        ctx.session.document_mut().execute(reset)?;
        return Ok(json!({"device":target,"param":key,"text":format!("{target} {key} reset")}));
    }
    let value = control.parse(a.pos(2)?, a.get("--unit"))?;
    tracks::set_param(
        &mut ctx.session,
        tracks::SetParamArgs {
            address: control.address,
            value,
        },
    )?;
    Ok(
        json!({"device":target,"param":key,"value":value,"unit":control.unit,
        "text":format!("{target} {key}={value} {}", control.unit)}),
    )
}

fn automation_control(
    ctx: &mut Context,
    target: &str,
    key: &str,
    writing: bool,
) -> Result<Control> {
    if ctx.refs.device(target).is_ok() {
        let (track, device) = locate(ctx, target)?;
        // Old projects may have lanes on controls that can no longer be automated.
        return device_control(ctx, track, device.id, key, writing);
    }
    let track = channel(ctx, target)?;
    let (target, unit) = match key {
        "volume" | "gain" => (ParamTarget::Volume, "dB"),
        "pan" => {
            ensure!(
                !track
                    .and_then(|id| ctx.project().track(id))
                    .is_some_and(|t| t.kind == TrackKind::Folder),
                "folders have no pan control"
            );
            (ParamTarget::Pan, "plain")
        }
        _ if key.starts_with("@s") => (
            ParamTarget::Send {
                send: ctx.refs.device(key)?,
            },
            "dB",
        ),
        _ => {
            let bus = key
                .strip_prefix("send:")
                .context("expected volume, pan, send:@bN or an @sN send")?;
            let Output::Bus(bus) = output(ctx, bus)? else {
                bail!("expected a bus")
            };
            let send = send_id(ctx, track.context("master has no sends")?, bus)?
                .context("no send to this bus")?;
            (ParamTarget::Send { send }, "dB")
        }
    };
    Ok(Control {
        address: ParamAddress { track, target },
        unit,
        stepped: false,
    })
}

fn point(raw: &str, unit: Option<&str>, control: &Control) -> Result<tracks::AutomationPointArg> {
    let fields = raw.split(',').map(str::trim).collect::<Vec<_>>();
    ensure!(
        (2..=4).contains(&fields.len()),
        "expected --point beat,value[,shape[,tension]]"
    );
    let beat = fields[0]
        .parse::<f64>()
        .context("invalid automation beat")?;
    ensure!(
        beat >= 0.0 && beat * (cadenza_core::PPQ as f64) < i64::MAX as f64,
        "invalid automation beat"
    );
    let shape = fields
        .get(2)
        .map(|name| serde_json::from_value::<PointShape>(json!(name)))
        .transpose()?;
    let tension = fields
        .get(3)
        .map(|s| s.parse::<f32>())
        .transpose()
        .context("invalid tension")?;
    Ok(tracks::AutomationPointArg {
        beat,
        value: control.parse(fields[1], unit)?,
        shape,
        tension,
    })
}

pub(super) fn automation(ctx: &mut Context, action: &str, a: &Args) -> Result<Value> {
    match action {
        "set" => {
            a.check(2, &["--point", "--unit"])?;
            ensure!(
                a.has("--point"),
                "provide --point beat,value or use automation clear"
            );
        }
        "clear" => a.check(2, &[])?,
        _ => bail!("expected automation set|clear"),
    }
    let target = a.pos(0)?;
    let key = a.pos(1)?;
    let control = automation_control(ctx, target, key, action == "set")?;
    let points = a
        .all("--point")
        .into_iter()
        .map(|p| point(p, a.get("--unit"), &control))
        .collect::<Result<Vec<_>>>()?;
    let count = points.len();
    tracks::set_automation(
        &mut ctx.session,
        tracks::SetAutomationArgs {
            address: control.address,
            points,
        },
    )?;
    Ok(
        json!({"target":target, "param":key, "points":count, "text":format!("{target} {key} points={count}")}),
    )
}

#[test]
fn mixer_reset_keeps_a_modulated_plugins_default_pinned_above_saved_state() -> Result<()> {
    use cadenza_model::{Command, Device, DeviceKind, ModTarget, Modulator};
    use cadenza_plugin_host::{FileStamp, PluginCatalog};

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.clap");
    let cache = dir.path().join("plugins.json");
    std::fs::write(&path, b"fixture")?;
    let plugin = json!({
        "format":"clap", "id":"fixture", "name":"Gain", "vendor":"", "version":"1",
        "path":path, "role":"effect", "description":"", "features":[],
        "audio_inputs":2, "audio_outputs":2, "note_input":false, "latency_samples":0,
        "params":[{"id":"7", "name":"Gain", "module":"", "min":0, "max":1,
            "default":0.5, "stepped":false, "automatable":true}]
    });
    std::fs::write(
        &cache,
        json!({
            "version":PluginCatalog::CACHE_VERSION, "blocked":{},
            "files":{(path.to_str().unwrap()):{"stamp":FileStamp::of(&path),"plugins":[plugin]}}
        })
        .to_string(),
    )?;
    let mut ctx = Context {
        session: cadenza_mcp::Session::with_plugin_cache(cache),
        refs: Default::default(),
        home: dir.path().into(),
        epoch: 1,
        rev: 0,
    };
    let mut device = Device::builtin("unused", "Gain").with_param("7", 0.8);
    device.kind = DeviceKind::Clap {
        plugin_id: "fixture".into(),
        path: path.clone(),
    };
    device.state = Some("AA==".into());
    let mut env = Modulator::envelope(Default::default());
    env.targets.push(ModTarget {
        param: "7".into(),
        depth: -0.3,
    });
    device.modulators.push(env);
    let id = device.id;
    ctx.session.document_mut().execute(Command::InsertDevice {
        track: None,
        device,
        index: None,
    })?;
    let before = ctx.project().clone();
    let args = ["@f1".into(), "Gain".into()];
    let reset = |ctx: &mut Context| edit(ctx, None, id, "reset", &Args::parse(&args, &[])?);
    reset(&mut ctx)?;
    let after = ctx.project().device(None, id).unwrap();
    assert_eq!(after.params["7"], 0.5);
    assert_eq!(after.state.as_deref(), Some("AA=="));
    assert_eq!(after.modulators.len(), 1);
    ctx.session.document_mut().undo()?;
    assert_eq!(ctx.project(), &before);
    std::fs::write(path, b"changed fixture")?;
    assert!(reset(&mut ctx).is_err());
    assert_eq!(ctx.project(), &before);
    Ok(())
}
