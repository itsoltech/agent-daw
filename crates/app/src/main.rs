//! `cadenza-app [project.cdz]`: the standalone Agent DAW editor.

// Release builds on Windows start without a console window (`cadenza gui` from a
// terminal still shows the CLI's output).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
	let mut args = std::env::args_os().skip(1);
	let project = args.next().map(PathBuf::from);
	if let Some(p) = &project
		&& (p == "-h" || p == "--help")
	{
		println!(
			"Agent DAW {}\nusage: cadenza-app [PROJECT.cdz]",
			cadenza_app::APP_VERSION
		);
		return ExitCode::SUCCESS;
	}
	match cadenza_app::run(project) {
		Ok(()) => ExitCode::SUCCESS,
		Err(e) => {
			cadenza_app::show_launch_error(&e.to_string());
			ExitCode::FAILURE
		}
	}
}
