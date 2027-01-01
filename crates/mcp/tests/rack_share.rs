//! Portable Rack exchange and concurrent preset library writers.
use std::fs;
use std::path::Path;
use std::sync::Barrier;

use cadenza_core::Tick;
use cadenza_engine::{RenderOptions, render_offline};
use cadenza_mcp::Session;
use cadenza_mcp::tools::{
	portable,
	presets::{self, rack},
};
use cadenza_model::{Clip, Device, Document, Note, Project, SampleZone, Track, TrackKind};

fn fixture(root: &Path) -> Device {
	let wav = root.join("original take.wav");
	let audio = cadenza_audio_io::AudioBuffer::from_planar(
		48000,
		vec![(0..4800).map(|i| (i as f32 * 0.1).sin() * 0.2).collect()],
	)
	.unwrap();
	cadenza_audio_io::export(
		&audio,
		&wav,
		&cadenza_audio_io::ExportOptions::wav(cadenza_audio_io::WavSampleFormat::Float32),
	)
	.unwrap();
	let mut d = Device::builtin("instrument_rack", "Original track label")
		.with_param("sample_solo", 1.0)
		.with_param("sample_mute", 0.0)
		.with_param("macro1", 23.0);
	for (lo, hi) in [(0., 0.49), (0.5, 1.)] {
		for tune in [-0.2, 0.2] {
			let mut zone = SampleZone::full_keyboard(&wav, 60);
			zone.vel_low = lo;
			zone.vel_high = hi;
			zone.tune = tune;
			zone.round_robin = 1;
			d.zones.push(zone);
		}
	}
	d
}

#[test]
fn share_relocate_import_undo_and_reopen_without_the_original_library() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let d = fixture(root);
	let mut track = Track::new("One", TrackKind::Instrument).with_instrument(d.clone());
	track.clips.push(
		Clip::midi("Loop", Tick::ZERO, Tick::from_beats(2.)).with_notes(
			[0.35, 0.35, 0.8, 0.8]
				.into_iter()
				.enumerate()
				.map(|(i, v)| {
					Note::new(
						60,
						Tick::from_beats(i as f64 * 0.5),
						Tick::from_beats(0.3),
						v,
					)
				}),
		),
	);
	let mut project = Project::new("Test");
	project.tracks.push(track);
	let opts = RenderOptions {
		end: Some(Tick::from_beats(2.)),
		..Default::default()
	};
	let original = render_offline(&project, &opts).unwrap();
	assert!(original.left.iter().any(|x| x.abs() > 0.001));
	let bundle = rack::export(&d, root).unwrap();
	assert_eq!(fs::read_dir(&bundle).unwrap().count(), 2);
	let manifest = fs::read_to_string(bundle.join("rack.json")).unwrap();
	assert!(!manifest.contains("original take") && !manifest.contains("Original track"));
	assert!(!manifest.contains(&*root.to_string_lossy()));
	let moved = root.join("received");
	fs::rename(bundle, &moved).unwrap();
	fs::remove_file(&d.zones[0].sample.path).unwrap();
	let receiver = root.join("receiver");
	let imported = rack::read(&moved, &receiver).unwrap();
	fs::remove_dir_all(&moved).unwrap();
	let target = project.tracks[0].id;
	let blank = Device::builtin("instrument_rack", "Blank");
	let id = blank.id;
	project.tracks[0].instrument = Some(blank);
	let mut session = Session::new();
	let file = root.join("song").join("local.cdz");
	session.reset(Document::new(project.clone()), Some(file.clone()));
	let result = imported.apply(&mut session, Some(target), id).unwrap();
	assert_eq!(result.zones, Some(4));
	assert_eq!(session.document().history_labels().len(), 1);
	session.document_mut().undo().unwrap();
	assert_eq!(session.document().project(), &project);
	session.document_mut().redo().unwrap();
	assert_eq!(
		render_offline(session.document().project(), &opts).unwrap(),
		original
	);
	let collected = portable::collect_files(&mut session, Default::default()).unwrap();
	assert_eq!(collected.copied.len(), 1);
	let now = session.document().project();
	now.save_json(&file).unwrap();
	let archive = root.join("song.cdzpack");
	assert!(
		portable::pack_project(now, &file, &archive, false)
			.unwrap()
			.outside
			.is_empty()
	);
	fs::remove_dir_all(&receiver).unwrap();
	fs::remove_dir_all(file.parent().unwrap()).unwrap();
	let unpacked = portable::unpack_project(&archive, &root.join("restored")).unwrap();
	let loaded = Project::load_json(&unpacked).unwrap();
	assert_eq!(render_offline(&loaded, &opts).unwrap(), original);
}

#[test]
fn incomplete_bundle_does_not_install_the_earlier_sample() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let bundle = rack::export(&fixture(root), root).unwrap();
	let file = bundle.join("rack.json");
	let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
	data["patch"]["zones"][3]["sample"]["path"] = format!("{}.wav", "0".repeat(64)).into();
	fs::write(file, serde_json::to_vec(&data).unwrap()).unwrap();
	let store = root.join("store");
	assert!(rack::read(&bundle, &store).is_err());
	let samples = store.join("instrument_rack/Samples");
	assert!(fs::read_dir(samples).unwrap().next().is_none());
}

#[test]
fn reject_tampering_missing_samples_and_external_references() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let d = fixture(root);
	let bundle = rack::export(&d, root).unwrap();
	let manifest = bundle.join("rack.json");
	let store = root.join("store");
	let sample = fs::read_dir(&bundle)
		.unwrap()
		.flatten()
		.map(|e| e.path())
		.find(|p| p != &manifest)
		.unwrap();
	let name = sample.file_name().unwrap().to_str().unwrap();
	let json = fs::read_to_string(&manifest).unwrap();
	fs::write(&manifest, json.replace(name, "../original take.wav")).unwrap();
	assert!(rack::read(&bundle, &store).is_err());
	fs::write(&manifest, json).unwrap();
	fs::write(&sample, b"damaged").unwrap();
	assert!(rack::read(&bundle, &store).is_err());
	fs::remove_file(&sample).unwrap();
	assert!(rack::read(&bundle, &store).is_err());
	#[cfg(unix)]
	{
		std::os::unix::fs::symlink(&d.zones[0].sample.path, &sample).unwrap();
		assert!(rack::read(&bundle, &store).is_err());
	}
}

fn save(root: &Path, barrier: &Barrier, value: f32) -> bool {
	let d = Device::builtin("instrument_rack", "Rack").with_param("macro1", value);
	let t = Track::new("One", TrackKind::Instrument).with_instrument(d.clone());
	let args = presets::SavePresetArgs {
		track_id: Some(t.id),
		device_id: d.id,
		name: "Test".into(),
		overwrite: false,
	};
	let mut p = Project::new("Test");
	p.tracks.push(t);
	let mut s = Session::new();
	s.set_preset_dir(root);
	s.reset(Document::new(p), None);
	barrier.wait();
	presets::save_preset(&mut s, args).is_ok()
}

#[test]
fn concurrent_saves_publish_only_one_complete_preset() {
	let temp = tempfile::tempdir().unwrap();
	let barrier = Barrier::new(2);
	std::thread::scope(|scope| {
		let first = scope.spawn(|| save(temp.path(), &barrier, 18.0));
		let second = save(temp.path(), &barrier, 77.0);
		assert_ne!(first.join().unwrap(), second);
		let bytes = fs::read(temp.path().join("instrument_rack/Test.json")).unwrap();
		let patch: presets::UserPreset = serde_json::from_slice(&bytes).unwrap();
		assert_eq!(patch.params["macro1"], if second { 77.0 } else { 18.0 });
	});
}

#[cfg(unix)]
#[test]
fn save_refuses_a_redirected_device_folder() {
	let temp = tempfile::tempdir().unwrap();
	let target = tempfile::tempdir().unwrap();
	std::os::unix::fs::symlink(target.path(), temp.path().join("instrument_rack")).unwrap();
	assert!(!save(temp.path(), &Barrier::new(1), 0.0));
	assert!(!target.path().join("Test.json").exists());
}
