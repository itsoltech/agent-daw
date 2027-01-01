//! The editable example exercises the same signal path as the desktop.
mod common;

use cadenza_engine::{RenderOptions, render_offline};
use cadenza_model::Project;
use common::*;

#[test]
fn example_reopens_with_audible_macro_automation_and_stable_block_boundaries() {
	let song = Project::load_json(concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/../../examples/after_hours.cdz"
	))
	.unwrap();
	song.validate().unwrap();
	assert_eq!(song.tracks[0].clips[0].notes().len(), 68);
	assert_eq!(song.automation.len(), 1);
	let path = tmp_path("after-hours.cdz");
	song.save_json(&path).unwrap();
	let reopened = Project::load_json(&path).unwrap();
	let keys = &reopened.tracks[1];
	let rack = keys.instrument.as_ref().unwrap();
	assert_eq!(rack.builtin_id(), Some("instrument_rack"));
	assert_eq!(
		reopened.automation[0].address,
		cadenza_core::ParamAddress::device(Some(keys.id), rack.id, "macro2")
	);
	let mut static_mix = reopened.clone();
	static_mix.automation.clear();
	for sample_rate in [44_100, 48_000, 96_000] {
		let mut options = RenderOptions {
			sample_rate,
			block_size: 73,
			start: beats(7.),
			..opts(11.)
		};
		let before = render_offline(&song, &options).unwrap();
		options.block_size = 1024;
		let after = render_offline(&reopened, &options).unwrap();
		assert_eq!(max_diff(&before, &after), 0.);
		assert!(after.left.iter().chain(&after.right).all(|s| s.abs() < 1.));
		let fixed = render_offline(&static_mix, &options).unwrap();
		assert!(
			max_diff(&after, &fixed) > 0.001,
			"inactive macro at {sample_rate}"
		);
	}
}
