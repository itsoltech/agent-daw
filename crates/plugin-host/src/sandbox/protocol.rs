//! Non-realtime control channel between the host and a sandbox child: one
//! JSON message per frame, prefixed by its length as a little-endian `u32`.
//! The host writes requests to the child's stdin. On Unix the child saves
//! stdout for replies before redirecting it to stderr. On Windows the host
//! sends a private reply pipe handle as a little-endian u64 before the first
//! frame. The plugin never sees the reply pipe as stdout. Binary payloads
//! (plugin state) are base64.
//!
//! Every frame is an [`Envelope`]: the reply carries its request's id, so a
//! reply that arrives after its request timed out is recognised and skipped
//! instead of answering the next request. The child never writes on its own:
//! editor events wait in the child until the host polls them.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::descriptor::PluginDescriptor;
use crate::editor::EditorEvent;

/// Largest frame either side accepts (plugin states can be a few MB).
pub(crate) const MAX_FRAME: usize = 256 << 20;

/// A request or reply with the id that pairs them.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Envelope<T> {
	pub id: u64,
	pub body: T,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum Request {
	Init {
		descriptor: Box<PluginDescriptor>,
		sample_rate: f32,
		max_block: usize,
		offline: bool,
		state: Option<String>,
	},
	Prepare {
		sample_rate: f32,
		max_block: usize,
	},
	SaveState,
	LoadState {
		data: String,
	},
	ListPresets,
	LoadPreset {
		key: String,
	},
	/// Opens (or raises) the plugin's editor window.
	EditorOpen {
		title: String,
	},
	EditorClose,
	/// Editor events since the last poll.
	EditorPoll,
	/// The live instance's state (base64 in `Reply::state`).
	EditorState,
	Shutdown,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Reply {
	/// `None` on success.
	pub error: Option<String>,
	pub latency: u32,
	pub tail_seconds: f32,
	/// `SaveState`: the state (base64); `LoadState`: unused.
	pub state: Option<String>,
	/// `LoadState`: whether the plugin accepted the data.
	pub accepted: bool,
	/// `Init` failed because the plugin refused the saved state (the host
	/// reports it as `PluginError::State` so callers can retry without it).
	pub state_rejected: bool,
	/// `ListPresets`: the plugin's factory presets.
	#[serde(default)]
	pub presets: Vec<WirePreset>,
	/// `EditorPoll`: what happened in the editor.
	#[serde(default)]
	pub events: Vec<EditorEvent>,
	/// `Init`: how the child's audio thread is scheduled (diagnostics).
	#[serde(default)]
	pub scheduling: Option<String>,
}

/// A factory preset as sent over the control channel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WirePreset {
	pub key: String,
	pub name: String,
	pub category: String,
}

fn encode_frame(msg: &impl Serialize) -> std::io::Result<Vec<u8>> {
	// Reserve the prefix so a large plugin state only needs one frame buffer.
	let mut frame = vec![0u8; 4];
	serde_json::to_writer(&mut frame, msg).map_err(std::io::Error::other)?;
	let len = frame.len() - 4;
	if len > MAX_FRAME {
		return Err(std::io::Error::other("control message too large"));
	}
	frame[..4].copy_from_slice(&(len as u32).to_le_bytes());
	Ok(frame)
}

pub(crate) fn write_frame(out: &mut impl Write, msg: &impl Serialize) -> std::io::Result<()> {
	out.write_all(&encode_frame(msg)?)?;
	out.flush()
}

fn parse<T: for<'de> Deserialize<'de>>(body: &[u8]) -> std::io::Result<T> {
	serde_json::from_slice(body).map_err(|e| {
		std::io::Error::new(
			std::io::ErrorKind::InvalidData,
			format!("bad control message: {e}"),
		)
	})
}

fn frame_len(header: [u8; 4]) -> std::io::Result<usize> {
	let len = u32::from_le_bytes(header) as usize;
	if len > MAX_FRAME {
		return Err(std::io::Error::new(
			std::io::ErrorKind::InvalidData,
			format!("control frame of {len} bytes exceeds the limit"),
		));
	}
	Ok(len)
}

/// Blocking read of one frame (child side).
pub(crate) fn read_frame<T: for<'de> Deserialize<'de>>(
	input: &mut impl Read,
) -> std::io::Result<T> {
	let mut header = [0u8; 4];
	input.read_exact(&mut header)?;
	let mut body = vec![0u8; frame_len(header)?];
	input.read_exact(&mut body)?;
	parse(&body)
}

/// Unix host endpoints. Only the parent's ends are nonblocking. In particular
/// the child still reads ordinary framed requests from stdin, with no preamble.
#[cfg(unix)]
pub(super) mod unix {
	use super::*;
	use std::io::{self, ErrorKind};
	use std::os::fd::{AsRawFd, RawFd};
	use std::process::{Child, ChildStdin, ChildStdout};
	use std::sync::{Arc, Mutex, TryLockError};

	#[derive(Clone)]
	pub(crate) struct Pipes(Arc<Mutex<Channel>>);

	struct Channel {
		stdin: Option<ChildStdin>,
		stdout: ChildStdout,
		id: u64,
		pending: Option<Incoming>,
	}

	impl Pipes {
		pub(crate) fn open(child: &mut Child) -> io::Result<Self> {
			let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
				return Err(io::Error::other("the sandbox process has no control pipes"));
			};
			Self::from_stdio(stdin, stdout)
		}

		pub(super) fn from_stdio(stdin: ChildStdin, stdout: ChildStdout) -> io::Result<Self> {
			for fd in [stdin.as_raw_fd(), stdout.as_raw_fd()] {
				// SAFETY: both descriptors are live, owned parent pipe ends.
				unsafe {
					let flags = libc::fcntl(fd, libc::F_GETFL);
					if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
						return Err(io::Error::last_os_error());
					}
				}
			}
			Ok(Self(Arc::new(Mutex::new(Channel {
				stdin: Some(stdin),
				stdout,
				id: 0,
				pending: None,
			}))))
		}

		pub(crate) fn request(&self, req: Request, timeout: Duration) -> io::Result<Reply> {
			let deadline = Instant::now() + timeout;
			// Count contention with an editor poll against the same deadline.
			let mut channel = loop {
				match self.0.try_lock() {
					Ok(lock) => break lock,
					Err(TryLockError::Poisoned(_)) => return Err(ErrorKind::BrokenPipe.into()),
					Err(TryLockError::WouldBlock) => {
						std::thread::sleep(remaining(deadline)?.min(Duration::from_millis(1)));
					}
				}
			};
			channel.request(req, deadline)
		}
	}

	impl Channel {
		fn request(&mut self, req: Request, deadline: Instant) -> io::Result<Reply> {
			// A previous editor poll may have timed out mid-reply. Drain it
			// before sending more data so both pipes cannot fill at once.
			if self.pending.is_some() {
				self.receive(deadline)?;
			}
			remaining(deadline)?;
			let out = self.stdin.as_mut().ok_or(ErrorKind::BrokenPipe)?;
			let id = self.id.wrapping_add(1);
			let frame = encode_frame(&Envelope { id, body: req })?;
			let mut sent = 0;
			while sent < frame.len() {
				match transfer(out.as_raw_fd(), libc::POLLOUT, deadline, || {
					out.write(&frame[sent..])
				}) {
					Ok(n) => sent += n,
					Err(e) => {
						// Never append a request or Shutdown to a truncated frame.
						if sent != 0 {
							self.stdin.take();
						}
						return Err(e);
					}
				}
			}
			drop(frame);
			self.id = id;
			let reply = self.receive(deadline)?;
			// A large reply may finish decoding after the deadline. The frame
			// is complete, so a later request can proceed immediately.
			remaining(deadline)?;
			Ok(reply)
		}

		fn receive(&mut self, deadline: Instant) -> io::Result<Reply> {
			let pending = self.pending.get_or_insert_default();
			let result = pending.read(&mut self.stdout, self.id, deadline);
			// Only a timeout leaves a reply that can be resumed.
			if let Err(e) = &result {
				if e.kind() == ErrorKind::TimedOut {
					return result;
				}
				self.stdin.take();
			}
			self.pending = None;
			result
		}
	}

	impl Drop for Channel {
		fn drop(&mut self) {
			// A single best-effort, nonblocking write. EOF and the reaper
			// cover a full pipe, an unfinished exchange or a hung child.
			if self.id != 0
				&& self.pending.is_none()
				&& let Some(out) = &mut self.stdin
				&& let Ok(frame) = encode_frame(&Envelope {
					id: self.id.wrapping_add(1),
					body: Request::Shutdown,
				}) {
				let _ = out.write(&frame);
			}
		}
	}

	#[derive(Default)]
	struct Incoming {
		header: [u8; 4],
		header_read: usize,
		body: Vec<u8>,
		body_read: usize,
	}

	impl Incoming {
		fn read(
			&mut self,
			input: &mut ChildStdout,
			id: u64,
			deadline: Instant,
		) -> io::Result<Reply> {
			let mut fill = |bytes: &mut [u8], offset: &mut usize| -> io::Result<()> {
				while *offset < bytes.len() {
					*offset += transfer(input.as_raw_fd(), libc::POLLIN, deadline, || {
						input.read(&mut bytes[*offset..])
					})?;
				}
				Ok(())
			};
			fill(&mut self.header, &mut self.header_read)?;
			self.body.resize(frame_len(self.header)?, 0);
			fill(&mut self.body, &mut self.body_read)?;
			let reply: Envelope<Reply> = parse(&self.body)?;
			if reply.id != id {
				return Err(io::Error::new(
					ErrorKind::InvalidData,
					"wrong sandbox reply id",
				));
			}
			Ok(reply.body)
		}
	}

	fn remaining(deadline: Instant) -> io::Result<Duration> {
		let left = deadline.saturating_duration_since(Instant::now());
		if left.is_zero() {
			return Err(io::Error::new(
				ErrorKind::TimedOut,
				"the sandboxed plugin did not answer in time",
			));
		}
		Ok(left)
	}

	/// Try nonblocking I/O first. Readiness alone does not bound a large
	/// blocking write, and neither partial progress nor EINTR resets the clock.
	fn transfer(
		fd: RawFd,
		events: libc::c_short,
		deadline: Instant,
		mut attempt: impl FnMut() -> io::Result<usize>,
	) -> io::Result<usize> {
		loop {
			remaining(deadline)?;
			match attempt() {
				Ok(0) if events == libc::POLLOUT => return Err(ErrorKind::WriteZero.into()),
				Ok(0) => {
					return Err(io::Error::new(
						ErrorKind::UnexpectedEof,
						"the sandbox process closed its control channel",
					));
				}
				Err(e) if e.kind() == ErrorKind::Interrupted => continue,
				Err(e) if e.kind() == ErrorKind::WouldBlock => {}
				result => return result,
			}
			let mut pfd = libc::pollfd {
				fd,
				events,
				revents: 0,
			};
			let ms = remaining(deadline)?.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
			// SAFETY: one valid pollfd for the duration of this call.
			if unsafe { libc::poll(&mut pfd, 1, ms) } < 0 {
				let e = io::Error::last_os_error();
				if e.kind() != ErrorKind::Interrupted {
					return Err(e);
				}
			}
		}
	}
}

/// Default deadline for control operations (plugin load, state, activation).
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);

// Windows stdio pipes use synchronous I/O. Put both directions on the same
// worker so the caller's deadline covers a full pipe as well as an empty one.
// Only this worker touches framing, including after an editor poll timed out
// halfway through a reply. The reaper can kill a stuck peer independently.
#[cfg(any(windows, test))]
pub(super) mod worker {
	use super::*;
	use std::io::{self, ErrorKind};
	use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};

	struct Job {
		request: Request,
		deadline: Instant,
		reply: SyncSender<io::Result<Reply>>,
	}

	#[derive(Clone)]
	pub(crate) struct Pipes(SyncSender<Job>);

	fn timed_out() -> io::Error {
		io::Error::new(
			ErrorKind::TimedOut,
			"the sandboxed plugin did not answer in time",
		)
	}

	fn disconnected() -> io::Error {
		io::Error::new(
			ErrorKind::BrokenPipe,
			"the sandbox process closed its control channel",
		)
	}

	impl Pipes {
		#[cfg(windows)]
		pub(crate) fn open(child: &mut std::process::Child) -> io::Result<Self> {
			use std::os::windows::io::AsRawHandle;
			use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
			use windows_sys::Win32::System::Threading::GetCurrentProcess;

			let stdin = child.stdin.take().ok_or_else(disconnected)?;
			let (reader, writer) = io::pipe()?;
			let mut remote = std::ptr::null_mut();
			// SAFETY: all handles are live during duplication. The non-inheritable
			// result belongs to the child, never to this process.
			let ok = unsafe {
				DuplicateHandle(
					GetCurrentProcess(),
					writer.as_raw_handle(),
					child.as_raw_handle(),
					&mut remote,
					0,
					0,
					DUPLICATE_SAME_ACCESS,
				)
			};
			if ok == 0 {
				return Err(io::Error::last_os_error());
			}
			drop(writer);
			Self::start(stdin, reader, remote as usize as u64)
		}

		pub(super) fn start(
			mut out: impl Write + Send + 'static,
			mut input: impl Read + Send + 'static,
			reply_handle: u64,
		) -> io::Result<Self> {
			let (tx, rx) = mpsc::sync_channel::<Job>(1);
			std::thread::Builder::new()
				.name("cadenza-sandbox-control".into())
				.spawn(move || {
					if out.write_all(&reply_handle.to_le_bytes()).is_err() {
						return;
					}
					let mut id = 0u64;
					for job in rx {
						if Instant::now() >= job.deadline {
							let _ = job.reply.send(Err(timed_out()));
							continue;
						}
						id = id.wrapping_add(1);
						let frame = Envelope {
							id,
							body: job.request,
						};
						let result = write_frame(&mut out, &frame).and_then(|()| {
							let reply: Envelope<Reply> = read_frame(&mut input)?;
							if reply.id != id {
								return Err(io::Error::new(
									ErrorKind::InvalidData,
									"wrong sandbox reply id",
								));
							}
							Ok(reply.body)
						});
						let failed = result.is_err();
						// A timed-out caller dropped only its own reply receiver.
						let _ = job.reply.send(result);
						if failed {
							return;
						}
					}
					// The last sender was dropped. Never wait for a shutdown reply.
					let _ = write_frame(
						&mut out,
						&Envelope {
							id: id.wrapping_add(1),
							body: Request::Shutdown,
						},
					);
				})?;
			Ok(Self(tx))
		}

		pub(crate) fn request(&self, req: Request, timeout: Duration) -> io::Result<Reply> {
			let deadline = Instant::now() + timeout;
			let (tx, rx) = mpsc::sync_channel(1);
			let mut job = Job {
				request: req,
				deadline,
				reply: tx,
			};
			// A processor control request can coincide with an editor poll.
			// Count queue contention against the same deadline as the I/O.
			loop {
				match self.0.try_send(job) {
					Ok(()) => break,
					Err(TrySendError::Disconnected(_)) => return Err(disconnected()),
					Err(TrySendError::Full(pending)) => {
						let left = deadline.saturating_duration_since(Instant::now());
						if left.is_zero() {
							return Err(timed_out());
						}
						job = pending;
						std::thread::sleep(left.min(Duration::from_millis(1)));
					}
				}
			}
			rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
				.map_err(|e| match e {
					RecvTimeoutError::Timeout => timed_out(),
					RecvTimeoutError::Disconnected => disconnected(),
				})?
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(unix)]
	#[test]
	fn unix_retains_partial_replies_across_editor_timeouts() {
		use std::os::fd::OwnedFd;

		let (mut requests, out) = std::io::pipe().unwrap();
		let (input, mut replies) = std::io::pipe().unwrap();
		let pipes = unix::Pipes::from_stdio(OwnedFd::from(out).into(), OwnedFd::from(input).into())
			.unwrap();
		let stale = encode_frame(&Envelope {
			id: 1,
			body: Reply::default(),
		})
		.unwrap();
		// Time out twice in the same frame, first in the header, then the
		// body. No new request should be sent until that reply is drained.
		for part in [&stale[..2], &stale[2..7]] {
			replies.write_all(part).unwrap();
			let err = pipes
				.request(Request::EditorPoll, Duration::from_millis(25))
				.unwrap_err();
			assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
		}
		replies.write_all(&stale[7..]).unwrap();
		write_frame(
			&mut replies,
			&Envelope {
				id: 2,
				body: Reply {
					state: Some("fresh".into()),
					..Reply::default()
				},
			},
		)
		.unwrap();
		let reply = pipes
			.request(Request::SaveState, Duration::from_secs(1))
			.unwrap();
		assert_eq!(reply.state.as_deref(), Some("fresh"));
		drop(pipes);

		// Unix starts with the first envelope and ends with a best-effort Shutdown.
		let mut next = || read_frame::<Envelope<Request>>(&mut requests).unwrap().body;
		assert!(matches!(next(), Request::EditorPoll));
		assert!(matches!(next(), Request::SaveState));
		assert!(matches!(next(), Request::Shutdown));
	}

	#[test]
	fn an_unexpected_reply_id_breaks_the_control_channel() {
		let mut replies = Vec::new();
		write_frame(
			&mut replies,
			&Envelope {
				id: 2,
				body: Reply::default(),
			},
		)
		.unwrap();
		let pipes =
			worker::Pipes::start(std::io::sink(), std::io::Cursor::new(replies), 1).unwrap();
		let error = pipes
			.request(Request::SaveState, Duration::from_secs(2))
			.unwrap_err();
		assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
		let error = pipes
			.request(Request::EditorPoll, Duration::from_secs(2))
			.unwrap_err();
		assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
	}

	#[test]
	fn late_partial_reply_is_drained_before_the_next_request() {
		let (mut requests, out) = std::io::pipe().unwrap();
		let (input, mut replies) = std::io::pipe().unwrap();
		let pipes = worker::Pipes::start(out, input, 0x1234).unwrap();
		let (resume, paused) = std::sync::mpsc::channel();
		let peer = std::thread::spawn(move || {
			let mut bootstrap = [0; 8];
			requests.read_exact(&mut bootstrap).unwrap();
			assert_eq!(u64::from_le_bytes(bootstrap), 0x1234);
			let first: Envelope<Request> = read_frame(&mut requests).unwrap();
			assert!(matches!(first.body, Request::EditorPoll));
			let mut buf = vec![];
			write_frame(
				&mut buf,
				&Envelope {
					id: first.id,
					body: Reply::default(),
				},
			)
			.unwrap();
			replies.write_all(&buf[..7]).unwrap();
			paused.recv_timeout(Duration::from_secs(3)).unwrap();
			replies.write_all(&buf[7..]).unwrap();
			let second: Envelope<Request> = read_frame(&mut requests).unwrap();
			assert!(matches!(second.body, Request::SaveState));
			assert_ne!(first.id, second.id);
			let body = Reply {
				state: Some("fresh".into()),
				..Reply::default()
			};
			write_frame(
				&mut replies,
				&Envelope {
					id: second.id,
					body,
				},
			)
			.unwrap();
			let last: Envelope<Request> = read_frame(&mut requests).unwrap();
			assert!(matches!(last.body, Request::Shutdown));
		});
		let error = pipes
			.request(Request::EditorPoll, Duration::from_millis(250))
			.unwrap_err();
		assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
		resume.send(()).unwrap();
		let fresh = pipes
			.request(Request::SaveState, Duration::from_secs(3))
			.unwrap();
		assert_eq!(fresh.state.as_deref(), Some("fresh"));
		drop(pipes);
		peer.join().unwrap();
	}

	#[test]
	fn a_child_not_reading_large_requests_cannot_block_the_caller() {
		let (requests, out) = std::io::pipe().unwrap();
		let (input, replies) = std::io::pipe().unwrap();
		let pipes = worker::Pipes::start(out, input, 1).unwrap();
		let (done, release) = std::sync::mpsc::channel();
		let peer = std::thread::spawn(move || {
			// A safety deadline also makes a blocking-write regression fail
			// the test instead of wedging the entire test suite.
			let _ = release.recv_timeout(Duration::from_secs(3));
			drop((requests, replies));
		});
		let state = Request::LoadState {
			data: "x".repeat(2 << 20),
		};
		let timeout = Duration::from_millis(150);
		let start = Instant::now();
		for req in [state, Request::EditorPoll, Request::EditorPoll] {
			assert_eq!(
				pipes.request(req, timeout).unwrap_err().kind(),
				std::io::ErrorKind::TimedOut
			);
		}
		drop(pipes);
		assert!(start.elapsed() < Duration::from_secs(2));
		done.send(()).unwrap();
		peer.join().unwrap();
	}

	#[test]
	fn frames_round_trip_and_reject_oversized_lengths() {
		let mut buf = Vec::new();
		write_frame(
			&mut buf,
			&Request::Prepare {
				sample_rate: 44_100.0,
				max_block: 64,
			},
		)
		.unwrap();
		match read_frame::<Request>(&mut buf.as_slice()).unwrap() {
			Request::Prepare {
				sample_rate,
				max_block,
			} => assert_eq!((sample_rate, max_block), (44_100.0, 64)),
			other => panic!("{other:?}"),
		}
		let huge = (u32::MAX).to_le_bytes();
		assert!(read_frame::<Reply>(&mut huge.as_slice()).is_err());
		let garbage = [3u8, 0, 0, 0, b'x', b'y', b'z'];
		assert!(read_frame::<Reply>(&mut garbage.as_slice()).is_err());
	}

	#[test]
	fn editor_requests_and_events_round_trip() {
		let mut buf = Vec::new();
		for (id, body) in [
			(
				1,
				Request::EditorOpen {
					title: "Surge XT — Lead".into(),
				},
			),
			(2, Request::EditorPoll),
			(3, Request::EditorClose),
			(4, Request::EditorState),
		] {
			write_frame(&mut buf, &Envelope { id, body }).unwrap();
		}
		let mut input = buf.as_slice();
		match read_frame::<Envelope<Request>>(&mut input).unwrap() {
			Envelope {
				id: 1,
				body: Request::EditorOpen { title },
			} => assert_eq!(title, "Surge XT — Lead"),
			other => panic!("{other:?}"),
		}
		for want in 2..=4 {
			let e = read_frame::<Envelope<Request>>(&mut input).unwrap();
			assert_eq!(e.id, want);
		}

		let reply = Reply {
			events: vec![
				EditorEvent::GestureBegin { param: "7".into() },
				EditorEvent::Value {
					param: "7".into(),
					value: -3.5,
				},
				EditorEvent::GestureEnd { param: "7".into() },
				EditorEvent::Closed,
			],
			..Reply::default()
		};
		let mut buf = Vec::new();
		write_frame(&mut buf, &Envelope { id: 9, body: reply }).unwrap();
		let back = read_frame::<Envelope<Reply>>(&mut buf.as_slice()).unwrap();
		assert_eq!(back.id, 9);
		assert_eq!(back.body.events.len(), 4);
		assert_eq!(back.body.events[3], EditorEvent::Closed);
		// Replies from before the editor protocol still parse (no `events`).
		let old: Reply = serde_json::from_str(
			r#"{"error":null,"latency":0,"tail_seconds":0.0,"state":null,"accepted":false,"state_rejected":false}"#,
		)
		.unwrap();
		assert!(old.events.is_empty());
	}
}
