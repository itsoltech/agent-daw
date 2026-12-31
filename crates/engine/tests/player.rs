//! Realtime player smoke test. Skips when the machine has no usable audio output.

mod common;

use cadenza_core::Tick;
use cadenza_engine::Player;
use common::*;

#[test]
fn player_controls_work_when_a_device_exists() {
	let mut player = match Player::new() {
		Ok(p) => p,
		Err(e) => {
			eprintln!("skipping player test: {e}");
			return;
		}
	};
	assert_eq!(
		player.audio_host(),
		cadenza_engine::selected_audio_host(None).unwrap()
	);
	// A silent project: exercises the stream without making noise.
	let warnings = player.load(&project(vec![])).unwrap();
	assert!(warnings.is_empty());
	assert!(player.sample_rate() >= 8_000);
	assert!(!player.is_playing());
	player.seek(beats(8.0)).unwrap();
	assert_eq!(player.position(), beats(8.0));
	player.play().unwrap();
	assert!(player.is_playing());
	std::thread::sleep(std::time::Duration::from_millis(150));
	player.stop().unwrap();
	assert!(!player.is_playing());
	assert!(player.position() >= beats(8.0));
	player.load(&mini_song()).unwrap();
	player.seek(Tick::ZERO).unwrap();
}

#[cfg(feature = "audio-jack")]
#[test]
#[ignore = "requires a running JACK server, e.g. jackd -r -d dummy"]
fn jack_lists_and_opens_each_direction_on_one_host() {
	use cadenza_engine::{AudioConfig, InputMode, audio_devices_for};

	let config = AudioConfig {
		host: Some("jack".into()),
		input_enabled: true,
		..Default::default()
	};
	let devices = audio_devices_for(config.host.as_deref()).unwrap();
	assert_eq!(devices.inputs.len(), 1);
	assert_eq!(devices.outputs.len(), 1);
	let input = &devices.inputs[0];
	let output = &devices.outputs[0];
	assert!(input.is_default && output.is_default);
	assert_ne!(input.name, output.name);
	let mut player = Player::open(&AudioConfig {
		input: Some(input.name.clone()),
		output: Some(output.name.clone()),
		..config
	})
	.unwrap();
	assert_eq!(player.audio_host(), "JACK");
	assert_eq!(player.output_device(), output.name);
	assert_eq!(player.input_info().unwrap().device, input.name);
	assert_eq!(player.input_info().unwrap().mode, InputMode::Exact);
	player.set_audio_input(None).unwrap();
	player.set_audio_input(Some(None)).unwrap();
	assert_eq!(player.input_info().unwrap().device, input.name);
}
