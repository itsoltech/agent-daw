//! Build editable examples and matched comparisons with the same devices,
//! project format, sample collection and render graph as the desktop.
//! cargo run --locked --example sound_design -- dist/Sound-Design

#[path = "sound_design/ensemble.rs"]
mod ensemble;

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use cadenza_analysis::{Analyzer, LevelStats};
use cadenza_core::{ParamAddress, TempoMap, Tick};
use cadenza_engine::{RenderOptions, StereoBuffer, factory, render_offline};
use cadenza_mcp::tools::portable;
use cadenza_mcp::tools::presets::rack;
use cadenza_model::{
	AutomationLane, AutomationPoint, Clip, Device, Document, Marker, Note, Project, Track,
	TrackKind,
};

fn beats(time: f64) -> Tick {
	Tick::from_beats(time)
}

fn patch(id: &str, name: &str) -> Result<Device> {
	let mut device = Device::builtin(
		id,
		cadenza_dsp::device_info(id)
			.context("unknown instrument")?
			.name,
	);
	let preset = cadenza_dsp::factory_presets(id)
		.iter()
		.find(|p| p.name == name)
		.context("unknown patch")?;
	factory::apply_preset(&mut device, preset)?;
	Ok(device)
}

fn note(pitch: u8, at: f64, length: f64, touch: f32) -> Note {
	Note::new(pitch, beats(at), beats(length), touch)
}

// An original four-bar phrase. All offsets are part of the performance.
// Each instrument receives the same clip, including the late offbeats.
fn beat() -> Vec<Note> {
	let mut notes = Vec::new();
	for bar in 0..4 {
		let down = bar as f64 * 4.0;
		let mut hit = |key, t, v| notes.push(note(key, down + t, 0.11, v));
		for (step, velocity) in [0.65, 0.32, 0.55, 0.41, 0.74, 0.33, 0.54, 0.39]
			.into_iter()
			.enumerate()
		{
			let key = match (bar, step) {
				(1, 7) | (3, 5) => 46,
				(2, 0) => 44,
				_ => 42,
			};
			hit(key, step as f64 * 0.5 + (step % 2) as f64 * 0.035, velocity);
		}
		hit(36, 0., 0.92);
		hit(36, [1.73, 1.53, 1.76, 0.76][bar], 0.63);
		hit(36, [2.52, 2.26, 2., 2.54][bar], 0.86);
		hit(38, 1.018, 0.9);
		hit(if bar == 3 { 40 } else { 38 }, 3.018, 0.85);
		hit(38, 2.775, 0.26);
		hit(37, if bar == 2 { 1.28 } else { 0.775 }, 0.39);
		hit(42, 1.79, 0.24);
		hit([36, 37, 36, 45][bar], [3.77, 3.26, 3.53, 3.76][bar], 0.53);
	}
	assert_eq!(notes.len(), 68);
	notes
}

fn chords() -> Vec<Note> {
	let mut notes = vec![];
	for (bar, chord) in [
		[53, 60, 63, 67],
		[56, 60, 63, 70],
		[51, 58, 62, 65],
		[55, 59, 62, 68],
	]
	.into_iter()
	.enumerate()
	{
		let at = bar as f64 * 4.;
		for (i, key) in chord.into_iter().enumerate() {
			notes.push(note(
				key,
				at + 0.27 + i as f64 * 0.016,
				1.26,
				0.64 - i as f32 * 0.024,
			));
			if bar != 3 && i > 0 {
				notes.push(note(key, at + 2.54, 0.48, 0.46));
			}
		}
	}
	notes
}

fn bass() -> Vec<Note> {
	let mut notes = vec![];
	for (bar, key) in [41, 44, 39, 43].into_iter().enumerate() {
		let at = bar as f64 * 4.;
		notes.push(note(key, at + 0.04, 1.13, 0.83));
		notes.push(note(key + 7, at + 1.77, 0.32, 0.52));
		notes.push(note(key + 12, at + 2., 0.42, 0.65));
		notes.push(note(key, at + 2.54, 0.93, 0.77));
	}
	notes
}

fn track(name: &str, color: &str, device: Device, notes: Vec<Note>, gain: f32) -> Track {
	let mut track = Track::new(name, TrackKind::Instrument).with_instrument(device);
	track.color = Some(color.into());
	track.channel.volume_db = gain;
	track
		.clips
		.push(Clip::midi(name, Tick::ZERO, beats(16.)).with_notes(notes));
	track
}

fn song() -> Result<Project> {
	let mut p = Project::new("After Hours");
	p.tempo = TempoMap::constant(96.);
	p.markers = vec![
		Marker::new(Tick::ZERO, "Pocket"),
		Marker::new(beats(8.), "Answer"),
	];
	let drums = track(
		"Warm Break",
		"#DE9663",
		patch("drum_designer", "Warm Break")?,
		beat(),
		-3.,
	);
	let mut keys = track(
		"Warm Keys",
		"#4AC9BB",
		patch("instrument_rack", "Warm Keys")?,
		chords(),
		-4.,
	);
	keys.channel.inserts.push(patch("vintage", "Gentle Tape")?);
	let line = track(
		"Phase Bass",
		"#899BF2",
		patch("hybrid_synth", "Phase Bass")?,
		bass(),
		-5.,
	);
	let answer = track(
		"Paper Harp",
		"#CB8FD5",
		patch("hybrid_synth", "Paper Harp")?,
		[
			(72, 3.27),
			(70, 3.55),
			(67, 7.25),
			(63, 7.56),
			(65, 10.77),
			(67, 11.28),
			(62, 14.55),
			(65, 14.78),
			(59, 15.26),
		]
		.into_iter()
		.map(|(key, t)| note(key, t, 0.22, 0.55))
		.collect(),
		-8.,
	);
	p.automation.push(AutomationLane::new(
		ParamAddress::device(
			Some(keys.id),
			keys.instrument.as_ref().unwrap().id,
			"macro2",
		),
		[(0., 0.), (7., 8.), (10., 38.), (15., 0.)]
			.map(|(time, v)| AutomationPoint::new(beats(time), v))
			.into(),
	));
	p.tracks = vec![drums, keys, line, answer];
	p.master.volume_db = -3.;
	Ok(p)
}

fn render(p: &Project) -> Result<StereoBuffer> {
	let options = RenderOptions {
		end: Some(beats(16.)),
		..Default::default()
	};
	p.validate()?;
	let mut buf = render_offline(p, &options)?;
	// Fade only the end of the listening excerpt. The actual projects keep their tails.
	for (i, (l, r)) in buf
		.left
		.iter_mut()
		.zip(&mut buf.right)
		.rev()
		.take(960)
		.enumerate()
	{
		*l *= i as f32 / 960.;
		*r *= i as f32 / 960.;
	}
	Ok(buf)
}

fn levels(buf: &StereoBuffer) -> LevelStats {
	let mut meter = Analyzer::new(buf.sample_rate);
	meter.push(&buf.left, &buf.right);
	meter.finish()
}

fn listen(dir: &Path, label: &str, a: &Project, b: &Project) -> Result<()> {
	let mut pair = [render(a)?, render(b)?];
	let target = pair
		.iter()
		.map(levels)
		.map(|s| s.lufs_integrated - s.true_peak_db - 1.5)
		.fold(-17., f32::min);
	let mut writer = hound::WavWriter::create(
		dir.join(format!("{label}.wav")),
		hound::WavSpec {
			channels: 2,
			sample_rate: 48000,
			bits_per_sample: 24,
			sample_format: hound::SampleFormat::Int,
		},
	)?;
	for (variant, buf) in ["A", "B"].into_iter().zip(&mut pair) {
		let gain = 10f32.powf((target - levels(buf).lufs_integrated) / 20.);
		for frame in buf.left.iter_mut().zip(&mut buf.right) {
			for v in [frame.0, frame.1] {
				*v *= gain;
				writer.write_sample((*v * 8_388_607.).round() as i32)?;
			}
		}
		let s = levels(buf);
		ensure!((s.lufs_integrated - target).abs() < 0.1 && s.true_peak_db <= -1.);
		println!(
			"{label} {variant}   {:.2} LUFS   {:.2} dBTP",
			s.lufs_integrated, s.true_peak_db
		);
	}
	writer.finalize()?;
	Ok(())
}

fn archive(dir: &Path, name: &str, p: Project) -> Result<()> {
	let file = dir.join(name).join(format!("{name}.cdz"));
	let plan = portable::plan_collect(&p, &file, true, &factory::factory_sample_dir())?;
	ensure!(plan.missing.is_empty());
	portable::run_copies(&plan, |_, _| {})?;
	let mut doc = Document::new(p);
	if let Some(command) = portable::relink_command(doc.project(), &plan.mapping, "Collect samples")
	{
		doc.execute(command)?;
	}
	let local = doc.project();
	local.save_json(&file)?;
	let pack = dir.join(format!("{name}.cdzpack"));
	ensure!(
		portable::pack_project(local, &file, &pack, false)?
			.outside
			.is_empty()
	);
	let tmp = tempfile::tempdir()?;
	let reopened = Project::load_json(portable::unpack_project(&pack, tmp.path())?)?;
	ensure!(render(&reopened)? == render(local)?);
	Ok(())
}

// One kit on one clip. Shape the initial strike in the instrument, then
// bring out the wooden midrange with the track's ordinary parametric EQ.
fn single_kit(dir: &Path, song: &Project) -> Result<()> {
	let mut p = Project::new("Close Kit");
	p.tempo = song.tempo.clone();
	let mut drums = song.tracks[0].clone();
	drums.name = "Close Kit".into();
	let kit = drums.instrument.as_mut().unwrap();
	for (key, value) in [
		("kick_level", -1.),
		("snare_level", 3.),
		("snare_wires", 92.),
		("snare_stick", 87.),
		("snare_brightness", 36.),
		("hat_level", -10.),
		("kick_beater", 65.),
		("rim_level", 0.),
		("tone", 28.),
	] {
		kit.params.insert(key.into(), value);
	}
	drums.channel.inserts.push(
		Device::builtin("eq", "Kit EQ")
			.with_param("peak1_freq", 280.)
			.with_param("peak1_gain", 2.)
			.with_param("peak1_q", 0.9)
			.with_param("peak2_freq", 1250.)
			.with_param("peak2_gain", 3.)
			.with_param("peak2_q", 0.85)
			.with_param("high_shelf_freq", 6200.)
			.with_param("high_shelf_gain", -3.5),
	);
	p.tracks.push(drums);
	p.master.volume_db = -3.;
	p.save_json(dir.join("Close-Kit.cdz"))?;
	ensure!(levels(&render(&p)?).true_peak_db < -1.);
	Ok(())
}

fn main() -> Result<()> {
	let dir = std::path::absolute(
		std::env::args_os()
			.nth(1)
			.context("provide a new listening folder")?,
	)?;
	fs::create_dir_all(dir.parent().unwrap())?;
	fs::create_dir(&dir)?;
	let b = song()?;
	single_kit(&dir, &b)?;
	ensemble::build(&dir, &b)?;
	let mut a = b.clone();
	a.name = "After Hours A".into();
	a.tracks[0].instrument = Some(Device::builtin("drum_machine", "Drum Machine"));
	// Balance the alternate drum source before comparing either full mix.
	let solo = |p: &Project, n: usize| {
		let mut copy = p.clone();
		copy.tracks[n].channel.solo = true;
		copy
	};
	let loudness = |p: &Project| -> Result<f32> { Ok(levels(&render(p)?).lufs_integrated) };
	a.tracks[0].channel.volume_db += loudness(&solo(&b, 0))? - loudness(&solo(&a, 0))?;
	a.save_json(dir.join("Drum-Machine.cdz"))?;
	b.save_json(dir.join("After-Hours.cdz"))?;
	ensure!(render(&Project::load_json(dir.join("After-Hours.cdz"))?)? == render(&b)?);
	listen(&dir, "Drums-solo", &solo(&a, 0), &solo(&b, 0))?;
	listen(&dir, "Drums-mix", &a, &b)?;
	let mut dry = b.clone();
	dry.name = "After Hours Dry".into();
	dry.tracks[1]
		.instrument
		.as_mut()
		.unwrap()
		.params
		.insert("ep_mute".into(), 1.);
	dry.tracks[1].channel.inserts[0].bypass = true;
	dry.tracks[1].channel.volume_db += loudness(&solo(&b, 1))? - loudness(&solo(&dry, 1))?;
	dry.save_json(dir.join("Dry-Keys.cdz"))?;
	listen(&dir, "Keys-solo", &solo(&dry, 1), &solo(&b, 1))?;
	listen(&dir, "Keys-mix", &dry, &b)?;
	let color = |name| -> Result<Project> {
		let mut p = solo(&b, 1);
		p.tracks[1].channel.inserts[0] = patch("vintage", name)?;
		Ok(p)
	};
	let vinyl = color("Clean 45")?;
	listen(&dir, "Tape-Vinyl", &solo(&b, 1), &vinyl)?;
	listen(&dir, "Vinyl-Sampler", &vinyl, &color("12-Bit Chops")?)?;
	let mut layers = b.clone();
	layers.name = "Layers".into();
	for (i, name) in [(0, "Attack and Body"), (2, "Layer Bass")] {
		layers.tracks[i].instrument = Some(patch("instrument_rack", name)?);
		layers.tracks[i].name = name.into();
	}
	archive(&dir, "Layers", layers)?;
	let mut pocket = Project::new("One Clip");
	pocket.tempo = b.tempo;
	let notes = beat()
		.into_iter()
		.chain(chords().into_iter().filter(|n| n.pitch >= 52))
		.collect();
	let mut t = track(
		"Pocket Ensemble",
		"#4AC9BB",
		patch("instrument_rack", "Pocket Ensemble")?,
		notes,
		-2.,
	);
	t.channel.inserts.push(patch("vintage", "Gentle Tape")?);
	let bundle = rack::export(t.instrument.as_ref().unwrap(), &dir)?;
	fs::rename(bundle, dir.join("Pocket-Rack"))?;
	pocket.tracks.push(t);
	archive(&dir, "One-Clip", pocket)?;
	Ok(())
}
