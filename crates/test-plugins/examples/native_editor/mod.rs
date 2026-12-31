//! Real child views shared by the CLAP and VST3 editor fixtures. Reject an
//! incorrect initial parent size at attachment, before the scripted resize.

#[cfg(target_os = "macos")]
pub use cocoa::Child;
#[cfg(windows)]
pub use win32::Child;

#[cfg(windows)]
mod win32 {
	use std::ptr::{null, null_mut};

	use windows_sys::Win32::Foundation::{HWND, RECT};
	use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows_sys::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DestroyWindow, GetClientRect, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
		SetWindowPos, WS_CHILD, WS_VISIBLE,
	};
	use windows_sys::core::w;

	pub struct Child(HWND);

	impl Child {
		/// The host supplies a parent on the plugin main thread.
		pub unsafe fn attach(parent: HWND) -> Option<Self> {
			let mut rect = RECT::default();
			// SAFETY: the parent lives through detach. Use a standard control
			// so no callback can survive unloading the test plugin.
			unsafe {
				if GetClientRect(parent, &mut rect) == 0 || (rect.right, rect.bottom) != (300, 200)
				{
					return None;
				}
				let hwnd = CreateWindowExW(
					0,
					w!("STATIC"),
					null(),
					WS_CHILD | WS_VISIBLE,
					0,
					0,
					300,
					200,
					parent,
					null_mut(),
					GetModuleHandleW(null()),
					null(),
				);
				if hwnd.is_null() {
					None
				} else {
					Some(Self(hwnd))
				}
			}
		}

		pub fn resize(&self, width: u32, height: u32) {
			// SAFETY: this fixture owns the child on the calling thread.
			unsafe {
				SetWindowPos(
					self.0,
					null_mut(),
					0,
					0,
					width as i32,
					height as i32,
					SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
				);
			}
		}
	}

	impl Drop for Child {
		fn drop(&mut self) {
			// SAFETY: detach runs on the thread that created this control.
			unsafe { DestroyWindow(self.0) };
		}
	}
}

#[cfg(target_os = "macos")]
mod cocoa {
	use std::ffi::c_void;

	use objc2::MainThreadOnly;
	use objc2::rc::Retained;
	use objc2_app_kit::NSView;
	use objc2_foundation::{MainThreadMarker, NSSize, NSString};

	pub struct Child(Retained<NSView>);

	impl Child {
		/// The host supplies a live NSView* on the process main thread.
		pub unsafe fn attach(parent: *mut c_void) -> Option<Self> {
			let mtm = MainThreadMarker::new()?;
			// SAFETY: the format's host guarantees an NSView for the Cocoa
			// API and keeps it alive until the plugin has detached.
			let parent = unsafe { parent.cast::<NSView>().as_ref()? };
			if parent.frame().size != NSSize::new(300.0, 200.0) {
				return None;
			}
			let child = NSView::initWithFrame(NSView::alloc(mtm), parent.bounds());
			parent.addSubview(&child);
			Some(Self(child))
		}

		pub fn resize(&self, width: u32, height: u32) {
			self.0
				.setFrameSize(NSSize::new(width as f64, height as f64));
		}

		/// Only the sandbox can inspect its Cocoa window. The test retitles
		/// it to request a frame resize after the plugin's own resize, then
		/// a close-button action once the plugin follows the host's change.
		pub fn close_if_requested(&self) {
			if let Some(window) = self.0.window()
				&& window.isVisible()
				&& window.title() == NSString::from_str("Agent DAW test — close after resize")
				&& let Some(content) = window.contentView()
				&& content.frame().size == self.0.frame().size
			{
				let size = content.frame().size;
				let resized = NSSize::new(360.0, 260.0);
				if size == NSSize::new(320.0, 240.0) {
					window.setContentSize(resized);
				} else if size == resized {
					window.performClose(None);
				}
			}
		}
	}

	impl Drop for Child {
		fn drop(&mut self) {
			self.0.removeFromSuperview();
		}
	}
}
