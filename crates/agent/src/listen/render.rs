//! Bounded offline stereo renders and loudness matching, entirely in memory.

use std::{io::Cursor, ops::Range};

use cadenza_core::{Tick, TrackId, db_to_gain, gain_to_db};
use cadenza_engine::{
	FLOOR_DB, RenderOptions, StereoBuffer,
	analysis::{levels::Levels, loudness::LoudnessMeter},
	render_channels_offline, render_offline,
};
use cadenza_mcp::session::uses_plugins;
use cadenza_model::Project;
use cadenza_model::validate::{MAX_BPM, MIN_BPM};

pub(super) const SAMPLE_RATE: u32 = 44_100;
const MAX_FRAMES: u64 = 15 * SAMPLE_RATE as u64;
const INVALID_RANGE: &str = "Choose a positive beat range starting at or after beat zero.";

pub(super) fn ticks(start_beat: f64, end_beat: f64) -> Result<(Tick, Tick), String> {
	// Tick conversion rounds and saturates, so reject invalid inputs first.
	if !start_beat.is_finite()
		|| !end_beat.is_finite()
		|| start_beat < 0.0
		|| end_beat <= start_beat
	{
		return Err(INVALID_RANGE.into());
	}
	Ok((Tick::from_beats(start_beat), Tick::from_beats(end_beat)))
}

/// Used both before requesting consent and on the snapshot before rendering. Match
/// the engine's rounding of the two absolute sample positions across tempo changes.
pub(super) fn checked_frames(project: &Project, start: Tick, end: Tick) -> Result<usize, String> {
	// Match Project::end_tick, but reject overflowing clip positions before rendering.
	let mut song_end = project.markers.iter().map(|m| m.tick.0).max().unwrap_or(0);
	for clip in project.tracks.iter().flat_map(|t| &t.clips) {
		let clip_end = clip
			.start
			.0
			.checked_add(clip.length.0)
			.ok_or(INVALID_RANGE)?;
		song_end = song_end.max(clip_end);
	}
	if start.0 >= song_end {
		return Err("The excerpt must start before the end of the song.".into());
	}
	if uses_plugins(project) {
		return Err("Listening is unavailable for projects with third-party plugins.".into());
	}
	let frames = samples(project, start, end)?;
	Ok((frames.end - frames.start) as usize)
}

/// File offsets also follow the project tempo, but can extend past song end.
pub(super) fn samples(project: &Project, start: Tick, end: Tick) -> Result<Range<u64>, String> {
	if start < Tick::ZERO || end <= start || end.0 == i64::MAX {
		return Err(INVALID_RANGE.into());
	}
	let tempo = &project.tempo;
	if tempo.points().first().is_none_or(|p| p.tick != Tick::ZERO)
		|| tempo
			.points()
			.iter()
			.any(|p| !(MIN_BPM..=MAX_BPM).contains(&p.bpm))
	{
		return Err("The project tempo is invalid.".into());
	}
	let first = tempo.tick_to_sample(start, f64::from(SAMPLE_RATE));
	let last = tempo.tick_to_sample(end, f64::from(SAMPLE_RATE));
	// Beyond this point f64 cannot distinguish adjacent samples. This also keeps
	// the engine's signed sample positions safely away from integer overflow.
	if last <= first || last > 1_u64 << f64::MANTISSA_DIGITS {
		return Err(INVALID_RANGE.into());
	}
	let frames = last - first;
	if frames > MAX_FRAMES {
		return Err("Choose an excerpt of at most 15 seconds.".into());
	}
	Ok(first..last)
}

pub(super) fn audio(
	project: &Project,
	start: Tick,
	end: Tick,
	channels: Option<&[TrackId]>,
) -> Result<StereoBuffer, String> {
	let frames = checked_frames(project, start, end)?;
	let options = RenderOptions {
		sample_rate: SAMPLE_RATE,
		start,
		end: Some(end),
		plugins: None,
		..RenderOptions::default()
	};
	// Engine diagnostics can contain local paths. Keep them out of tool results.
	let audio = match channels {
		None => render_offline(project, &options),
		Some(ids) => render_channels_offline(project, &options, ids),
	}
	.map_err(|_| "Could not render the audio excerpt.")?;
	if audio.sample_rate != SAMPLE_RATE || audio.left.len() != frames || audio.right.len() != frames
	{
		return Err("The rendered mix did not match the requested excerpt.".into());
	}
	Ok(audio)
}

/// Attenuate to the quieter integrated loudness, reducing the common target
/// further if either excerpt would clip. Never normalize the two peaks separately.
pub(super) fn match_loudness(
	a: &mut StereoBuffer,
	b: &mut StereoBuffer,
) -> Result<(&'static str, [f32; 2]), String> {
	let measure = |audio: &StereoBuffer| {
		let mut levels = Levels::default();
		levels.push(&audio.left, &audio.right);
		let mut meter = LoudnessMeter::new(audio.sample_rate);
		meter.push(&audio.left, &audio.right);
		(levels, meter.integrated())
	};
	let (a_levels, a_lufs) = measure(a);
	let (b_levels, b_lufs) = measure(b);
	if a_levels.peak == 0.0 || b_levels.peak == 0.0 {
		return Err(
			"Cannot match a silent excerpt. Choose a range audible in both versions.".into(),
		);
	}
	let (method, la, lb) = if a_lufs > FLOOR_DB && b_lufs > FLOOR_DB {
		("LUFS", a_lufs, b_lufs)
	} else {
		// BS.1770's absolute gate excludes very quiet material.
		(
			"RMS",
			gain_to_db(a_levels.rms() as f32),
			gain_to_db(b_levels.rms() as f32),
		)
	};
	let target =
		(la - gain_to_db(a_levels.peak).max(0.0)).min(lb - gain_to_db(b_levels.peak).max(0.0));
	let gains = [target - la, target - lb];
	for (audio, gain) in [a, b].into_iter().zip(gains) {
		let scale = db_to_gain(gain);
		for sample in audio.left.iter_mut().chain(&mut audio.right) {
			*sample *= scale;
		}
	}
	Ok((method, gains))
}

pub(super) fn encode(left: &[f32], right: &[f32]) -> Result<Vec<u8>, String> {
	// One gain for the whole stereo excerpt preserves dynamics and channel balance.
	let mut peak = 1.0_f32;
	for &value in left.iter().chain(right) {
		if !value.is_finite() {
			return Err("The mix contains invalid audio samples.".into());
		}
		peak = peak.max(value.abs());
	}
	let scale = f32::from(i16::MAX) / peak;
	let spec = hound::WavSpec {
		channels: 2,
		sample_rate: SAMPLE_RATE,
		bits_per_sample: 16,
		sample_format: hound::SampleFormat::Int,
	};
	let mut bytes = Vec::with_capacity(44 + left.len() * 4);
	let error = |_| "Could not encode the audio excerpt.";
	let mut writer = hound::WavWriter::new(Cursor::new(&mut bytes), spec).map_err(error)?;
	for (&l, &r) in left.iter().zip(right) {
		for value in [l, r] {
			writer
				.write_sample((value * scale).round() as i16)
				.map_err(error)?;
		}
	}
	writer.finalize().map_err(error)?;
	Ok(bytes)
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_model::{Clip, Device, DeviceKind, Note, Track, TrackKind};

	fn range(project: &Project, start: f64, end: f64) -> Result<(Tick, Tick, f64), String> {
		let (start, end) = ticks(start, end)?;
		let frames = checked_frames(project, start, end)?;
		Ok((start, end, frames as f64 / f64::from(SAMPLE_RATE)))
	}

	fn wav(project: &Project, start: Tick, end: Tick) -> Result<Vec<u8>, String> {
		let audio = audio(project, start, end, None)?;
		encode(&audio.left, &audio.right)
	}

	fn song() -> Project {
		let mut song = Project::new("Song");
		let mut track = Track::new("Lead", TrackKind::Instrument)
			.with_instrument(Device::builtin("poly_synth", "Synth"));
		let note = Note::new(60, Tick::from_beats(2.0), Tick::from_beats(1.0), 0.8);
		track
			.clips
			.push(Clip::midi("Lead", Tick::ZERO, Tick::from_beats(32.0)).with_notes([note]));
		song.tracks.push(track);
		song
	}

	#[test]
	fn renders_only_the_requested_beats_as_stereo_pcm() {
		let project = song();
		let (start, end, seconds) = range(&project, 2.0, 3.0).unwrap();
		assert_eq!(seconds, 0.5);
		let bytes = wav(&project, start, end).unwrap();
		let mut audio = hound::WavReader::new(Cursor::new(bytes)).unwrap();
		assert_eq!(audio.spec().sample_rate, 44_100);
		assert_eq!(audio.spec().channels, 2);
		assert_eq!(audio.spec().sample_format, hound::SampleFormat::Int);
		assert_eq!(audio.spec().bits_per_sample, 16);
		assert_eq!(audio.duration(), 22_050);
		assert!(audio.samples::<i16>().any(|s| s.unwrap() != 0));
	}

	#[test]
	fn enforces_the_frame_limit_across_tempo_changes_at_both_stages() {
		let mut project = song();
		project.tempo.set_point(Tick::from_beats(4.0), 60.0);
		let (start, end, seconds) = range(&project, 0.0, 17.0).unwrap();
		assert_eq!(seconds, 15.0);
		let bytes = wav(&project, start, end).unwrap();
		let audio = hound::WavReader::new(Cursor::new(bytes)).unwrap();
		assert_eq!(audio.duration(), 15 * SAMPLE_RATE);
		let too_long = end + Tick(1);
		assert!(range(&project, 0.0, too_long.beats()).is_err());
		assert!(wav(&project, start, too_long).is_err());
		project.tempo.set_point(Tick::ZERO, 60.0);
		assert!(wav(&project, start, end).is_err());
	}

	#[test]
	fn rejects_empty_or_extreme_ranges() {
		let mut project = song();
		for (start, end) in [
			(-0.00001, 1.0),
			(0.0, 0.00001),
			(3.0, 2.0),
			(32.0, 33.0),
			(f64::NAN, 1.0),
			(0.0, f64::INFINITY),
			(0.0, f64::MAX),
		] {
			assert!(range(&project, start, end).is_err());
		}
		assert!(range(&Project::new("Empty"), 0.0, 1.0).is_err());
		assert!(wav(&project, Tick(-1), Tick(1)).is_err());
		assert!(wav(&project, Tick::ZERO, Tick(i64::MAX)).is_err());
		project.tracks[0].clips[0].start = Tick(i64::MAX);
		assert!(range(&project, 0.0, 1.0).is_err());
	}

	#[test]
	fn rejects_even_bypassed_plugins_without_revealing_their_paths() {
		let mut project = song();
		let (start, end, _) = range(&project, 0.0, 1.0).unwrap();
		project.master.inserts.push(Device {
			kind: DeviceKind::Clap {
				plugin_id: "fx".into(),
				path: "/private/fx.clap".into(),
			},
			bypass: true,
			..Device::builtin("unused", "FX")
		});
		assert!(range(&project, 0.0, 1.0).is_err());
		assert!(!wav(&project, start, end).unwrap_err().contains("private"));
	}

	#[test]
	fn gain_match_uses_weighted_loudness_and_common_peak_headroom() {
		let tone = |hz: f32, gain: f32| {
			let left: Vec<_> = (0..SAMPLE_RATE)
				.map(|n| gain * (std::f32::consts::TAU * hz * n as f32 / SAMPLE_RATE as f32).sin())
				.collect();
			StereoBuffer {
				sample_rate: SAMPLE_RATE,
				right: left.clone(),
				left,
			}
		};
		let integrated = |a: &StereoBuffer| {
			let mut meter = LoudnessMeter::new(a.sample_rate);
			meter.push(&a.left, &a.right);
			meter.integrated()
		};
		let mut a = tone(100.0, 2.);
		let mut b = tone(4000.0, 2.);
		assert!((integrated(&a) - integrated(&b)).abs() > 2.);
		let (method, gains) = match_loudness(&mut a, &mut b).unwrap();
		assert_eq!(method, "LUFS");
		assert!(gains.iter().all(|gain| *gain <= -6.0));
		assert!((integrated(&a) - integrated(&b)).abs() < 0.01);
		assert!(a.left.iter().chain(&b.left).all(|s| s.abs() <= 1.00001));
		assert!(match_loudness(&mut a, &mut tone(440., 0.)).is_err());
		let mut quiet = tone(440., 0.0001);
		let (method, _) = match_loudness(&mut quiet, &mut b).unwrap();
		assert_eq!(method, "RMS");
	}

	#[test]
	fn only_attenuates_overloads_and_keeps_stereo_balance() {
		let samples = |left: &[f32], right: &[f32]| {
			hound::WavReader::new(Cursor::new(encode(left, right).unwrap()))
				.unwrap()
				.into_samples::<i16>()
				.map(Result::unwrap)
				.collect::<Vec<_>>()
		};
		assert_eq!(samples(&[0.5], &[-0.25]), [16384, -8192]);
		assert_eq!(samples(&[1.0, 0.5], &[-2.0, 0.0]), [16384, -32767, 8192, 0]);
		assert!(encode(&[0.0], &[f32::NAN]).is_err());
	}
}
