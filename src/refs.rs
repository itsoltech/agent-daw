//! Short references belong to an epoch. Slots are never reused, even on an undo branch.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use anyhow::{Context, Result, bail, ensure};
use cadenza_core::{ClipId, DeviceId, NoteId, ParamTarget, Tick, TrackId};
use cadenza_model::{
    Channel, Clip, ClipContent, Device, DeviceKind, Output, Project, Send, Track, TrackKind,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::{args::Args, error};

/// One namespace per prefix. Only the key and live bit of each slot go on disk.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(transparent)]
struct Slots {
    entries: Vec<(String, bool)>,
    #[serde(skip)]
    index: HashMap<String, usize>,
}

impl<'de> Deserialize<'de> for Slots {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let entries = Vec::<(String, bool)>::deserialize(d)?;
        let mut index = HashMap::with_capacity(entries.len());
        for (i, (key, _)) in entries.iter().enumerate() {
            if index.insert(key.clone(), i).is_some() {
                return Err(serde::de::Error::custom("duplicate reference key"));
            }
        }
        Ok(Self { entries, index })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Refs(BTreeMap<String, Slots>);

fn stale(value: &str) -> anyhow::Error {
    error(11, format!("STALE_REF {} refresh=snapshot", label(value)))
}

impl Refs {
    fn bind(&mut self, prefix: &str, key: String) -> usize {
        let slots = match self.0.get_mut(prefix) {
            Some(slots) => slots,
            None => self.0.entry(prefix.into()).or_default(),
        };
        if let Some(&i) = slots.index.get(&key) {
            slots.entries[i].1 = true;
            return i + 1;
        }
        slots.index.insert(key.clone(), slots.entries.len());
        slots.entries.push((key, true));
        slots.entries.len()
    }

    pub fn register(&mut self, prefix: &str, key: impl ToString) -> String {
        let number = self.bind(prefix, key.to_string());
        format!("@{prefix}{number}")
    }

    fn short(&self, prefix: &str, key: impl ToString) -> String {
        let key = key.to_string();
        match self.0.get(prefix).and_then(|slots| slots.index.get(&key)) {
            Some(i) => format!("@{prefix}{}", i + 1),
            None => key,
        }
    }

    /// Also used by diff, which needs the old names of deleted objects.
    pub fn id(&self, key: impl ToString) -> String {
        let key = key.to_string();
        let mut matches = self
            .0
            .iter()
            .filter_map(|(prefix, slots)| slots.index.get(&key).map(|i| (prefix, i + 1)));
        match (matches.next(), matches.next()) {
            (Some((prefix, number)), None) => format!("@{prefix}{number}"),
            _ => key,
        }
    }

    fn lookup(&self, value: &str, allowed: &[&str]) -> Result<String> {
        let accepts = |prefix: &str| allowed.is_empty() || allowed.contains(&prefix);
        if let Some(short) = value.strip_prefix('@') {
            let first_digit = short
                .find(|c: char| c.is_ascii_digit())
                .ok_or_else(|| stale(value))?;
            let (prefix, number) = short.split_at(first_digit);
            if !accepts(prefix) || number.starts_with('0') {
                return Err(stale(value));
            }
            let n = number.parse::<usize>().map_err(|_| stale(value))?;
            return match self.0.get(prefix).and_then(|s| s.entries.get(n - 1)) {
                Some((key, true)) => Ok(key.clone()),
                _ => Err(stale(value)),
            };
        }

        // A raw UUID must pass the same membership and kind checks as a short ref.
        let key = uuid::Uuid::parse_str(value)
            .map(|id| id.to_string())
            .unwrap_or_else(|_| value.to_owned());
        let mut matches = self.0.iter().filter(|(prefix, slots)| {
            accepts(prefix) && slots.index.get(&key).is_some_and(|&i| slots.entries[i].1)
        });
        if matches.next().is_some() && matches.next().is_none() {
            Ok(key)
        } else {
            Err(stale(value))
        }
    }

    pub fn resolve(&self, value: &str) -> Result<String> {
        self.lookup(value, &[])
    }

    pub fn track(&self, value: &str) -> Result<TrackId> {
        self.lookup(value, &["t", "b"])?
            .parse()
            .map_err(|_| stale(value))
    }

    pub fn clip(&self, value: &str) -> Result<ClipId> {
        self.lookup(value, &["c"])?
            .parse()
            .map_err(|_| stale(value))
    }

    pub fn device(&self, value: &str) -> Result<DeviceId> {
        self.lookup(value, &["i", "f", "s"])?
            .parse()
            .map_err(|_| stale(value))
    }

    // Cadenza can retain NoteIds even when making an independent clip copy.
    pub fn note_id(&self, clip: ClipId, note: NoteId) -> String {
        self.short("n", format!("clip{}/{note}", self.short("c", clip)))
    }

    pub fn note(&self, clip: ClipId, value: &str) -> Result<NoteId> {
        let owner = format!("clip{}/", self.short("c", clip));
        let key = if value.starts_with('@') {
            self.lookup(value, &["n"])?
        } else {
            let id = value.parse::<NoteId>().map_err(|_| stale(value))?;
            self.lookup(&format!("{owner}{id}"), &["n"])
                .map_err(|_| stale(value))?
        };
        key.strip_prefix(&owner)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| stale(value))
    }

    pub fn refresh(&mut self, project: &Project) {
        // Catalog descriptors and other externally registered keys outlive edits.
        for prefix in ["t", "b", "c", "i", "f", "s", "n"] {
            if let Some(slots) = self.0.get_mut(prefix) {
                for (_, live) in &mut slots.entries {
                    *live = false;
                }
            }
        }
        self.bind("p", "project".into());
        for track in &project.tracks {
            self.bind(track_prefix(track), track.id.to_string());
            if let Some(instrument) = &track.instrument {
                self.bind("i", instrument.id.to_string());
            }
            self.bind_channel(&track.channel);
            for clip in &track.clips {
                let c = self.bind("c", clip.id.to_string());
                for note in clip.notes() {
                    self.bind("n", format!("clip@c{c}/{}", note.id));
                }
            }
        }
        self.bind_channel(&project.master);
    }

    fn bind_channel(&mut self, channel: &Channel) {
        for effect in &channel.inserts {
            self.bind("f", effect.id.to_string());
        }
        for send in &channel.sends {
            self.bind("s", send.id.to_string());
        }
    }
}

#[derive(Clone, Copy)]
struct Page {
    offset: usize,
    limit: usize,
}

impl Page {
    const FIRST: Self = Self {
        offset: 0,
        limit: 64,
    };

    fn parse(args: &Args<'_>) -> Result<Self> {
        let offset = args
            .get("--offset")
            .unwrap_or("0")
            .parse()
            .context("expected --offset >= 0")?;
        let limit = args
            .get("--limit")
            .map(str::parse)
            .transpose()
            .context("expected --limit 1..1024")?
            .unwrap_or(Self::FIRST.limit);
        ensure!((1..=1024).contains(&limit), "expected --limit 1..1024");
        Ok(Self { offset, limit })
    }

    fn slice<T>(self, items: &[T]) -> &[T] {
        let start = self.offset.min(items.len());
        &items[start..(start + self.limit).min(items.len())]
    }

    fn next(self, total: usize) -> Option<usize> {
        let end = self.offset.saturating_add(self.limit);
        (end < total).then_some(end)
    }

    fn describe(self, out: &mut Value, total: usize) {
        out["total"] = json!(total);
        out["offset"] = json!(self.offset);
        out["limit"] = json!(self.limit);
        out["next_offset"] = json!(self.next(total));
    }
}

fn track_prefix(track: &Track) -> &'static str {
    if track.kind == TrackKind::Bus {
        "b"
    } else {
        "t"
    }
}

fn kind(track: &Track) -> &'static str {
    match track.kind {
        TrackKind::Instrument => "midi",
        TrackKind::Audio => "audio",
        TrackKind::Bus => "bus",
        TrackKind::Folder => "folder",
    }
}

fn format_of(device: &Device) -> &'static str {
    match device.kind {
        DeviceKind::Builtin { .. } => "builtin",
        DeviceKind::Clap { .. } => "CLAP",
        DeviceKind::Vst3 { .. } => "VST3",
    }
}

fn meter(project: &Project) -> String {
    let ts = project.time_signature;
    format!("{}/{}", ts.numerator, ts.denominator)
}

fn bars(project: &Project) -> f64 {
    (project.meter().bar_position(project.end_tick()) * 1000.0).round() / 1000.0
}

// Prevent names from injecting extra commands/rows or terminal control sequences.
fn label(name: &str) -> String {
    let mut chars = name.chars();
    let mut out: String = chars
        .by_ref()
        .take(48)
        .map(|c| {
            if c.is_control() || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn compact_channel(text: &mut String, refs: &Refs, channel: &Channel, instrument: Option<&Device>) {
    write!(text, " {}dB", channel.volume_db).unwrap();
    if channel.pan != 0.0 {
        write!(text, " pan={}", channel.pan).unwrap();
    }
    if channel.mute {
        text.push_str(" mute");
    }
    if channel.solo {
        text.push_str(" solo");
    }
    if let Some(device) = instrument {
        write!(text, " {}", refs.short("i", device.id)).unwrap();
    }
    for fx in &channel.inserts {
        write!(text, " {}", refs.short("f", fx.id)).unwrap();
    }
    if let Output::Bus(bus) = channel.output {
        write!(text, " ->{}", refs.short("b", bus)).unwrap();
    }
    for send in &channel.sends {
        write!(
            text,
            " {}->{}={}dB",
            refs.short("s", send.id),
            refs.short("b", send.target),
            send.level_db
        )
        .unwrap();
        if send.pre_fader {
            text.push_str("(pre)");
        }
    }
}

struct View<'a> {
    refs: &'a Refs,
    project: &'a Project,
    rev: u64,
    epoch: u64,
}

impl View<'_> {
    fn compact(&self, tracks: &[&Track]) -> String {
        let p = self.project;
        let refs = self.refs;
        let length = bars(p);
        let mut text = format!(
            "@p1 {} rev={} epoch={}\n{}bpm {} {length}bar{}",
            label(&p.name),
            self.rev,
            self.epoch,
            p.tempo.bpm_at(Tick::ZERO),
            meter(p),
            if length == 1.0 { "" } else { "s" }
        );
        if p.tempo.points().len() > 1 {
            write!(text, " tempos={}", p.tempo.points().len()).unwrap();
        }
        if !p.time_signature_changes.is_empty() {
            write!(text, " meters={}", p.time_signature_changes.len() + 1).unwrap();
        }
        if !p.markers.is_empty() {
            write!(text, " markers={}", p.markers.len()).unwrap();
        }
        for t in tracks {
            write!(
                text,
                "\n{} {} {}",
                refs.track_ref(t),
                kind(t),
                label(&t.name)
            )
            .unwrap();
            compact_channel(&mut text, refs, &t.channel, t.instrument.as_ref());
            if t.velocity_variation != 0 {
                write!(text, " velocity_variation={}%", t.velocity_variation).unwrap();
            }
            if let Some(arp) = &t.arpeggiator
                && arp.enabled
            {
                write!(text, " arp={}/beat", arp.rate).unwrap();
            }
            if !t.clips.is_empty() {
                write!(text, " clips={}", t.clips.len()).unwrap();
            }
            if t.freeze.is_some() {
                text.push_str(" frozen");
            }
        }
        text.push_str("\nmaster");
        compact_channel(&mut text, refs, &p.master, None);
        let effects = |d| ("f", d);
        let devices = tracks.iter().flat_map(|t| {
            t.instrument
                .iter()
                .map(|d| ("i", d))
                .chain(t.channel.inserts.iter().map(effects))
        });
        for (prefix, device) in devices.chain(p.master.inserts.iter().map(effects)) {
            write!(
                text,
                "\n{} {} {}",
                refs.short(prefix, device.id),
                format_of(device),
                label(&device.name)
            )
            .unwrap();
            if device.bypass {
                text.push_str(" bypass");
            }
        }
        text
    }

    fn snapshot(&self, args: &Args<'_>, positions: usize) -> Result<Value> {
        args.check(
            positions,
            &[
                "--compact",
                "--track",
                "--type",
                "--query",
                "--offset",
                "--limit",
            ],
        )?;
        let page = Page::parse(args)?;
        let ids = args
            .all("--track")
            .into_iter()
            .map(|id| self.refs.track(id))
            .collect::<Result<HashSet<_>>>()?;
        let filter = match args.get("--type") {
            Some("instrument") => Some("midi"),
            Some(t @ ("midi" | "audio" | "bus" | "folder")) => Some(t),
            Some(t) => bail!("unknown track type '{t}', expected midi, audio, bus or folder"),
            None => None,
        };
        let query = args.get("--query").map(str::to_lowercase);
        let matching: Vec<_> = self
            .project
            .tracks
            .iter()
            .filter(|t| {
                (ids.is_empty() || ids.contains(&t.id))
                    && filter.is_none_or(|f| f == kind(t))
                    && query
                        .as_ref()
                        .is_none_or(|s| t.name.to_lowercase().contains(s))
            })
            .collect();
        let tracks = page.slice(&matching);
        let mut out = if args.has("--compact") {
            let mut text = self.compact(tracks);
            if let Some(next) = page.next(matching.len()) {
                write!(text, "\nnext --offset {next} total={}", matching.len()).unwrap();
            }
            json!({"text": text})
        } else {
            let mut out = project_fields(self.project);
            out["ref"] = json!("@p1");
            out["rev"] = json!(self.rev);
            out["epoch"] = json!(self.epoch);
            out["length_beats"] = json!(self.project.end_tick().beats());
            out["length_bars"] = json!(bars(self.project));
            out["track_count"] = json!(self.project.tracks.len());
            out["master"] = self.channel(None, &self.project.master, true);
            out["tracks"] = Value::Array(
                tracks
                    .iter()
                    .map(|track| self.track(track, Some(Page::FIRST), true))
                    .collect(),
            );
            out
        };
        page.describe(&mut out, matching.len());
        Ok(out)
    }

    fn channel(&self, owner: Option<TrackId>, channel: &Channel, fx: bool) -> Value {
        let mut out = self.refs.channel_fields(channel);
        if owner.is_none() {
            out.as_object_mut().unwrap().remove("output");
        }
        out["sends"] = Value::Array(
            channel
                .sends
                .iter()
                .map(|s| self.refs.send_fields(s))
                .collect(),
        );
        if fx {
            out["inserts"] = Value::Array(
                channel
                    .inserts
                    .iter()
                    .map(|d| self.refs.device_fields(d, "f"))
                    .collect(),
            );
        }
        out["automation"] = Value::Array(
            self.project
                .automation
                .iter()
                .filter(|a| a.address.track == owner)
                .map(|a| {
                    let target = match &a.address.target {
                        ParamTarget::Volume => "volume".into(),
                        ParamTarget::Pan => "pan".into(),
                        ParamTarget::Device { device, param } => {
                            format!("{}/{param}", self.refs.id(device))
                        }
                        ParamTarget::Send { send } => self.refs.short("s", send),
                    };
                    json!({"target":target, "points":a.points.len()})
                })
                .collect(),
        );
        out
    }

    fn track(&self, track: &Track, clips: Option<Page>, fx: bool) -> Value {
        let mut out = self.channel(Some(track.id), &track.channel, fx);
        self.refs.add_track_fields(&mut out, track);
        out["armed"] = json!(self.project.armed.contains(&track.id));
        out["clip_count"] = json!(track.clips.len());
        if let Some(arp) = &track.arpeggiator {
            out["arpeggiator"] = json!(arp);
        }
        if let Some(page) = clips {
            out["clips"] = Value::Array(
                page.slice(&track.clips)
                    .iter()
                    .map(|c| self.refs.clip_fields(c))
                    .collect(),
            );
            page.describe(&mut out, track.clips.len());
        }
        if fx && let Some(instrument) = &track.instrument {
            out["instrument"] = self.refs.device_fields(instrument, "i");
        }
        if track.freeze.is_some() {
            out["freeze_stale"] = json!(self.project.freeze_is_stale(track.id));
        }
        out
    }

    fn inspect(&self, args: &Args<'_>) -> Result<Value> {
        let target = args.pos(0)?;
        if target == "@p1" {
            return self.snapshot(args, 1);
        }
        if target.starts_with("@c") {
            args.check(1, &["--notes", "--offset", "--limit"])?;
            let id = self.refs.clip(target)?;
            let (track, clip) = self.project.find_clip(id).ok_or_else(|| stale(target))?;
            let mut out = self.refs.clip_fields(clip);
            out["track"] = json!(self.refs.track_ref(track));
            if let Some(link) = clip.link {
                out["linked_clips"] = Value::Array(
                    self.project
                        .linked_clips(link)
                        .filter(|c| c.id != id)
                        .map(|c| json!(self.refs.short("c", c.id)))
                        .collect(),
                );
            }
            if args.has("--notes") || args.has("--offset") || args.has("--limit") {
                ensure!(clip.is_midi(), "note pages require a MIDI clip");
                let page = Page::parse(args)?;
                out["notes"] = Value::Array(page.slice(clip.notes()).iter().map(|n| json!({
                    "ref":self.refs.note_id(id, n.id), "pitch":n.pitch, "start":n.start.beats(),
                    "length":n.length.beats(), "velocity":(n.velocity * 127.0).round() as u8
                })).collect());
                page.describe(&mut out, clip.notes().len());
            }
            return Ok(out);
        }
        args.check(1, &["--fx", "--clips", "--offset", "--limit"])?;
        let id = self.refs.track(target)?;
        let track = self.project.track(id).ok_or_else(|| stale(target))?;
        let clips = args.has("--clips") || !args.has("--fx");
        let fx = args.has("--fx") || !args.has("--clips");
        ensure!(
            clips || !(args.has("--offset") || args.has("--limit")),
            "clip pagination requires --clips"
        );
        Ok(self.track(track, clips.then_some(Page::parse(args)?), fx))
    }

    fn read(&self, argv: &[String]) -> Result<Value> {
        let (command, rest) = argv.split_first().context("missing read command")?;
        let args = Args::parse(rest, &["--compact", "--clips", "--fx", "--notes"])?;
        match command.as_str() {
            "snapshot" => self.snapshot(&args, 0),
            "inspect" => self.inspect(&args),
            _ => bail!("expected snapshot or inspect"),
        }
    }
}

pub async fn run(ctx: &mut crate::Context, args: &[String]) -> Result<Value> {
    View {
        refs: &ctx.refs,
        project: ctx.project(),
        rev: ctx.rev,
        epoch: ctx.epoch,
    }
    .read(args)
}

fn project_fields(p: &Project) -> Value {
    let mut out = json!({
        "name":p.name, "bpm":p.tempo.bpm_at(Tick::ZERO), "meter":meter(p),
        "markers":p.markers.iter().map(|m| json!({"name":m.name, "beat":m.tick.beats()})).collect::<Vec<_>>(),
        "tempo_changes":p.tempo.points().iter().skip(1).map(|t| json!({"beat":t.tick.beats(), "bpm":t.bpm})).collect::<Vec<_>>(),
        "meter_changes":p.meter().change_ticks().map(|(i, tick, ts)| {
            json!({"bar":i+1, "beat":tick.beats(), "meter":format!("{}/{}", ts.numerator,ts.denominator)})
        }).collect::<Vec<_>>(),
    });
    if let Some(style) = &p.meta.style {
        out["style"] = json!(style);
    }
    out
}

impl Refs {
    fn track_ref(&self, t: &Track) -> String {
        self.short(track_prefix(t), t.id)
    }

    fn add_track_fields(&self, out: &mut Value, t: &Track) {
        out["ref"] = json!(self.track_ref(t));
        out["type"] = json!(kind(t));
        out["name"] = json!(t.name);
        if let Some(color) = &t.color {
            out["color"] = json!(color);
        }
        if let Some(folder) = t.folder {
            out["folder"] = json!(self.short("t", folder));
        }
        if let Some(input) = t.input {
            out["input"] = json!(input);
        }
        if t.velocity_variation != 0 {
            out["velocity_variation"] = json!(t.velocity_variation);
        }
        if t.freeze.is_some() {
            out["frozen"] = json!(true);
        }
    }

    fn channel_fields(&self, channel: &Channel) -> Value {
        let output = match channel.output {
            Output::Bus(id) => self.short("b", id),
            Output::Master => "master".into(),
        };
        json!({"gain_db":channel.volume_db, "pan":channel.pan, "mute":channel.mute, "solo":channel.solo, "output":output})
    }

    fn send_fields(&self, send: &Send) -> Value {
        json!({
            "ref":self.short("s", send.id), "target":self.short("b", send.target),
            "level_db":send.level_db, "pre_fader": send.pre_fader
        })
    }

    fn device_fields(&self, device: &Device, prefix: &str) -> Value {
        let descriptor = match &device.kind {
            DeviceKind::Builtin { id } => format!("builtin:{id}"),
            DeviceKind::Clap { plugin_id, .. } => format!("clap:{plugin_id}"),
            DeviceKind::Vst3 { class_id, .. } => format!("vst3:{class_id}"),
        };
        let mut out = json!({
            "ref":self.short(prefix,device.id), "name":device.name,
            "format":format_of(device), "kind":descriptor, "bypass":device.bypass,
            "has_state":device.state.is_some()
        });
        if let Some(side) = &device.sidechain {
            out["sidechain"] = json!({"track":self.id(side.track), "pre_fader":side.pre_fader});
        }
        if let Some(midi) = device.midi_input {
            out["midi_input"] = json!(self.short("t", midi));
        }
        if !device.aux_outputs.is_empty() {
            out["aux_outputs"] = Value::Array(device.aux_outputs.iter().map(|route| {
                json!({"port":route.port, "bus":route.bus.map(|b| self.short("b",b))})
            }).collect());
        }
        out
    }

    fn clip_fields(&self, clip: &Clip) -> Value {
        let mut out = json!({
            "ref":self.short("c",clip.id), "name":clip.name,
            "start":clip.start.beats(), "length":clip.length.beats(),
            "muted":clip.muted, "linked":clip.link.is_some()
        });
        if let Some(take) = clip.take {
            out["take"] = json!(take);
        }
        match &clip.content {
            ClipContent::Midi { notes, controllers } => {
                out["type"] = json!("midi");
                out["note_count"] = json!(notes.len());
                if !controllers.is_empty() {
                    out["controllers"] = Value::Array(controllers.iter().map(|c| {
                        json!({"controller":c.controller.to_string(), "events":c.points.len()})
                    }).collect());
                }
            }
            ClipContent::Audio {
                file,
                offset_seconds,
                gain_db,
                gain_regions,
                fade_in,
                fade_out,
                notes,
            } => {
                out["type"] = json!("audio");
                out["file"] = json!(file.to_string_lossy());
                out["offset_seconds"] = json!(offset_seconds);
                out["gain_db"] = json!(gain_db);
                if !gain_regions.is_empty() {
                    out["gain_regions"] = json!(gain_regions);
                }
                out["fade_in"] = json!(fade_in);
                out["fade_out"] = json!(fade_out);
                if let Some(notes) = notes {
                    out["audio_notes"] = json!(notes.summary());
                }
            }
        }
        out
    }
}

// Keep the large fields borrowed. A single fader edit must not serialize plugin state
// or copy every note, controller point and audio detection in both revisions.
#[derive(PartialEq)]
enum Item<'a> {
    Project(&'a Project),
    Channel(Option<&'a Track>, &'a Channel),
    Clip(&'a Clip),
    Device(&'a Device, &'static str),
    Send(&'a Send),
}

type Index<'a> = BTreeMap<String, (String, Item<'a>)>;

fn index<'a>(refs: &Refs, project: &'a Project) -> Index<'a> {
    let mut objects = BTreeMap::new();
    objects.insert("@p1".to_owned(), (String::new(), Item::Project(project)));
    for track in project.tracks.iter().map(Some).chain([None]) {
        let owner = track.map_or_else(|| "master".into(), |t| refs.track_ref(t));
        let channel = track.map_or(&project.master, |t| &t.channel);
        objects.insert(
            owner.clone(),
            (String::new(), Item::Channel(track, channel)),
        );
        if let Some(t) = track {
            for c in &t.clips {
                objects.insert(refs.short("c", c.id), (owner.clone(), Item::Clip(c)));
            }
            if let Some(d) = &t.instrument {
                objects.insert(refs.short("i", d.id), (owner.clone(), Item::Device(d, "i")));
            }
        }
        for d in &channel.inserts {
            objects.insert(refs.short("f", d.id), (owner.clone(), Item::Device(d, "f")));
        }
        for s in &channel.sends {
            objects.insert(refs.short("s", s.id), (owner.clone(), Item::Send(s)));
        }
    }
    objects
}

fn fields(refs: &Refs, owner: &str, item: &Item<'_>) -> Value {
    let mut out = match item {
        Item::Project(p) => project_fields(p),
        Item::Channel(track, c) => {
            let mut out = refs.channel_fields(c);
            if let Some(t) = track {
                refs.add_track_fields(&mut out, t);
            }
            out
        }
        Item::Clip(c) => refs.clip_fields(c),
        Item::Device(d, prefix) => refs.device_fields(d, prefix),
        Item::Send(s) => refs.send_fields(s),
    };
    out.as_object_mut().unwrap().remove("ref");
    if !owner.is_empty() {
        out["track"] = json!(owner);
    }
    out
}

/// Removed fields are explicitly null. This also handles device parameters reset to defaults.
fn changed_fields(old: Value, mut new: Value) -> Value {
    let map = new.as_object_mut().unwrap();
    for (key, value) in old.as_object().unwrap() {
        match map.get(key) {
            Some(updated) if updated == value => {
                map.remove(key);
            }
            None => {
                map.insert(key.clone(), Value::Null);
            }
            Some(_) => {}
        }
    }
    new
}

fn hidden_changes(refs: &Refs, old: &Item<'_>, new: &Item<'_>, out: &mut Value) {
    match (old, new) {
        (Item::Project(a), Item::Project(b)) => {
            if a.midi_map != b.midi_map {
                out["midi_map_changed"] = json!(true);
            }
            if a.armed != b.armed {
                out["armed"] = json!(b.armed.iter().map(|id| refs.id(id)).collect::<Vec<_>>());
            }
            if let Some(order) = reordered(
                a.tracks.iter().map(|t| refs.track_ref(t)),
                b.tracks.iter().map(|t| refs.track_ref(t)),
            ) {
                out["order"] = json!(order);
            }
        }
        (Item::Channel(a, old), Item::Channel(b, new)) => {
            if let Some(order) = reordered(
                old.inserts.iter().map(|d| refs.short("f", d.id)),
                new.inserts.iter().map(|d| refs.short("f", d.id)),
            ) {
                out["inserts"] = json!(order);
            }
            if let Some(order) = reordered(
                old.sends.iter().map(|s| refs.short("s", s.id)),
                new.sends.iter().map(|s| refs.short("s", s.id)),
            ) {
                out["sends"] = json!(order);
            }
            if let (Some(a), Some(b)) = (a, b)
                && a.freeze != b.freeze
                && a.freeze.is_some()
                && b.freeze.is_some()
            {
                out["freeze_changed"] = json!(true);
            }
        }
        (Item::Clip(a), Item::Clip(b)) => {
            if a.notes() != b.notes() {
                out["notes_changed"] = json!(true);
            }
            if a.controllers() != b.controllers() {
                out["controllers_changed"] = json!(true);
            }
            if a.link != b.link && a.link.is_some() && b.link.is_some() {
                out["link_changed"] = json!(true);
            }
            if let (ClipContent::Audio { notes: x, .. }, ClipContent::Audio { notes: y, .. }) =
                (&a.content, &b.content)
                && x != y
            {
                out["audio_notes_changed"] = json!(true);
            }
        }
        (Item::Device(a, _), Item::Device(b, _)) => {
            if a.kind != b.kind {
                out["kind_changed"] = json!(true);
            }
            if a.state != b.state {
                out["state_changed"] = json!(true);
            }
            if a.params != b.params {
                out["params"] = changed_fields(json!(a.params), json!(b.params));
            }
            if a.zones != b.zones {
                out["zones_changed"] = json!(true);
            }
            if a.modulators != b.modulators {
                out["modulators_changed"] = json!(true);
            }
        }
        _ => {}
    }
}

// Ignore index shifts caused solely by adding/removing a neighbor.
fn reordered(
    old: impl Iterator<Item = String>,
    new: impl Iterator<Item = String>,
) -> Option<Vec<String>> {
    let old: Vec<_> = old.collect();
    let new: Vec<_> = new.collect();
    let prior: HashSet<_> = old.iter().collect();
    let current: HashSet<_> = new.iter().collect();
    let moved = old
        .iter()
        .filter(|id| current.contains(id))
        .ne(new.iter().filter(|id| prior.contains(id)));
    moved.then_some(new)
}

fn compact_field(key: &str, value: &Value) -> String {
    if let Some(n) = value.as_f64() {
        match key {
            "gain_db" => return format!("gain={}dB", n as f32),
            "level_db" => return format!("level={}dB", n as f32),
            "pan" => return format!("pan={}", n as f32),
            _ => {}
        }
    }
    if value == true && key.ends_with("_changed") {
        return key.into();
    }
    let display = match value {
        Value::String(s) => label(s),
        Value::Object(_) | Value::Array(_) => label(&value.to_string()),
        _ => value.to_string(),
    };
    format!("{key}={display}")
}

// A lane belongs to a channel, but Cadenza stores lanes on the project. Compare
// their points by address so an edit to one curve doesn't invalidate every track.
fn automation_changes(before: &Project, after: &Project) -> HashSet<Option<TrackId>> {
    let mut previous: HashMap<_, _> = before
        .automation
        .iter()
        .map(|lane| (&lane.address, &lane.points))
        .collect();
    let mut changed = HashSet::new();
    for lane in &after.automation {
        if previous.remove(&lane.address) != Some(&lane.points) {
            changed.insert(lane.address.track);
        }
    }
    changed.extend(previous.into_keys().map(|address| address.track));
    changed
}

pub fn diff(refs: &Refs, before: &Project, after: &Project) -> Value {
    let automation = automation_changes(before, after);
    let mut prior = index(refs, before);
    let mut changes = Vec::new();
    let mut lines = Vec::new();
    for (id, (owner, item)) in index(refs, after) {
        if let Some((old_owner, old)) = prior.remove(&id) {
            let automated =
                matches!(&item, Item::Channel(t,_) if automation.contains(&t.map(|t|t.id)));
            if owner == old_owner && item == old && !automated {
                continue;
            }
            let mut patch =
                changed_fields(fields(refs, &old_owner, &old), fields(refs, &owner, &item));
            hidden_changes(refs, &old, &item, &mut patch);
            if automated {
                patch["automation_changed"] = json!(true);
            }
            let map = patch.as_object().unwrap();
            if !map.is_empty() {
                let description = map
                    .iter()
                    .map(|(key, value)| compact_field(key, value))
                    .collect::<Vec<_>>()
                    .join(" ");
                lines.push(format!("~ {id} {description}"));
                changes.push(json!({"op":"change","ref":id,"fields":patch}));
            }
        } else {
            let data = fields(refs, &owner, &item);
            let mut line = format!("+ {id}");
            if let Some(name) = data["name"].as_str() {
                write!(line, " {}", label(name)).unwrap();
            }
            if !owner.is_empty() {
                write!(line, " track={owner}").unwrap();
            }
            lines.push(line);
            changes.push(json!({"op":"add","ref":id,"fields":data}));
        }
    }
    for id in prior.keys() {
        lines.push(format!("- {id}"));
        changes.push(json!({"op":"remove","ref":id}));
    }
    let text = if lines.is_empty() {
        "no changes".into()
    } else {
        lines.join("\n")
    };
    json!({"changes":changes,"text":text})
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadenza_model::{Command, Document, Note};

    fn session() -> (Refs, Project) {
        let mut p = Project::new("Midnight");
        let bus = Track::new("Room", TrackKind::Bus);
        let mut bass = Track::new("Bass", TrackKind::Instrument)
            .with_instrument(Device::builtin("poly_synth", "Synth"));
        bass.channel.inserts.push(Device::builtin("gain", "Gain"));
        bass.channel.sends.push(Send::new(bus.id, -16.0));
        bass.clips.push(
            Clip::midi("Loop", Tick::ZERO, Tick::from_beats(4.0)).with_notes([
                Note::new(36, Tick::ZERO, Tick::from_beats(1.0), 100.0 / 127.0),
                Note::new(41, Tick::from_beats(2.0), Tick::from_beats(1.0), 0.5),
            ]),
        );
        p.tracks = vec![bass, bus, Track::new("Lead", TrackKind::Audio)];
        p.master.inserts.push(Device::builtin("limiter", "Limiter"));
        let mut refs = Refs::default();
        refs.refresh(&p);
        (refs, p)
    }

    fn assert_stale<T: std::fmt::Debug>(r: Result<T>) {
        let failure = r.unwrap_err();
        assert_eq!(failure.downcast_ref::<crate::Failure>().unwrap().0, 11);
    }

    #[test]
    fn reorder_delete_reload_undo_redo_and_branch_do_not_reassign_ids() -> Result<()> {
        let (mut refs, p) = session();
        let bass = refs.track("@t1")?;
        let (bus, lead) = (p.tracks[1].id, p.tracks[2].id);
        assert_eq!(refs.register("d", "builtin:reverb"), "@d1");
        assert_eq!(refs.register("param", "builtin:reverb/mix"), "@param1");
        let mut doc = Document::new(p);
        doc.execute(Command::MoveTrack {
            track: bass,
            index: 2,
        })?;
        refs.refresh(doc.project());
        assert_eq!(refs.track("@t1")?, bass);
        assert_eq!(refs.track("@t2")?, lead);
        assert_eq!(refs.track("@b1")?, bus);
        assert_eq!(refs.track(&bass.to_string())?, bass);

        doc.execute(Command::RemoveTrack { track: bass })?;
        refs.refresh(doc.project());
        let persisted = serde_json::to_string(&refs)?;
        let mut refs: Refs = serde_json::from_str(&persisted)?;
        assert_eq!(refs.resolve("@d1")?, "builtin:reverb");
        assert_eq!(refs.resolve("@param1")?, "builtin:reverb/mix");
        assert_eq!(refs.device("@f2")?, doc.project().master.inserts[0].id);
        assert_eq!(refs.id(bass), "@t1");
        assert_stale(refs.track(&bass.to_string()));
        for name in ["@t1", "@f1", "@i1", "@s1", "@c1", "@n1"] {
            assert_stale(refs.resolve(name));
        }
        doc.undo()?;
        refs.refresh(doc.project());
        let track = doc.project().track(bass).unwrap();
        assert_eq!(refs.track("@t1")?, bass);
        assert_eq!(refs.device("@i1")?, track.instrument.as_ref().unwrap().id);
        assert_eq!(refs.device("@s1")?, track.channel.sends[0].id);
        assert_eq!(refs.clip("@c1")?, track.clips[0].id);
        doc.redo()?;
        refs.refresh(doc.project());
        assert_stale(refs.track("@t1"));
        let new = Track::new("Bass", TrackKind::Audio);
        let replacement = new.id;
        doc.execute(Command::AddTrack {
            track: new,
            index: Some(0),
        })?;
        refs.refresh(doc.project());
        assert_eq!(refs.track("@t3")?, replacement);
        doc.undo()?;
        refs.refresh(doc.project());
        doc.execute(Command::AddTrack {
            track: Track::new("Bass", TrackKind::Audio),
            index: None,
        })?;
        refs.refresh(doc.project());
        assert_stale(refs.track("@t3"));
        assert_ne!(refs.track("@t4")?, replacement);
        Ok(())
    }

    #[test]
    fn malformed_wrong_kind_and_ambiguous_raw_refs_fail_closed() -> Result<()> {
        let (mut refs, p) = session();
        for bad in [
            "@",
            "@t",
            "@t0",
            "@t01",
            "@t-1",
            "@t9",
            "@t1x",
            "@t999999999999999999999",
            "@t１",
            "@c1",
        ] {
            assert_stale(refs.track(bad));
        }
        assert_stale(refs.clip("@b1"));
        assert_stale(refs.device("@t1"));
        let key = p.tracks[0].id.to_string();
        refs.register("d", &key);
        assert_eq!(refs.id(&key), key);
        assert_stale(refs.resolve(&key));
        assert_stale(refs.track("@d1"));
        assert_eq!(refs.track("@t1")?, p.tracks[0].id);
        assert_eq!(refs.track(&key)?, p.tracks[0].id);
        Ok(())
    }

    #[test]
    fn copied_note_ids_are_local_to_each_clip() -> Result<()> {
        let (mut refs, mut p) = session();
        let mut copy = p.tracks[0].clips[0].clone();
        let original_id = copy.id;
        let note = copy.notes()[0].id;
        copy.id = ClipId::new();
        let copy_id = copy.id;
        p.tracks[0].clips.push(copy);
        refs.refresh(&p);
        assert_eq!(refs.note_id(original_id, note), "@n1");
        assert_eq!(refs.note_id(copy_id, note), "@n3");
        assert_stale(refs.note(copy_id, "@n1"));
        assert_eq!(refs.note(copy_id, &note.to_string())?, note);
        p.tracks[0].clips.remove(0);
        refs.refresh(&p);
        assert_stale(refs.note(original_id, "@n1"));
        assert_eq!(refs.note(copy_id, "@n3")?, note);
        Ok(())
    }

    fn read(refs: &Refs, p: &Project, cmd: &str) -> Result<Value> {
        View {
            refs,
            project: p,
            rev: 42,
            epoch: 3,
        }
        .read(
            &cmd.split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn compact_24_tracks_with_96_clips_under_800_bytes() -> Result<()> {
        let mut p = Project::new("Midnight");
        for i in 1..=24 {
            let mut t = Track::new(format!("Mic{i:02}"), TrackKind::Audio);
            t.channel.volume_db = -6.0;
            for j in 0..4 {
                t.clips.push(Clip::audio(
                    "Take",
                    Tick::from_beats(j as f64 * 4.0),
                    Tick::from_beats(4.0),
                    "take.wav",
                ));
            }
            p.tracks.push(t);
        }
        let mut refs = Refs::default();
        refs.refresh(&p);
        let out = read(&refs, &p, "snapshot --compact")?;
        let text = out["text"].as_str().unwrap();
        assert!(text.starts_with("@p1 Midnight rev=42 epoch=3\n120bpm 4/4 4bars"));
        assert_eq!(text.matches("clips=4").count(), 24);
        assert!(text.contains("@t24 audio Mic24 -6dB"));
        assert!(
            text.len() < 800,
            "{} bytes with the CLI newline",
            text.len() + 1
        );
        assert!(out.get("tracks").is_none());
        Ok(())
    }

    #[test]
    fn selective_reads_filter_before_paging_and_preserve_project_ids() -> Result<()> {
        let (mut refs, mut p) = session();
        p.tracks
            .extend((0..80).map(|i| Track::new(format!("Lead {i}"), TrackKind::Audio)));
        refs.refresh(&p);
        let page = read(
            &refs,
            &p,
            "snapshot --query LEAD --type audio --offset 1 --limit 2",
        )?;
        assert_eq!(page["total"], 81);
        assert_eq!(page["next_offset"], 3);
        assert_eq!(page["tracks"][0]["ref"], "@t3");
        assert_eq!(page["tracks"][1]["name"], "Lead 1");
        let filtered = read(&refs, &p, "snapshot --compact --track @b1 --track @t2")?;
        let text = filtered["text"].as_str().unwrap();
        assert!(text.contains("@b1 bus Room") && text.contains("@t2 audio Lead"));
        assert!(!text.contains("Bass") && !text.contains("@f1"));
        assert_eq!(read(&refs, &p, "inspect @p1")?["next_offset"], 64);
        assert_eq!(
            read(&refs, &p, "snapshot --offset 1000")?["tracks"],
            json!([])
        );
        assert_stale(read(&refs, &p, "snapshot --track @t900"));
        for bad in [
            "snapshot --type unknown",
            "snapshot --limit 0",
            "snapshot --limit 1025",
            "snapshot --offset -1",
            "snapshot unexpected",
            "inspect @t1 --foo 4",
        ] {
            assert!(read(&refs, &p, bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn audio_clip_pages_continue_from_snapshot_and_names_cannot_inject_rows() -> Result<()> {
        let (mut refs, mut p) = session();
        let lead = &mut p.tracks[2];
        lead.name = "Vocal\n@t999\x1b[0m".into();
        for i in 0..66 {
            lead.clips.push(Clip::audio(
                "Take",
                Tick::from_beats(i as f64),
                Tick::from_beats(1.0),
                "vocals.wav",
            ));
        }
        refs.refresh(&p);
        let compact = read(&refs, &p, "snapshot --compact --track @t2")?;
        let text = compact["text"].as_str().unwrap();
        assert!(!text.contains("\n@t999") && !text.contains('\x1b'));
        let full = read(&refs, &p, "snapshot --track @t2")?;
        let track = &full["tracks"][0];
        assert_eq!(track["name"], p.tracks[2].name);
        assert_eq!(track["clips"].as_array().unwrap().len(), 64);
        assert_eq!(track["next_offset"], 64);
        let tail = read(&refs, &p, "inspect @t2 --clips --offset 64 --limit 2")?;
        assert_eq!(tail["clips"][0]["ref"], "@c66");
        assert!(tail["next_offset"].is_null());
        let clip = read(&refs, &p, "inspect @c66")?;
        assert_eq!(clip["file"], "vocals.wav");
        assert_eq!(clip["start"], 64.0);
        assert_eq!(clip["track"], "@t2");
        assert!(read(&refs, &p, "inspect @c66 --notes").is_err());
        Ok(())
    }

    #[test]
    fn inspect_track_and_clip_omit_bulk_data_by_default() -> Result<()> {
        let (refs, mut p) = session();
        p.tracks[0].channel.inserts[0].state = Some("opaque".repeat(4096));
        let out = read(&refs, &p, "inspect @t1 --clips --fx")?;
        assert_eq!(out["instrument"]["ref"], "@i1");
        assert_eq!(out["sends"][0]["ref"], "@s1");
        assert_eq!(out["sends"][0]["target"], "@b1");
        assert_eq!(out["inserts"][0]["has_state"], true);
        assert!(!out.to_string().contains("opaque"));
        assert_eq!(out["clips"][0]["note_count"], 2);
        assert!(out["clips"][0].get("notes").is_none());
        assert!(read(&refs, &p, "inspect @t1 --fx")?.get("clips").is_none());
        assert!(
            read(&refs, &p, "inspect @t1 --clips")?
                .get("inserts")
                .is_none()
        );
        let clip = read(&refs, &p, "inspect @c1 --notes --limit 1")?;
        assert_eq!(clip["track"], "@t1");
        assert_eq!(clip["notes"][0]["velocity"], 100);
        assert_eq!(clip["notes"][0]["ref"], "@n1");
        assert_eq!(clip["next_offset"], 1);
        assert_eq!(read(&refs, &p, "inspect @b1")?["type"], "bus");
        Ok(())
    }

    #[test]
    fn diff_reports_only_changed_fields_and_handles_hidden_edits() {
        let (mut refs, mut before) = session();
        before.tracks[0].channel.inserts[0].state = Some("previous".into());
        let mut after = before.clone();
        assert_eq!(diff(&refs, &before, &after)["changes"], json!([]));
        after.tracks[0].channel.volume_db = -4.0;
        assert_eq!(diff(&refs, &before, &after)["text"], "~ @t1 gain=-4dB");
        if let ClipContent::Midi { notes, .. } = &mut after.tracks[0].clips[0].content {
            notes[0].pitch += 1;
        }
        after.tracks[0].channel.inserts[0].state = Some("opaque".repeat(100));
        after.master.inserts[0].params.insert("gain".into(), -3.0);
        after.tracks[0]
            .channel
            .inserts
            .push(Device::builtin("eq", "EQ"));
        after.tracks.pop();
        refs.refresh(&after);
        let result = diff(&refs, &before, &after);
        let text = result["text"].as_str().unwrap();
        for expected in [
            "~ @c1 notes_changed",
            "~ @f1 state_changed",
            "+ @f3 EQ track=@t1",
            "- @t2",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert!(!result.to_string().contains("opaque"));
        let undo = diff(&refs, &after, &before);
        let fx = undo["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["ref"] == "@f2")
            .unwrap();
        assert_eq!(fx["fields"], json!({"params":{"gain":null}}));
    }

    #[test]
    fn diff_locates_automation_edits_without_emitting_all_points() {
        use cadenza_core::ParamAddress;
        use cadenza_model::{AutomationLane, AutomationPoint};
        let (refs, mut before) = session();
        let bus = before.tracks[1].id;
        before.automation.push(AutomationLane::new(
            ParamAddress::track_volume(bus),
            vec![AutomationPoint::new(Tick::ZERO, -6.0)],
        ));
        let mut after = before.clone();
        after.automation[0].points[0].value = -3.0;
        let bus_edit = "~ @b1 automation_changed";
        assert_eq!(diff(&refs, &before, &after)["text"], bus_edit);
        after.automation.clear();
        assert_eq!(diff(&refs, &before, &after)["text"], bus_edit);
        assert_eq!(diff(&refs, &after, &before)["text"], bus_edit);
        after.tracks.swap(0, 1);
        let order = diff(&refs, &before, &after);
        assert!(order["text"].as_str().unwrap().contains("~ @p1 order="));
    }
}
