//! Realtime vocal tuning shared by the embedded agent and the CLI.

use std::collections::BTreeMap;

use cadenza_core::{DeviceId, TrackId};
use cadenza_dsp::effects::pitch_correct::{INFO, SCALE_NAMES, VOCAL_STYLES, vocal_style};
use cadenza_model::{ModelError, TrackKind};
use cadenza_theory::PitchClass;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::convert::DeviceSpec;
use crate::tools::tracks;
use crate::{McpError, Session};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVocalTuneArgs {
	/// Unfrozen audio track with a solo vocal or other monophonic source.
	pub track_id: TrackId,
	#[schemars(description = format!(
		"Choose {}. Sets retune, amount, humanize and tolerance before explicit overrides. \
		 Defaults to Natural on insertion only.", VOCAL_STYLES.join(", ")
	))]
	pub style: Option<String>,
	/// Root note without an octave, e.g. C, F# or Bb.
	pub key: Option<String>,
	#[schemars(description = format!(
		"Choose {}. New effects default to Chromatic.", SCALE_NAMES.join(", ")
	))]
	pub scale: Option<String>,
	/// True for low latency monitoring (8 ms), false for Studio (20 ms). Set before recording.
	pub live: Option<bool>,
	/// Retune time in milliseconds. Zero snaps to the target instantly.
	#[schemars(range(min = 0, max = 400))]
	pub retune_ms: Option<f32>,
	/// Percentage of the pitch correction applied (100 reaches the target).
	#[schemars(range(min = 0, max = 100))]
	pub amount_pct: Option<f32>,
	/// Humanize strength in percent. Higher values preserve more movement on sustained notes.
	#[schemars(range(min = 0, max = 100))]
	pub humanize_pct: Option<f32>,
	/// Leave deviations within this many cents of the target alone.
	#[schemars(range(min = 0, max = 50))]
	pub tolerance_cents: Option<f32>,
	/// Shift vocal resonances in semitones. Negative values darken the voice.
	#[schemars(range(min = -4, max = 4))]
	pub formant_semitones: Option<f32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetVocalTuneOutput {
	pub track_id: TrackId,
	pub device_id: DeviceId,
	/// True if Pitch Correct was added at the start of the effect chain.
	pub inserted: bool,
	/// False if the existing effect already matched and no undo step was added.
	pub changed: bool,
	/// A bypassed effect stays bypassed until enabled with set_bypass.
	pub bypass: bool,
	/// Stored Pitch Correct parameters in native units. Missing values use device defaults.
	pub params: BTreeMap<String, f32>,
}

impl SetVocalTuneArgs {
	fn settings(&self, insert: bool) -> Result<DeviceSpec, McpError> {
		let mut spec = DeviceSpec::new(INFO.id);
		if let Some(name) = self.style.as_deref().or(insert.then_some("Natural")) {
			let style = vocal_style(name).ok_or_else(|| {
				McpError::Invalid(format!(
					"unknown style '{name}', choose {}",
					VOCAL_STYLES.join(", ")
				))
			})?;
			spec.params
				.extend(style.map(|(id, value)| (id.to_owned(), value)));
		}
		if let Some(key) = &self.key {
			let root = PitchClass::parse(key)?;
			spec.params.insert("key".into(), f32::from(root.0));
		}
		if let Some(name) = &self.scale {
			let index = SCALE_NAMES
				.iter()
				.position(|s| s.eq_ignore_ascii_case(name.trim()))
				.ok_or_else(|| {
					McpError::Invalid(format!(
						"unknown scale '{name}', choose {}",
						SCALE_NAMES.join(", ")
					))
				})?;
			spec.params.insert("scale".into(), index as f32);
		}
		for (id, value) in [
			("live", self.live.map(f32::from)),
			("retune", self.retune_ms),
			("amount", self.amount_pct),
			("humanize", self.humanize_pct),
			("tolerance", self.tolerance_cents),
			("formant", self.formant_semitones),
		] {
			if let Some(value) = value {
				spec.params.insert(id.into(), value);
			}
		}
		Ok(spec)
	}
}

/// Edit the first built-in Pitch Correct in place, or insert one before the other effects.
/// Both track tools validate all values against the DSP registry before a single undoable edit.
pub fn set_vocal_tune(
	session: &mut Session,
	args: SetVocalTuneArgs,
) -> Result<SetVocalTuneOutput, McpError> {
	let track = session
		.document()
		.project()
		.track(args.track_id)
		.ok_or(ModelError::TrackNotFound(args.track_id))?;
	if track.kind != TrackKind::Audio {
		return Err(McpError::Invalid(
			"vocal tune requires an audio track".into(),
		));
	}
	if track.freeze.is_some() {
		return Err(McpError::Invalid("unfreeze this track first".into()));
	}
	let existing = track
		.channel
		.inserts
		.iter()
		.find(|d| d.builtin_id() == Some(INFO.id));
	let inserted = existing.is_none();
	let mut spec = args.settings(inserted)?;
	let track_id = Some(args.track_id);
	let (device_id, changed) = if let Some(device) = existing {
		let device_id = device.id;
		spec.params
			.retain(|key, value| device.params.get(key) != Some(value));
		let changed = !spec.params.is_empty();
		if changed {
			tracks::set_device_params(
				session,
				tracks::SetDeviceParamsArgs {
					track_id,
					device_id,
					params: spec.params,
				},
			)?;
		}
		(device_id, changed)
	} else {
		let result = tracks::insert_device(
			session,
			tracks::InsertDeviceArgs {
				track_id,
				device: spec,
				index: Some(0),
			},
		)?;
		(result.device_id, true)
	};
	let effect = session
		.document()
		.project()
		.device(track_id, device_id)
		.ok_or_else(|| ModelError::DeviceNotFound {
			location: format!("track {}", args.track_id),
			device: device_id,
		})?;
	Ok(SetVocalTuneOutput {
		track_id: args.track_id,
		device_id,
		inserted,
		changed,
		bypass: effect.bypass,
		params: effect.params.clone(),
	})
}
