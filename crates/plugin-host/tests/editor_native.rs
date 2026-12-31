//! Embedded CLAP and VST3 lifecycle on a Windows or macOS desktop.
//! Run explicitly on a worker with an interactive desktop session.
//! `cargo test --release --locked -p cadenza-plugin-host --test editor_native -- --ignored --nocapture --test-threads=1`
//!
//! The fixtures require a 300×200 native parent at attach time and create a
//! real child view. Only the sandbox runs AppKit on the process main thread.

#![cfg(any(windows, target_os = "macos"))]

mod common;

use std::time::{Duration, Instant};

use cadenza_dsp::Processor;
use cadenza_plugin_host::{
	EditorEvent, PluginDescriptor, PluginEditor, ProcessMode, instantiate_sandboxed,
};
use common::{gui_descriptor, sandbox_options, vst3_gain_descriptor};

fn poll_until(
	processor: &mut dyn Processor,
	editor: &PluginEditor,
	done: impl Fn(&[EditorEvent]) -> bool,
) -> Vec<EditorEvent> {
	let start = Instant::now();
	let mut events = Vec::new();
	while !done(&events) {
		assert!(
			start.elapsed() < Duration::from_secs(10),
			"editor timed out with {events:?}"
		);
		processor.idle();
		events.extend(editor.poll());
		std::thread::sleep(Duration::from_millis(5));
	}
	events
}

fn lifecycle(processor: &mut dyn Processor, editor: &PluginEditor, pid: u32) {
	let title = format!("Agent DAW — {} ({pid})", editor.plugin_id());
	assert!(!editor.is_open());
	editor.open(&title).unwrap();
	assert!(editor.is_open());
	let gesture = [
		EditorEvent::GestureBegin { param: "0".into() },
		EditorEvent::Value {
			param: "0".into(),
			value: -6.0,
		},
		EditorEvent::GestureEnd { param: "0".into() },
	];
	let events = poll_until(processor, editor, |events| events.contains(&gesture[2]));
	assert!(
		events.windows(gesture.len()).any(|w| w == gesture),
		"{events:?}"
	);
	assert!(!editor.save_state().unwrap().unwrap().is_empty());

	// Opening an existing editor retitles it. Verify the scripted 320×240
	// resize, a manual resize to 360×260 and a native close-button action.
	#[cfg(windows)]
	let parent = win32::check_resize_and_close(editor, &title, pid);
	#[cfg(target_os = "macos")]
	{
		// The sandboxed fixture checks both NSViews, then invokes performClose:.
		editor.open("Agent DAW test — close after resize").unwrap();
	}
	let events = poll_until(processor, editor, |events| {
		events.contains(&EditorEvent::Closed)
	});
	assert_eq!(
		events.iter().filter(|e| **e == EditorEvent::Closed).count(),
		1
	);
	assert!(!editor.is_open());
	assert!(!editor.poll().contains(&EditorEvent::Closed));
	#[cfg(windows)]
	win32::assert_destroyed(parent);

	// A crash can also report Closed. Reopen the same instance and close it
	// explicitly to verify that both the plugin and its GUI are still usable.
	editor.open(&title).unwrap();
	assert!(editor.is_open());
	#[cfg(windows)]
	let parent = win32::window(&title, pid);
	editor.close().unwrap();
	editor.close().unwrap();
	assert!(!editor.is_open());
	assert!(!editor.poll().contains(&EditorEvent::Closed));
	#[cfg(windows)]
	win32::assert_destroyed(parent);
}

#[cfg(windows)]
mod win32 {
	use std::ptr::{null, null_mut};

	use cadenza_plugin_host::editor::find_window;
	use windows_sys::Win32::Foundation::{HWND, RECT};
	use windows_sys::Win32::UI::WindowsAndMessaging::*;
	use windows_sys::core::w;

	use super::*;

	pub fn window(title: &str, pid: u32) -> HWND {
		let title: Vec<_> = title.encode_utf16().chain([0]).collect();
		let mut owner = 0;
		// SAFETY: the title is terminated. Verify ownership before sending
		// any messages to a window found by title.
		unsafe {
			let hwnd = FindWindowW(null(), title.as_ptr());
			assert!(!hwnd.is_null());
			GetWindowThreadProcessId(hwnd, &mut owner);
			assert_eq!(owner, pid);
			assert_ne!(IsWindowVisible(hwnd), 0);
			hwnd
		}
	}

	fn wait_size(title: &str, child: HWND, size: (u32, u32)) {
		let start = Instant::now();
		loop {
			let parent_size = find_window(title).unwrap();
			let mut rect = RECT::default();
			// SAFETY: query a child of the verified test window.
			assert_ne!(unsafe { GetClientRect(child, &mut rect) }, 0);
			let child_size = (rect.right as u32, rect.bottom as u32);
			if parent_size == Some(size) && child_size == size {
				break;
			}
			assert!(
				start.elapsed() < Duration::from_secs(5),
				"expected {size:?}, parent {parent_size:?}, child {child_size:?}"
			);
			std::thread::sleep(Duration::from_millis(10));
		}
	}

	pub fn check_resize_and_close(editor: &PluginEditor, title: &str, pid: u32) -> HWND {
		let parent = window(title, pid);
		let renamed = format!("{title} — zmiana");
		editor.open(&renamed).unwrap();
		assert_eq!(window(&renamed, pid), parent);
		assert_eq!(find_window(title).unwrap(), None);
		// SAFETY: look up the fixture's standard control within our parent.
		let child = unsafe { FindWindowExW(parent, null_mut(), w!("STATIC"), null()) };
		assert!(!child.is_null());
		wait_size(&renamed, child, (320, 240));

		// Resize the frame like a user. The host must pass the new client
		// dimensions back to the plugin so its child follows the parent.
		let mut rect = RECT::default();
		// SAFETY: the verified editor is open and owns the target HWND.
		unsafe {
			assert_ne!(GetWindowRect(parent, &mut rect), 0);
			assert_ne!(
				SetWindowPos(
					parent,
					null_mut(),
					0,
					0,
					rect.right - rect.left + 40,
					rect.bottom - rect.top + 20,
					SWP_ASYNCWINDOWPOS | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
				),
				0
			);
		}
		wait_size(&renamed, child, (360, 260));
		// SAFETY: WM_CLOSE carries no pointers and targets only this editor.
		assert_ne!(unsafe { PostMessageW(parent, WM_CLOSE, 0, 0) }, 0);
		parent
	}

	pub fn assert_destroyed(hwnd: HWND) {
		// SAFETY: IsWindow accepts previously destroyed handles.
		assert_eq!(unsafe { IsWindow(hwnd) }, 0);
	}
}

fn sandboxed(desc: &PluginDescriptor) {
	let mut p = instantiate_sandboxed(
		desc,
		48_000.0,
		256,
		None,
		ProcessMode::Realtime,
		sandbox_options(),
	)
	.unwrap();
	let editor = p.editor();
	let pid = p.pid().unwrap();
	lifecycle(&mut p, &editor, pid);
	assert!(p.crashed().is_none());
}

#[cfg(windows)]
fn in_process(desc: &PluginDescriptor) {
	let (mut p, editor) = cadenza_plugin_host::instantiate_with_editor(
		desc,
		48_000.0,
		256,
		None,
		ProcessMode::Realtime,
	)
	.unwrap();
	lifecycle(p.as_mut(), &editor, std::process::id());
}

#[test]
#[ignore = "opens a native plugin editor on the desktop"]
fn sandboxed_clap() {
	sandboxed(gui_descriptor());
}

#[test]
#[ignore = "opens a native plugin editor on the desktop"]
fn sandboxed_vst3() {
	sandboxed(vst3_gain_descriptor());
}

#[cfg(windows)]
#[test]
#[ignore = "opens a native plugin editor on the desktop"]
fn in_process_clap() {
	in_process(gui_descriptor());
}

#[cfg(windows)]
#[test]
#[ignore = "opens a native plugin editor on the desktop"]
fn in_process_vst3() {
	in_process(vst3_gain_descriptor());
}
