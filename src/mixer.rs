//! CLI for channels, effect chains, instruments and automation. All writes go through the
//! Cadenza document so the session can undo them and validate the routing graph.

mod catalog;
mod params;
#[cfg(test)]
mod tests;
mod vocal;

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_core::{DeviceId, TrackId};
use cadenza_dsp::DeviceRole;
use cadenza_mcp::tools::{presets, tracks};
use cadenza_model::{ChannelPatch, Command, Device, Output, SendPatch, TrackKind, TrackPatch};
use serde_json::{Value, json};

use crate::{Context, args::Args, error};

pub async fn run(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let Some((group, rest)) = args.split_first() else {
        bail!("missing command")
    };
    if group == "inspect" {
        return catalog::inspect(ctx, rest);
    }
    let Some((action, rest)) = rest.split_first() else {
        bail!("missing {group} action")
    };
    let action = action.as_str();
    match group.as_str() {
        "plugin" => catalog::plugin(ctx, action, rest).await,
        "track" => track(ctx, action, &Args::parse(rest, &[])?),
        "mix" => mix(ctx, action, &Args::parse(rest, &["--pre", "--post"])?),
        "fx" => fx(ctx, action, &Args::parse(rest, &["--pre"])?),
        "vocal" if action == "tune" => vocal::tune(ctx, &Args::parse(rest, &[])?),
        "vocal" => bail!("expected vocal tune TRACK"),
        "automation" => params::automation(ctx, action, &Args::parse(rest, &[])?),
        _ => bail!("unknown command {group}"),
    }
}

fn channel(ctx: &Context, value: &str) -> Result<Option<TrackId>> {
    match value {
        "master" | "@master" => Ok(None),
        _ => {
            let id = ctx.refs.track(value)?;
            ensure!(
                ctx.project().track(id).is_some(),
                error(11, format!("unknown track {value}"))
            );
            Ok(Some(id))
        }
    }
}

fn output(ctx: &Context, value: &str) -> Result<Output> {
    match channel(ctx, value)? {
        None => Ok(Output::Master),
        Some(bus) => {
            ensure!(
                ctx.project()
                    .track(bus)
                    .is_some_and(|t| t.kind == TrackKind::Bus),
                "INVALID_BUS {value} is not a bus"
            );
            Ok(Output::Bus(bus))
        }
    }
}

fn toggle(value: Option<&str>) -> Result<bool> {
    match value {
        None | Some("on" | "1" | "true") => Ok(true),
        Some("off" | "0" | "false") => Ok(false),
        _ => bail!("expected on or off"),
    }
}

fn index(args: &Args) -> Result<usize> {
    ensure!(
        args.optional(1).is_none() || !args.has("--index"),
        "provide one index"
    );
    args.optional(1)
        .or_else(|| args.get("--index"))
        .context("missing index")?
        .parse()
        .context("expected a zero-based index")
}

fn track(ctx: &mut Context, action: &str, a: &Args) -> Result<Value> {
    if action == "add" {
        a.check(
            1,
            &["--type", "--instrument", "--color", "--output", "--preset"],
        )?;
        let name = a.pos(0)?;
        let instrument = a.get("--instrument");
        let kind = match a.get("--type") {
            None if instrument.is_some() => TrackKind::Instrument,
            None | Some("audio") => TrackKind::Audio,
            Some("midi" | "instrument") => TrackKind::Instrument,
            Some("bus") => TrackKind::Bus,
            Some("folder") => TrackKind::Folder,
            _ => bail!("expected --type audio|midi|bus|folder"),
        };
        ensure!(
            instrument.is_none() || kind == TrackKind::Instrument,
            "only MIDI tracks take instruments"
        );
        ensure!(
            !a.has("--preset") || kind == TrackKind::Instrument,
            "--preset needs a MIDI track"
        );
        let instrument = (kind == TrackKind::Instrument)
            .then(|| catalog::spec(ctx, instrument.unwrap_or("builtin:poly_synth"), a))
            .transpose()?;
        let output = a.get("--output").map(|v| output(ctx, v)).transpose()?;
        ensure!(
            kind != TrackKind::Folder || output.is_none(),
            "folders have no output"
        );
        let args = tracks::CreateTrackArgs {
            name: name.into(),
            kind,
            instrument,
            color: a.get("--color").map(str::to_owned),
            output: match output {
                Some(Output::Bus(bus)) => Some(bus),
                _ => None,
            },
        };
        let created =
            tracks::create_track(&mut ctx.session, args).map_err(catalog::device_error)?;
        ctx.refresh();
        let track = ctx.refs.id(created.track_id);
        let device = created.instrument_device_id.map(|id| ctx.refs.id(id));
        let text = match &device {
            Some(d) => format!("{track} {name} {d}"),
            None => format!("{track} {name}"),
        };
        return Ok(json!({"track": track, "name": name, "device": device, "text": text}));
    }

    let target = a.pos(0)?;
    let track = ctx.refs.track(target)?;
    let mut device = None;
    match action {
        "update" => {
            a.check(
                1,
                &[
                    "--name",
                    "--color",
                    "--folder",
                    "--instrument",
                    "--preset",
                    "--velocity-variation",
                ],
            )?;
            let mut commands = Vec::new();
            if a.has("--name") || a.has("--color") || a.has("--velocity-variation") {
                let patch = TrackPatch {
                    velocity_variation: a
                        .get("--velocity-variation")
                        .map(str::parse::<u8>)
                        .transpose()
                        .context("velocity variation must be an integer from 0 to 100")?,
                    name: a.get("--name").map(str::to_owned),
                    color: a
                        .get("--color")
                        .map(|c| (c != "none").then(|| c.to_owned())),
                    ..Default::default()
                };
                commands.push(Command::UpdateTrack { track, patch });
            }
            if let Some(folder) = a.get("--folder") {
                let folder = (folder != "none")
                    .then(|| ctx.refs.track(folder))
                    .transpose()?;
                commands.push(Command::SetTrackFolder { track, folder });
            }
            if let Some(key) = a.get("--instrument") {
                let spec = catalog::spec(ctx, key, a)?;
                let catalog = cadenza_mcp::convert::needs_catalog(&spec.device)
                    .then(|| ctx.session.plugins());
                let instrument = cadenza_mcp::convert::build_device(
                    &spec,
                    DeviceRole::Instrument,
                    catalog.as_deref(),
                )
                .map_err(catalog::device_error)?;
                device = Some(instrument.id);
                commands.push(Command::SetInstrument {
                    track,
                    device: Some(instrument),
                });
            } else {
                ensure!(!a.has("--preset"), "--preset needs --instrument");
            }
            ensure!(!commands.is_empty(), "provide a track property to update");
            ctx.session.document_mut().execute(Command::Batch {
                label: "Update track".into(),
                commands,
            })?;
            ctx.refresh();
        }
        "delete" => {
            a.check(1, &[])?;
            tracks::delete_track(
                &mut ctx.session,
                tracks::DeleteTrackArgs { track_id: track },
            )?;
        }
        "reorder" => {
            a.check(2, &["--index"])?;
            ctx.session.document_mut().execute(Command::MoveTrack {
                track,
                index: index(a)?,
            })?;
        }
        _ => bail!("expected track add|update|delete|reorder"),
    }
    let device = device.map(|id| ctx.refs.id(id));
    Ok(
        json!({"track": target, "device": device, "text": format!("{target} {action}{}", device.as_ref().map(|d| format!(" {d}")).unwrap_or_default())}),
    )
}

/// Resolve the owner from the immutable UUID. Track and insert order can change.
fn locate<'a>(ctx: &'a Context, target: &str) -> Result<(Option<TrackId>, &'a Device)> {
    let id = ctx.refs.device(target)?;
    for track in &ctx.project().tracks {
        if let Some(device) = track.device(id) {
            return Ok((Some(track.id), device));
        }
    }
    let device = ctx
        .project()
        .device(None, id)
        .ok_or_else(|| error(11, format!("unknown device {target}")))?;
    Ok((None, device))
}

fn fx(ctx: &mut Context, action: &str, a: &Args) -> Result<Value> {
    let target = a.pos(0)?;
    if action == "add" {
        a.check(2, &["--preset", "--index"])?;
        let args = tracks::InsertDeviceArgs {
            track_id: channel(ctx, target)?,
            device: catalog::spec(ctx, a.pos(1)?, a)?,
            index: a
                .get("--index")
                .map(str::parse)
                .transpose()
                .context("expected a zero-based index")?,
        };
        let created =
            tracks::insert_device(&mut ctx.session, args).map_err(catalog::device_error)?;
        ctx.refresh();
        let device = ctx.refs.id(created.device_id);
        return Ok(
            json!({"track": target, "device": device, "text": format!("{target} +{device}")}),
        );
    }
    let (track, device) = locate(ctx, target)?;
    let device = device.id;
    match action {
        "set" | "reset" => return params::edit(ctx, track, device, action, a),
        "remove" => {
            a.check(1, &[])?;
            let instrument = track.filter(|&t| {
                ctx.project()
                    .track(t)
                    .and_then(|t| t.instrument.as_ref())
                    .is_some_and(|i| i.id == device)
            });
            let command = match instrument {
                Some(track) => Command::SetInstrument {
                    track,
                    device: None,
                },
                None => Command::RemoveDevice { track, device },
            };
            ctx.session.document_mut().execute(command)?;
        }
        "bypass" => {
            a.check(2, &[])?;
            let bypass = toggle(a.optional(1))?;
            tracks::set_bypass(
                &mut ctx.session,
                tracks::SetBypassArgs {
                    track_id: track,
                    device_id: device,
                    bypass,
                },
            )?;
            return Ok(
                json!({"device":target, "bypass":bypass, "text":format!("{target} bypass={bypass}")}),
            );
        }
        "reorder" => {
            a.check(2, &["--index"])?;
            ctx.session.document_mut().execute(Command::MoveDevice {
                track,
                device,
                index: index(a)?,
            })?;
        }
        "sidechain" => {
            a.check(2, &["--pre"])?;
            let source = a.pos(1)?;
            let source_track_id = (source != "none")
                .then(|| ctx.refs.track(source))
                .transpose()?;
            tracks::set_sidechain(
                &mut ctx.session,
                tracks::SetSidechainArgs {
                    track_id: track,
                    device_id: device,
                    source_track_id,
                    pre_fader: a.has("--pre"),
                },
            )?;
        }
        "capture" => {
            a.check(1, &[])?;
            let instance = ctx
                .project()
                .device(track, device)
                .context("device missing")?;
            ensure!(
                instance.is_plugin(),
                "built-ins save their parameters directly"
            );
            let plugins = ctx.session.plugins();
            let plugin =
                cadenza_mcp::convert::device_ref_for(ctx.project(), track, device, Some(&plugins));
            ensure!(
                matches!(plugin, Some(cadenza_mcp::convert::DeviceRef::Plugin(p)) if p.path.exists()),
                error(21, "plugin unavailable. Run plugin scan")
            );
            let result = presets::capture_plugin_state(
                &mut ctx.session,
                presets::CapturePluginStateArgs {
                    track_id: track,
                    device_id: Some(device),
                },
            )
            .map_err(|e| error(22, e.to_string()))?;
            ensure!(
                result.warnings.is_empty(),
                error(22, result.warnings.join(", "))
            );
        }
        _ => bail!("expected fx add|set|reset|bypass|reorder|remove|sidechain|capture"),
    }
    Ok(json!({"device": target, "text": format!("{target} {action}")}))
}

fn mix(ctx: &mut Context, action: &str, a: &Args) -> Result<Value> {
    let target = a.pos(0)?;
    let track_id = channel(ctx, target)?;
    let folder = track_id
        .and_then(|id| ctx.project().track(id))
        .is_some_and(|t| t.kind == TrackKind::Folder);
    ensure!(
        !folder || matches!(action, "gain" | "mute" | "solo"),
        "folders support gain, mute and solo"
    );
    if action == "send" {
        return send(ctx, track_id.context("master has no sends")?, a);
    }
    a.check(2, &[])?;
    let mut patch = ChannelPatch::default();
    let value = match action {
        "gain" => {
            patch.volume_db = Some(params::number(a.pos(1)?, "dB")?);
            json!(patch.volume_db)
        }
        "pan" => {
            patch.pan = Some(params::number(a.pos(1)?, "")?);
            json!(patch.pan)
        }
        "mute" => {
            // This version of Cadenza accepts a master.mute bit in the document,
            // but its graph only applies mutes to track and bus nodes.
            ensure!(
                track_id.is_some(),
                "master mute is unsupported by this renderer. Mute individual tracks or buses"
            );
            patch.mute = Some(toggle(a.optional(1))?);
            json!(patch.mute)
        }
        "solo" => {
            patch.solo = Some(toggle(a.optional(1))?);
            json!(patch.solo)
        }
        "route" => {
            patch.output = Some(output(ctx, a.pos(1)?)?);
            json!(a.pos(1)?)
        }
        _ => bail!("expected mix gain|pan|mute|solo|route|send"),
    };
    tracks::set_channel(&mut ctx.session, tracks::SetChannelArgs { track_id, patch })?;
    let display = match value.as_f64() {
        Some(v) => (v as f32).to_string(),
        None => value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string()),
    };
    let unit = if action == "gain" { "dB" } else { "" };
    Ok(
        json!({"track": target, (action):value, "text":format!("{target} {action}={display}{unit}")}),
    )
}

fn send_id(ctx: &Context, track: TrackId, bus: TrackId) -> Result<Option<DeviceId>> {
    let origin = ctx.project().track(track).context("unknown send source")?;
    let mut sends = origin.channel.sends.iter().filter(|s| s.target == bus);
    let id = sends.next().map(|s| s.id);
    ensure!(
        sends.next().is_none(),
        "multiple sends to this bus, cannot choose one"
    );
    Ok(id)
}

fn send(ctx: &mut Context, track: TrackId, a: &Args) -> Result<Value> {
    a.check(3, &["--pre", "--post"])?;
    let (source, destination, setting) = (a.pos(0)?, a.pos(1)?, a.pos(2)?);
    let Output::Bus(bus) = output(ctx, destination)? else {
        bail!("send destination must be a bus")
    };
    let pre_fader = match (a.has("--pre"), a.has("--post")) {
        (true, true) => bail!("choose --pre or --post"),
        (false, false) => None,
        (pre, _) => Some(pre),
    };
    let existing = send_id(ctx, track, bus)?;
    let send = if setting == "off" {
        ensure!(pre_fader.is_none(), "cannot set tap on a removed send");
        let send = existing.context("no send to this bus")?;
        tracks::remove_send(
            &mut ctx.session,
            tracks::RemoveSendArgs {
                track_id: track,
                send_id: send,
            },
        )?;
        send
    } else {
        let level_db = params::number(setting, "dB")?;
        // Updating a send in place preserves any automation attached to it.
        if let Some(send) = existing {
            let patch = SendPatch {
                level_db: Some(level_db),
                pre_fader,
            };
            ctx.session
                .document_mut()
                .execute(Command::UpdateSend { track, send, patch })?;
            send
        } else {
            let result = tracks::add_send(
                &mut ctx.session,
                tracks::AddSendArgs {
                    track_id: track,
                    bus_track_id: bus,
                    level_db,
                    pre_fader: pre_fader.unwrap_or(false),
                },
            )?;
            ctx.refresh();
            result.send_id
        }
    };
    Ok(
        json!({"track":source, "bus":destination, "send":ctx.refs.id(send), "text":format!("{source} send {destination}={setting}")}),
    )
}
