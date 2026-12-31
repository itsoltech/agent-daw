//! Win32 parents for embedded CLAP and VST3 editors. The native title bar and
//! frame are outside the client rectangle, so the top-level HWND itself is
//! the plugin's parent. Only synthetic ids cross the shared editor API.
//!
//! User32 can call our window procedure synchronously, including while a
//! plugin is attaching or detaching. The procedure records events without
//! calling the plugin. Never hold a registry borrow across a Win32 call.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
	BLACK_BRUSH, GetMonitorInfoW, GetStockObject, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
	MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowEvent {
	Resized { width: u32, height: u32 },
	CloseRequested,
	Destroyed,
}

pub(crate) struct EditorWindow {
	pub top: u32,
}

pub(crate) struct Display {
	instance: HINSTANCE,
	windows: RefCell<HashMap<u32, Rc<Window>>>,
}

struct Window {
	hwnd: Cell<HWND>,
	plugin_id: String,
	pending: Cell<Option<WindowEvent>>,
}

thread_local! {
	static NEXT_ID: Cell<u32> = const { Cell::new(0) };
	// No borrowed Rust pointers in the HWND. A plugin can run a nested
	// message loop or destroy a window before Display::events is called.
	static WINDOWS: RefCell<HashMap<HWND, Weak<Window>>> = RefCell::new(HashMap::new());
}

const CLASS: PCWSTR = w!("Agent DAW.PluginEditor");
const RESIZE_STYLE: u32 = WS_THICKFRAME | WS_MAXIMIZEBOX;

fn wide_title(title: &str) -> Vec<u16> {
	title.replace('\0', " ").encode_utf16().chain([0]).collect()
}

fn win_error(operation: &str) -> String {
	let error = std::io::Error::last_os_error();
	format!("cannot {operation} the plugin editor window: {error}")
}

impl Display {
	pub fn connect() -> Result<Self, String> {
		static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
		// SAFETY: null requests the executable module, valid until process exit.
		let instance = unsafe { GetModuleHandleW(null()) };
		if instance.is_null() {
			return Err(win_error("get the module for"));
		}
		REGISTERED
			.get_or_init(|| {
				// SAFETY: the class name and callback are static, the system owns
				// the shared arrow cursor and stock brush.
				unsafe {
					let class = WNDCLASSW {
						lpfnWndProc: Some(window_proc),
						hInstance: instance,
						// winresource embeds the application icon as resource 1.
						// Test and sandbox binaries may have no icon.
						hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
						hCursor: LoadCursorW(null_mut(), IDC_ARROW),
						hbrBackground: GetStockObject(BLACK_BRUSH),
						lpszClassName: CLASS,
						..Default::default()
					};
					if RegisterClassW(&class) == 0 {
						return Err(win_error("register the class for"));
					}
				}
				Ok(())
			})
			.clone()?;
		Ok(Self {
			instance,
			windows: RefCell::new(HashMap::new()),
		})
	}

	pub fn create_window(
		&self,
		title: &str,
		plugin_id: &str,
		width: u32,
		height: u32,
		resizable: bool,
	) -> Result<EditorWindow, String> {
		let top = NEXT_ID
			.with(|id| {
				let next = id.get().checked_add(1)?;
				id.set(next);
				Some(next)
			})
			.ok_or("plugin editor window ids exhausted")?;
		let mut style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
		if !resizable {
			style &= !RESIZE_STYLE;
		}
		let (width, height) = (dimension(width), dimension(height));
		let (x, y) = initial_position(plugin_id, width, height);
		let title = wide_title(title);
		// SAFETY: registered class, terminated title, no parent, menu or
		// creation data. Create hidden and size for this monitor's DPI before
		// exposing the HWND to the plugin.
		let hwnd = unsafe {
			CreateWindowExW(
				0,
				CLASS,
				title.as_ptr(),
				style,
				x,
				y,
				width,
				height,
				null_mut(),
				null_mut(),
				self.instance,
				null(),
			)
		};
		if hwnd.is_null() {
			return Err(win_error("create"));
		}
		let window = Rc::new(Window {
			hwnd: Cell::new(hwnd),
			plugin_id: plugin_id.to_string(),
			pending: Cell::new(None),
		});
		WINDOWS.with(|windows| windows.borrow_mut().insert(hwnd, Rc::downgrade(&window)));
		size_client(hwnd, width, height)?;
		if window.hwnd.get().is_null() {
			return Err("the plugin editor window was destroyed during creation".into());
		}
		if matches!(window.pending.get(), Some(WindowEvent::Resized { .. })) {
			window.pending.set(None);
		}
		self.windows.borrow_mut().insert(top, window);
		Ok(EditorWindow { top })
	}

	pub fn content_window(&self, top: u32) -> Option<HWND> {
		let hwnd = self.windows.borrow().get(&top)?.hwnd.get();
		(!hwnd.is_null()).then_some(hwnd)
	}

	pub fn set_title(&self, window: u32, title: &str) {
		if let Some(hwnd) = self.content_window(window) {
			// SAFETY: live HWND on this thread and a terminated UTF-16 title.
			unsafe { SetWindowTextW(hwnd, wide_title(title).as_ptr()) };
		}
	}

	pub fn set_size_hints(&self, window: u32, width: u32, height: u32, resizable: bool) {
		let Some(hwnd) = self.content_window(window) else {
			return;
		};
		// SAFETY: GWL_STYLE is a 32-bit value even on 64-bit Windows. Keep
		// other flags, in particular visibility and WS_CLIPCHILDREN.
		let old = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
		let style = if resizable {
			old | RESIZE_STYLE
		} else {
			old & !RESIZE_STYLE
		};
		if old != style {
			// SAFETY: this thread owns the parent window. Changing its style
			// can dispatch messages, so resize checks liveness again.
			unsafe { SetWindowLongW(hwnd, GWL_STYLE, style as i32) };
			self.resize(window, width, height);
		}
	}

	pub fn resize(&self, window: u32, width: u32, height: u32) {
		if let Some(hwnd) = self.content_window(window) {
			let _ = size_client(hwnd, dimension(width), dimension(height));
		}
	}

	pub fn show(&self, window: u32) {
		if let Some(hwnd) = self.content_window(window) {
			// SAFETY: live HWND on the plugin main thread.
			unsafe {
				let show = if IsIconic(hwnd) != 0 {
					SW_RESTORE
				} else {
					SW_SHOW
				};
				ShowWindow(hwnd, show);
			}
			// A repeated open should also raise an already visible editor.
			// SAFETY: recheck the id after ShowWindow dispatched messages.
			if self.content_window(window) == Some(hwnd) {
				unsafe { SetForegroundWindow(hwnd) };
			}
		}
	}

	pub fn hide(&self, window: u32) {
		if let Some(hwnd) = self.content_window(window) {
			// SAFETY: live HWND on the plugin main thread.
			unsafe { ShowWindow(hwnd, SW_HIDE) };
		}
	}

	pub fn destroy(&self, window: u32) {
		// Release the map borrow before Drop calls DestroyWindow.
		let _removed = self.windows.borrow_mut().remove(&window);
	}

	pub fn events(&self) -> Result<Vec<(u32, WindowEvent)>, String> {
		pump_events();
		let mut events = Vec::new();
		self.windows.borrow_mut().retain(|&id, window| {
			if let Some(event) = window.pending.take() {
				events.push((id, event));
			}
			!window.hwnd.get().is_null()
		});
		Ok(events)
	}
}

impl Drop for Window {
	fn drop(&mut self) {
		let hwnd = self.hwnd.get();
		if !hwnd.is_null() {
			// SAFETY: the last owner is on the creating thread. WM_NCDESTROY
			// clears the handle if Windows already destroyed this parent.
			unsafe { DestroyWindow(hwnd) };
		}
	}
}

fn dimension(v: u32) -> i32 {
	v.clamp(1, 16_384) as i32
}

/// Restore the last position if that monitor still exists. Otherwise center
/// the editor on the monitor under the pointer.
fn initial_position(plugin_id: &str, width: i32, height: i32) -> (i32, i32) {
	if let Some((x, y)) = super::remembered_position(plugin_id)
		// SAFETY: a screen point is passed by value.
		&& !unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_null()
	{
		return (x, y);
	}
	let mut pointer = POINT::default();
	let mut info = MONITORINFO {
		cbSize: std::mem::size_of::<MONITORINFO>() as u32,
		..Default::default()
	};
	// SAFETY: initialized out buffers, no stored pointers.
	unsafe {
		if GetCursorPos(&mut pointer) == 0
			|| GetMonitorInfoW(
				MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST),
				&mut info,
			) == 0
		{
			return (CW_USEDEFAULT, CW_USEDEFAULT);
		}
	}
	let r = info.rcWork;
	(
		r.left + (r.right - r.left - width).max(0) / 2,
		r.top + (r.bottom - r.top - height).max(0) / 2,
	)
}

/// Keep the plugin's dimensions in client pixels, including after a change
/// to the resize border or the monitor DPI.
fn size_client(hwnd: HWND, width: i32, height: i32) -> Result<(), String> {
	let mut rect = RECT {
		right: width,
		bottom: height,
		..Default::default()
	};
	// SAFETY: caller passes our live HWND, this class has no menu, and
	// AdjustWindowRectExForDpi writes only the local rectangle.
	unsafe {
		let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
		let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
		if AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, GetDpiForWindow(hwnd)) == 0
			|| SetWindowPos(
				hwnd,
				null_mut(),
				0,
				0,
				rect.right - rect.left,
				rect.bottom - rect.top,
				// The default WM_WINDOWPOSCHANGING handler applies interactive
				// tracking limits even to an explicit plugin size. Fixed-size
				// views can be narrower than the minimum caption width.
				SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOSENDCHANGING,
			) == 0
		{
			return Err(win_error("size"));
		}
	}
	Ok(())
}

unsafe extern "system" fn window_proc(
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> LRESULT {
	if matches!(
		message,
		WM_CLOSE | WM_NCDESTROY | WM_SIZE | WM_MOVE | WM_DPICHANGED
	) && let Ok(Some(window)) = WINDOWS.try_with(|windows| {
		let mut windows = windows.borrow_mut();
		if message == WM_NCDESTROY {
			windows.remove(&hwnd)?.upgrade()
		} else {
			windows.get(&hwnd)?.upgrade()
		}
	}) {
		match message {
			WM_CLOSE => {
				// The host must detach the view before destroying its parent.
				window.pending.set(Some(WindowEvent::CloseRequested));
				return 0;
			}
			WM_NCDESTROY => {
				window.hwnd.set(null_mut());
				window.pending.set(Some(WindowEvent::Destroyed));
			}
			WM_SIZE if wparam != SIZE_MINIMIZED as usize => {
				let width = (lparam as u32) & 0xffff;
				let height = (lparam as u32) >> 16;
				// Many changes can arrive inside the modal sizing loop. Only
				// keep the last, and never replace a pending close.
				if width > 0
					&& height > 0 && window.pending.get() != Some(WindowEvent::CloseRequested)
				{
					window
						.pending
						.set(Some(WindowEvent::Resized { width, height }));
				}
			}
			WM_MOVE => {
				let mut rect = RECT::default();
				// SAFETY: live window, valid out buffer. WM_MOVE itself carries
				// client coordinates, but creation takes the outer position.
				unsafe {
					if IsIconic(hwnd) == 0
						&& IsZoomed(hwnd) == 0
						&& GetWindowRect(hwnd, &mut rect) != 0
					{
						super::remember_position(&window.plugin_id, (rect.left, rect.top));
					}
				}
			}
			WM_DPICHANGED => {
				let mut rect = RECT::default();
				// SAFETY: live window and a local client rectangle.
				if unsafe { GetClientRect(hwnd, &mut rect) } != 0 {
					let _ = size_client(hwnd, rect.right, rect.bottom);
				}
				return 0;
			}
			_ => {}
		}
	}
	// SAFETY: forward unhandled messages, including creation-time messages,
	// with exactly the arguments supplied by User32.
	unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Pump the whole plugin thread, including child controls, floating windows
/// and timers. Bound each batch so a busy plugin cannot starve host jobs.
pub(crate) fn pump_events() {
	let mut msg = MSG::default();
	for _ in 0..256 {
		// SAFETY: the calling thread owns the queue. Only dispatch messages
		// successfully removed from it into our local buffer.
		unsafe {
			if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
				break;
			}
			TranslateMessage(&msg);
			DispatchMessageW(&msg);
		}
	}
}

/// Client size of a titled window, including windows in a sandbox process.
pub fn find_window_titled(title: &str) -> Result<Option<(u32, u32)>, String> {
	let title = wide_title(title);
	let mut actual = vec![0; title.len() + 1];
	let mut hwnd = null_mut();
	let mut rect = RECT::default();
	loop {
		// SAFETY: null class matches floating editors too. FindWindowExW
		// ignores case, so check the exact title in a local buffer with
		// room for an extra character in case the title changed.
		unsafe {
			hwnd = FindWindowExW(null_mut(), hwnd, null(), title.as_ptr());
			if hwnd.is_null() {
				return Ok(None);
			}
			let len = GetWindowTextW(hwnd, actual.as_mut_ptr(), actual.len() as i32) as usize;
			if actual.get(..=len) == Some(title.as_slice()) && GetClientRect(hwnd, &mut rect) != 0 {
				return Ok(Some((rect.right as u32, rect.bottom as u32)));
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parent_keeps_the_requested_client_size_and_hosts_a_real_child() {
		let display = Display::connect().unwrap();
		let title = format!("Agent DAW — 测试 {}", std::process::id());
		let id = display
			.create_window(&title, "size", 300, 200, false)
			.unwrap()
			.top;
		let hwnd = display.content_window(id).unwrap();
		assert_eq!(find_window_titled(&title).unwrap(), Some((300, 200)));
		assert_eq!(find_window_titled(&title.to_lowercase()).unwrap(), None);
		// SAFETY: use a built-in control as a plugin would, with the live
		// parent returned by the host. It is destroyed with its parent.
		let child = unsafe {
			assert_eq!(IsWindowVisible(hwnd), 0);
			assert_eq!(GetWindowLongW(hwnd, GWL_STYLE) as u32 & RESIZE_STYLE, 0);
			CreateWindowExW(
				0,
				w!("STATIC"),
				null(),
				WS_CHILD | WS_VISIBLE,
				0,
				0,
				300,
				200,
				hwnd,
				null_mut(),
				display.instance,
				null(),
			)
		};
		assert!(!child.is_null());
		display.set_title(id, &format!("{title}\0✓"));
		assert_eq!(find_window_titled(&title).unwrap(), None);
		let title = format!("{title} ✓");
		display.set_size_hints(id, 300, 200, true);
		assert_eq!(find_window_titled(&title).unwrap(), Some((300, 200)));
		// SAFETY: the live HWND belongs to this display.
		unsafe {
			assert_eq!(
				GetWindowLongW(hwnd, GWL_STYLE) as u32 & RESIZE_STYLE,
				RESIZE_STYLE
			);
		}
		display.resize(id, 310, 210);
		display.resize(id, 320, 240);
		assert_eq!(find_window_titled(&title).unwrap(), Some((320, 240)));
		assert_eq!(
			display.events().unwrap(),
			[(
				id,
				WindowEvent::Resized {
					width: 320,
					height: 240
				}
			)]
		);
		display.set_size_hints(id, 320, 240, false);
		// A fixed-size plugin may ask for less than the default minimum
		// window width. Its client size is still authoritative.
		display.resize(id, 64, 80);
		assert_eq!(find_window_titled(&title).unwrap(), Some((64, 80)));
		drop(display);
		// SAFETY: IsWindow accepts handles that are no longer valid.
		assert_eq!(unsafe { IsWindow(child) }, 0);
		assert_eq!(find_window_titled(&title).unwrap(), None);
	}

	#[test]
	fn close_is_deferred_and_destroyed_handles_are_invalidated_before_poll() {
		let display = Display::connect().unwrap();
		let create = || {
			display
				.create_window("Editor", "lifetime", 320, 240, true)
				.unwrap()
				.top
		};
		let id = create();
		let hwnd = display.content_window(id).unwrap();
		// SAFETY: parameterless messages to a live window on this thread.
		unsafe {
			assert_ne!(PostMessageW(hwnd, WM_CLOSE, 0, 0), 0);
			assert_ne!(PostMessageW(hwnd, WM_CLOSE, 0, 0), 0);
		}
		pump_events();
		display.resize(id, 450, 320);
		assert_eq!(
			display.events().unwrap(),
			[(id, WindowEvent::CloseRequested)]
		);
		assert_eq!(display.content_window(id), Some(hwnd));
		display.destroy(id);
		display.destroy(id);
		assert!(display.events().unwrap().is_empty());
		assert_eq!(display.content_window(id), None);

		let other = create();
		let hwnd = display.content_window(other).unwrap();
		// SAFETY: simulate the plugin destroying the parent synchronously.
		unsafe {
			SendMessageW(hwnd, WM_CLOSE, 0, 0);
			assert_ne!(DestroyWindow(hwnd), 0);
		}
		assert_eq!(display.content_window(other), None);
		let next = create();
		assert_ne!(other, next);
		display.destroy(id);
		assert_eq!(display.events().unwrap(), [(other, WindowEvent::Destroyed)]);
		assert!(display.events().unwrap().is_empty());
		assert!(display.content_window(next).is_some());
	}

	#[test]
	fn resize_can_synchronously_destroy_the_parent() {
		// Simulate an embedded plugin that subclasses the parent.
		unsafe extern "system" fn subclass(
			hwnd: HWND,
			message: u32,
			wparam: WPARAM,
			lparam: LPARAM,
		) -> LRESULT {
			// SAFETY: this test installs the subclass on a live editor on its
			// own thread and forwards all other messages to the original proc.
			unsafe {
				if message == WM_WINDOWPOSCHANGED {
					DestroyWindow(hwnd);
					return 0;
				}
				window_proc(hwnd, message, wparam, lparam)
			}
		}

		let display = Display::connect().unwrap();
		let id = display
			.create_window("Editor", "subclass", 300, 200, true)
			.unwrap()
			.top;
		let hwnd = display.content_window(id).unwrap();
		// SAFETY: the static procedure has the WNDPROC signature and lives
		// until the window is destroyed.
		unsafe {
			assert_ne!(
				SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass as *const () as _),
				0
			);
		}
		display.resize(id, 320, 240);
		assert_eq!(display.content_window(id), None);
		assert_eq!(display.events().unwrap(), [(id, WindowEvent::Destroyed)]);
	}

	#[test]
	#[ignore = "shows a native editor window"]
	fn visible_window_can_be_hidden_reopened_and_moved() {
		let display = Display::connect().unwrap();
		let create = || {
			display
				.create_window("Editor", "move", 300, 200, true)
				.unwrap()
				.top
		};
		let id = create();
		let hwnd = display.content_window(id).unwrap();
		display.show(id);
		// SAFETY: these queries and moves use the live parent on its owning thread.
		unsafe {
			assert_ne!(IsWindowVisible(hwnd), 0);
			assert_ne!(
				SetWindowPos(hwnd, null_mut(), 60, 80, 0, 0, SWP_NOSIZE | SWP_NOZORDER),
				0
			);
			display.hide(id);
			assert_eq!(IsWindowVisible(hwnd), 0);
			display.destroy(id);
			let next = create();
			let mut rect = RECT::default();
			assert_ne!(
				GetWindowRect(display.content_window(next).unwrap(), &mut rect),
				0
			);
			assert_eq!((rect.left, rect.top), (60, 80));
		}
	}
}
