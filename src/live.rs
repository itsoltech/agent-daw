//! Foreground playback and single-track audio/MIDI recording.
//! The player and device handles stay on one blocking worker. Only a finished
//! take can produce an edit, including when a new track is needed.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cadenza_core::{ClipId, Tick, TrackId};
use cadenza_engine::{
    AudioConfig, AudioDeviceInfo, AudioDevices, EngineError, MetronomeSettings, MidiItem, MidiPort,
    Player, RecordOptions, RecordSetup, RecordTrack, Recording, audio_devices_for,
    available_audio_hosts, default_audio_host, find_midi_input, midi_input_ports, record_commands,
    selected_audio_host,
};
use cadenza_model::{
    ClipContent, Command, Device, MonitorMode, Project, Track, TrackInput, TrackKind,
};
use serde_json::{Value, json};

use crate::{args::Args, error, refs::Refs};

pub async fn run(ctx: &mut crate::Context, args: &[String]) -> Result<Value> {
    let (verb, rest) = args
        .split_first()
        .context("expected devices, play or record")?;
    if verb == "devices" {
        return list_devices(rest).await;
    }

    let job = Job::parse(verb, rest, ctx.project(), &ctx.refs, &ctx.home)?;
    let plugins = ctx.session.plugins_for_project();
    let hosting = ctx.session.plugin_hosting().clone();
    let mut result = tokio::task::spawn_blocking(move || {
        // Player::load would otherwise fall back to in-process hosting if
        // the sandbox was requested but its helper is missing.
        if plugins.is_some() && hosting.mode == cadenza_engine::HostingMode::Sandboxed {
            let available = hosting.sandbox.executable.as_ref().map_or_else(
                || cadenza_plugin_host::sandbox_path().is_ok(),
                |path| path.is_file(),
            );
            if !available || !cadenza_plugin_host::SANDBOX_SUPPORTED {
                return Err(error(21, "plugin playback requires cadenza-plugin-sandbox"));
            }
        }
        let port = job.midi.as_deref().map(find_midi_input).transpose()?;
        let mut player = Player::open(&job.config).map_err(|e| {
            error(
                20,
                format!("{e}. Use 'devices --hosts' to check hosts and 'devices' to list outputs."),
            )
        })?;
        player.set_plugins(plugins);
        player.set_hosting(hosting);
        if let Some(port) = port {
            player.set_midi_input(Some(&port))?;
        }
        job.drive(&mut player, || std::thread::sleep(Duration::from_millis(4)))
    })
    .await??;

    let mut text = if let Some((cmd, track, clip)) = result.edit {
        ctx.session.document_mut().execute(cmd)?;
        ctx.refresh();
        let track = ctx.refs.id(track);
        let clip = ctx.refs.id(clip);
        result.data["track"] = json!(track);
        result.data["clip"] = json!(clip);
        format!("recorded {track} {clip}")
    } else {
        "played".to_string()
    };
    text.push_str(&format!(" {:.3}s", result.seconds));
    for warning in &result.warnings {
        text.push_str(&format!("\nwarning: {warning}"));
    }
    result.data["text"] = json!(text);
    result.data["warnings"] = json!(result.warnings);
    Ok(result.data)
}

async fn list_devices(rest: &[String]) -> Result<Value> {
    let args = Args::parse(rest, &["--hosts"])?;
    args.check(0, &["--host", "--hosts"])?;
    ensure!(args.all("--host").len() <= 1, "duplicate --host");
    ensure!(args.all("--hosts").len() <= 1, "duplicate --hosts");
    if args.has("--hosts") {
        ensure!(!args.has("--host"), "choose --hosts or --host NAME");
        // Discovery should work even if an old environment setting is invalid,
        // no audio device is attached, or the MIDI subsystem is unavailable.
        let hosts = available_audio_hosts();
        let default = default_audio_host();
        let mut warnings = Vec::new();
        let selected = match selected_audio_host(None) {
            Ok(host) => Some(host),
            Err(error) => {
                warnings.push(error.to_string());
                None
            }
        };
        let mut lines: Vec<_> = hosts
            .iter()
            .map(|&name| {
                let native = if name == default { " (default)" } else { "" };
                let active = if selected == Some(name) {
                    " (selected)"
                } else {
                    ""
                };
                format!("{name}{native}{active}")
            })
            .collect();
        lines.extend(warnings.iter().cloned());
        return Ok(json!({
            "audio_hosts": hosts, "default_audio_host": default, "audio_host": selected,
            "warnings": warnings, "text": lines.join("\n")
        }));
    }
    let requested = args.get("--host");
    ensure!(
        requested.is_none_or(|s| !s.trim().is_empty()),
        "empty --host"
    );
    let host = selected_audio_host(requested).map_err(|e| error(20, e.to_string()))?;
    tokio::task::spawn_blocking(move || {
        let audio = audio_devices_for(Some(host)).map_err(|e| error(20, e.to_string()))?;
        Ok(devices(host, audio, midi_input_ports()))
    })
    .await?
}

fn devices(host: &str, audio: AudioDevices, ports: Result<Vec<MidiPort>, EngineError>) -> Value {
    let mut text = Vec::new();
    let mut warnings = Vec::new();
    let mut list = |kind: &str, devices: &[AudioDeviceInfo]| {
        if devices.is_empty() {
            text.push(format!("{kind}: none"));
        }
        devices
            .iter()
            .map(|d| {
                let default = if d.is_default { " (default)" } else { "" };
                text.push(format!(
                    "{kind} {}{default}  {}ch  {:?} Hz",
                    d.name, d.channels, d.sample_rates
                ));
                json!({"name": d.name, "default": d.is_default, "channels": d.channels,
                   "sample_rates": d.sample_rates})
            })
            .collect::<Vec<_>>()
    };
    let outputs = list("output", &audio.outputs);
    let inputs = list("input", &audio.inputs);
    // A missing ALSA sequencer must not hide working audio devices.
    let mut midi = Vec::new();
    match ports {
        Ok(ports) => {
            for p in ports {
                text.push(format!("MIDI {}  {}", p.index, p.name));
                midi.push(json!({"index": p.index, "name": p.name}));
            }
        }
        Err(e) => warnings.push(e.to_string()),
    }
    if midi.is_empty() {
        text.push("MIDI: none".into());
    }
    text.extend(warnings.iter().cloned());
    json!({"audio_host": host, "audio_hosts": available_audio_hosts(),
           "default_audio_host": default_audio_host(),
           "outputs": outputs, "inputs": inputs, "midi_inputs": midi,
           "warnings": warnings, "text": text.join("\n")})
}

struct Job {
    project: Project,
    config: AudioConfig,
    start: Tick,
    end: Tick,
    seconds: f64,
    metronome: bool,
    midi: Option<String>,
    monitor: Option<TrackId>,
    record: Option<RecordSetup>,
    new_track: Option<Track>,
}

struct Outcome {
    data: Value,
    seconds: f64,
    warnings: Vec<String>,
    edit: Option<(Command, TrackId, ClipId)>,
}

fn time_range(args: &Args<'_>, project: &Project, record: bool) -> Result<(Tick, Tick, f64)> {
    let at: f64 = args
        .get("--at")
        .unwrap_or("0")
        .parse()
        .context("--at expects beats")?;
    ensure!(
        at.is_finite() && at >= 0.0,
        "--at must be a nonnegative beat position"
    );
    let start = Tick::from_beats(at);
    let from = project.tempo.tick_to_seconds(start);
    let end = if let Some(value) = args.get("--seconds") {
        let duration: f64 = value.parse().context("--seconds expects a duration")?;
        ensure!(
            duration > 0.0 && duration.is_finite(),
            "--seconds must be finite and positive"
        );
        // Bound conversion to the engine's integer sample timeline.
        ensure!(
            from + duration < f64::from(u32::MAX),
            "time range too large"
        );
        project.tempo.seconds_to_tick(from + duration)
    } else {
        ensure!(!record, "record requires --seconds");
        project.end_tick()
    };
    ensure!(end > start, "empty time range, specify a longer --seconds");
    let until = project.tempo.tick_to_seconds(end);
    ensure!(until < f64::from(u32::MAX), "time range too large");

    Ok((start, end, until - from))
}

fn audio_config(args: &Args<'_>, input_enabled: bool) -> Result<AudioConfig> {
    let sample_rate = args
        .get("--sample-rate")
        .map(str::parse::<u32>)
        .transpose()
        .context("--sample-rate expects an integer in Hz")?;
    let buffer_frames = args
        .get("--buffer")
        .map(str::parse::<u32>)
        .transpose()
        .context("--buffer expects a frame count")?;
    ensure!(
        sample_rate.is_none_or(|r| (8000..=384000).contains(&r)),
        "--sample-rate must be 8000..384000 Hz"
    );
    ensure!(
        buffer_frames.is_none_or(|n| (1..=65536).contains(&n)),
        "--buffer must be 1..65536 frames"
    );
    Ok(AudioConfig {
        host: args.get("--host").map(String::from),
        input_enabled,
        input: args.get("--input").map(String::from),
        output: args.get("--output").map(String::from),
        sample_rate,
        buffer_frames,
    })
}

fn audio_route(args: &Args<'_>, existing: Option<TrackInput>) -> Result<TrackInput> {
    let channel = args
        .get("--channel")
        .map(str::parse::<u16>)
        .transpose()
        .context("--channel expects a positive integer")?;
    let mut input = existing.unwrap_or(TrackInput::mono(0));
    if let Some(n) = channel {
        input.channel = n.checked_sub(1).context("--channel starts at 1")?;
        input.stereo = false;
    }
    input.stereo |= args.has("--stereo");
    ensure!(
        usize::from(input.channel) + usize::from(input.stereo)
            < cadenza_engine::input::MAX_INPUT_CHANNELS,
        "input channel out of range"
    );
    input.monitor = if args.has("--monitor") {
        MonitorMode::Auto
    } else {
        MonitorMode::Off
    };
    Ok(input)
}

fn check_audio_input(player: &Player, input: TrackInput, seconds: f64) -> Result<()> {
    if let Some(reason) = player.input_error() {
        return Err(error(
            20,
            format!("{reason}. Use 'devices' to list available inputs."),
        ));
    }
    let info = player
        .input_info()
        .ok_or_else(|| error(20, "no audio input open"))?;
    ensure!(
        *input.channels().end() < info.channels,
        "{} has {} input channels, cannot use {}",
        info.device,
        info.channels,
        input.label()
    );
    // Cadenza writes 32-bit float RIFF WAVs. Leave room for the header
    // and up to one second of raw input past the punch for compensation.
    let bytes =
        (seconds + 1.0) * f64::from(player.sample_rate()) * 4.0 * input.channels().count() as f64;
    ensure!(
        bytes < f64::from(u32::MAX - 4096),
        "take exceeds the WAV size limit"
    );
    Ok(())
}

impl Job {
    fn parse(
        verb: &str,
        rest: &[String],
        project: &Project,
        refs: &Refs,
        home: &Path,
    ) -> Result<Self> {
        let record = match verb {
            "play" => false,
            "record" => true,
            _ => bail!("expected devices, play or record"),
        };
        let switches = ["--metronome", "--stereo", "--monitor"];
        let args = Args::parse(rest, &switches)?;
        let mut flags = vec![
            "--at",
            "--seconds",
            "--host",
            "--output",
            "--midi",
            "--track",
            "--sample-rate",
            "--buffer",
            "--metronome",
        ];
        if record {
            flags.extend(["--input", "--channel", "--stereo", "--monitor", "--name"]);
        }
        args.check(usize::from(record), &flags)?;
        for flag in flags {
            ensure!(args.all(flag).len() <= 1, "duplicate {flag}");
            ensure!(
                switches.contains(&flag) || args.get(flag).is_none_or(|v| !v.trim().is_empty()),
                "empty {flag}"
            );
        }
        let (start, end, seconds) = time_range(&args, project, record)?;
        let midi = args.get("--midi").map(String::from);
        let audio = record && midi.is_none();
        if midi.is_some() {
            for flag in ["--input", "--channel", "--stereo", "--monitor"] {
                ensure!(!args.has(flag), "{flag} is for audio recording only");
            }
        }
        let config = audio_config(&args, audio)?;
        ensure!(
            args.optional(0).is_none() || !args.has("--track"),
            "specify a track only once"
        );
        let target = args.optional(0).or_else(|| args.get("--track"));
        ensure!(
            target.is_none() || !args.has("--name"),
            "--name is for new tracks only"
        );
        ensure!(
            record || target.is_some() == midi.is_some(),
            "play needs --track and --midi together"
        );
        let mut project = project.clone();
        // MonitorMode::On can replace clips with silence during playback and
        // cause feedback during capture. Enable the requested route only.
        for track in &mut project.tracks {
            if let Some(input) = &mut track.input {
                input.monitor = MonitorMode::Off;
            }
        }
        let mut new_track = None;
        let mut monitor = None;
        let mut setup = None;
        if record || midi.is_some() {
            let kind = if audio {
                TrackKind::Audio
            } else {
                TrackKind::Instrument
            };
            let index = if let Some(target) = target {
                let id = refs.track(target)?;
                project
                    .track_index(id)
                    .ok_or_else(|| error(11, format!("unknown track {target}")))?
            } else {
                let name = args
                    .get("--name")
                    .unwrap_or(if audio { "Recording" } else { "MIDI" });
                let mut track = Track::new(name, kind);
                if !audio {
                    track.instrument = Some(Device::builtin("poly_synth", "Poly Synth"));
                }
                new_track = Some(track.clone());
                project.tracks.push(track);
                project.tracks.len() - 1
            };
            let track = &mut project.tracks[index];
            ensure!(track.kind == kind, "this input requires an {kind:?} track");
            ensure!(track.freeze.is_none(), "unfreeze this track first");
            if audio {
                ensure!(seconds >= 0.001, "audio takes must be at least 1 ms");
                let input = audio_route(&args, track.input)?;
                track.input = Some(input);
            } else {
                monitor = Some(track.id);
            }
            if record {
                let route = RecordTrack {
                    track: track.id,
                    name: track.name.clone(),
                    input: track.input.filter(|_| audio),
                };
                let mut take = RecordSetup::new(
                    std::path::absolute(home.join("recordings"))?,
                    start,
                    vec![route],
                );
                take.punch_out = Some(end);
                setup = Some(take);
            }
        }
        Ok(Self {
            project,
            config,
            start,
            end,
            seconds,
            metronome: args.has("--metronome"),
            midi,
            monitor,
            record: setup,
            new_track,
        })
    }

    // On hardware the callback runs independently and tick() sleeps between
    // position checks. Tests use tick() to run a virtual duplex callback.
    fn drive(self, player: &mut Player, mut tick: impl FnMut()) -> Result<Outcome> {
        let rate = player.sample_rate();
        let audio_input = self.record.as_ref().and_then(|r| r.tracks[0].input);
        if let Some(input) = audio_input {
            check_audio_input(player, input, self.seconds)?;
        }
        let mut warnings = player.load(&self.project)?;
        if let Some(requested) = self.config.sample_rate.filter(|r| *r != rate) {
            warnings.push(format!(
                "output opened at {rate} Hz instead of {requested} Hz"
            ));
        }
        player.set_metronome(MetronomeSettings {
            on_play: self.metronome,
            on_record: self.metronome,
            ..Default::default()
        })?;
        if let Some(track) = self.monitor {
            player.set_monitor_track(Some(track))?;
        }
        player.seek(self.start)?;
        if let Some(setup) = &self.record {
            player.set_armed(setup.tracks[0].track, true)?;
            player.start_recording(setup)?;
        } else {
            player.play()?;
        }
        let progress = self.wait(player, &mut tick, Duration::from_secs(3));
        // Even a stalled stream has to hand its tap back and close the writer.
        let recording = if self.record.is_some() {
            player.request_stop_recording()?;
            tick();
            Some(player.finish_recording(cadenza_engine::record::FINISH_TIMEOUT))
        } else {
            player.stop()?;
            None
        };
        progress?;
        let recording = recording.transpose()?;
        if self.record.is_none() {
            // The final callback has submitted audio that may still be queued.
            let delay = player.output_latency().min(u64::from(rate));
            std::thread::sleep(Duration::from_secs_f64(delay as f64 / f64::from(rate)));
        }
        let xruns = player.device_xruns();
        if xruns != 0 {
            warnings.push(format!("{xruns} output buffer over/underruns"));
        }
        let lost = player.dropped_midi_events();
        if lost != 0 {
            if self.record.is_some() {
                return Err(error(
                    20,
                    format!("incomplete take, dropped {lost} MIDI events"),
                ));
            }
            warnings.push(format!("{lost} dropped MIDI events"));
        }
        warnings.extend(player.plugin_crashes().into_iter().map(|c| c.message));
        let mut data = json!({
            "at": self.start.beats(), "end": self.end.beats(), "seconds": self.seconds,
            "audio_host": player.audio_host(), "output": player.output_device(),
            "sample_rate": rate, "xruns": xruns,
            "midi_input": player.midi_input(), "dropped_midi_events": lost,
            "input": player.input_info().map(|info| &info.device),
        });
        if let Some(input) = audio_input {
            data["channel"] = json!(input.channel + 1);
            data["stereo"] = json!(input.stereo);
            let stats = player.input_stats();
            if input
                .channels()
                .all(|c| stats.take_peak(usize::from(c)) == 0.0)
            {
                warnings.push("no signal detected on the selected audio input".into());
            }
        }
        let edit = recording
            .map(|rec| self.make_edit(rec, &mut data))
            .transpose()?;
        Ok(Outcome {
            data,
            seconds: self.seconds,
            warnings,
            edit,
        })
    }

    fn wait(&self, player: &Player, tick: &mut impl FnMut(), stall: Duration) -> Result<()> {
        let began = Instant::now();
        let mut changed = began;
        let mut last = self.start;
        let tempo = &self.project.tempo;
        let end_seconds = tempo.tick_to_seconds(self.end);
        loop {
            let now = player.position();
            if now >= self.end {
                if self.record.is_none() {
                    return Ok(());
                }
                let latency = if self.midi.is_some() {
                    player.output_latency() as f64
                } else {
                    player.recording_latency() as f64
                };
                let extra = (latency / f64::from(player.sample_rate())).min(1.0);
                // position() rounds to the closest tick. Pass the punch point
                // to make sure the complete last tick reached the input tap.
                if now > tempo.seconds_to_tick(end_seconds + extra) {
                    return Ok(());
                }
            }
            if now != last {
                changed = Instant::now();
                last = now;
            }
            if changed.elapsed() >= stall || began.elapsed().as_secs_f64() > self.seconds + 5.0 {
                return Err(error(
                    40,
                    "audio transport timed out, check the output device",
                ));
            }
            tick();
        }
    }

    fn make_edit(
        &self,
        mut rec: Recording,
        data: &mut Value,
    ) -> Result<(Command, TrackId, ClipId)> {
        if !rec.warnings.is_empty() {
            return Err(error(
                20,
                format!("incomplete recording: {}", rec.warnings.join(", ")),
            ));
        }
        let out = rec.punch_out.context("missing punch-out")?;
        if self.config.input_enabled {
            let audio = rec
                .audio
                .first()
                .ok_or_else(|| error(20, "no audio frames captured"))?;
            let wav = hound::WavReader::open(&audio.file)?;
            if u64::from(wav.duration()) != audio.frames
                || (audio.frames as i64) < out - rec.start + rec.latency
            {
                return Err(error(
                    20,
                    format!("incomplete audio take in {}", audio.file.display()),
                ));
            }
            data["file"] = json!(audio.file);
            data["latency_frames"] = json!(rec.latency);
        } else {
            // Cadenza's punch tail also includes MIDI. Exclude late events
            // before the engine applies its output-latency correction.
            let start = rec.start + rec.midi_latency;
            rec.midi.retain_mut(|item| match item {
                MidiItem::Event { tag, .. } => {
                    *tag = (*tag).max(start);
                    *tag < out + rec.midi_latency
                }
                MidiItem::Wrap { .. } => true,
            });
            data["latency_frames"] = json!(rec.midi_latency);
        }
        let Some(Command::Batch {
            label,
            mut commands,
        }) = record_commands(&self.project, &rec, &RecordOptions::default())
        else {
            return Err(error(
                20,
                "empty recording, no playable audio or MIDI events captured",
            ));
        };
        // An overlapping audio take can also split existing clips. Report
        // only the new recording, never one of those split regions.
        let (track, clip) = commands
            .iter()
            .find_map(|cmd| {
                let Command::AddClip { track, clip } = cmd else {
                    return None;
                };
                let recorded = match &clip.content {
                    ClipContent::Midi { .. } => self.midi.is_some(),
                    ClipContent::Audio { file, .. } => rec.audio.iter().any(|a| a.file == *file),
                };
                recorded.then_some((*track, clip.id))
            })
            .context("recording did not create a clip")?;
        if let Some(track) = &self.new_track {
            commands.insert(
                0,
                Command::AddTrack {
                    track: track.clone(),
                    index: None,
                },
            );
        }
        Ok((Command::Batch { label, commands }, track, clip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadenza_midi_io::{RawMessage, TimedMessage};
    use cadenza_model::Document;

    fn parse(command: &str, project: &Project, home: &Path) -> Result<Job> {
        let mut refs = Refs::default();
        refs.refresh(project);
        let words: Vec<_> = command.split_whitespace().map(String::from).collect();
        Job::parse(&words[0], &words[1..], project, &refs, home)
    }

    #[test]
    fn missing_midi_backend_keeps_audio_devices_visible() {
        let output = AudioDeviceInfo {
            name: "USB".into(),
            is_default: true,
            channels: 2,
            sample_rates: vec![48000],
        };
        let result = devices(
            default_audio_host(),
            AudioDevices {
                inputs: vec![],
                outputs: vec![output],
            },
            Err(EngineError::Midi("unavailable".into())),
        );
        assert_eq!(result["audio_host"], default_audio_host());
        assert_eq!(result["audio_hosts"], json!(available_audio_hosts()));
        assert_eq!(result["default_audio_host"], default_audio_host());
        assert_eq!(result["outputs"][0]["default"], true);
        assert_eq!(result["outputs"][0]["sample_rates"], json!([48000]));
        assert_eq!(result["midi_inputs"], json!([]));
        assert!(
            result["warnings"][0]
                .as_str()
                .unwrap()
                .contains("unavailable")
        );
        let result = devices(
            default_audio_host(),
            AudioDevices::default(),
            Ok(vec![MidiPort {
                index: 3,
                name: "Keys".into(),
            }]),
        );
        assert_eq!(
            result["midi_inputs"][0],
            json!({"index": 3, "name": "Keys"})
        );
        assert_eq!(result["text"], "output: none\ninput: none\nMIDI 3  Keys");
    }

    #[tokio::test]
    async fn host_discovery_and_invalid_options_need_no_devices() -> Result<()> {
        let result = list_devices(&["--hosts".into()]).await?;
        assert_eq!(result["audio_hosts"][0], default_audio_host());
        assert!(result["text"].as_str().unwrap().contains("(default)"));
        let err = list_devices(&["--host=unknown-backend".into()])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("unknown-backend"));
        assert!(err.to_string().contains(default_audio_host()));
        for args in [
            "--host=",
            "--host",
            "--hosts --host default",
            "--host default --host default",
            "--hosts --hosts",
            "--hosts=x",
            "extra",
        ] {
            let words: Vec<_> = args.split_whitespace().map(String::from).collect();
            assert!(list_devices(&words).await.is_err(), "{args}");
        }
        Ok(())
    }

    #[test]
    fn audio_take_respects_tempo_channel_pair_and_latency_and_plays_back() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut project = Project::new("Live");
        project.tempo.set_point(Tick::from_beats(2.0), 60.0);
        let job = parse(
            "record --host default --at 1.5 --seconds 0.75 --name Pair --input Interface --output Monitors --channel 2 --stereo",
            &project,
            dir.path(),
        )?;
        assert_eq!(job.config.host.as_deref(), Some("default"));
        assert_eq!(job.config.output.as_deref(), Some("Monitors"));
        assert_eq!(job.config.input.as_deref(), Some("Interface"));
        let (mut player, mut dev) = Player::virtual_device(48000, 3);
        player.set_latency_offset(120);
        let mut out = [0.0; 512];
        let input = [0.75, 0.25, -0.5].repeat(256);
        let result = job.drive(&mut player, || dev.process(&mut out, &input))?;
        assert_eq!(result.warnings, Vec::<String>::new());
        assert_eq!(result.data["end"], 2.5);
        assert_eq!(result.data["audio_host"], "virtual");
        assert_eq!(result.data["latency_frames"], 120);
        let (cmd, track_id, clip_id) = result.edit.unwrap();
        let mut doc = Document::new(project);
        doc.execute(cmd)?;
        let (track, clip) = doc.project().find_clip(clip_id).unwrap();
        assert_eq!(track.id, track_id);
        assert_eq!(track.name, "Pair");
        assert_eq!((clip.start.beats(), clip.end().beats()), (1.5, 2.5));
        let ClipContent::Audio {
            file,
            offset_seconds,
            ..
        } = &clip.content
        else {
            panic!()
        };
        assert_eq!(*offset_seconds, 120.0 / 48000.0);
        assert!(file.starts_with(dir.path().join("recordings")));
        let mut reader = hound::WavReader::open(file)?;
        assert_eq!(reader.spec().channels, 2);
        let samples = reader
            .samples::<f32>()
            .take(2)
            .collect::<hound::Result<Vec<_>>>()?;
        assert_eq!(samples, [0.25, -0.5]);

        let play = parse("play --at 1.5 --host=default", doc.project(), dir.path())?;
        assert_eq!(play.config.host.as_deref(), Some("default"));
        let (mut player, mut dev) = Player::virtual_device(48000, 0);
        let mut heard = false;
        let played = play.drive(&mut player, || {
            dev.process(&mut out, &[]);
            heard |= out.iter().any(|sample| sample.abs() > 0.01);
        })?;
        assert!(heard);
        assert_eq!(played.data["audio_host"], "virtual");
        assert!(!player.is_playing());
        assert!(played.edit.is_none());
        doc.undo()?;
        assert!(doc.project().tracks.is_empty());
        doc.redo()?;
        assert!(doc.project().find_clip(clip_id).is_some());
        Ok(())
    }

    #[test]
    fn overlap_creates_an_active_take_on_the_existing_track() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut doc = Document::new(Project::new("Overdub"));
        for (command, sample) in [
            ("record --seconds 0.5", 0.2),
            ("record @t1 --at 0.25 --seconds 0.25 --monitor", 0.4),
        ] {
            let job = parse(command, doc.project(), dir.path())?;
            let (mut player, mut dev) = Player::virtual_device(48000, 1);
            let mut out = [0.0; 512];
            let result = job.drive(&mut player, || dev.process(&mut out, &[sample; 256]))?;
            let (cmd, _, clip_id) = result.edit.unwrap();
            doc.execute(cmd)?;
            let (_, clip) = doc.project().find_clip(clip_id).unwrap();
            let ClipContent::Audio { file, .. } = &clip.content else {
                panic!()
            };
            assert_eq!(result.data["file"], json!(file));
            assert!(clip.plays());
        }
        assert_eq!(doc.project().tracks.len(), 1);
        let track = &doc.project().tracks[0];
        assert!(track.clips.iter().any(|c| !c.plays()));
        assert!(track.input.is_none(), "transient monitoring persisted");
        doc.undo()?;
        assert_eq!(doc.project().tracks[0].clips.len(), 1);
        Ok(())
    }

    #[test]
    fn midi_queue_creates_notes_and_monitors_the_new_instrument() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = Project::new("Keys");
        let job = parse(
            "record --midi 0 --at 1.25 --seconds 0.25",
            &project,
            dir.path(),
        )?;
        assert!(!job.config.input_enabled);
        let (mut player, mut dev) = Player::virtual_device(48000, 0);
        let (mut tx, rx) = cadenza_midi_io::new_queue(64);
        player.set_midi_queue(rx)?;
        let mut block = 0;
        let mut out = [0.0; 512];
        let mut heard = false;
        let result = job.drive(&mut player, || {
            if block == 5 || block == 25 {
                let status = if block == 5 { 0x90 } else { 0x80 };
                tx.push(TimedMessage {
                    host_micros: 0,
                    message: RawMessage::from_bytes(&[status, 64, 100]).unwrap(),
                })
                .unwrap();
            }
            dev.process(&mut out, &[]);
            heard |= out.iter().any(|v| v.abs() > 0.001);
            block += 1;
        })?;
        assert!(heard);
        let (cmd, _, clip_id) = result.edit.unwrap();
        let mut doc = Document::new(project);
        doc.execute(cmd)?;
        let (_, clip) = doc.project().find_clip(clip_id).unwrap();
        assert_eq!(clip.notes().len(), 1);
        let note = &clip.notes()[0];
        assert_eq!(note.pitch, 64);
        assert_eq!(clip.start + note.start, Tick::from_beats(1.25) + Tick(51));
        assert_eq!(note.length, Tick(205));
        assert!(!dir.path().join("recordings").exists());
        Ok(())
    }

    #[test]
    fn unavailable_input_empty_midi_and_stalled_transport_do_not_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = Project::new("Errors");
        let (mut player, mut dev) = Player::virtual_device(48000, 0);
        let audio = parse("record --seconds 1", &project, dir.path())?;
        assert!(audio.drive(&mut player, || panic!()).is_err());
        let midi = parse("record --midi 1 --seconds 0.1", &project, dir.path())?;
        let mut out = [0.0; 512];
        let err = midi
            .drive(&mut player, || dev.process(&mut out, &[]))
            .err()
            .unwrap();
        assert!(err.to_string().contains("empty recording"));
        assert!(!player.is_recording());
        let play = parse("play --seconds 1", &project, dir.path())?;
        let err = play
            .wait(&player, &mut || panic!(), Duration::ZERO)
            .unwrap_err();
        assert!(err.to_string().contains("timed out"));
        assert!(project.tracks.is_empty());
        assert!(!dir.path().join("recordings").exists());
        Ok(())
    }

    #[test]
    fn rejects_bad_options_before_opening_hardware() {
        let mut project = Project::new("Invalid");
        project.tracks.push(Track::new("Voice", TrackKind::Audio));
        for command in [
            "record",
            "play --seconds NaN",
            "play --at -1 --seconds 1",
            "record --seconds 1 --channel 0",
            "record --seconds 1 --channel 32 --stereo",
            "record --seconds 1 --midi 0 --input Mic",
            "record --seconds 1 --midi 0 @t1",
            "record --seconds 1 --name New @t1",
            "play --input Mic --seconds 1",
            "play --seconds 1 --midi 0",
            "record @t1 --seconds 1 --track @t1",
            "record --seconds 1 --seconds 2",
            "play --seconds 1 --buffer 0",
            "play --seconds 1 --host=",
            "record --seconds 1 --host one --host two",
        ] {
            assert!(
                parse(command, &project, Path::new(".")).is_err(),
                "{command}"
            );
        }
    }
}
