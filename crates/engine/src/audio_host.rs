//! Resolve a CPAL host on the control thread, before looking up any device.

use std::ffi::OsStr;

use crate::EngineError;

/// Default audio host for players and device listings without an explicit selection.
pub const AUDIO_HOST_ENV: &str = "AGENT_DAW_AUDIO_HOST";

// Keep discovery independent of device initialization. In particular CPAL's
// default_host() panics if it cannot load the ALSA configuration.
fn native_host() -> cpal::HostId {
	#[cfg(target_os = "linux")]
	{
		cpal::HostId::Alsa
	}
	#[cfg(target_os = "macos")]
	{
		cpal::HostId::CoreAudio
	}
	#[cfg(windows)]
	{
		cpal::HostId::Wasapi
	}
	#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
	{
		cpal::default_host().id()
	}
}

/// Platform default, independent of the user's selection.
pub fn default_audio_host() -> &'static str {
	native_host().name()
}

/// Hosts reported available by CPAL for this build, native host first. An ASIO
/// driver or running JACK server is only needed when querying/opening devices.
pub fn available_audio_hosts() -> Vec<&'static str> {
	let mut ids = cpal::available_hosts();
	let default = native_host();
	ids.sort_by_key(|id| *id != default);
	ids.iter().map(cpal::HostId::name).collect()
}

fn resolve(request: Option<&str>, env: Option<&OsStr>) -> Result<cpal::HostId, EngineError> {
	let name = match (request, env) {
		(Some(name), _) => name.trim(),
		(None, Some(value)) => value
			.to_str()
			.ok_or_else(|| EngineError::Audio(format!("{AUDIO_HOST_ENV} must be valid Unicode")))?
			.trim(),
		(None, None) => return Ok(native_host()),
	};
	if name.eq_ignore_ascii_case("default") || (request.is_none() && name.is_empty()) {
		return Ok(native_host());
	}
	if let Some(id) = cpal::available_hosts()
		.into_iter()
		.find(|id| id.name().eq_ignore_ascii_case(name))
	{
		return Ok(id);
	}
	let source = if request.is_none() {
		AUDIO_HOST_ENV
	} else {
		"audio host"
	};
	let hint = match name.to_ascii_lowercase().as_str() {
		"asio" => ". ASIO requires Windows and a build with the audio-asio feature",
		"jack" => ". JACK requires a build with the audio-jack feature",
		_ => "",
	};
	Err(EngineError::Audio(format!(
		"{source} '{name}' is unavailable on {}. Available hosts: {}{hint}",
		std::env::consts::OS,
		available_audio_hosts().join(", ")
	)))
}

/// Resolves an explicit selection, then [`AUDIO_HOST_ENV`], then the platform
/// default. An explicit `"default"` ignores the environment. No devices are opened.
pub fn selected_audio_host(request: Option<&str>) -> Result<&'static str, EngineError> {
	Ok(resolve(request, std::env::var_os(AUDIO_HOST_ENV).as_deref())?.name())
}

pub(crate) fn open_host(request: Option<&str>) -> Result<cpal::Host, EngineError> {
	let id = resolve(request, std::env::var_os(AUDIO_HOST_ENV).as_deref())?;
	cpal::host_from_id(id)
		.map_err(|e| EngineError::Audio(format!("cannot initialize {}: {e}", id.name())))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{AudioConfig, Player, audio_devices_for};

	#[test]
	fn native_first_and_extra_backends_only_when_enabled() {
		let hosts = available_audio_hosts();
		assert_eq!(hosts.first().copied(), Some(default_audio_host()));
		#[cfg(target_os = "linux")]
		assert_eq!(default_audio_host(), "ALSA");
		#[cfg(target_os = "macos")]
		assert_eq!(default_audio_host(), "CoreAudio");
		#[cfg(windows)]
		assert_eq!(default_audio_host(), "WASAPI");
		assert_eq!(
			hosts.contains(&"ASIO"),
			cfg!(all(windows, feature = "audio-asio"))
		);
		#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
		assert_eq!(hosts.contains(&"JACK"), cfg!(feature = "audio-jack"));
	}

	#[test]
	fn explicit_host_overrides_env_and_default_is_native() {
		let invalid = Some(OsStr::new("not-a-host"));
		assert!(
			resolve(None, invalid)
				.unwrap_err()
				.to_string()
				.contains(AUDIO_HOST_ENV)
		);
		for name in ["default", " DEFAULT ", default_audio_host()] {
			assert_eq!(resolve(Some(name), invalid).unwrap(), native_host());
		}
		for env in [None, Some(OsStr::new("   ")), Some(OsStr::new("default"))] {
			assert_eq!(resolve(None, env).unwrap(), native_host());
		}
		for host in available_audio_hosts() {
			let name = format!(" {} ", host.to_ascii_lowercase());
			assert_eq!(resolve(None, Some(OsStr::new(&name))).unwrap().name(), host);
			assert_eq!(selected_audio_host(Some(&name)).unwrap(), host);
		}
	}

	#[test]
	fn unknown_host_never_opens_default_devices() {
		let mut config: AudioConfig = serde_json::from_str(r#"{"input_enabled":true}"#).unwrap();
		assert_eq!(config.host, None);
		config.host = Some("missing-host".into());
		let query = audio_devices_for(config.host.as_deref())
			.unwrap_err()
			.to_string();
		assert!(query.contains("missing-host"));
		assert!(query.contains(default_audio_host()));
		assert_eq!(Player::open(&config).err().unwrap().to_string(), query);
	}
}
