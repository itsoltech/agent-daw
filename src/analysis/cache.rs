//! A reference identifies a specific measurement, even when a fresh render of
//! the same project produces a different result (e.g. a random synthesizer).
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use cadenza_mcp::tools::mix;
use cadenza_model::{ClipContent, DeviceKind, Project};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::Report;
use crate::{Context, error};

const SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Stamp {
    schema: u32,
    pub epoch: u64,
    pub rev: u64,
    pub sample_rate: u32,
    inputs: [u8; 32],
}

pub(super) fn stale(reason: impl std::fmt::Display) -> anyhow::Error {
    error(
        31,
        format!("stale analysis ({reason}), run analyze mix --cache again"),
    )
}

// The Linux change time also detects a same-size in-place rewrite with the
// original mtime restored. A bundle's directory timestamp alone misses edits
// inside it. Walk in stable order and break cycles through directory symlinks.
fn stamp_file(path: &Path, digest: &mut Sha256, dirs: &mut BTreeSet<PathBuf>) -> Result<()> {
    let m = path
        .metadata()
        .with_context(|| format!("stat {}", path.display()))?;
    let bytes = path.as_os_str().as_encoded_bytes();
    digest.update(bytes.len().to_le_bytes());
    digest.update(bytes);
    digest.update(m.len().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        digest.update(m.dev().to_le_bytes());
        digest.update(m.ino().to_le_bytes());
        digest.update(m.ctime().to_le_bytes());
        digest.update(m.ctime_nsec().to_le_bytes());
        digest.update(m.mtime().to_le_bytes());
        digest.update(m.mtime_nsec().to_le_bytes());
    }
    #[cfg(not(unix))]
    if m.is_file() {
        use std::io::Read;
        let mut file = fs::File::open(path)?;
        let mut buf = vec![0; 65536];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
    }
    if m.is_dir() && dirs.insert(path.canonicalize()?) {
        let files = fs::read_dir(path)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<BTreeSet<_>>>()?;
        for file in files {
            stamp_file(&file, digest, dirs)?;
        }
    }
    Ok(())
}

fn media(project: &Project) -> BTreeSet<PathBuf> {
    let mut files: BTreeSet<_> = project.file_refs().into_iter().map(|f| f.path).collect();
    for track in &project.tracks {
        if let Some(freeze) = &track.freeze {
            files.insert(freeze.file.clone());
        }
        for clip in &track.clips {
            if let ClipContent::Audio {
                file,
                notes: Some(edits),
                ..
            } = &clip.content
                && edits.is_edited()
                && let Some(cache) = cadenza_engine::note_render::ready(file, edits)
            {
                files.insert(cache);
            }
        }
    }
    files
}

impl Stamp {
    pub fn current(ctx: &mut Context, sample_rate: u32) -> Result<Self> {
        let plugins = ctx.session.plugins_for_project();
        let library = ctx.session.library();
        let project = ctx.project();
        let mut digest = Sha256::new();
        digest.update(env!("CARGO_PKG_VERSION"));
        digest.update(serde_json::to_vec(project)?);
        digest.update(serde_json::to_vec(&mix::resolve_targets(
            project,
            &library,
            &Default::default(),
        ))?);
        // A clip referring to a library pattern can change the inferred
        // track role even if the project's style and audio have not changed.
        for track in &project.tracks {
            if track.clips.iter().any(|clip| clip.name.ends_with(']')) {
                digest.update(serde_json::to_vec(&mix::track_role(
                    project, &library, track.id,
                ))?);
            }
        }
        let mut files = media(project);
        ensure!(
            files.iter().all(|p| p.is_file()),
            "missing or invalid audio file"
        );
        if let Some(catalog) = plugins {
            let hosting = ctx.session.plugin_hosting();
            digest.update(format!("{hosting:?}"));
            if hosting.mode == cadenza_engine::HostingMode::Sandboxed {
                files.insert(match &hosting.sandbox.executable {
                    Some(path) => path.clone(),
                    None => cadenza_plugin_host::sandbox_path()?,
                });
            }
            let devices = project
                .tracks
                .iter()
                .flat_map(|t| t.devices())
                .chain(&project.master.inserts);
            for d in devices {
                let path = match &d.kind {
                    DeviceKind::Builtin { .. } => continue,
                    DeviceKind::Clap { path, .. } | DeviceKind::Vst3 { path, .. } => path,
                };
                let desc = cadenza_mcp::convert::plugin_ref_of(d, &catalog)
                    .filter(|p| p.path == *path)
                    .with_context(|| format!("missing plug-in {}", d.name))?;
                digest.update(serde_json::to_vec(desc)?);
                files.insert(desc.path.clone());
            }
        }
        let mut dirs = BTreeSet::new();
        for file in files {
            stamp_file(&file, &mut digest, &mut dirs)?;
        }
        Ok(Self {
            schema: SCHEMA,
            epoch: ctx.epoch,
            rev: ctx.rev,
            sample_rate,
            inputs: digest.finalize().into(),
        })
    }

    pub fn verify(&self, ctx: &mut Context) -> Result<()> {
        if self.epoch != ctx.epoch || self.rev != ctx.rev {
            return Err(stale("project revision changed"));
        }
        if *self != Self::current(ctx, self.sample_rate).map_err(stale)? {
            return Err(stale("render inputs changed"));
        }
        Ok(())
    }

    fn index(&self, ctx: &Context) -> PathBuf {
        ctx.home
            .join("analysis")
            .join(format!("latest-{}-{}.json", self.epoch, self.sample_rate))
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("missing analysis directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

pub(super) fn key(bytes: &[u8]) -> Uuid {
    let digest = Sha256::digest(bytes);
    let mut id = [0; 16];
    id.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(id)
}

pub(super) fn save(ctx: &mut Context, kind: &str, data: &impl Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(data)?;
    let id = key(&bytes);
    write(
        &ctx.home.join("analysis").join(format!("{kind}-{id}.json")),
        &bytes,
    )?;
    Ok(ctx.refs.register(kind, id))
}

pub(super) fn load<T: DeserializeOwned>(ctx: &Context, kind: &str, name: &str) -> Result<T> {
    let id = Uuid::parse_str(&ctx.refs.resolve(name).map_err(stale)?).map_err(stale)?;
    let path = ctx.home.join("analysis").join(format!("{kind}-{id}.json"));
    let bytes = fs::read(path).map_err(|_| stale(format!("{name} unavailable")))?;
    ensure!(key(&bytes) == id, stale("damaged entry"));
    serde_json::from_slice(&bytes).map_err(stale)
}

pub(super) fn historical(ctx: &Context, name: &str) -> Result<Report> {
    let report: Report = load(ctx, "r", name)?;
    ensure!(
        report.stamp.epoch == ctx.epoch && report.stamp.schema == SCHEMA,
        stale("different project or analysis version")
    );
    Ok(report)
}

pub(super) fn latest(ctx: &mut Context, stamp: &Stamp) -> Option<(String, Report)> {
    let raw = fs::read(stamp.index(ctx)).ok()?;
    let id: Uuid = serde_json::from_slice(&raw).ok()?;
    let report = historical(ctx, &id.to_string()).ok()?;
    (report.stamp == *stamp).then(|| (ctx.refs.register("r", id), report))
}

pub(super) fn publish(ctx: &mut Context, report: &Report) -> Result<String> {
    let name = save(ctx, "r", report)?;
    write(
        &report.stamp.index(ctx),
        &serde_json::to_vec(&ctx.refs.resolve(&name)?)?,
    )?;
    Ok(name)
}

#[test]
fn nested_plugin_replacement_invalidates_bundle_with_unchanged_root_timestamp() {
    let temp = tempfile::tempdir().unwrap();
    let bundle = temp.path().join("Effect.vst3");
    let dir = bundle.join("Contents/x86_64-linux");
    fs::create_dir_all(&dir).unwrap();
    let lib = dir.join("Effect.so");
    fs::write(&lib, b"test").unwrap();
    let stamp = || {
        let mut digest = Sha256::new();
        stamp_file(&bundle, &mut digest, &mut BTreeSet::new()).unwrap();
        digest.finalize()
    };
    let original = stamp();
    let mtime = bundle.metadata().unwrap().modified().unwrap();
    let replacement = dir.join("replacement.so");
    fs::write(&replacement, b"next").unwrap();
    fs::rename(&replacement, &lib).unwrap();
    assert_eq!(mtime, bundle.metadata().unwrap().modified().unwrap());
    assert_ne!(stamp(), original);
}
