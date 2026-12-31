//! AppKit windows for CLAP Cocoa and VST3 NSView editors. Both protocols
//! measure the content area in logical points, including on Retina displays.
//! Only the sandbox drives AppKit here. The desktop app owns its own run loop.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, available, define_class, msg_send};
use objc2_app_kit::{
	NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask, NSView,
	NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWindowTabbingMode,
};
use objc2_foundation::{
	MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSNotification, NSObject, NSObjectProtocol,
	NSPoint, NSRect, NSRunLoop, NSSize, NSString,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowEvent {
	Resized { width: u32, height: u32 },
	CloseRequested,
	Destroyed,
}

pub(crate) struct EditorWindow {
	pub top: u32,
}

thread_local! {
	static LAUNCHED: Cell<bool> = const { Cell::new(false) };
	static LAST_ID: Cell<u32> = const { Cell::new(0) };
}

fn application(mtm: MainThreadMarker) -> Retained<NSApplication> {
	let app = NSApplication::sharedApplication(mtm);
	if !LAUNCHED.replace(true) && !app.isRunning() {
		// The sandbox is a helper executable. It needs keyboard focus, but
		// should not add another Dock icon for each plugin instance.
		app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
		app.finishLaunching();
	}
	app
}

/// Service AppKit between sandbox jobs, including plugins with floating GUIs
/// that never ask us for a Display. Never wait for input or drain an unbounded
/// stream of events at the expense of plugin callbacks and control requests.
pub(crate) fn pump_events() {
	let Some(mtm) = MainThreadMarker::new() else {
		return;
	};
	autoreleasepool(|_| {
		let app = application(mtm);
		let past = NSDate::distantPast();
		// SAFETY: Foundation's immutable constant, valid for the process lifetime.
		let mode = unsafe { NSDefaultRunLoopMode };
		// Give timers and other run-loop sources a turn even without NSEvents.
		NSRunLoop::currentRunLoop().runMode_beforeDate(mode, &past);
		for _ in 0..64 {
			let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
				NSEventMask::Any,
				Some(&past),
				mode,
				true,
			) else {
				break;
			};
			app.sendEvent(&event);
		}
		app.updateWindows();
	});
}

// Keep only flags on the delegate. AppKit can call it synchronously during
// a host operation, including inside the plugin's own nested event loop.
// It must never borrow Display or call back into the plugin in response.
#[derive(Default)]
struct Notifications {
	moved: Cell<bool>,
	resized: Cell<bool>,
	close_requested: Cell<bool>,
	closed: Cell<bool>,
}

impl Notifications {
	fn pending(&self) -> bool {
		self.moved.get() || self.resized.get() || self.close_requested.get()
	}

	fn closing(&self) -> bool {
		self.close_requested.get() || self.closed.get()
	}

	fn take_event(&self, size: impl FnOnce() -> (u32, u32)) -> Option<WindowEvent> {
		let resized = self.resized.take();
		if self.close_requested.take() {
			Some(WindowEvent::CloseRequested)
		} else if resized && !self.closed.get() {
			let (width, height) = size();
			Some(WindowEvent::Resized { width, height })
		} else {
			None
		}
	}
}

define_class!(
	// SAFETY: NSObject has no subclassing requirements. AppKit owns the
	// callback dispatch on the main thread and we provide no custom dealloc.
	#[unsafe(super = NSObject)]
	#[thread_kind = MainThreadOnly]
	#[ivars = Notifications]
	struct WindowDelegate;

	// SAFETY: No additional requirements for NSObjectProtocol or NSWindowDelegate.
	unsafe impl NSObjectProtocol for WindowDelegate {}

	unsafe impl NSWindowDelegate for WindowDelegate {
		#[unsafe(method(windowShouldClose:))]
		fn should_close(&self, _sender: &NSWindow) -> bool {
			// The format handler must detach its editor before we close.
			self.ivars().close_requested.set(true);
			false
		}

		#[unsafe(method(windowWillClose:))]
		fn will_close(&self, _notification: &NSNotification) {
			// A direct -close bypasses windowShouldClose:. Keep both objects
			// alive for normal plugin teardown even in this case.
			self.ivars().closed.set(true);
			self.ivars().close_requested.set(true);
		}

		#[unsafe(method(windowDidResize:))]
		fn did_resize(&self, _notification: &NSNotification) {
			self.ivars().resized.set(true);
		}

		#[unsafe(method(windowDidMove:))]
		fn did_move(&self, _notification: &NSNotification) {
			self.ivars().moved.set(true);
		}
	}
);

impl WindowDelegate {
	fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Notifications::default());
		// SAFETY: NSObject's designated initializer, after initializing our ivars.
		unsafe { msg_send![super(this), init] }
	}
}

const MAX_DIM: u32 = 16_384;

fn content_size(width: u32, height: u32) -> NSSize {
	NSSize::new(
		width.clamp(1, MAX_DIM) as f64,
		height.clamp(1, MAX_DIM) as f64,
	)
}

fn view_size(view: &NSView) -> (u32, u32) {
	let size = view.frame().size;
	(size.width.round() as u32, size.height.round() as u32)
}

struct Window {
	native: Retained<NSWindow>,
	content: Retained<NSView>,
	// NSWindow's delegate property is weak.
	delegate: Retained<WindowDelegate>,
	plugin_id: String,
}

impl Window {
	fn remember_move(&self) {
		if self.delegate.ivars().moved.take() {
			let frame = self.native.frame();
			let top_left = (
				frame.origin.x.round() as i32,
				(frame.origin.y + frame.size.height).round() as i32,
			);
			super::remember_position(&self.plugin_id, top_left);
		}
	}

	fn set_size_hints(&self, width: u32, height: u32, resizable: bool) {
		let mut style = self.native.styleMask();
		if style.contains(NSWindowStyleMask::Resizable) != resizable {
			style.set(NSWindowStyleMask::Resizable, resizable);
			self.native.setStyleMask(style);
		}
		// A fixed window can still be resized by the plugin. Relax the old
		// upper bound before applying a potentially larger minimum.
		let (min, max) = if resizable {
			(
				content_size(width.min(120), height.min(64)),
				content_size(MAX_DIM, MAX_DIM),
			)
		} else {
			let size = content_size(width, height);
			(size, size)
		};
		let old_max = self.native.contentMaxSize();
		if old_max.width < min.width || old_max.height < min.height {
			self.native
				.setContentMaxSize(content_size(MAX_DIM, MAX_DIM));
		}
		if self.native.contentMinSize() != min {
			self.native.setContentMinSize(min);
		}
		if self.native.contentMaxSize() != max {
			self.native.setContentMaxSize(max);
		}
	}
}

impl Drop for Window {
	fn drop(&mut self) {
		self.native.setDelegate(None);
		self.remember_move();
		if !self.delegate.ivars().closed.get() {
			self.native.close();
		}
	}
}

pub(crate) struct Display {
	app: Retained<NSApplication>,
	windows: RefCell<HashMap<u32, Rc<Window>>>,
}

impl Display {
	pub fn connect() -> Result<Self, String> {
		let mtm = MainThreadMarker::new().ok_or(
			"macOS plugin editors require the process main thread. Use a sandboxed plugin instance.",
		)?;
		Ok(Self {
			app: application(mtm),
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
		// Never use a truncated pointer or recycle an ID from a closed window.
		let top = LAST_ID
			.get()
			.checked_add(1)
			.ok_or("no more editor window IDs")?;
		LAST_ID.set(top);
		let mtm = self.app.mtm();
		let mut style = NSWindowStyleMask::Titled
			| NSWindowStyleMask::Closable
			| NSWindowStyleMask::Miniaturizable;
		style.set(NSWindowStyleMask::Resizable, resizable);
		let rect = NSRect::new(NSPoint::new(0.0, 0.0), content_size(width, height));
		// SAFETY: Main-thread allocation, valid frame and style. Only Retained
		// releases our ownership, even if Cocoa closes the window directly.
		let native = unsafe {
			let window = NSWindow::initWithContentRect_styleMask_backing_defer(
				NSWindow::alloc(mtm),
				rect,
				style,
				NSBackingStoreType::Buffered,
				false,
			);
			window.setReleasedWhenClosed(false);
			window
		};
		let content = native
			.contentView()
			.ok_or("the editor window has no content view")?;
		let window = Window {
			native,
			content,
			delegate: WindowDelegate::new(mtm),
			plugin_id: plugin_id.to_owned(),
		};
		window
			.native
			.setTabbingMode(NSWindowTabbingMode::Disallowed);
		window.native.setTitle(&NSString::from_str(title));
		window.set_size_hints(width, height, resizable);
		if let Some((x, y)) = super::remembered_position(plugin_id) {
			window
				.native
				.setFrameTopLeftPoint(NSPoint::new(x as f64, y as f64));
		} else {
			window.native.center();
		}
		window
			.native
			.setDelegate(Some(ProtocolObject::from_ref(&*window.delegate)));
		self.windows.borrow_mut().insert(top, Rc::new(window));
		Ok(EditorWindow { top })
	}

	// No map borrow may span a call to AppKit. Resizing can trigger a plugin
	// callback that synchronously re-enters the host.
	fn open_window(&self, top: u32) -> Option<Rc<Window>> {
		self.windows
			.borrow()
			.get(&top)
			.filter(|window| !window.delegate.ivars().closing())
			.cloned()
	}

	/// Borrowed NSView*. The host must detach the plugin before destroy().
	pub fn content_window(&self, top: u32) -> Option<*mut c_void> {
		let windows = self.windows.borrow();
		let window = windows.get(&top)?;
		Some(Retained::as_ptr(&window.content).cast_mut().cast())
	}

	pub fn set_title(&self, top: u32, title: &str) {
		if let Some(window) = self.open_window(top) {
			window.native.setTitle(&NSString::from_str(title));
		}
	}

	pub fn set_size_hints(&self, top: u32, width: u32, height: u32, resizable: bool) {
		if let Some(window) = self.open_window(top) {
			window.set_size_hints(width, height, resizable);
		}
	}

	pub fn resize(&self, top: u32, width: u32, height: u32) {
		if let Some(window) = self.open_window(top) {
			let size = content_size(width, height);
			if window.content.frame().size != size {
				window.native.setContentSize(size);
			}
		}
	}

	pub fn show(&self, top: u32) {
		if let Some(window) = self.open_window(top) {
			if window.native.isMiniaturized() {
				window.native.deminiaturize(None);
			}
			window.native.makeKeyAndOrderFront(None);
			if available!(macos = 14.0) {
				self.app.activate();
			} else {
				#[allow(deprecated)]
				self.app.activateIgnoringOtherApps(true);
			}
		}
	}

	pub fn hide(&self, top: u32) {
		if let Some(window) = self.open_window(top) {
			window.native.orderOut(None);
		}
	}

	pub fn destroy(&self, top: u32) {
		let removed = self.windows.borrow_mut().remove(&top);
		drop(removed);
	}

	pub fn events(&self) -> Result<Vec<(u32, WindowEvent)>, String> {
		let pending: Vec<_> = self
			.windows
			.borrow()
			.iter()
			.filter(|(_, window)| window.delegate.ivars().pending())
			.map(|(&top, window)| (top, Rc::clone(window)))
			.collect();
		let mut events = Vec::new();
		for (top, window) in pending {
			window.remember_move();
			if let Some(event) = window
				.delegate
				.ivars()
				.take_event(|| view_size(&window.content))
			{
				events.push((top, event));
			}
		}
		Ok(events)
	}
}

/// Diagnostics for visible windows in this process, on its Cocoa main thread.
pub fn find_window_titled(title: &str) -> Result<Option<(u32, u32)>, String> {
	let mtm = MainThreadMarker::new().ok_or("window lookup requires the macOS main thread")?;
	Ok(autoreleasepool(|_| {
		let title = NSString::from_str(title);
		NSApplication::sharedApplication(mtm)
			.windows()
			.to_vec()
			.into_iter()
			.find(|window| window.isVisible() && window.title() == title)
			.and_then(|window| window.contentView())
			.map(|view| view_size(&view))
	}))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn resize_notifications_coalesce_to_the_current_content_size() {
		let flags = Notifications::default();
		flags.resized.set(true);
		flags.resized.set(true);
		assert_eq!(
			flags.take_event(|| (320, 240)),
			Some(WindowEvent::Resized {
				width: 320,
				height: 240
			})
		);
		assert!(!flags.pending());
		assert_eq!(flags.take_event(|| unreachable!()), None);
	}

	#[test]
	fn close_preempts_resize_without_accessing_the_view() {
		for already_closed in [false, true] {
			let flags = Notifications::default();
			flags.resized.set(true);
			flags.closed.set(already_closed);
			flags.close_requested.set(true);
			assert!(flags.closing());
			assert_eq!(
				flags.take_event(|| unreachable!()),
				Some(WindowEvent::CloseRequested)
			);
			assert!(!flags.pending());
			assert_eq!(flags.take_event(|| unreachable!()), None);
			if already_closed {
				assert!(flags.closing());
				flags.resized.set(true);
				assert_eq!(flags.take_event(|| unreachable!()), None);
			}
		}
	}

	#[test]
	fn content_dimensions_are_bounded_and_in_points() {
		assert_eq!(content_size(0, u32::MAX), NSSize::new(1.0, 16_384.0));
		assert_eq!(content_size(375, 221), NSSize::new(375.0, 221.0));
	}

	#[test]
	fn worker_threads_cannot_open_appkit_windows() {
		std::thread::spawn(|| {
			assert!(Display::connect().is_err());
			assert!(find_window_titled("editor").is_err());
		})
		.join()
		.unwrap();
	}
}
