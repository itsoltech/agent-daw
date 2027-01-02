//! Catalogue of built-in devices and their factory.

use crate::effects::{
	amp_cab, chorus, compressor, delay, eq, gain, guitar_amp, limiter, multiband_saturator,
	pitch_correct, rate_reducer, resonant_saturator, reverb, saturator, studio_room,
	transient_shaper, vintage, volume_shaper, wah,
};
use crate::instruments::{
	drum_designer, drum_machine, drum_sampler, electric_piano, hybrid_synth, instrument_rack,
	poly_synth, sampler,
};
use crate::processor::{DeviceInfo, Processor};

static REGISTRY: [&DeviceInfo; 27] = [
	&poly_synth::INFO,
	&instrument_rack::INFO,
	&hybrid_synth::INFO,
	&drum_designer::INFO,
	&drum_machine::INFO,
	&electric_piano::INFO,
	&sampler::INFO,
	&drum_sampler::INFO,
	&eq::INFO,
	&vintage::INFO,
	&compressor::INFO,
	&limiter::INFO,
	&reverb::INFO,
	&studio_room::INFO,
	&delay::INFO,
	&chorus::INFO,
	&saturator::INFO,
	&gain::INFO,
	&pitch_correct::INFO,
	&transient_shaper::INFO,
	&rate_reducer::INFO,
	&amp_cab::INFO,
	&multiband_saturator::INFO,
	&resonant_saturator::INFO,
	&guitar_amp::INFO,
	&wah::INFO,
	&volume_shaper::INFO,
];

/// Every built-in device, instruments first.
pub fn registry() -> &'static [&'static DeviceInfo] {
	&REGISTRY
}

/// Looks up a device description by its stable id.
pub fn device_info(id: &str) -> Option<&'static DeviceInfo> {
	REGISTRY.iter().copied().find(|d| d.id == id)
}

/// Whether changing this built-in param changes the device's `latency()`: hosts
/// must recompile (PDC) instead of sending the value live.
pub fn param_changes_latency(device: &str, param: &str) -> bool {
	matches!(
		(device, param),
		("limiter", "oversample") | ("pitch_correct", "live")
	)
}

/// Whether the built-in effect `device` uses MIDI notes fed to it (a MIDI input from
/// another track): `pitch_correct` takes its target notes from them.
pub fn effect_takes_midi(device: &str) -> bool {
	device == "pitch_correct"
}

/// Instantiates a built-in device by id. Call `prepare` before `process`.
pub fn create(id: &str) -> Option<Box<dyn Processor>> {
	Some(match id {
		"drum_designer" => Box::new(drum_designer::DrumDesigner::new()),
		"hybrid_synth" => Box::new(hybrid_synth::HybridSynth::new()),
		"instrument_rack" => Box::new(instrument_rack::InstrumentRack::new()),
		"poly_synth" => Box::new(poly_synth::PolySynth::new()),
		"drum_machine" => Box::new(drum_machine::DrumMachine::new()),
		"electric_piano" => Box::new(electric_piano::ElectricPiano::new()),
		"sampler" => Box::new(sampler::Sampler::new()),
		"drum_sampler" => Box::new(drum_sampler::DrumSampler::new()),
		"vintage" => Box::new(vintage::Vintage::new()),
		"eq" => Box::new(eq::Eq::new()),
		"compressor" => Box::new(compressor::Compressor::new()),
		"limiter" => Box::new(limiter::Limiter::new()),
		"reverb" => Box::new(reverb::Reverb::new()),
		"studio_room" => Box::new(studio_room::StudioRoom::new()),
		"delay" => Box::new(delay::Delay::new()),
		"chorus" => Box::new(chorus::Chorus::new()),
		"saturator" => Box::new(saturator::Saturator::new()),
		"gain" => Box::new(gain::Gain::new()),
		"pitch_correct" => Box::new(pitch_correct::PitchCorrect::new()),
		"transient_shaper" => Box::new(transient_shaper::TransientShaper::new()),
		"rate_reducer" => Box::new(rate_reducer::RateReducer::new()),
		"amp_cab" => Box::new(amp_cab::AmpCab::new()),
		"multiband_saturator" => Box::new(multiband_saturator::MultibandSaturator::new()),
		"resonant_saturator" => Box::new(resonant_saturator::ResonantSaturator::new()),
		"guitar_amp" => Box::new(guitar_amp::GuitarAmp::new()),
		"wah" => Box::new(wah::Wah::new()),
		"volume_shaper" => Box::new(volume_shaper::VolumeShaper::new()),
		_ => return None,
	})
}
