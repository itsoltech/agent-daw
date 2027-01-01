//! Record the processed master from an immutable offline graph. The destination
//! enters the document only after capture and starts muted to avoid doubling.

use std::path::{Path, PathBuf};

use cadenza_core::paths::real_path;
use cadenza_engine::{RenderOptions, export::print_master};
use cadenza_model::{Clip, Command, Project, ProjectLayout, Track, TrackKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::McpError;
use crate::session::{ChangeKey, Session, SharedSession};
use crate::tools::render::resolve_range;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PrintMixArgs {
	/// First beat to capture, counting quarter notes from zero. Defaults to song start.
	pub start_beat: Option<f64>,
	/// Exclusive end beat. Defaults to the last clip or marker, with no extra tail.
	pub end_beat: Option<f64>,
	/// First bar to capture, starting at bar 1. Use bars or beats for the whole range.
	pub start_bar: Option<u32>,
	/// Last bar to include. For example, bars 2 through 5 print four bars.
	pub end_bar: Option<u32>,
	/// Stereo float WAV sample rate in Hz, 8000 to 384000. Defaults to 48000.
	pub sample_rate: Option<u32>,
	/// Output folder. Required for an unsaved project. Defaults to the project's Audio folder.
	pub output_dir: Option<String>,
	/// Name of the new muted audio track and clip. The file gets a unique generated name.
	pub name: Option<String>,
}

fn io(path: &Path, error: impl std::fmt::Display) -> McpError {
	McpError::Io {
		path: path.display().to_string(),
		message: error.to_string(),
	}
}

fn destination(project_path: Option<&Path>, folder: Option<&str>) -> Result<PathBuf, McpError> {
	let dir = match folder {
		Some(dir) if dir.trim().is_empty() => {
			return Err(McpError::Invalid("Supply a nonempty output_dir.".into()));
		}
		Some(folder) => PathBuf::from(folder),
		None => ProjectLayout::new(project_path.ok_or_else(|| {
			McpError::Invalid("Save the project or supply output_dir for the print.".into())
		})?)
		.audio_dir(),
	};
	std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
	// Refuse a redirected Audio folder, including an existing junction.
	let meta = dir.symlink_metadata().map_err(|e| io(&dir, e))?;
	if !meta.is_dir() {
		return Err(McpError::Invalid(
			"Use a regular output folder for the print.".into(),
		));
	}
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt;
		if meta.file_attributes() & 0x400 != 0 {
			return Err(McpError::Invalid(
				"Choose an output folder without a junction.".into(),
			));
		}
	}
	let real = real_path(&dir).map_err(|e| io(&dir, e))?;
	if real.to_str().is_none() {
		return Err(McpError::Invalid(
			"Choose a UTF-8 output path for the project.".into(),
		));
	}
	Ok(real)
}

struct Print {
	temp: NamedTempFile,
	path: PathBuf,
	track: Track,
	sample_rate: u32,
	frames: u64,
}

impl Print {
	fn capture(
		project: &Project,
		project_path: Option<&Path>,
		args: PrintMixArgs,
		mut opts: RenderOptions,
	) -> Result<Self, McpError> {
		if [args.start_beat, args.end_beat]
			.into_iter()
			.flatten()
			.any(|b| !b.is_finite() || b < 0.0)
		{
			return Err(McpError::Invalid(
				"Use finite, nonnegative beats for the print.".into(),
			));
		}
		let (start, end) = resolve_range(
			project,
			args.start_beat,
			args.end_beat,
			args.start_bar,
			args.end_bar,
		)?;
		let end = end.unwrap_or_else(|| project.end_tick());
		if end <= start {
			return Err(McpError::Invalid(
				"Choose a print range ending after its start.".into(),
			));
		}
		opts.start = start;
		opts.end = Some(end);
		let dir = destination(project_path, args.output_dir.as_deref())?;
		let temp = NamedTempFile::new_in(&dir).map_err(|e| io(&dir, e))?;
		let frames = print_master(project, &opts, temp.as_file(), temp.path())?;
		temp.as_file().sync_all().map_err(|e| io(temp.path(), e))?;

		let name = args
			.name
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.unwrap_or("Mix print");
		let mut track = Track::new(name, TrackKind::Audio);
		let path = dir.join(format!("print-{}.wav", track.id));
		track.channel.mute = true;
		track
			.clips
			.push(Clip::audio(name, start, end - start, &path));
		Ok(Self {
			temp,
			path,
			track,
			sample_rate: opts.sample_rate,
			frames,
		})
	}

	fn attach(
		self,
		session: &mut Session,
		key: ChangeKey,
		project_path: Option<&Path>,
	) -> Result<Value, McpError> {
		if session.change_key() != key || session.path() != project_path {
			return Err(McpError::Invalid(
				"The project changed during capture. Print the current mix again.".into(),
			));
		}
		let clip = &self.track.clips[0];
		let result = json!({
			"track_id": self.track.id,
			"clip_id": clip.id,
			"path": self.path,
			"start_beat": clip.start.beats(),
			"length_beats": clip.length.beats(),
			"sample_rate": self.sample_rate,
			"frames": self.frames,
			"muted": self.track.channel.mute,
		});
		self.temp
			.persist_noclobber(&self.path)
			.map_err(|e| io(&self.path, e))?;
		let command = Command::AddTrack {
			track: self.track,
			index: None,
		};
		if let Err(error) = session.document_mut().execute(command) {
			std::fs::remove_file(&self.path).map_err(|e| io(&self.path, e))?;
			return Err(error.into());
		}
		// Undo removes the track and its clip together. Redo still needs the file.
		Ok(result)
	}
}

/// Print a range of the master, including inserts and automation, as one undoable edit.
pub async fn print_mix(session: SharedSession, args: PrintMixArgs) -> Result<Value, McpError> {
	let lock = || {
		session
			.lock()
			.map_err(|_| McpError::Invalid("The session is unavailable.".into()))
	};
	let (key, project_path, project, opts) = {
		let mut s = lock()?;
		let opts = RenderOptions {
			sample_rate: args.sample_rate.unwrap_or(48_000),
			plugins: s.plugins_for_project(),
			hosting: s.plugin_hosting().clone(),
			..RenderOptions::default()
		};
		(
			s.change_key(),
			s.path().map(Path::to_owned),
			s.document().project().clone(),
			opts,
		)
	};
	let (print, project_path) = tokio::task::spawn_blocking(move || {
		Print::capture(&project, project_path.as_deref(), args, opts).map(|p| (p, project_path))
	})
	.await
	.map_err(|e| McpError::Invalid(format!("The mix print task failed. {e}")))??;
	let mut s = lock()?;
	print.attach(&mut s, key, project_path.as_deref())
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_engine::render_offline;
	use cadenza_model::{ClipContent, Device, Document, Note};

	fn song() -> Project {
		let mut p = Project::new("Print test");
		p.tempo.set_point(Tick::from_beats(8.0), 96.0);
		let mut t = Track::new("Pattern", TrackKind::Instrument)
			.with_instrument(Device::builtin("poly_synth", "Synth").with_param("amp_attack", 0.0));
		t.channel.pan = 0.3;
		let notes = [(64, 3.75), (59, 7.0), (62, 11.5), (55, 18.0)].map(|(pitch, beat)| {
			Note::new(pitch, Tick::from_beats(beat), Tick::from_beats(0.125), 0.7)
		});
		t.clips
			.push(Clip::midi("Notes", Tick::ZERO, Tick::from_beats(20.0)).with_notes(notes));
		p.tracks.push(t);
		p.master.inserts.push(
			Device::builtin("delay", "Echo")
				.with_param("sync", 0.0)
				.with_param("time", 250.0)
				.with_param("feedback", 0.0)
				.with_param("mix", 100.0),
		);
		p.master
			.inserts
			.push(Device::builtin("limiter", "Lookahead"));
		p.master.volume_db = -3.0;
		p
	}

	#[tokio::test]
	async fn four_bars_match_the_processed_master_and_undo_in_one_step() {
		let dir = tempfile::tempdir().unwrap();
		let saved = dir.path().join("mix.cdz");
		let p = song();
		p.save_json(&saved).unwrap();
		let opts = RenderOptions {
			sample_rate: 12_000,
			end: Some(p.end_tick()),
			..Default::default()
		};
		let full = render_offline(&p, &opts).unwrap();
		let mut s = Session::new();
		s.reset(Document::new(p.clone()), Some(saved));
		let shared = s.into_shared();
		let result = print_mix(
			shared.clone(),
			PrintMixArgs {
				sample_rate: Some(12_000),
				start_bar: Some(2),
				end_bar: Some(5),
				..Default::default()
			},
		)
		.await
		.unwrap();
		let path = Path::new(result["path"].as_str().unwrap());
		assert_eq!(
			path.parent().unwrap(),
			real_path(dir.path().join("Audio")).unwrap()
		);
		let wav = cadenza_audio_io::decode_file(path).unwrap();
		assert_eq!(wav.sample_rate(), 12_000);
		assert_eq!(wav.frames(), 114_000);
		assert_eq!(result["frames"], wav.frames());
		assert_eq!(result["start_beat"], 4.0);
		assert_eq!(result["length_beats"], 16.0);
		// The first echo is from a note that ended before the print started.
		assert!(wav.channel(0)[..6_000].iter().any(|v| v.abs() > 0.001));
		assert_eq!(wav.channel(0), &full.left[24_000..]);
		assert_eq!(wav.channel(1), &full.right[24_000..]);
		let mut s = shared.lock().unwrap();
		let doc = s.document_mut();
		assert_eq!(doc.revision(), 1);
		let track = &doc.project().tracks[1];
		assert_eq!(result["track_id"], json!(track.id));
		assert!(track.channel.mute && track.input.is_none() && track.channel.sends.is_empty());
		let clip = &track.clips[0];
		assert_eq!(result["clip_id"], json!(clip.id));
		assert_eq!(clip.start, Tick::from_beats(4.0));
		assert_eq!(clip.end(), p.end_tick());
		assert!(matches!(&clip.content, ClipContent::Audio { file, .. } if file == path));
		assert_eq!(render_offline(doc.project(), &opts).unwrap(), full);
		doc.undo().unwrap();
		assert_eq!(doc.project(), &p);
		assert!(!doc.can_undo());
		doc.redo().unwrap();
		assert!(path.is_file());
		assert_eq!(
			doc.project().tracks[1].clips[0].start,
			Tick::from_beats(4.0)
		);
	}

	fn small_print(dir: &Path) -> PrintMixArgs {
		PrintMixArgs {
			output_dir: Some(dir.to_string_lossy().into_owned()),
			name: Some("../mix".into()),
			end_beat: Some(0.25),
			..Default::default()
		}
	}

	#[tokio::test]
	async fn unsaved_needs_a_folder_and_duplicate_names_never_reuse_files() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = Session::new();
		s.reset(Document::new(song()), None);
		let shared = s.into_shared();
		let err = print_mix(shared.clone(), PrintMixArgs::default())
			.await
			.unwrap_err();
		assert!(err.to_string().contains("output_dir"));
		let server = crate::CadenzaServer::with_shared_session(shared);
		let mut paths = Vec::new();
		for _ in 0..2 {
			let out = server
				.call_tool_json(
					"print_mix",
					json!({
						"output_dir": dir.path(),
						"name": "../mix",
						"start_beat": 4.0,
						"end_beat": 5.0
					}),
				)
				.await
				.unwrap();
			assert_eq!(out["frames"], 24_000);
			let path = PathBuf::from(out["path"].as_str().unwrap());
			assert_eq!(path.parent().unwrap(), real_path(dir.path()).unwrap());
			assert!(path.is_file());
			paths.push(path);
		}
		assert_ne!(paths[0], paths[1]);
		assert_eq!(
			std::fs::read(&paths[0]).unwrap(),
			std::fs::read(&paths[1]).unwrap()
		);
		assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
	}

	#[test]
	fn stale_or_colliding_print_drops_staged_media_without_an_edit() {
		let dir = tempfile::tempdir().unwrap();
		let mut s = Session::new();
		let stage = || {
			Print::capture(
				&song(),
				None,
				small_print(dir.path()),
				RenderOptions::default(),
			)
			.unwrap()
		};
		let pending = stage();
		let key = s.change_key();
		s.reset(Document::new(song()), None);
		assert!(pending.attach(&mut s, key, None).is_err());
		let pending = stage();
		let key = s.change_key();
		s.document_mut()
			.execute(Command::AddTrack {
				track: Track::new("Another edit", TrackKind::Audio),
				index: None,
			})
			.unwrap();
		assert!(pending.attach(&mut s, key, None).is_err());
		assert_eq!(s.document().history_labels().len(), 1);
		assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
		let pending = stage();
		let path = pending.path.clone();
		std::fs::write(&path, b"existing file").unwrap();
		let key = s.change_key();
		assert!(pending.attach(&mut s, key, None).is_err());
		assert_eq!(std::fs::read(&path).unwrap(), b"existing file");
		assert_eq!(s.change_key(), key);
		assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
	}

	#[tokio::test]
	async fn invalid_ranges_and_render_warnings_leave_no_clip_or_wav() {
		let dir = tempfile::tempdir().unwrap();
		let mut p = Project::new("Missing input");
		let mut t = Track::new("Missing", TrackKind::Audio);
		t.clips.push(Clip::audio(
			"Source",
			Tick::ZERO,
			Tick(960),
			dir.path().join("missing.wav"),
		));
		p.tracks.push(t);
		let mut s = Session::new();
		s.reset(Document::new(p.clone()), None);
		let shared = s.into_shared();
		for args in [
			PrintMixArgs {
				start_beat: Some(-1.0),
				..small_print(dir.path())
			},
			PrintMixArgs {
				start_beat: Some(0.25),
				..small_print(dir.path())
			},
			PrintMixArgs {
				start_bar: Some(1),
				..small_print(dir.path())
			},
			PrintMixArgs {
				end_beat: Some(f64::MAX),
				..small_print(dir.path())
			},
			PrintMixArgs {
				sample_rate: Some(0),
				..small_print(dir.path())
			},
			PrintMixArgs {
				start_beat: Some(1e9),
				end_beat: Some(1e9 + 1.0),
				..small_print(dir.path())
			},
		] {
			assert!(matches!(
				print_mix(shared.clone(), args).await,
				Err(McpError::Invalid(_)
					| McpError::Engine(cadenza_engine::EngineError::InvalidOptions(_)))
			));
		}
		let err = print_mix(shared.clone(), small_print(dir.path()))
			.await
			.unwrap_err();
		assert!(err.to_string().contains("missing.wav"), "{err}");
		assert_eq!(shared.lock().unwrap().document().project(), &p);
		assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
	}

	#[cfg(unix)]
	#[test]
	fn linked_audio_directory_is_rejected() {
		let dir = tempfile::tempdir().unwrap();
		let elsewhere = tempfile::tempdir().unwrap();
		std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("Audio")).unwrap();
		assert!(destination(Some(&dir.path().join("mix.cdz")), None).is_err());
		assert!(
			std::fs::read_dir(elsewhere.path())
				.unwrap()
				.next()
				.is_none()
		);
	}
}
