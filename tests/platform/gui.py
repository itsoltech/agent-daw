"""Open a CLI-created project in the sibling native desktop executable.

Run python tests/platform/gui.py --bin target/release/agent-daw
Linux needs Xvfb, xdotool and a wgpu driver (e.g. Mesa lavapipe). Windows
and macOS need a desktop session. No screen captures or global input events.
"""

import argparse
from contextlib import contextmanager, ExitStack
import ctypes as c
import os
from pathlib import Path
import secrets
import select
import signal
import subprocess
import sys
import tempfile
import time
import unicodedata


START_TIMEOUT = 60
CLOSE_TIMEOUT = 15
SONG = "Łódź 音"


def bind(lib, name, result, *args):
    """Declare the native types, including pointer-sized window handles."""
    fn = getattr(lib, name)
    fn.restype = result
    fn.argtypes = args
    return fn


def wait_for_window(app, expected, windows):
    deadline = time.monotonic() + START_TIMEOUT
    seen = set()
    previous = set()
    while time.monotonic() < deadline:
        if app.poll() is not None:
            raise RuntimeError(f"GUI exited before opening the project (exit {app.returncode})")
        matched = set()
        for handle, title in windows():
            # macOS may decompose accents during path canonicalization.
            if unicodedata.normalize("NFC", title) == expected:
                # Require the window to survive its first frame, even when
                # macOS doesn't provide a way to request a graceful shutdown.
                if handle in previous and app.poll() is None:
                    return handle
                matched.add(handle)
            seen.add(title)
        previous = matched
        time.sleep(0.25)
    raise RuntimeError(f"No visible window titled {expected!r} for PID {app.pid} within "
                       f"{START_TIMEOUT}s. Observed child titles: {sorted(seen)!r}")


@contextmanager
def virtual_display(env, log):
    # Let our own Xvfb allocate a free display. Never reuse the caller's desktop.
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY"):
        env.pop(key, None)
    env["ALSA_CONFIG_PATH"] = os.devnull
    args = ["Xvfb", "-displayfd", "1", "-nolisten", "tcp", "-noreset",
            "-screen", "0", "1600x1000x24"]
    with subprocess.Popen(args, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=log) as server:
        try:
            if not select.select([server.stdout], [], [], 10)[0]:
                raise RuntimeError("Xvfb did not start within 10s")
            number = os.read(server.stdout.fileno(), 32).strip()
            if not number.isdigit() or server.poll() is not None:
                raise RuntimeError("Xvfb failed to allocate a private display")
            env["DISPLAY"] = ":" + number.decode("ascii")
            yield
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()


def x11(app, expected, env):
    def xdo(*args):
        result = subprocess.run(["xdotool", *args], env=env, capture_output=True,
                                encoding="utf-8", timeout=5)
        if args[0] == "search" and result.returncode == 1 and not result.stderr:
            return ""
        if result.returncode:
            raise RuntimeError(f"xdotool {args[0]} failed: {result.stderr.strip()}")
        return result.stdout.rstrip("\n")

    def windows():
        ids = xdo("search", "--onlyvisible", "--pid", str(app.pid))
        for wid in ids.splitlines():
            if xdo("getwindowpid", wid) == str(app.pid):
                yield wid, xdo("getwindowname", wid)

    wid = wait_for_window(app, expected, windows)
    # xdotool windowclose destroys the drawable. Instead send the ICCCM
    # window manager close request so the app gets to run its shutdown code.
    class ClientMessage(c.Structure):
        _fields_ = [("type", c.c_int), ("serial", c.c_ulong), ("send_event", c.c_int),
                    ("display", c.c_void_p), ("window", c.c_ulong), ("message_type", c.c_ulong),
                    ("format", c.c_int), ("data", c.c_long * 5)]

    lib = c.CDLL("libX11.so.6")
    connect = bind(lib, "XOpenDisplay", c.c_void_p, c.c_char_p)
    intern = bind(lib, "XInternAtom", c.c_ulong, c.c_void_p, c.c_char_p, c.c_int)
    send = bind(lib, "XSendEvent", c.c_int, c.c_void_p, c.c_ulong, c.c_int, c.c_long, c.c_void_p)
    disconnect = bind(lib, "XCloseDisplay", c.c_int, c.c_void_p)
    display = connect(env["DISPLAY"].encode("ascii"))
    if not display:
        raise RuntimeError("Could not reconnect to Xvfb to close the GUI")
    try:
        # XEvent has room for 24 longs, including its ClientMessage variant.
        event = (c.c_long * 24)()
        msg = ClientMessage.from_buffer(event)
        msg.type, msg.window, msg.format = 33, int(wid), 32
        msg.message_type = intern(display, b"WM_PROTOCOLS", 0)
        msg.data[0] = intern(display, b"WM_DELETE_WINDOW", 0)
        if xdo("getwindowpid", wid) != str(app.pid) or app.poll() is not None:
            raise RuntimeError("X11 window owner changed before close")
        if not send(display, msg.window, 0, 0, event):
            raise RuntimeError("Could not send WM_DELETE_WINDOW")
    finally:
        disconnect(display)


def win32(app, expected):
    from ctypes import wintypes as w

    lib = c.WinDLL("user32", use_last_error=True)
    callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    enum = bind(lib, "EnumWindows", w.BOOL, callback, w.LPARAM)
    owner = bind(lib, "GetWindowThreadProcessId", w.DWORD, w.HWND, c.POINTER(w.DWORD))
    visible = bind(lib, "IsWindowVisible", w.BOOL, w.HWND)
    caption = bind(lib, "GetWindowTextW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
    get_class = bind(lib, "GetClassNameW", c.c_int, w.HWND, w.LPWSTR, c.c_int)
    post = bind(lib, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)

    def ours(hwnd):
        pid = w.DWORD()
        return owner(hwnd, c.byref(pid)) and pid.value == app.pid

    def windows():
        owned = []

        @callback
        def collect(hwnd, _):
            if ours(hwnd) and visible(hwnd):
                owned.append(hwnd)
            return True

        if not enum(collect, 0):
            raise c.WinError(c.get_last_error())
        text = c.create_unicode_buffer(1024)
        for hwnd in owned:
            if ours(hwnd) and caption(hwnd, text, len(text)):
                title = text.value
                if get_class(hwnd, text, len(text)) and text.value == "#32770":
                    raise RuntimeError("GUI opened a startup dialog. Check the desktop session "
                                       "and Direct3D 12 adapter.")
                yield hwnd, title

    hwnd = wait_for_window(app, expected, windows)
    if not ours(hwnd) or app.poll() is not None:
        raise RuntimeError("Win32 window owner changed before close")
    if not post(hwnd, 0x0010, 0, 0):  # WM_CLOSE
        raise c.WinError(c.get_last_error())


def macos(app, expected, log):
    # Quartz can redact other processes' window titles. Use Accessibility
    # only if this process already has access. Never ask for TCC permissions.
    lib = c.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    ptr = c.c_void_p
    release = bind(lib, "CFRelease", None, ptr)
    count = bind(lib, "CFArrayGetCount", c.c_long, ptr)
    at = bind(lib, "CFArrayGetValueAtIndex", ptr, ptr, c.c_long)
    lookup = bind(lib, "CFDictionaryGetValue", ptr, ptr, ptr)
    number = bind(lib, "CFNumberGetValue", c.c_bool, ptr, c.c_int, ptr)
    decode = bind(lib, "CFStringGetCString", c.c_bool, ptr, ptr, c.c_long, c.c_uint)
    encode = bind(lib, "CFStringCreateWithCString", ptr, ptr, c.c_char_p, c.c_uint)
    onscreen = bind(lib, "CGWindowListCopyWindowInfo", ptr, c.c_uint, c.c_uint)
    trusted = bind(lib, "AXIsProcessTrusted", c.c_bool)()
    application = bind(lib, "AXUIElementCreateApplication", ptr, c.c_int)
    attribute = bind(lib, "AXUIElementCopyAttributeValue", c.c_int, ptr, ptr, c.POINTER(ptr))
    press = bind(lib, "AXUIElementPerformAction", c.c_int, ptr, ptr)
    timeout = bind(lib, "AXUIElementSetMessagingTimeout", c.c_int, ptr, c.c_float)
    utf8 = 0x08000100
    pid_key = ptr.in_dll(lib, "kCGWindowOwnerPID")
    layer_key = ptr.in_dll(lib, "kCGWindowLayer")
    name_key = ptr.in_dll(lib, "kCGWindowName")

    def integer(value):
        result = c.c_int()
        if value and number(value, 9, c.byref(result)):  # kCFNumberIntType
            return result.value

    def string(value):
        buf = c.create_string_buffer(4096)
        if value and decode(value, buf, len(buf), utf8):
            return buf.value.decode("utf-8")
        return ""

    def diagnostic_title():
        # Read only this launcher's stderr, without changing its write offset.
        prefix = "Agent DAW window title: "
        data = os.pread(log.fileno(), 65536, 0).decode("utf-8", "replace")
        for line in reversed(data.splitlines()):
            if line.startswith(prefix):
                return line[len(prefix):]
        return ""

    def accessible_window(close=False):
        with ExitStack() as refs:
            def keep(ref):
                if ref:
                    refs.callback(release, ref)
                return ref

            def key(name):
                return keep(encode(None, name, utf8))

            def get(node, name):
                result = ptr()
                if node and attribute(node, key(name), c.byref(result)) == 0:
                    return keep(result.value)

            target = keep(application(app.pid))
            if not target:
                return ""
            timeout(target, 1)
            window = get(target, b"AXMainWindow")
            title = unicodedata.normalize("NFC", string(get(window, b"AXTitle")))
            if close and title == expected and app.poll() is None:
                button = get(window, b"AXCloseButton")
                return button and press(button, key(b"AXPress")) == 0
            return title if not close else False

    def windows():
        items = onscreen(1 | 16, 0)  # On-screen only, excluding desktop elements
        if not items:
            raise RuntimeError("Quartz requires a logged-in WindowServer session")
        titles = []
        try:
            for index in range(count(items)):
                item = at(items, index)
                if integer(lookup(item, pid_key)) != app.pid:
                    continue
                if integer(lookup(item, layer_key)) == 0:
                    titles.append(string(lookup(item, name_key)))
        finally:
            release(items)
        if any(titles):
            return [("Quartz", title) for title in titles if title]
        if not titles:
            return []
        if trusted and (title := accessible_window()):
            return [("Accessibility", title)]
        return [("stderr", diagnostic_title() or "Title hidden and no GUI diagnostic")]

    if wait_for_window(app, expected, windows) == "stderr":
        print("macOS hid the window title. Verified the visible Quartz window by PID "
              "and matched the exact title in the GUI child's stderr.")
    if trusted and accessible_window(close=True):
        return True
    # No Apple Events, global keystrokes or permission dialogs to quit.
    print("No accessible close button. Ending only the verified GUI child with SIGTERM.")
    app.terminate()
    return False


def smoke(binary, gui, work, log):
    env = os.environ.copy()
    env.pop("AGENT_DAW_AUDIO_HOST", None)
    env.update(HOME=str(work), USERPROFILE=str(work), CFFIXED_USER_HOME=str(work),
               AGENT_DAW_GUI_DIAGNOSTICS="1")
    for key in ("AGENT_DAW_HOME", "AGENT_DAW_GUI_STORAGE_DIR", "APPDATA", "LOCALAPPDATA",
                "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                "XDG_RUNTIME_DIR"):
        directory = work / key
        directory.mkdir(mode=0o700)
        env[key] = str(directory)

    project = work / f"Próba 音 {secrets.token_hex(6)}.cdz"
    expected = f"{SONG} ({project.name}) — Agent DAW"
    options = dict(cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log)
    # The GUI must open its single path argument without relying on CLI state.
    for command, value in (("new", SONG), ("save", project)):
        subprocess.run([binary, "--home", work / "cli", "project", command, value],
                       check=True, timeout=30, **options)
    if not project.is_file():
        raise RuntimeError("CLI did not create the project")
    with ExitStack() as stack:
        if sys.platform == "linux":
            stack.enter_context(virtual_display(env, log))
        log.seek(0)
        log.truncate()
        with subprocess.Popen([gui, project], **options) as app:
            try:
                graceful = True
                if sys.platform == "linux":
                    x11(app, expected, env)
                elif sys.platform == "win32":
                    win32(app, expected)
                else:
                    graceful = macos(app, expected, log)
                result = app.wait(timeout=CLOSE_TIMEOUT)
                if result != (0 if graceful else -signal.SIGTERM):
                    raise RuntimeError(f"Unexpected GUI exit status {result}")
                if graceful and (work / ".cadenza/session.lock").exists():
                    raise RuntimeError("GUI left a stale project session lock after close")
            finally:
                if app.poll() is None:
                    app.kill()
    print(f"Verified the visible native window for PID {app.pid}: {expected}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", required=True, type=Path, help="Path to the Agent DAW CLI")
    binary = parser.parse_args().bin.resolve()
    if sys.platform not in ("linux", "win32", "darwin"):
        parser.error(f"Unsupported platform {sys.platform}")
    suffix = ".exe" if os.name == "nt" else ""
    if suffix and not binary.suffix:
        binary = binary.with_suffix(suffix)
    gui = binary.with_name("agent-daw-gui" + suffix)
    for path in (binary, gui):
        if not path.is_file() or not os.access(path, os.X_OK):
            parser.error(f"Missing or non-executable {path}")
    if binary.samefile(gui):
        parser.error("--bin must point to the CLI")
    with tempfile.TemporaryDirectory(prefix="Agent DAW GUI ") as tmp, tempfile.TemporaryFile() as log:
        try:
            smoke(binary, gui, Path(tmp).resolve(), log)
        except (RuntimeError, OSError, subprocess.SubprocessError) as error:
            log.seek(max(0, os.fstat(log.fileno()).st_size - 4096))
            print(log.read().decode("utf-8", "replace"), file=sys.stderr)
            raise SystemExit(f"Native GUI smoke test failed on {sys.platform}: {error}") from error


if __name__ == "__main__":
    main()
