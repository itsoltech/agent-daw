//! Windows and Unix media paths, including archives produced on another OS.

use std::{fs, io::Write, path::Path};

use cadenza_core::Tick;
use cadenza_mcp::tools::portable::*;
use cadenza_model::{Clip, Device, Project, SampleZone, Track, TrackKind};
use zip::{ZipWriter, write::SimpleFileOptions};

fn project(audio: &str, sample: &str) -> Project {
	let mut p = Project::new("Tour");
	let mut track = Track::new("Vocal", TrackKind::Audio);
	track
		.clips
		.push(Clip::audio("Lead", Tick::ZERO, Tick(960), audio));
	p.tracks.push(track);
	let mut drums = Device::builtin("sampler", "Drums");
	drums.zones.push(SampleZone::full_keyboard(sample, 60));
	p.tracks
		.push(Track::new("Beat", TrackKind::Instrument).with_instrument(drums));
	p
}

fn write_zip(archive: &Path, entries: &[(&str, &[u8])]) {
	let mut zip = ZipWriter::new(fs::File::create(archive).unwrap());
	for (path, data) in entries {
		zip.start_file(*path, SimpleFileOptions::default()).unwrap();
		zip.write_all(data).unwrap();
	}
	zip.finish().unwrap();
}

#[test]
fn windows_separators_in_zip_and_project_reopen_and_repack_with_native_paths() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let archive = root.join("Windows.cdzpack");
	let p = project(r"Audio\Main.wav", r"Samples\Kit\Stopa.wav");
	write_zip(
		&archive,
		&[
			(r"Tour\Tour.CDZ", p.to_json_string().unwrap().as_bytes()),
			(r"Tour\Audio\Main.wav", b"vocal"),
			(r"Tour\Samples\Kit\Stopa.wav", b"kick"),
		],
	);
	let opened = unpack_project(&archive, &root.join("one")).unwrap();
	assert_eq!(opened, root.join("one/Tour/Tour.CDZ"));
	let (doc, missing) = open_document(&opened).unwrap();
	assert!(missing.is_empty(), "{missing:?}");
	let refs = doc.project().file_refs();
	assert_eq!(refs[0].path, root.join("one/Tour/Audio/Main.wav"));
	assert_eq!(refs[1].path, root.join("one/Tour/Samples/Kit/Stopa.wav"));

	let copy = root.join("one/Tour/Tour.cdzpack");
	let report = pack_project(doc.project(), &opened, &copy, false).unwrap();
	assert_eq!(report.files, 3);
	assert!(report.outside.is_empty());
	let other = unpack_project(&copy, &root.join("two")).unwrap();
	let json = fs::read_to_string(&other).unwrap();
	assert!(json.contains("\"Audio/Main.wav\""));
	assert!(json.contains("\"Samples/Kit/Stopa.wav\""));
	let (doc, missing) = open_document(&other).unwrap();
	assert!(missing.is_empty());
	assert_eq!(
		fs::read(&doc.project().file_refs()[1].path).unwrap(),
		b"kick"
	);
}

#[test]
fn windows_paths_stay_external_and_search_leaves_tied_matches_unresolved() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let p = project(
		r"C:\Other\Vocals\Main.wav",
		r"C:\Other\samples\factory\Kick.wav",
	);
	let file = root.join("Tour/Tour.cdz");
	p.save_json(&file).unwrap();
	let p = Project::load_json(&file).unwrap();
	let missing = p.missing_files();
	assert_eq!(missing.len(), 2);
	let folder = root.join("library");
	let factory = folder.join("samples/factory");
	let vocal = folder.join("Vocals/Main.wav");
	for path in [
		&vocal,
		&folder.join("other/Main.wav"),
		&factory.join("Kick.wav"),
	] {
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, b"audio").unwrap();
	}
	let report = pack_project(&p, &file, &root.join("Tour.cdzpack"), false).unwrap();
	assert_eq!(report.outside.len(), 2);
	let (index, _) = index_folder(&folder).unwrap();
	let mapping = find_relinks(&missing, &index);
	assert_eq!(mapping[&missing[0].path], vocal);
	assert_eq!(
		factory_relinks(&p, &factory)[&missing[1].path],
		factory.join("Kick.wav")
	);

	let duplicate = folder.join("backup/Vocals/Main.wav");
	fs::create_dir_all(duplicate.parent().unwrap()).unwrap();
	fs::write(duplicate, b"other").unwrap();
	let (index, _) = index_folder(&folder).unwrap();
	let mapping = find_relinks(&missing, &index);
	assert!(!mapping.contains_key(&missing[0].path));
	assert_eq!(mapping.len(), 1);
}

#[test]
fn collected_sample_names_work_on_case_insensitive_systems() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let mut sampler = Device::builtin("sampler", "Sampler");
	for (i, name) in ["Kick.wav", "KICK.wav", "CON.wav"].iter().enumerate() {
		let file = root.join(format!("{i}.wav"));
		fs::write(&file, [i as u8]).unwrap();
		let mut zone = SampleZone::full_keyboard(file, 60);
		zone.sample.name = name.to_string();
		sampler.zones.push(zone);
	}
	let mut p = Project::new("Tour");
	p.tracks
		.push(Track::new("Drums", TrackKind::Instrument).with_instrument(sampler));
	let file = root.join("Tour/Tour.cdz");
	let plan = plan_collect(&p, &file, true, root).unwrap();
	run_copies(&plan, |_, _| {}).unwrap();
	for (i, name) in ["Kick.wav", "KICK (2).wav", "_CON.wav"].iter().enumerate() {
		assert_eq!(
			fs::read(root.join("Tour/Samples").join(name)).unwrap(),
			[i as u8]
		);
	}
}

#[test]
fn unsafe_zip_entries_are_rejected_before_writing_any_media() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let archive = root.join("Bad.zip");
	let dest = root.join("unpacked");
	for name in [
		"../outside",
		r"Tour\..\..\outside",
		"/absolute",
		r"C:\outside",
		r"\\server\share\file",
		"Tour/f.wav:stream",
		"Tour/NUL.wav",
		"Tour/Trailing. ",
		r"Tour\Audio\a.wav",
		"Tour/Audio/A.wav",
		"Tour/audio/b.wav",
		"Tour/Audio/a.wav/child",
	] {
		write_zip(
			&archive,
			&[
				("Tour/Tour.cdz", b"{}"),
				("Tour/Audio/a.wav", b"first"),
				(name, b"second"),
			],
		);
		assert!(unpack_project(&archive, &dest).is_err(), "accepted {name}");
		assert!(!dest.exists(), "{name}");
	}
	let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
	zip.start_file("Tour.cdz", SimpleFileOptions::default())
		.unwrap();
	zip.add_symlink("Audio", "../outside", SimpleFileOptions::default())
		.unwrap();
	zip.finish().unwrap();
	assert!(unpack_project(&archive, &dest).is_err());
	assert!(!dest.exists());
}

#[cfg(unix)]
#[test]
fn existing_symlinks_cannot_redirect_extraction_collection_or_packing() {
	use std::os::unix::fs::symlink;
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let outside = root.join("outside");
	let dest = root.join("out");
	fs::create_dir_all(&outside).unwrap();
	fs::create_dir_all(&dest).unwrap();
	symlink(&outside, dest.join("Audio")).unwrap();
	let archive = root.join("Tour.cdzpack");
	write_zip(&archive, &[("Tour.cdz", b"{}"), ("Audio/a.wav", b"audio")]);
	assert!(unpack_project(&archive, &dest).is_err());
	assert!(!dest.join("Tour.cdz").exists());
	assert!(!outside.join("a.wav").exists());

	let media = outside.join("original.wav");
	fs::write(&media, b"keep").unwrap();
	let p = project(media.to_str().unwrap(), media.to_str().unwrap());
	let file = dest.join("Tour.cdz");
	assert!(plan_collect(&p, &file, true, &outside).is_err());
	symlink(&media, archive.with_extension("packing")).unwrap();
	assert!(pack_project(&p, &file, &archive, false).is_err());
	assert_eq!(fs::read(media).unwrap(), b"keep");
}
