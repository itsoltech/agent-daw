//! Arrangement and musical edits. Keep every mutation on Cadenza's document/undo path.
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};
use cadenza_core::{ClipId, NoteId, Tick, TrackId};
use cadenza_mcp::convert::PitchInput;
use cadenza_mcp::tools::{audio, clips, compose, controllers, midi};
use cadenza_model::{AudioClipPatch, Clip, ClipContent, ClipPatch, Command, NotePatch};
use serde_json::{Value, json};

use crate::{Context, args::Args, error};

pub async fn run(ctx: &mut Context, args: &[String]) -> Result<Value> {
    let [group, op, tail @ ..] = args else {
        bail!("expected a subcommand for audio, midi, clip or compose");
    };
    match (group.as_str(), op.as_str()) {
        ("audio", op) => audio_command(ctx, op, &Args::parse(tail, &[])?),
        ("clip", op) => clip_command(ctx, op, &Args::parse(tail, &["--linked"])?),
        ("compose", op) => compose_command(ctx, op, &Args::parse(tail, &["--no-bass"])?),
        ("midi", "clip") if tail.first().is_some_and(|s| s == "add") => {
            add_midi_clip(ctx, &Args::parse(&tail[1..], &[])?)
        }
        ("midi", "notes") => {
            let (action, rest) = match tail.split_first() {
                Some((s, rest))
                    if matches!(
                        s.as_str(),
                        "list" | "add" | "set" | "edit" | "update" | "remove" | "delete"
                    ) =>
                {
                    (s.as_str(), rest)
                }
                _ => ("list", tail),
            };
            notes(ctx, action, &Args::parse(rest, &["--all"])?)
        }
        ("midi", "cc") => controller(ctx, &Args::parse(tail, &["--merge"])?),
        ("midi", "arp") => arpeggiator(ctx, &Args::parse(tail, &["--off", "--on", "--clear"])?),
        ("midi", "wavetable") => wavetable(ctx, &Args::parse(tail, &[])?),
        ("midi", "import") => import_midi(
            ctx,
            &Args::parse(tail, &["--split-by-channel", "--notes-only"])?,
        ),
        ("midi", "export") | ("export", "midi") => {
            export_midi(ctx, &Args::parse(tail, &["--mpe", "--force"])?)
        }
        ("midi", "quantize" | "transpose" | "humanize") => {
            transform(ctx, op, &Args::parse(tail, &[])?)
        }
        _ => bail!("unknown command {group} {op}"),
    }
}

fn wavetable(ctx: &mut Context, a: &Args) -> Result<Value> {
    a.check(2, &["--osc"])?;
    let track = ctx.refs.track(a.pos(0)?)?;
    let path = Path::new(a.pos(1)?);
    require_file(path)?;
    let osc: usize = number(a.get("--osc").unwrap_or("1"), "--osc")?;
    ensure!((1..=2).contains(&osc), "--osc must be 1 or 2");
    let device = ctx
        .project()
        .track(track)
        .and_then(|t| t.instrument.as_ref())
        .context("select a track with Poly Synth")?;
    let cmd = cadenza_engine::wavetable::import(device, Some(track), osc - 1, path)
        .map_err(anyhow::Error::msg)?;
    execute(ctx, cmd)?;
    Ok(json!({"track":a.pos(0)?, "osc":osc, "table":"Custom", "embedded":true}))
}

fn arpeggiator(ctx: &mut Context, a: &Args) -> Result<Value> {
    const EDIT: [&str; 5] = ["--mode", "--rate", "--octaves", "--swing", "--steps"];
    a.check(
        1,
        &[
            "--off",
            "--on",
            "--clear",
            "--mode",
            "--rate",
            "--octaves",
            "--swing",
            "--steps",
        ],
    )?;
    let name = a.pos(0)?;
    let track = ctx.refs.track(name)?;
    let t = ctx.project().track(track).context("track not found")?;
    ensure!(
        t.kind == cadenza_model::TrackKind::Instrument,
        "arpeggiator needs an instrument track"
    );
    let mut settings = t.arpeggiator.as_deref().cloned();
    let editing = EDIT.iter().any(|k| a.has(k));
    let switches = ["--off", "--on", "--clear"]
        .iter()
        .filter(|k| a.has(k))
        .count();
    ensure!(
        switches <= 1 && !(a.has("--clear") && editing),
        "use --clear alone, or select either --on or --off"
    );
    if switches > 0 || editing {
        if a.has("--clear") {
            settings = None;
        } else {
            let arp = settings.get_or_insert_default();
            if switches > 0 {
                arp.enabled = a.has("--on");
            }
            if let Some(mode) = a.get("--mode") {
                arp.mode = serde_json::from_value(json!(mode))?;
            }
            for (key, field) in [
                ("--rate", &mut arp.rate),
                ("--octaves", &mut arp.octaves),
                ("--swing", &mut arp.swing),
            ] {
                if let Some(v) = a.get(key) {
                    *field = number(v, key)?;
                }
            }
            if let Some(pattern) = a.get("--steps") {
                arp.steps = pattern
                    .split(',')
                    .map(|s| {
                        let mut fields = s.split(':');
                        let mut step = cadenza_model::ArpStep {
                            velocity: number(fields.next().unwrap_or_default(), "velocity")?,
                            ..Default::default()
                        };
                        if let Some(gate) = fields.next() {
                            step.gate = number(gate, "gate")?;
                        }
                        if let Some(pitch) = fields.next() {
                            step.transpose = number(pitch, "transpose")?;
                        }
                        ensure!(
                            fields.next().is_none(),
                            "expected velocity[:gate[:transpose]]"
                        );
                        Ok(step)
                    })
                    .collect::<Result<_>>()?;
            }
        }
        if settings.as_ref() != t.arpeggiator.as_deref() {
            execute(
                ctx,
                Command::SetArpeggiator {
                    track,
                    settings: settings.clone(),
                },
            )?;
        }
    }
    let text = settings.as_ref().map_or_else(
        || format!("{name} arp off"),
        |s| format!("{name} arp {}", json!(s)),
    );
    Ok(json!({"text": text,"track":name,"arpeggiator": settings}))
}

fn required<'a>(args: &'a Args, flag: &str) -> Result<&'a str> {
    args.get(flag).with_context(|| format!("missing {flag}"))
}

fn number<T: std::str::FromStr>(s: &str, name: &str) -> Result<T> {
    s.trim()
        .parse()
        .map_err(|_| error(2, format!("invalid {name} '{s}'")))
}

fn beat(s: &str) -> Result<f64> {
    let value = number::<f64>(s, "beat")?;
    // Keep headroom for clip + note + duration in tick arithmetic.
    ensure!(
        (0.0..=1.0e12).contains(&value),
        "invalid beat '{s}', expected a nonnegative position"
    );
    Ok(value)
}

fn duration(s: &str) -> Result<f64> {
    let value = beat(s)?;
    ensure!(
        Tick::from_beats(value) > Tick::ZERO,
        "duration '{s}' rounds to zero ticks"
    );
    Ok(value)
}

fn unit(s: &str, name: &str) -> Result<f64> {
    let v = number(s, name)?;
    ensure!((0.0..=1.0).contains(&v), "{name} must be in 0..=1");
    Ok(v)
}

fn db(s: &str) -> Result<f32> {
    let lower = s.to_ascii_lowercase();
    let v = number(lower.strip_suffix("db").unwrap_or(&lower), "gain")?;
    ensure!(
        (cadenza_model::validate::MIN_VOLUME_DB..=cadenza_model::validate::MAX_VOLUME_DB)
            .contains(&v),
        "gain must be -144..=12 dB"
    );
    Ok(v)
}

// Fractions are musical note values. A bare decimal already counts quarter beats.
fn grid(s: &str) -> Result<f64> {
    if let Some((num, den)) = s.split_once('/') {
        let n: u32 = number(num, "grid numerator")?;
        let d: u32 = number(den, "grid denominator")?;
        ensure!(
            n > 0 && d > 0,
            "grid numerator and denominator must be positive"
        );
        let value = 4.0 * f64::from(n) / f64::from(d);
        ensure!(
            Tick::from_beats(value) > Tick::ZERO,
            "grid rounds to zero ticks"
        );
        Ok(value)
    } else {
        duration(s)
    }
}

fn track_opt(ctx: &Context, args: &Args) -> Result<Option<TrackId>> {
    args.get("--track").map(|s| ctx.refs.track(s)).transpose()
}

fn find_clip(ctx: &Context, id: ClipId) -> Result<(TrackId, &Clip)> {
    ctx.project()
        .find_clip(id)
        .map(|(track, clip)| (track.id, clip))
        .ok_or_else(|| error(11, format!("unknown clip {}", ctx.refs.id(id))))
}

fn midi_clip(ctx: &Context, name: &str) -> Result<ClipId> {
    let id = ctx.refs.clip(name)?;
    ensure!(find_clip(ctx, id)?.1.is_midi(), "{name} is not a MIDI clip");
    Ok(id)
}

fn clip_summary(ctx: &Context, track: TrackId, clip: &Clip) -> Value {
    json!({
        "track": ctx.refs.id(track), "clip": ctx.refs.id(clip.id), "name": clip.name,
        "type": if clip.is_midi() { "midi" } else { "audio" },
        "start": clip.start.beats(), "length": clip.length.beats(),
        "note_count": clip.notes().len(), "muted": clip.muted, "linked": clip.link.is_some()
    })
}

fn clip_result(ctx: &mut Context, id: ClipId, action: &str) -> Result<Value> {
    ctx.refresh();
    let (track, c) = find_clip(ctx, id)?;
    let mut result = clip_summary(ctx, track, c);
    result["text"] = json!(format!(
        "{} {} {action} start={} length={}",
        ctx.refs.id(track),
        ctx.refs.id(id),
        c.start.beats(),
        c.length.beats()
    ));
    Ok(result)
}

fn execute(ctx: &mut Context, command: Command) -> Result<()> {
    ctx.session.document_mut().execute(command)?;
    Ok(())
}

fn require_file(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(error(
            20,
            format!("audio file not found: {}", path.display()),
        ));
    }
    Ok(())
}

fn audio_command(ctx: &mut Context, op: &str, a: &Args) -> Result<Value> {
    match op {
        "import" => {
            a.check(1, &["--track", "--at", "--name", "--gain"])?;
            let path = a.pos(0)?.trim().to_owned();
            let input = audio::ImportAudioArgs {
                track_id: track_opt(ctx, a)?,
                at_beats: a.get("--at").map(beat).transpose()?,
                gain_db: a.get("--gain").map(db).transpose()?,
                name: a.get("--name").map(str::to_owned),
                path,
            };
            require_file(Path::new(&input.path))?;
            let out = audio::import_audio(&mut ctx.session, input).map_err(audio_error)?;
            let mut result = clip_result(ctx, out.clip_id, "imported")?;
            result["created_track"] = json!(out.created_track);
            result["file"] = json!(out.file);
            Ok(result)
        }
        "info" => {
            a.check(1, &[])?;
            let name = a.pos(0)?;
            let mut input = audio::GetAudioInfoArgs::default();
            if name.starts_with('@') || name.parse::<ClipId>().is_ok() {
                let id = ctx.refs.clip(name)?;
                let ClipContent::Audio { file, .. } = &find_clip(ctx, id)?.1.content else {
                    bail!("{name} is not an audio clip");
                };
                require_file(file)?;
                input.clip_id = Some(id);
            } else {
                require_file(Path::new(name.trim()))?;
                input.path = Some(name.to_owned());
            }
            let out = audio::get_audio_info(&ctx.session, input).map_err(audio_error)?;
            let mut result = json!({"file":out.file});
            if let Some(c) = out.clip {
                result["clip"] = json!(ctx.refs.id(c.clip_id));
                result["audio"] = json!(c);
            }
            Ok(result)
        }
        "trim" => trim(ctx, a),
        "fade" => fade(ctx, a),
        "gain" => {
            a.check(2, &[])?;
            let clip = ctx.refs.clip(a.pos(0)?)?;
            let gain = db(a.pos(1)?)?;
            execute(
                ctx,
                Command::UpdateAudioClip {
                    clip,
                    patch: AudioClipPatch {
                        gain_db: Some(gain),
                        ..Default::default()
                    },
                },
            )?;
            Ok(json!({"clip":ctx.refs.id(clip), "gain_db":gain}))
        }
        "stretch" => {
            a.check(1, &["--ratio", "--semitones"])?;
            #[cfg(feature = "stretch")]
            {
                stretch(ctx, a)
            }
            #[cfg(not(feature = "stretch"))]
            {
                bail!("audio stretch needs a build with --features stretch")
            }
        }
        _ => bail!("expected audio import, info, trim, fade, gain or stretch"),
    }
}

fn audio_error(err: cadenza_mcp::McpError) -> anyhow::Error {
    match err {
        cadenza_mcp::McpError::Invalid(_) | cadenza_mcp::McpError::Io { .. } => {
            error(20, err.to_string())
        }
        _ => err.into(),
    }
}

fn fade(ctx: &mut Context, a: &Args) -> Result<Value> {
    a.check(1, &["--in", "--out", "--curve"])?;
    let clip_id = ctx.refs.clip(a.pos(0)?)?;
    let length = find_clip(ctx, clip_id)?.1.length;
    let curve = a
        .get("--curve")
        .map(|s| serde_json::from_value(json!(s.replace('-', "_"))))
        .transpose()?;
    let parse = |s: &str| -> Result<_> {
        let (seconds, beats) = if let Some(ms) = s.strip_suffix("ms") {
            (Some(beat(ms)? / 1000.0), None)
        } else if let Some(seconds) = s.strip_suffix('s') {
            (Some(beat(seconds)?), None)
        } else {
            let beats = beat(s)?;
            // Cadenza clamps a fade-out at project beat zero. Reject a longer
            // request here even when the clip itself starts at zero.
            ensure!(
                Tick::from_beats(beats) <= length,
                "fade exceeds clip length"
            );
            (None, Some(beats))
        };
        Ok(audio::FadeInput {
            seconds,
            beats,
            curve,
        })
    };
    let out = audio::set_clip_fades(
        &mut ctx.session,
        audio::SetClipFadesArgs {
            clip_id,
            fade_in: a.get("--in").map(parse).transpose()?,
            fade_out: a.get("--out").map(parse).transpose()?,
        },
    )?;
    Ok(json!({"clip":ctx.refs.id(clip_id), "fade_in":out.fade_in, "fade_out":out.fade_out}))
}

// Cadenza checks the sum of fades on add/set, but not when moving or resizing.
fn check_fades(ctx: &Context, c: &Clip, start: Tick, length: Tick) -> Result<()> {
    let (left, right) = c.fades();
    let needed = left.map_or(0.0, |f| f.seconds) + right.map_or(0.0, |f| f.seconds);
    let tempo = &ctx.project().tempo;
    let available = tempo.tick_to_seconds(start + length) - tempo.tick_to_seconds(start);
    ensure!(
        needed <= available + 1e-6,
        "shorten the audio fades to fit {available:.3} seconds"
    );
    Ok(())
}

fn trim(ctx: &mut Context, a: &Args) -> Result<Value> {
    a.check(1, &["--from", "--to"])?;
    ensure!(
        a.has("--from") || a.has("--to"),
        "trim needs --from and/or --to in clip-relative beats"
    );
    let clip = ctx.refs.clip(a.pos(0)?)?;
    let (_, c) = find_clip(ctx, clip)?;
    let ClipContent::Audio { offset_seconds, .. } = &c.content else {
        bail!("trim requires an audio clip")
    };
    let from = Tick::from_beats(beat(a.get("--from").unwrap_or("0"))?);
    let to = a
        .get("--to")
        .map(beat)
        .transpose()?
        .map(Tick::from_beats)
        .unwrap_or(c.length);
    ensure!(
        from < to && to <= c.length,
        "trim requires 0 <= from < to <= clip length"
    );
    let start = c.start + from;
    let length = to - from;
    check_fades(ctx, c, start, length)?;
    let tempo = &ctx.project().tempo;
    let offset = *offset_seconds + (tempo.tick_to_seconds(start) - tempo.tick_to_seconds(c.start));
    execute(
        ctx,
        Command::Batch {
            label: "Trim audio clip".into(),
            commands: vec![
                Command::UpdateAudioClip {
                    clip,
                    patch: AudioClipPatch {
                        offset_seconds: Some(offset),
                        ..Default::default()
                    },
                },
                Command::UpdateClip {
                    clip,
                    patch: ClipPatch {
                        start: Some(start),
                        length: Some(length),
                        ..Default::default()
                    },
                },
            ],
        },
    )?;
    let mut result = clip_result(ctx, clip, "trimmed")?;
    result["offset_seconds"] = json!(offset);
    Ok(result)
}

#[cfg(feature = "stretch")]
fn stretch(ctx: &mut Context, a: &Args) -> Result<Value> {
    use cadenza_audio_io::{self as io, AudioBuffer, ExportOptions, WavSampleFormat};
    let clip = ctx.refs.clip(a.pos(0)?)?;
    let (_, c) = find_clip(ctx, clip)?;
    let ClipContent::Audio {
        file,
        offset_seconds,
        gain_regions,
        notes,
        ..
    } = &c.content
    else {
        bail!("stretch requires an audio clip");
    };
    ensure!(notes.is_none(), "remove audio note edits before stretching");
    ensure!(
        a.has("--ratio") || a.has("--semitones"),
        "stretch needs --ratio or --semitones"
    );
    let ratio: f64 = number(a.get("--ratio").unwrap_or("1"), "ratio")?;
    let pitch: f32 = number(a.get("--semitones").unwrap_or("0"), "pitch shift")?;
    ensure!(
        io::stretch::STRETCH_RATIO_RANGE.contains(&ratio),
        "ratio must be 0.05..=20"
    );
    ensure!(
        io::stretch::PITCH_SEMITONES_RANGE.contains(&pitch),
        "semitones must be -48..=48"
    );
    require_file(file)?;
    let mut input = io::decode_file(file).map_err(|e| error(20, e.to_string()))?;
    let sr = input.sample_rate();
    let tempo = &ctx.project().tempo;
    let first = (offset_seconds * sr as f64).round() as usize;
    let frames = (c.duration_seconds(tempo) * sr as f64).round() as usize;
    ensure!(first < input.frames() && frames > 0, "empty source region");
    // Match playback of a clip extended past the file, including the silent tail.
    let samples = frames as f64 * input.num_channels() as f64 * ratio.max(1.0);
    ensure!(
        samples <= 100_000_000.0,
        "stretch a smaller selection (up to 100 million samples)"
    );
    // Gain regions use the original file's clock, including any trimmed head.
    if !gain_regions.is_empty() {
        cadenza_engine::apply_clip_gains(&mut input, gain_regions);
    }
    let mut region = AudioBuffer::silence(sr, input.num_channels(), frames)?;
    let count = frames.min(input.frames() - first);
    for (i, channel) in input.channels().iter().enumerate() {
        region.channel_mut(i)[..count].copy_from_slice(&channel[first..first + count]);
    }
    drop(input);
    let output = io::stretch_and_shift(&region, ratio, pitch)?;
    let length =
        tempo.seconds_to_tick(tempo.tick_to_seconds(c.start) + output.duration_seconds()) - c.start;
    ensure!(length > Tick::ZERO, "output is shorter than one tick");
    check_fades(ctx, c, c.start, length)?;
    let dir = ctx.home.join("audio");
    std::fs::create_dir_all(&dir)?;
    let temp = tempfile::Builder::new()
        .prefix("stretch-")
        .suffix(".wav")
        .tempfile_in(dir.canonicalize()?)?;
    io::export(
        &output,
        temp.path(),
        &ExportOptions::wav(WavSampleFormat::Float32),
    )?;
    let path = temp.path().to_owned();
    let mut commands = vec![
        Command::UpdateAudioClip {
            clip,
            patch: AudioClipPatch {
                file: Some(path.clone()),
                offset_seconds: Some(0.0),
                ..Default::default()
            },
        },
        Command::UpdateClip {
            clip,
            patch: ClipPatch {
                length: Some(length),
                ..Default::default()
            },
        },
    ];
    if !gain_regions.is_empty() {
        commands.push(Command::SetClipGainRegions {
            clip,
            regions: vec![],
        });
    }
    execute(
        ctx,
        Command::Batch {
            label: "Stretch audio clip".into(),
            commands,
        },
    )?;
    temp.keep()?;
    let mut result = clip_result(ctx, clip, "stretched")?;
    result["file"] = json!(path);
    Ok(result)
}

fn clip_command(ctx: &mut Context, op: &str, a: &Args) -> Result<Value> {
    if op == "list" {
        a.check(1, &["--track"])?;
        ensure!(
            a.optional(0).is_none() || !a.has("--track"),
            "specify one track"
        );
        let target = a
            .optional(0)
            .or(a.get("--track"))
            .map(|s| ctx.refs.track(s))
            .transpose()?;
        let mut clips = Vec::new();
        for t in ctx
            .project()
            .tracks
            .iter()
            .filter(|t| target.is_none_or(|id| id == t.id))
        {
            clips.extend(t.clips.iter().map(|c| clip_summary(ctx, t.id, c)));
        }
        return Ok(json!({"clips":clips, "total":clips.len()}));
    }
    let id = ctx.refs.clip(a.pos(0)?)?;
    let (track, c) = find_clip(ctx, id)?;
    let mut output_id = id;
    match op {
        "info" => {
            a.check(1, &[])?;
            let mut out = clip_summary(ctx, track, c);
            out["linked_clips"] = json!(
                ctx.project()
                    .link_siblings(id)
                    .into_iter()
                    .filter(|&other| other != id)
                    .map(|other| ctx.refs.id(other))
                    .collect::<Vec<_>>()
            );
            return Ok(out);
        }
        "duplicate" => {
            a.check(1, &["--at", "--track", "--linked"])?;
            let start = beat(required(a, "--at")?)?;
            let dest = track_opt(ctx, a)?.unwrap_or(track);
            if a.has("--linked") {
                output_id = clips::duplicate_clip(
                    &mut ctx.session,
                    clips::DuplicateClipArgs {
                        clip_id: id,
                        track_id: Some(dest),
                        linked: true,
                        to_beat: start,
                    },
                )?
                .clip_id;
            } else {
                // Preserve mute and controller lanes. Short linked instances may contain
                // notes from a longer sibling that an independent clip cannot hold.
                let mut copy = Clip {
                    id: ClipId::new(),
                    start: Tick::from_beats(start),
                    link: None,
                    take: None,
                    ..c.clone()
                };
                if let ClipContent::Midi { notes, .. } = &mut copy.content {
                    notes.retain(|n| n.start < copy.length);
                    for n in notes {
                        n.id = NoteId::new();
                    }
                }
                output_id = copy.id;
                execute(
                    ctx,
                    Command::AddClip {
                        track: dest,
                        clip: copy,
                    },
                )?;
            }
        }
        "split" => {
            a.check(1, &["--at"])?;
            ensure!(
                c.take.is_none(),
                "cannot split a single take within a take group"
            );
            let at = Tick::from_beats(beat(required(a, "--at")?)?);
            // The engine drops a fade if a cut crosses it, and can leave an
            // overlong fade-in on the left. Ask for explicit fade changes first.
            let (fade_in, fade_out) = c.fades();
            let time = |t| ctx.project().tempo.tick_to_seconds(t);
            ensure!(
                fade_in.is_none_or(|f| f.seconds < time(at) - time(c.start))
                    && fade_out.is_none_or(|f| f.seconds < time(c.end()) - time(at)),
                "split inside the unfaded region or shorten the fades first"
            );
            output_id = ClipId::new();
            let commands = cadenza_model::takes::split_clip(ctx.project(), id, at, output_id, None)
                .context("--at must be inside the clip in project beats")?;
            execute(
                ctx,
                Command::Batch {
                    label: "Split clip".into(),
                    commands,
                },
            )?;
        }
        "unlink" => {
            a.check(1, &[])?;
            let command = cadenza_model::links::make_unique(ctx.project(), id)
                .context("clip is already independent")?;
            execute(ctx, command)?;
        }
        "move" => {
            a.check(1, &["--at", "--track"])?;
            let start_beat = a.get("--at").map(beat).transpose()?;
            let track_id = track_opt(ctx, a)?;
            if let Some(start) = start_beat {
                check_fades(ctx, c, Tick::from_beats(start), c.length)?;
            }
            clips::move_clip(
                &mut ctx.session,
                clips::MoveClipArgs {
                    clip_id: id,
                    start_beat,
                    track_id,
                },
            )?;
        }
        "resize" => {
            a.check(1, &["--length"])?;
            let length_beats = duration(required(a, "--length")?)?;
            check_fades(ctx, c, c.start, Tick::from_beats(length_beats))?;
            clips::resize_clip(
                &mut ctx.session,
                clips::ResizeClipArgs {
                    clip_id: id,
                    length_beats,
                },
            )?;
        }
        "delete" => {
            a.check(1, &[])?;
            clips::delete_clip(&mut ctx.session, clips::DeleteClipArgs { clip_id: id })?;
            return Ok(json!({"track":ctx.refs.id(track), "clip":ctx.refs.id(id), "deleted":true}));
        }
        "rename" | "mute" | "unmute" => {
            let mut patch = ClipPatch::default();
            if op == "rename" {
                a.check(2, &[])?;
                patch.name = Some(a.pos(1)?.to_owned());
            } else {
                a.check(1, &[])?;
                patch.muted = Some(op == "mute");
            }
            execute(ctx, Command::UpdateClip { clip: id, patch })?;
        }
        _ => bail!(
            "expected clip list, info, duplicate, split, unlink, move, resize, delete, rename, mute or unmute"
        ),
    }
    let mut result = clip_result(ctx, output_id, op)?;
    if id != output_id {
        result["source"] = json!(ctx.refs.id(id));
    }
    Ok(result)
}

// Cadenza parses note octaves as i32, then multiplies by 12 without checking overflow.
fn check_octave(s: &str) -> Result<()> {
    if let Ok(note) = cadenza_theory::parse_note_name(s) {
        ensure!(
            (-2..=10).contains(&note.octave),
            "invalid MIDI octave in '{s}'"
        );
    }
    Ok(())
}

fn pitch(s: &str) -> Result<u8> {
    check_octave(s)?;
    Ok(cadenza_theory::parse_pitch(s)?)
}

fn velocity(s: &str) -> Result<f32> {
    let v: u8 = number(s, "velocity")?;
    ensure!(v <= 127, "velocity must be an integer in 0..=127");
    Ok(f32::from(v) / 127.0)
}

fn note_input(raw: &str) -> Result<clips::NoteInput> {
    let fields = raw.split(',').map(str::trim).collect::<Vec<_>>();
    let [key, start, length, vel] = fields.as_slice() else {
        bail!("expected --note pitch,start,length,velocity");
    };
    Ok(clips::NoteInput {
        pitch: PitchInput(pitch(key)?),
        start: beat(start)?,
        length: duration(length)?,
        velocity: Some(velocity(vel)?),
        bend: None,
        pressure: None,
        timbre: None,
    })
}

fn add_midi_clip(ctx: &mut Context, a: &Args) -> Result<Value> {
    a.check(1, &["--start", "--length", "--name", "--note"])?;
    let input = clips::AddMidiClipArgs {
        track_id: ctx.refs.track(a.pos(0)?)?,
        start_beat: beat(a.get("--start").unwrap_or("0"))?,
        length_beats: duration(required(a, "--length")?)?,
        name: a.get("--name").map(str::to_owned),
        notes: a
            .all("--note")
            .into_iter()
            .map(note_input)
            .collect::<Result<_>>()?,
    };
    let id = clips::add_midi_clip(&mut ctx.session, input)?.clip_id;
    clip_result(ctx, id, "created")
}

fn notes(ctx: &mut Context, action: &str, a: &Args) -> Result<Value> {
    let clip_id = midi_clip(ctx, a.pos(0)?)?;
    let clip = ctx.refs.id(clip_id);
    match action {
        "list" => list_notes(ctx, clip_id, a),
        "add" => {
            a.check(1, &["--note"])?;
            let notes = a
                .all("--note")
                .into_iter()
                .map(note_input)
                .collect::<Result<Vec<_>>>()?;
            ensure!(!notes.is_empty(), "use --note pitch,start,length,velocity");
            let out = clips::add_notes(&mut ctx.session, clips::AddNotesArgs { clip_id, notes })?;
            ctx.refresh();
            let ids = out
                .note_ids
                .iter()
                .map(|&id| ctx.refs.note_id(clip_id, id))
                .collect::<Vec<_>>();
            Ok(json!({"clip":clip, "added":ids.len(), "note_ids":ids,
                "text":format!("{clip} added={} {}", ids.len(), ids.iter().take(6).cloned().collect::<Vec<_>>().join(" "))}))
        }
        "remove" | "delete" => {
            a.check(2, &["--id", "--all"])?;
            let all = a.has("--all");
            let note_ids = a
                .optional(1)
                .into_iter()
                .chain(a.all("--id"))
                .map(|s| ctx.refs.note(clip_id, s))
                .collect::<Result<Vec<_>>>()?;
            ensure!(all == note_ids.is_empty(), "specify note IDs or --all");
            let count = if all {
                find_clip(ctx, clip_id)?.1.notes().len()
            } else {
                note_ids.len()
            };
            clips::remove_notes(
                &mut ctx.session,
                clips::RemoveNotesArgs {
                    clip_id,
                    note_ids,
                    all,
                },
            )?;
            Ok(json!({"clip":clip, "removed":count}))
        }
        "edit" | "update" | "set" => {
            a.check(
                2,
                &[
                    "--id",
                    "--pitch",
                    "--start",
                    "--length",
                    "--velocity",
                    "--bend",
                    "--pressure",
                    "--timbre",
                ],
            )?;
            ensure!(
                a.all("--id").len() + usize::from(a.optional(1).is_some()) == 1,
                "provide one note ID"
            );
            let id = ctx.refs.note(
                clip_id,
                a.optional(1).or(a.get("--id")).context("missing note ID")?,
            )?;
            let patch = note_patch(id, a)?;
            execute(
                ctx,
                Command::UpdateNotes {
                    clip: clip_id,
                    notes: vec![patch],
                },
            )?;
            Ok(json!({"clip":clip, "note":ctx.refs.note_id(clip_id, id)}))
        }
        _ => bail!("expected midi notes add, list, set or remove"),
    }
}

fn point(raw: &str) -> Result<(f64, f32)> {
    let (at, v) = raw.split_once(',').context("expected beat,value")?;
    let v: f32 = number(v, "point value")?;
    ensure!(v.is_finite(), "point value must be finite");
    Ok((beat(at)?, v))
}

fn note_patch(id: NoteId, a: &Args) -> Result<NotePatch> {
    use cadenza_model::NoteExpression;
    let flags = [
        "--pitch",
        "--start",
        "--length",
        "--velocity",
        "--bend",
        "--pressure",
        "--timbre",
    ];
    ensure!(
        flags.iter().any(|flag| a.has(flag)),
        "provide a note property to change"
    );
    let curve = |flag: &str| -> Result<Vec<(f64, f32)>> {
        let points = a.all(flag);
        if points == ["clear"] {
            return Ok(Vec::new());
        }
        // MCP samples a segment every 1/64 beat. Bound work before interpolation.
        points
            .into_iter()
            .map(|s| {
                let (at, value) = point(s)?;
                ensure!(at <= 4096.0, "curve points cannot exceed 4096 beats");
                ensure!(
                    value.abs() <= cadenza_model::MAX_NOTE_BEND,
                    "bend exceeds 48 semitones"
                );
                Ok((at, value))
            })
            .collect()
    };
    let expression = |flag: &str, kind| -> Result<_> {
        if !a.has(flag) {
            return Ok(None);
        }
        let points = curve(flag)?
            .into_iter()
            .map(|(at_beats, value)| clips::ValueInput { at_beats, value })
            .collect::<Vec<_>>();
        Ok(Some(clips::value_points(&points, kind)?))
    };
    let bend = if a.has("--bend") {
        let points = curve("--bend")?
            .into_iter()
            .map(|(at_beats, semitones)| clips::BendInput {
                at_beats,
                semitones,
            })
            .collect::<Vec<_>>();
        Some(clips::bend_points(&points)?)
    } else {
        None
    };
    Ok(NotePatch {
        id,
        pitch: a.get("--pitch").map(pitch).transpose()?,
        velocity: a.get("--velocity").map(velocity).transpose()?,
        start: a
            .get("--start")
            .map(beat)
            .transpose()?
            .map(Tick::from_beats),
        length: a
            .get("--length")
            .map(duration)
            .transpose()?
            .map(Tick::from_beats),
        bend,
        pressure: expression("--pressure", NoteExpression::Pressure)?,
        timbre: expression("--timbre", NoteExpression::Timbre)?,
    })
}

fn page(a: &Args) -> Result<(usize, usize)> {
    let offset = number(a.get("--offset").unwrap_or("0"), "offset")?;
    let limit = number(a.get("--limit").unwrap_or("32"), "limit")?;
    ensure!((1..=1024).contains(&limit), "limit must be 1..=1024");
    Ok((offset, limit))
}

fn list_notes(ctx: &Context, clip: ClipId, a: &Args) -> Result<Value> {
    a.check(
        1,
        &[
            "--offset", "--limit", "--fields", "--bars", "--from", "--to",
        ],
    )?;
    let (offset, limit) = page(a)?;
    let (_, c) = find_clip(ctx, clip)?;
    let (from, to) = if let Some(bars) = a.get("--bars") {
        ensure!(
            !a.has("--from") && !a.has("--to"),
            "use --bars or --from/--to"
        );
        let (first, last) = bars.split_once(':').context("--bars expects FIRST:LAST")?;
        let first = number::<u32>(first, "first bar")?;
        let last = number::<u32>(last, "last bar")?;
        ensure!(
            first > 0 && last >= first,
            "bars start at 1 and must be ordered"
        );
        let meter = ctx.project().meter();
        (
            meter.bar_start(i64::from(first) - 1) - c.start,
            meter.bar_start(last.into()) - c.start,
        )
    } else {
        let lo = a
            .get("--from")
            .map(beat)
            .transpose()?
            .map(Tick::from_beats)
            .unwrap_or(Tick::ZERO);
        let hi = a
            .get("--to")
            .map(beat)
            .transpose()?
            .map(Tick::from_beats)
            .unwrap_or(Tick(i64::MAX));
        ensure!(lo < hi, "expected --from < --to");
        (lo, hi)
    };
    let fields = a
        .get("--fields")
        .unwrap_or("id,pitch,start,length,velocity")
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    for (index, &f) in fields.iter().enumerate() {
        ensure!(!fields[..index].contains(&f), "repeated note field '{f}'");
        ensure!(
            matches!(
                f,
                "id" | "ref"
                    | "pitch"
                    | "name"
                    | "start"
                    | "length"
                    | "duration"
                    | "velocity"
                    | "bend"
                    | "pressure"
                    | "timbre"
            ),
            "unknown note field '{f}'"
        );
    }
    // Cadenza keeps the notes sorted by (start, pitch, id), including linked clips.
    let all = c.notes();
    let rows = &all[all.partition_point(|n| n.start < from)..all.partition_point(|n| n.start < to)];
    let total = rows.len();
    let end = offset.saturating_add(limit).min(total);
    let next = (end < total).then_some(end);
    let short = ctx.refs.id(clip);
    let mut text = format!(
        "{short} total={total} offset={offset}\n{}",
        fields.join(",")
    );
    let mut notes = Vec::new();
    for n in &rows[offset.min(total)..end] {
        let mut row = json!({});
        for &field in &fields {
            row[field] = match field {
                "id" | "ref" => json!(ctx.refs.note_id(clip, n.id)),
                "pitch" => json!(n.pitch),
                "name" => json!(cadenza_theory::format_pitch(n.pitch, false)),
                "start" => json!(n.start.beats()),
                "length" | "duration" => json!(n.length.beats()),
                "velocity" => json!((n.velocity * 127.0).round() as u8),
                "bend" => json!(clips::bend_shape(&n.bend)),
                "pressure" => json!(clips::value_shape(&n.pressure)),
                "timbre" => json!(clips::value_shape(&n.timbre)),
                _ => unreachable!(),
            };
        }
        text.push('\n');
        text.push_str(
            &fields
                .iter()
                .map(|&f| match &row[f] {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
        );
        notes.push(row);
    }
    Ok(
        json!({"clip":short,"offset":offset,"limit":limit,"total":total,"next_offset":next,"notes":notes,"text":text}),
    )
}

fn transform(ctx: &mut Context, op: &str, a: &Args) -> Result<Value> {
    let clip_id = midi_clip(ctx, a.pos(0)?)?;
    let mut result = json!({"clip":ctx.refs.id(clip_id)});
    match op {
        "quantize" => {
            a.check(1, &["--grid", "--strength"])?;
            let grid_beats = grid(a.get("--grid").unwrap_or("1/16"))?;
            let strength = unit(a.get("--strength").unwrap_or("1"), "strength")?;
            clips::quantize_notes(
                &mut ctx.session,
                clips::QuantizeNotesArgs {
                    clip_id,
                    grid_beats,
                    strength,
                },
            )?;
            result["grid_beats"] = json!(grid_beats);
            result["strength"] = json!(strength);
        }
        "transpose" => {
            a.check(2, &["--semitones", "--id"])?;
            ensure!(
                !a.has("--semitones") || a.optional(1).is_none(),
                "specify semitones once"
            );
            let semitones = number(
                a.optional(1)
                    .or(a.get("--semitones"))
                    .context("missing semitones")?,
                "semitones",
            )?;
            ensure!(
                (-127..=127).contains(&semitones),
                "semitones must be -127..=127"
            );
            let note_ids = a
                .all("--id")
                .into_iter()
                .map(|s| ctx.refs.note(clip_id, s))
                .collect::<Result<_>>()?;
            clips::transpose_notes(
                &mut ctx.session,
                clips::TransposeNotesArgs {
                    clip_id,
                    note_ids,
                    semitones,
                },
            )?;
            result["semitones"] = json!(semitones);
        }
        "humanize" => {
            a.check(1, &["--timing", "--velocity", "--seed"])?;
            let timing_beats = beat(a.get("--timing").unwrap_or("0.02"))?;
            let velocity = velocity(a.get("--velocity").unwrap_or("6"))?;
            let seed = number(a.get("--seed").unwrap_or("0"), "seed")?;
            clips::humanize_notes(
                &mut ctx.session,
                clips::HumanizeNotesArgs {
                    clip_id,
                    timing_beats,
                    velocity,
                    seed,
                },
            )?;
            result["seed"] = json!(seed);
        }
        _ => unreachable!(),
    }
    Ok(result)
}

fn controller(ctx: &mut Context, a: &Args) -> Result<Value> {
    let action = a.pos(0)?;
    let clip_id = midi_clip(ctx, a.pos(1)?)?;
    let controller = a.pos(2)?.to_owned();
    let clip = ctx.refs.id(clip_id);
    match action {
        "list" => {
            a.check(3, &["--offset", "--limit"])?;
            let (offset, limit) = page(a)?;
            let lane: cadenza_model::Controller =
                controller.parse().map_err(|e: String| error(2, e))?;
            let points = find_clip(ctx, clip_id)?
                .1
                .controller(lane)
                .map_or(&[][..], |lane| &lane.points);
            let total = points.len();
            let end = offset.saturating_add(limit).min(total);
            let events = points[offset.min(total)..end]
                .iter()
                .map(|p| json!({"beat":p.tick.beats(),"value":p.value}))
                .collect::<Vec<_>>();
            Ok(
                json!({"clip":clip, "controller":lane.to_string(), "events":events,
                "offset":offset,"limit":limit,"total":total,"next_offset":(end < total).then_some(end)}),
            )
        }
        "set" | "clear" => {
            let events = if action == "clear" {
                a.check(3, &[])?;
                Vec::new()
            } else {
                a.check(3, &["--point", "--merge"])?;
                ensure!(a.has("--point"), "use --point beat,value");
                a.all("--point")
                    .into_iter()
                    .map(|s| {
                        let (beat, value) = point(s)?;
                        Ok(controllers::ControllerEventInput { beat, value })
                    })
                    .collect::<Result<_>>()?
            };
            let output = controllers::set_controller_events(
                &mut ctx.session,
                controllers::SetControllerEventsArgs {
                    clip_id,
                    controller,
                    events,
                    replace: Some(!a.has("--merge")),
                },
            )?;
            Ok(json!({"clip":clip,"controller":output.controller,"event_count":output.event_count}))
        }
        _ => bail!("expected midi cc set, list or clear"),
    }
}

fn import_midi(ctx: &mut Context, a: &Args) -> Result<Value> {
    use cadenza_midi_io::{ImportOptions, ImportTarget, import_smf};
    a.check(
        1,
        &["--track", "--at", "--split-by-channel", "--notes-only"],
    )?;
    let track = track_opt(ctx, a)?;
    let position = Tick::from_beats(beat(a.get("--at").unwrap_or("0"))?);
    ensure!(
        track.is_none() || !a.has("--split-by-channel"),
        "--split-by-channel creates new tracks"
    );
    let options = ImportOptions {
        target: match track {
            Some(track) => ImportTarget::ExistingTrack { track, position },
            None => ImportTarget::NewTracks,
        },
        split_by_channel: a.has("--split-by-channel"),
    };
    let path = Path::new(a.pos(0)?);
    ensure!(path.is_file(), "missing MIDI file {}", path.display());
    let bytes = std::fs::read(path)?;
    ensure!(
        bytes.starts_with(b"MThd") && bytes.len() >= 14 && bytes[12..14] != [0, 0],
        "expected a standard MIDI file with nonzero time division"
    );
    ensure!(
        u16::from_be_bytes([bytes[8], bytes[9]]) <= 1,
        "expected SMF type 0 or 1"
    );
    let imported = std::panic::catch_unwind(|| import_smf(&bytes, &options))
        .map_err(|_| error(2, "malformed MIDI file"))??;
    let Command::Batch {
        label,
        mut commands,
    } = imported.command
    else {
        bail!("unexpected MIDI import result")
    };
    if a.has("--notes-only") {
        commands.retain(|c| matches!(c, Command::AddTrack { .. } | Command::AddClip { .. }));
    }
    let mut ids = Vec::new();
    let mut tempos = 0;
    let mut markers = 0;
    let mut meters = 0;
    for command in &mut commands {
        match command {
            Command::AddTrack { track, .. } => {
                for clip in &mut track.clips {
                    clip.start = position;
                    ids.push(clip.id);
                }
            }
            Command::AddClip { clip, .. } => ids.push(clip.id),
            Command::SetTempo { .. } => tempos += 1,
            Command::SetTimeSignature { .. } => meters += 1,
            Command::AddMarker { .. } => markers += 1,
            _ => {}
        }
    }
    ensure!(!commands.is_empty(), "nothing to import");
    execute(ctx, Command::Batch { label, commands })?;
    ctx.refresh();
    let mut tracks = Vec::new();
    for id in ids {
        let (track, c) = find_clip(ctx, id)?;
        tracks.push(clip_summary(ctx, track, c));
    }
    let mut result = json!({"tracks":tracks, "tempo_points":tempos,"meter_points":meters,"markers":markers,
        "warnings":imported.warnings});
    if let Some(first) = tracks.first() {
        result["track"] = first["track"].clone();
        result["clip"] = first["clip"].clone();
    }
    Ok(result)
}

fn export_midi(ctx: &Context, a: &Args) -> Result<Value> {
    a.check(1, &["--track", "--clip", "--mpe", "--force"])?;
    let track_id = track_opt(ctx, a)?;
    let clip_id = a.get("--clip").map(|s| midi_clip(ctx, s)).transpose()?;
    ensure!(
        track_id.is_none() || clip_id.is_none(),
        "choose --track or --clip"
    );
    let path = Path::new(a.pos(0)?);
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi")),
        "MIDI export path must end in .mid or .midi"
    );
    // Stage alongside the target so an I/O failure never truncates an earlier export.
    let folder = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = tempfile::Builder::new()
        .suffix(".mid")
        .tempfile_in(folder)?;
    let out = midi::export_midi(
        &ctx.session,
        midi::ExportMidiArgs {
            track_id,
            clip_id,
            mpe: a.has("--mpe"),
            path: file
                .path()
                .to_str()
                .context("MIDI path must be UTF-8")?
                .to_owned(),
        },
    )?;
    // MCP reports the model's note count, including muted clips and shared
    // notes past a shorter link's end. Count the events that made it to disk.
    let smf = cadenza_midi_io::parse_smf(&std::fs::read(file.path())?)?;
    let notes: usize = smf.tracks.iter().map(|track| track.notes.len()).sum();
    let tracks = smf
        .tracks
        .iter()
        .filter(|t| !t.notes.is_empty() || !t.other_events.is_empty())
        .count();
    ensure!(tracks > 0, "no MIDI events to export");
    file.as_file().sync_all()?;
    if a.has("--force") {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)
            .context("could not write MIDI, use --force to replace an existing file")?;
    }
    Ok(json!({"path":path,"tracks":tracks,"notes":notes,"warnings":out.warnings}))
}

fn compose_command(ctx: &mut Context, op: &str, a: &Args) -> Result<Value> {
    match op {
        "scale" => {
            a.check(1, &[])?;
            Ok(json!(compose::scale_info(compose::ScaleInfoArgs {
                scale: a.pos(0)?.to_owned()
            })?))
        }
        "snap" => {
            a.check(2, &[])?;
            let clip_id = midi_clip(ctx, a.pos(0)?)?;
            let scale = a.pos(1)?.to_owned();
            compose::snap_to_scale(
                &mut ctx.session,
                compose::SnapToScaleArgs { clip_id, scale },
            )?;
            Ok(json!({"clip":ctx.refs.id(clip_id), "scale":a.pos(1)?}))
        }
        "chords" | "pattern" | "drums" => {
            let track = ctx.refs.track(a.pos(0)?)?;
            ensure!(
                !a.has("--at") || !a.has("--start"),
                "specify a single start beat"
            );
            let start = beat(a.get("--at").or(a.get("--start")).unwrap_or("0"))?;
            if op == "chords" {
                chords(ctx, track, start, a)
            } else {
                drums(ctx, track, start, a)
            }
        }
        _ => bail!("expected compose chords, pattern, drums, scale or snap"),
    }
}

fn chords(ctx: &mut Context, track: TrackId, start: f64, a: &Args) -> Result<Value> {
    use cadenza_theory::{self as theory, ArpDirection, CompPattern, PatternOptions, VoicingStyle};
    a.check(
        2,
        &[
            "--at",
            "--start",
            "--progression",
            "--key",
            "--beats",
            "--durations",
            "--voicing",
            "--pattern",
            "--rate",
            "--center",
            "--velocity",
            "--no-bass",
            "--bass-octave",
            "--repeat",
        ],
    )?;
    ensure!(
        !a.has("--progression") || a.optional(1).is_none(),
        "provide the progression once"
    );
    let progression = a
        .optional(1)
        .or(a.get("--progression"))
        .context("missing chord progression")?;
    let chords = if let Some(key) = a.get("--key") {
        theory::parse_roman_progression(progression, &theory::Scale::parse(key)?)?
    } else {
        progression
            .split(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '|' | ','))
            .filter(|s| !s.is_empty())
            .map(theory::Chord::parse)
            .collect::<theory::Result<Vec<_>>>()?
    };
    let repeat: u32 = number(a.get("--repeat").unwrap_or("1"), "repeat")?;
    let count = chords.len();
    ensure!(
        count > 0 && repeat > 0 && (count as u64) * u64::from(repeat) <= 16384,
        "expected 1..=16384 chords including repeats"
    );
    ensure!(
        !a.has("--beats") || !a.has("--durations"),
        "use --beats or --durations"
    );
    let durations = if let Some(values) = a.get("--durations") {
        values
            .split(',')
            .map(duration)
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![duration(a.get("--beats").unwrap_or("4"))?; count]
    };
    ensure!(
        durations.len() == count,
        "expected one duration for each of {count} chords"
    );
    let total = durations.iter().sum::<f64>() * f64::from(repeat);
    ensure!(total <= 1.0e12, "progression too long");
    let rate = a.get("--rate").map(grid).transpose()?;
    let arp = |direction| CompPattern::Arpeggio {
        direction,
        rate_beats: rate.unwrap_or(0.25),
    };
    let pattern = match a
        .get("--pattern")
        .unwrap_or("sustain")
        .replace('_', "-")
        .as_str()
    {
        "sustain" => CompPattern::Sustain,
        "strum" => CompPattern::Strum,
        "pulse" => CompPattern::Pulse {
            rate_beats: rate.unwrap_or(0.5),
        },
        "arpeggio-up" => arp(ArpDirection::Up),
        "arpeggio-down" => arp(ArpDirection::Down),
        "arpeggio-updown" => arp(ArpDirection::UpDown),
        _ => bail!("expected sustain, strum, pulse, arpeggio-up, arpeggio-down or arpeggio-updown"),
    };
    match pattern {
        CompPattern::Pulse { rate_beats } | CompPattern::Arpeggio { rate_beats, .. } => {
            ensure!(
                rate_beats >= 0.01,
                "minimum pulse or arpeggio rate is 0.01 beats"
            );
            ensure!(
                total / rate_beats <= 65536.0,
                "use at most 65536 pulse or arpeggio steps"
            );
        }
        _ => ensure!(rate.is_none(), "--rate applies to pulse and arpeggios"),
    }
    let style: VoicingStyle = serde_json::from_value(json!(a.get("--voicing").unwrap_or("close")))?;
    let options = PatternOptions {
        center: pitch(a.get("--center").unwrap_or("C4"))?,
        velocity: a
            .get("--velocity")
            .map(velocity)
            .transpose()?
            .unwrap_or(0.8),
        include_bass: !a.has("--no-bass"),
        bass_octave: number(a.get("--bass-octave").unwrap_or("2"), "bass octave")?,
    };
    ensure!(
        (-1..=9).contains(&options.bass_octave),
        "bass octave must be -1..=9"
    );
    ensure!(
        !a.has("--no-bass") || !a.has("--bass-octave"),
        "cannot set an octave with --no-bass"
    );

    let pairs = chords
        .iter()
        .cloned()
        .zip(durations)
        .cycle()
        .take(count * repeat as usize)
        .collect::<Vec<_>>();
    // Theory works in fractional beats. A triplet loop can end one floating-point
    // step before the chord boundary, leaving an extra zero-tick event.
    let length = Tick::from_beats(total);
    let events = theory::progression_to_notes(&pairs, style, pattern, &options);
    let notes = events.into_iter().filter_map(|n| {
        let start = Tick::from_beats(n.start_beats);
        let end = Tick::from_beats(n.start_beats + n.length_beats).min(length);
        (end > start).then(|| cadenza_model::Note::new(n.pitch, start, end - start, n.velocity))
    });
    let clip = Clip::midi("Chords", Tick::from_beats(start), length).with_notes(notes);
    ensure!(!clip.notes().is_empty(), "progression produced no notes");
    let id = clip.id;
    execute(ctx, Command::AddClip { track, clip })?;
    let mut result = clip_result(ctx, id, "chords")?;
    result["chords"] = json!(chords.iter().map(|c| &c.symbol).collect::<Vec<_>>());
    Ok(result)
}

fn drums(ctx: &mut Context, track_id: TrackId, start_beat: f64, a: &Args) -> Result<Value> {
    a.check(
        1,
        &[
            "--at",
            "--start",
            "--bars",
            "--steps-per-beat",
            "--swing",
            "--lane",
        ],
    )?;
    let bars: u32 = number(a.get("--bars").unwrap_or("1"), "bars")?;
    let steps: u32 = number(a.get("--steps-per-beat").unwrap_or("4"), "steps per beat")?;
    ensure!(
        bars > 0 && (1..=960).contains(&steps),
        "bars must be positive and steps per beat 1..=960"
    );
    let swing = unit(a.get("--swing").unwrap_or("0"), "swing")?;
    let mut lanes = BTreeMap::new();
    for spec in a.all("--lane") {
        let (name, pattern) = spec
            .split_once('=')
            .context("expected --lane NAME=PATTERN")?;
        let name = name.trim();
        ensure!(!name.is_empty(), "empty lane name");
        check_octave(name)?;
        ensure!(
            pattern
                .chars()
                .all(|c| matches!(c, 'X' | 'x' | 'o' | '.' | '-' | '|' | ' ')),
            "drum steps must use X, x, o, . or -"
        );
        ensure!(
            lanes.insert(name.to_owned(), pattern.to_owned()).is_none(),
            "duplicate lane '{name}'"
        );
    }
    let meter = ctx.project().meter();
    let start = Tick::from_beats(start_beat);
    let end = meter.tick_at_bar_position(meter.bar_position(start) + f64::from(bars));
    let per_lane = ((end - start).beats() * f64::from(steps)).round();
    ensure!(
        !lanes.is_empty() && per_lane >= 1.0 && per_lane * lanes.len() as f64 <= 262144.0,
        "expected 1..=262144 total drum steps"
    );
    let out = compose::write_drum_pattern(
        &mut ctx.session,
        compose::WriteDrumPatternArgs {
            track_id,
            start_beat,
            bars,
            steps_per_beat: Some(steps),
            swing: Some(swing),
            lanes,
        },
    )?;
    let mut result = clip_result(ctx, out.clip_id, "pattern")?;
    if !out.warnings.is_empty() {
        let mut text = result["text"].as_str().unwrap_or_default().to_owned();
        for warning in &out.warnings {
            text.push_str(&format!("\nwarning: {warning}"));
        }
        result["text"] = json!(text);
    }
    result["warnings"] = json!(out.warnings);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadenza_model::{Track, TrackKind};

    fn session(home: &Path) -> Context {
        let mut ctx = Context {
            home: home.to_owned(),
            session: cadenza_mcp::Session::with_plugin_cache(home.join("plugins.json")),
            epoch: 1,
            rev: 0,
            refs: Default::default(),
        };
        execute(
            &mut ctx,
            Command::AddTrack {
                track: Track::new("Bass", TrackKind::Instrument),
                index: None,
            },
        )
        .unwrap();
        ctx.refresh();
        ctx
    }

    async fn cmd(ctx: &mut Context, command: &str) -> Result<Value> {
        let result = run(ctx, &shell_words::split(command)?).await?;
        ctx.project().validate()?;
        ctx.refresh();
        Ok(result)
    }

    #[tokio::test]
    async fn arp_keeps_pattern_when_bypassed_and_validates_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let a = cmd(
            &mut ctx,
            "midi arp @t1 --mode up_down --rate 6 --steps 120:60:12,0,85",
        )
        .await?;
        assert_eq!(a["arpeggiator"]["steps"][0]["transpose"], 12);
        assert_eq!(a["arpeggiator"]["steps"][1]["velocity"], 0);
        assert!(cmd(&mut ctx, "midi arp @t1 --rate 7").await.is_err());
        let b = cmd(&mut ctx, "midi arp @t1 --off").await?;
        assert_eq!(b["arpeggiator"]["enabled"], false);
        assert_eq!(cmd(&mut ctx, "midi arp @t1 --on").await?, a);
        assert!(cmd(&mut ctx, "midi arp @t1 --clear").await?["arpeggiator"].is_null());
        Ok(())
    }

    #[tokio::test]
    async fn report_sequence_and_selective_pages() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let created = cmd(&mut ctx, "midi clip add @t1 --start 0 --length 16").await?;
        assert_eq!(created["track"], "@t1");
        assert_eq!(created["clip"], "@c1");
        let added = cmd(&mut ctx,"midi notes add @c1 --note 36,0,1,100 --note 36,2,1,96 --note 43,4,1,105 --note 41,6,1,98").await?;
        assert_eq!(added["added"], 4);
        assert_eq!(added["note_ids"][0], "@n1");
        let page = cmd(&mut ctx, "midi notes list @c1 --offset 1 --limit 2").await?;
        assert_eq!(page["total"], 4);
        assert_eq!(page["next_offset"], 3);
        assert_eq!(page["notes"][1]["velocity"], 105);
        let q = cmd(&mut ctx, "midi quantize @c1 --grid 1/16 --strength 0.85").await?;
        assert_eq!(q["grid_beats"], 0.25);
        let linked = cmd(&mut ctx, "clip duplicate @c1 --at 16 --linked").await?;
        assert_eq!(linked["linked"], true);
        cmd(&mut ctx, "clip duplicate @c1 --at 32 --linked").await?;
        let selected = cmd(
            &mut ctx,
            "midi notes @c3 --bars 9:9 --limit 32 --fields pitch,start,duration,velocity",
        )
        .await?;
        assert_eq!(
            selected["notes"],
            json!([
                {"pitch":36,"start":0.0,"duration":1.0,"velocity":100},
                {"pitch":36,"start":2.0,"duration":1.0,"velocity":96}
            ])
        );
        cmd(
            &mut ctx,
            "midi notes set @c1 @n1 --start 0.15 --pitch C4 --velocity 127",
        )
        .await?;
        cmd(&mut ctx, "midi quantize @c2 --grid 1/16 --strength 0.5").await?;
        let changed = cmd(&mut ctx, "midi notes @c3 --from 0 --to 1").await?;
        assert_eq!(changed["notes"][0]["start"], 0.2);
        assert_eq!(changed["notes"][0]["pitch"], 60);
        assert_eq!(changed["notes"][0]["velocity"], 127);
        cmd(&mut ctx, "clip unlink @c3").await?;
        cmd(&mut ctx, "midi notes remove @c1 --id @n1 --id @n2").await?;
        assert_eq!(cmd(&mut ctx, "midi notes @c2").await?["total"], 2);
        assert_eq!(cmd(&mut ctx, "midi notes @c3").await?["total"], 4);
        Ok(())
    }

    #[tokio::test]
    async fn independent_copy_keeps_controllers_but_trims_a_short_link() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        cmd(
            &mut ctx,
            "midi clip add @t1 --length 8 --note C4,0,1,64 --note D4,6,1,1",
        )
        .await?;
        cmd(&mut ctx, "clip duplicate @c1 --at 8 --linked").await?;
        cmd(&mut ctx, "clip resize @c2 --length 4").await?;
        cmd(&mut ctx, "clip mute @c2").await?;
        cmd(&mut ctx, "midi cc set @c2 sustain --point 0,1 --point 2,0").await?;
        let copy = cmd(&mut ctx, "clip duplicate @c2 --at 12").await?;
        assert_eq!(copy["note_count"], 1);
        assert_eq!(copy["muted"], true);
        assert_eq!(copy["linked"], false);
        let clips = &ctx.project().tracks[0].clips;
        assert_ne!(clips[0].notes()[0].id, clips[2].notes()[0].id);
        cmd(&mut ctx, "midi cc clear @c1 cc64").await?;
        assert_eq!(cmd(&mut ctx, "midi cc list @c2 cc64").await?["total"], 0);
        let lane = cmd(&mut ctx, "midi cc list @c3 cc64 --limit 1").await?;
        assert_eq!(lane["next_offset"], 1);
        assert_eq!(lane["events"][0]["value"], 1.0);
        cmd(&mut ctx, "midi transpose @c3 --semitones -12").await?;
        assert_eq!(
            cmd(&mut ctx, "midi notes @c1").await?["notes"][0]["pitch"],
            60
        );
        assert_eq!(
            cmd(&mut ctx, "midi notes @c3").await?["notes"][0]["pitch"],
            48
        );
        Ok(())
    }

    #[tokio::test]
    async fn incorrect_values_and_unknown_refs_leave_document_unchanged() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        cmd(&mut ctx, "midi clip add @t1 --length 4 --note 60,0,1,80").await?;
        let before = ctx.project().clone();
        for bad in [
            "midi notes add @c1 --note 64,0,1,0 --note 64,1,1,128",
            "midi notes add @c1 --note C4,0,1,100 --note 64,4,1,64",
            "midi notes set @c1 @n1 --pitch C2147483647",
            "midi notes set @c1 @n1 --start NaN",
            "midi notes set @c1 @n1 --length 0.000001",
            "midi notes set @c1 @n1 --pressure 0,0 --pressure 1000000000,1",
            "midi notes remove @c1 --all --id @n1",
            "midi notes list @c1 --limit 0",
            "midi notes list @c1 --fields bogus",
            "midi quantize @c1 --grid 1/0",
            "midi quantize @c1 --strength 1.1",
            "clip duplicate @c1 --at -1",
            "clip move @c1 --at inf",
            "clip move @c1 --track @c1",
            "clip move @c1 --at 2 --oops bad",
            "clip split @c1 --at 4",
            "compose chords @t1 Am --repeat 4294967295",
            "compose pattern @t1 --lane kick=x --bars 4294967295",
        ] {
            assert!(cmd(&mut ctx, bad).await.is_err(), "{bad}");
            assert_eq!(ctx.project(), &before, "{bad}");
        }
        Ok(())
    }

    fn fixture_wav(dir: &Path) -> Result<String> {
        let path = dir.join("demo tone.wav");
        let mut file = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..48000 {
            file.write_sample(((i as f32 * 0.04).sin() * 14000.0) as i16)?;
        }
        file.finalize()?;
        Ok(shell_words::quote(path.to_str().unwrap()).into_owned())
    }

    #[tokio::test]
    async fn audio_trim_fades_split_and_undo_preserve_source_timing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let wav = fixture_wav(dir.path())?;
        let added = cmd(&mut ctx, &format!("audio import {wav} --at 4 --gain -3dB")).await?;
        assert_eq!(added["track"], "@t2");
        assert_eq!(added["clip"], "@c1");
        assert_eq!(added["length"], 2.0);
        cmd(&mut ctx, &format!("audio import {wav} --track @t2 --at 8")).await?;
        let trimmed = cmd(&mut ctx, "audio trim @c1 --from 0.5 --to 1.5").await?;
        assert_eq!(trimmed["start"], 4.5);
        assert_eq!(trimmed["offset_seconds"], 0.25);
        cmd(
            &mut ctx,
            "audio fade @c1 --in 10ms --out 0.25 --curve equal-power",
        )
        .await?;
        assert!(cmd(&mut ctx, "clip resize @c1 --length 0.1").await.is_err());
        assert!(cmd(&mut ctx, "clip split @c1 --at 5.4").await.is_err());
        assert!(
            cmd(&mut ctx, "clip duplicate @c1 --at 16 --linked")
                .await
                .is_err()
        );
        let before = ctx.project().clone();
        let split = cmd(&mut ctx, "clip split @c1 --at 5").await?;
        assert_eq!(split["clip"], "@c3");
        let audio = cmd(&mut ctx, "audio info @c3").await?;
        assert_eq!(audio["audio"]["offset_seconds"], 0.5);
        assert_eq!(audio["audio"]["gain_db"], -3.0);
        assert_eq!(audio["audio"]["fade_out"]["seconds"], 0.125);
        ctx.session.document_mut().undo()?;
        assert_eq!(ctx.project(), &before);
        ctx.refresh();
        let moved = cmd(&mut ctx, "clip move @c2 --at 1").await?;
        assert_eq!(moved["start"], 1.0);
        cmd(&mut ctx, "clip delete @c1").await?;
        assert_eq!(cmd(&mut ctx, "clip list @t2").await?["total"], 1);
        cmd(&mut ctx, "clip move @c2 --at 0").await?;
        assert!(cmd(&mut ctx, "audio fade @c2 --out 3").await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn seeded_humanization_and_muted_clip_export() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        cmd(&mut ctx, "midi clip add @t1 --length 4 --note 60,1,1,90").await?;
        let edits = "midi humanize @c1 --timing 0.1 --velocity 10 --seed 13";
        cmd(&mut ctx, edits).await?;
        let altered = ctx.project().clone();
        ctx.session.document_mut().undo()?;
        assert_ne!(&altered, ctx.project());
        cmd(&mut ctx, edits).await?;
        assert_eq!(&altered, ctx.project());

        cmd(&mut ctx, "clip duplicate @c1 --at 4 --linked").await?;
        cmd(&mut ctx, "clip mute @c2").await?;
        let path = dir.path().join("Zażółć played.mid");
        let file = shell_words::quote(path.to_str().unwrap());
        let export = format!("midi export {file} --track @t1 --force");
        let out = cmd(&mut ctx, &export).await?;
        assert_eq!(out["notes"], 1);
        let old = std::fs::read(&path)?;
        cmd(&mut ctx, "clip mute @c1").await?;
        assert!(cmd(&mut ctx, &export).await.is_err());
        assert_eq!(old, std::fs::read(path)?);
        Ok(())
    }

    #[cfg(feature = "stretch")]
    #[tokio::test]
    async fn stretch_uses_a_new_source_and_leaves_original_on_disk() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let wav = fixture_wav(dir.path())?;
        cmd(&mut ctx, &format!("audio import {wav}")).await?;
        cmd(&mut ctx, "audio trim @c1 --from 1").await?;
        let out = cmd(&mut ctx, "audio stretch @c1 --ratio 1.5 --semitones 2").await?;
        let file = out["file"].as_str().unwrap();
        assert_eq!(out["length"], 1.5);
        assert_eq!(cadenza_audio_io::decode_file(file)?.frames(), 36000);
        ctx.session.document_mut().undo()?;
        assert_eq!(
            cmd(&mut ctx, "audio info @c1").await?["audio"]["offset_seconds"],
            0.5
        );
        Ok(())
    }

    #[cfg(feature = "stretch")]
    #[tokio::test]
    async fn stretch_bakes_trimmed_source_gains_once_and_undo_restores_regions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let wav = fixture_wav(dir.path())?;
        cmd(&mut ctx, &format!("audio import {wav} --at 4 --gain -3dB")).await?;
        cmd(&mut ctx, "audio trim @c1 --from 0.5 --to 1.5").await?;
        let clip = ctx.refs.clip("@c1")?;
        // The visible range is 0.25..0.75 s. Only its first half is attenuated.
        execute(
            &mut ctx,
            Command::SetClipGainRegions {
                clip,
                regions: vec![cadenza_model::ClipGainRegion {
                    start_seconds: 0.125,
                    end_seconds: 0.5,
                    gain_db: -12.0,
                    ramp_seconds: 0.01,
                }],
            },
        )?;
        let before = ctx.project().clone();
        cmd(&mut ctx, "audio stretch @c1 --ratio 1.5 --semitones 2").await?;
        let ClipContent::Audio {
            file,
            offset_seconds,
            gain_db,
            gain_regions,
            ..
        } = &find_clip(&ctx, clip)?.1.content
        else {
            panic!("expected a stretched audio clip");
        };
        assert_eq!(*offset_seconds, 0.0);
        assert_eq!(*gain_db, -3.0);
        assert!(gain_regions.is_empty());
        let output = cadenza_audio_io::decode_file(file)?;
        assert_eq!(output.frames(), 36_000);
        // Compare the steady tone away from the ramps and stretch transients.
        let rms = |samples: &[f32]| {
            (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
        };
        let tone = output.channel(0);
        let change_db = 20.0 * (rms(&tone[4_800..14_400]) / rms(&tone[21_600..31_200])).log10();
        assert!((change_db + 12.0).abs() < 0.5, "measured {change_db} dB");
        ctx.session.document_mut().undo()?;
        assert_eq!(ctx.project(), &before);
        Ok(())
    }

    #[tokio::test]
    async fn smf_roundtrip_and_overwrite_guard() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        let path = dir.path().join("Bass 'n' drums.mid");
        let file = shell_words::quote(path.to_str().unwrap());
        cmd(
            &mut ctx,
            "midi clip add @t1 --start 8 --length 4 --note C#2,0.5,1,95",
        )
        .await?;
        cmd(
            &mut ctx,
            "midi notes set @c1 @n1 --bend 0,0 --bend 0.5,2 --timbre 0,0.9",
        )
        .await?;
        let export = cmd(&mut ctx, &format!("midi export {file} --clip @c1")).await?;
        assert_eq!(export["notes"], 1);
        assert_eq!(export["warnings"].as_array().unwrap().len(), 1);
        let bytes = std::fs::read(&path)?;
        assert!(bytes.starts_with(b"MThd"));
        assert!(cmd(&mut ctx, &format!("midi export {file}")).await.is_err());
        assert_eq!(std::fs::read(&path)?, bytes);
        let import = cmd(
            &mut ctx,
            &format!("midi import {file} --track @t1 --at 16 --notes-only"),
        )
        .await?;
        assert_eq!(import["clip"], "@c2");
        assert_eq!(import["tracks"][0]["start"], 16.0);
        assert_eq!(import["tempo_points"], 0);
        let imported = cmd(&mut ctx, "midi notes @c2").await?;
        assert_eq!(imported["notes"][0]["pitch"], 37);
        assert_eq!(imported["notes"][0]["velocity"], 95);
        assert_eq!(imported["notes"][0]["start"], 0.5);
        let new_tracks = cmd(&mut ctx, &format!("midi import {file} --split-by-channel")).await?;
        assert_eq!(new_tracks["track"], "@t2");
        assert_eq!(new_tracks["clip"], "@c3");
        let mpe = cmd(
            &mut ctx,
            &format!("export midi {file} --mpe --clip @c1 --force"),
        )
        .await?;
        assert_eq!(mpe["warnings"], json!([]));
        assert_ne!(std::fs::read(path)?, bytes);
        Ok(())
    }

    #[tokio::test]
    async fn composition_uses_project_meter_and_converts_note_values() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut ctx = session(dir.path());
        execute(
            &mut ctx,
            Command::SetTimeSignature {
                bar: 1,
                time_signature: cadenza_core::TimeSignature {
                    numerator: 3,
                    denominator: 4,
                },
            },
        )?;
        let progression = cmd(&mut ctx,"compose chords @t1 'vi ii V I' --key 'C major' --beats 1 --pattern arpeggio-up --rate 1/8 --no-bass").await?;
        assert_eq!(progression["note_count"], 8);
        let triplets = cmd(
            &mut ctx,
            "compose chords @t1 Am --beats 2 --pattern arpeggio-up --rate 1/12 --no-bass",
        )
        .await?;
        assert_eq!(triplets["note_count"], 6);
        let drums = cmd(
            &mut ctx,
            "compose pattern @t1 --at 4 --bars 2 --lane kick=X... --lane snare=..x.",
        )
        .await?;
        assert_eq!(drums["length"], 6.0);
        assert_eq!(drums["note_count"], 12);
        let selection = cmd(&mut ctx, "midi notes @c3 --bars 3:3 --fields name,start").await?;
        assert_eq!(selection["total"], 6);
        assert_eq!(selection["notes"][0]["start"], 3.0);
        assert_eq!(
            cmd(&mut ctx, "compose scale 'C major'").await?["pitches"][0],
            60
        );
        Ok(())
    }
}
