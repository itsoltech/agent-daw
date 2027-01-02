//! Portable Poly Synth table. WAV decoding happens on import, mipmap generation
//! when compiling the graph. The project keeps no reference to the original path.
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use cadenza_core::{ParamAddress, TrackId};
use cadenza_dsp::util::wavetable::{FRAMES, N_TABLES, Table, user_table};
use cadenza_model::{Command, Device, Project};
use hound::{SampleFormat, WavReader};

const HEADER: &[u8] = b"WT01";
const CYCLE: usize = 2048;
const MAX_INPUT: usize = CYCLE * 256;

/// Decode the versioned payload into one to 32 mono cycles of 2048 samples each.
pub fn decode(state: &str) -> Result<Vec<f32>, String> {
	let invalid = || "Invalid embedded Poly Synth wavetable".to_owned();
	if state.len() > (HEADER.len() + FRAMES * CYCLE * 2).div_ceil(3) * 4 {
		return Err(invalid());
	}
	let bytes = STANDARD.decode(state).map_err(|_| invalid())?;
	let pcm = bytes.strip_prefix(HEADER).ok_or_else(invalid)?;
	if pcm.is_empty() || pcm.len() % (2 * CYCLE) != 0 || pcm.len() > 2 * FRAMES * CYCLE {
		return Err(invalid());
	}
	Ok(pcm
		.as_chunks::<2>()
		.0
		.iter()
		.map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.)
		.collect())
}

pub(crate) fn build(state: &str) -> Result<Table, String> {
	user_table(&decode(state)?).map_err(str::to_owned)
}

/// Include future selections when warning about a missing slot. Automation
/// segments stay between endpoints, so checking every point covers ramps too.
pub(crate) fn selects_custom(project: &Project, track: Option<TrackId>, device: &Device) -> bool {
	// Match the oscillator's clamp and rounding to the nearest table.
	let custom = |v: f32| v.round() >= N_TABLES as f32;
	["osc1_table", "osc2_table"].into_iter().any(|id| {
		device.params.get(id).copied().is_some_and(custom)
			|| project
				.automation_lane(&ParamAddress::device(track, device.id, id))
				.is_some_and(|lane| lane.points.iter().any(|p| custom(p.value)))
	})
}

fn read_wav(path: &Path) -> Result<String, String> {
	let mut reader = WavReader::open(path).map_err(|e| e.to_string())?;
	let spec = reader.spec();
	let channels = usize::from(spec.channels);
	if !(1..=2).contains(&channels) {
		return Err("Use a mono or stereo WAV".into());
	}
	let len = reader.duration() as usize;
	if !((64..=CYCLE).contains(&len) && len.is_power_of_two()
		|| (CYCLE..=MAX_INPUT).contains(&len) && len.is_multiple_of(CYCLE))
	{
		return Err("Use one cycle of 64, 128, 256, 512, 1024 or 2048 samples, or up to 256 cycles of 2048 samples".into());
	}
	let mut mono = Vec::with_capacity(len);
	let mut read =
		|samples: &mut dyn Iterator<Item = Result<f32, hound::Error>>| -> Result<(), String> {
			for _ in 0..len {
				let mut sum = 0.;
				for _ in 0..channels {
					sum += samples
						.next()
						.ok_or("Incomplete WAV")?
						.map_err(|e| e.to_string())?;
				}
				if !sum.is_finite() {
					return Err("Non-finite WAV sample".into());
				}
				mono.push(sum / channels as f32);
			}
			Ok(())
		};
	match (spec.sample_format, spec.bits_per_sample) {
		(SampleFormat::Int, bits @ (16 | 24 | 32)) => {
			let scale = 2_f32.powi(i32::from(bits) - 1);
			read(&mut reader.samples::<i32>().map(|s| s.map(|x| x as f32 / scale)))?;
		}
		(SampleFormat::Float, 32) => read(&mut reader.samples::<f32>())?,
		_ => return Err("Use PCM16, PCM24, PCM32 or float32 WAV".into()),
	}
	let size = len.min(CYCLE);
	let cycles = len / size;
	let stored = cycles.min(FRAMES);
	let mut frames = Vec::with_capacity(CYCLE * stored);
	for i in 0..stored {
		// Subsample the sequence including both end frames. Short single
		// cycles interpolate through the wrap, never through an adjacent cycle.
		let start = i * (cycles - 1) / (stored - 1).max(1) * size;
		let cycle = &mono[start..start + size];
		let peak = cycle.iter().fold(0.0_f32, |p, x| p.max(x.abs()));
		if peak <= 1e-8 {
			return Err("Wavetable contains a silent cycle".into());
		}
		for j in 0..CYCLE {
			let pos = (j * size) as f32 / CYCLE as f32;
			let a = pos as usize;
			let x = cycle[a] / peak;
			let y = cycle[(a + 1) % size] / peak;
			frames.push(x + (y - x) * pos.fract());
		}
	}
	// Quantizing an out-of-band waveform can add low harmonics that would
	// otherwise be amplified to full scale. Check the source before rounding.
	user_table(&frames).map_err(str::to_owned)?;
	let mut bytes = Vec::with_capacity(HEADER.len() + 2 * frames.len());
	bytes.extend_from_slice(HEADER);
	for x in frames {
		let sample = (x * 32767.).round() as i16;
		bytes.extend_from_slice(&sample.to_le_bytes());
	}
	let encoded = STANDARD.encode(bytes);
	// Check the actual quantized spectrum before adding an undo entry.
	build(&encoded)?;
	Ok(encoded)
}

/// Replace the shared slot and select it for one oscillator (zero-based).
pub fn import(
	device: &Device,
	track: Option<TrackId>,
	osc: usize,
	path: &Path,
) -> Result<Command, String> {
	if device.builtin_id() != Some("poly_synth") || osc > 1 {
		return Err("Choose Poly Synth oscillator 1 or 2".into());
	}
	let state = read_wav(path)?;
	let mut params = device.params.clone();
	params.insert(
		format!("osc{}_wave", osc + 1),
		cadenza_dsp::response::WAVE_WAVETABLE as f32,
	);
	params.insert(format!("osc{}_table", osc + 1), N_TABLES as f32);
	Ok(Command::SetDeviceState {
		track,
		device: device.id,
		state: Some(state),
		params: Some(params),
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;
	use cadenza_model::{AutomationLane, AutomationPoint, Track, TrackKind};

	#[test]
	fn check_each_retained_cycle_before_and_after_pcm16_conversion() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("stack.wav");
		let stack = |harmonic: f64, dc: f64, gain: f64| {
			let mut wav = hound::WavWriter::create(
				&file,
				hound::WavSpec {
					channels: 1,
					sample_rate: 48_000,
					bits_per_sample: 32,
					sample_format: SampleFormat::Float,
				},
			)
			.unwrap();
			for (h, offset, level) in [(1.0, 0.0, 1.0), (harmonic, dc, gain)] {
				for i in 0..CYCLE {
					let phase = std::f64::consts::TAU * i as f64 / CYCLE as f64;
					wav.write_sample((offset + level * (h * phase).sin()) as f32)
						.unwrap();
				}
			}
			wav.finalize().unwrap();
			read_wav(&file)
		};
		// Bin 513 is discarded. Its PCM16 rounding noise would pass the
		// spectrum check if that check ran only on the stored data.
		assert!(stack(513.0, 0.0, 1.0).is_err());
		// A small AC component on a large offset disappears in PCM16.
		assert!(stack(1.0, 0.9, 1e-6).is_err());
		assert!(stack(512.0, 0.0, 1.0).is_ok());
	}

	#[test]
	fn warn_once_when_either_automation_lane_selects_an_empty_custom_slot() {
		let synth = Device::builtin("poly_synth", "Synth")
			.with_param("osc1_wave", 4.0)
			.with_param("osc2_wave", 4.0);
		let id = synth.id;
		let track = Track::new("Keys", TrackKind::Instrument).with_instrument(synth);
		let mut song = Project::new("Automation");
		for param in ["osc1_table", "osc2_table"] {
			song.automation.push(AutomationLane {
				address: ParamAddress::device(Some(track.id), id, param),
				points: vec![
					AutomationPoint::new(Tick::ZERO, 0.0),
					AutomationPoint::new(Tick::from_beats(1.0), 15.49),
				],
			});
		}
		song.tracks.push(track);
		let warnings = |song: &Project| {
			crate::compile(song, 48_000, 256)
				.unwrap()
				.warnings()
				.to_vec()
		};
		assert!(warnings(&song).is_empty());
		song.automation[1].points[1].value = 15.5;
		let missing = warnings(&song);
		assert_eq!(missing.len(), 1);
		assert!(missing[0].contains("no custom wavetable"));
		song.automation[0].points[1].value = N_TABLES as f32;
		assert_eq!(warnings(&song), missing);
	}
}
