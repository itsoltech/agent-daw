"""Small synchronous MCP stdio client and offline production pipeline (Python 3.10+)."""
import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import time
from collections import Counter

ROOT = Path(__file__).resolve().parents[2]


class Daw:
    """One local child process per client. Calls are serialized, one response per ID."""

    def __init__(self, folder, *, binary=None, timeout=360):
        self.folder = Path(folder).resolve()
        self.home = self.folder / ".session"
        self.binary = Path(binary or os.environ.get(
            "AGENT_DAW_BIN", ROOT / "target/release/agent-daw")).resolve()
        self.timeout = timeout
        self.rev = self.epoch = self.serial = 0
        self.pending = b""
        self.calls = Counter()

    def __enter__(self):
        self.home.mkdir(exist_ok=True, parents=True)
        env = dict(os.environ, HOME=str(self.home), AGENT_DAW_HOME=str(self.home))
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
            env.pop(key, None)
        self.child = subprocess.Popen(
            [self.binary, "--home", self.home, "mcp"], cwd=self.folder, env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, start_new_session=True)
        try:
            self.info = self.rpc("initialize", {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "agent-daw-lab", "version": "1.0"}})
            self.rpc("notifications/initialized", {}, notify=True)
            self.tools = {x["name"]: x for x in self.rpc("tools/list", {})["tools"]}
            if not {"daw_help", "daw_command", "daw_apply", "daw_snapshot"} <= self.tools.keys():
                raise RuntimeError(f"Missing DAW tools: {list(self.tools)}")
        except BaseException:
            self.close()
            raise
        return self

    def close(self):
        try:
            self.child.stdin.close()
        except BrokenPipeError:
            pass
        try:
            self.child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
        finally:
            self.child.stdout.close()

    def __exit__(self, *_):
        self.close()

    def rpc(self, method, params, *, notify=False):
        self.serial += 1
        request = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            request["id"] = self.serial
        self.child.stdin.write((json.dumps(request, allow_nan=False) + "\n").encode())
        self.child.stdin.flush()
        if notify:
            return
        deadline = time.monotonic() + self.timeout
        while True:
            while b"\n" not in self.pending:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([self.child.stdout], [], [], remaining)[0]:
                    raise TimeoutError(f"MCP {method} timed out, outcome unknown")
                chunk = os.read(self.child.stdout.fileno(), 65536)
                if not chunk:
                    raise RuntimeError(f"MCP disconnected during {method}, exit={self.child.poll()}")
                self.pending += chunk
            line, self.pending = self.pending.split(b"\n", 1)
            reply = json.loads(line)
            if "id" not in reply and "method" in reply:
                continue
            if reply.get("id") != self.serial or reply.get("jsonrpc") != "2.0":
                raise RuntimeError(f"Invalid MCP response to {method}")
            if "error" in reply:
                raise RuntimeError(f"MCP {method}: {reply['error']}")
            return reply["result"]

    def tool(self, name, **kwargs):
        self.calls[name] += 1
        result = self.rpc("tools/call", {"name": name, "arguments": kwargs})
        reply = result.get("structuredContent")
        if not isinstance(reply, dict) or reply.get("ok") != (not result.get("isError", False)):
            raise RuntimeError(f"Unexpected {name} reply: {str(result)[:500]}")
        if reply["ok"] and "epoch" in reply:
            # Retrying a request can return a receipt for an earlier revision.
            self.epoch, self.rev = max((self.epoch, self.rev), (reply["epoch"], reply["rev"]))
        return reply

    def raw(self, *args, rev=None, epoch=None, request_id=None):
        opts = {"rev": rev, "epoch": epoch, "request_id": request_id}
        return self.tool("daw_command", argv=list(map(str, args)),
                         **{k: v for k, v in opts.items() if v is not None})

    @staticmethod
    def _checked(reply):
        if not reply["ok"]:
            raise RuntimeError(f"DAW {reply['code']}: {reply['error']}")
        return reply["data"]

    def __call__(self, *args, **opts):
        return self._checked(self.raw(*args, **opts))

    def apply(self, operations, *, request_id=None):
        opts = {"request_id": request_id} if request_id else {}
        return self._checked(self.tool("daw_apply", operations=list(operations),
                                       epoch=self.epoch, rev=self.rev, **opts))

    def snapshot(self):
        return self._checked(self.tool("daw_snapshot"))


# Target LUFS, HP frequency, high shelf, threshold, ratio, attack, release.
CHAINS = {
    "neon_relay": (-13, 26, 0.8, -20, 1.8, 24, 135),
    "glass_orchard": (-16, 29, 0.45, -23, 1.35, 38, 250),
    "low_tide": (-14, 23, 0.65, -20, 1.6, 32, 180),
    "prad": (-13.5, 25, 0.6, -19, 1.7, 22, 130),
}


def finish(d, out, slug, title, end):
    """Keep the original multitrack project and master a frozen stereo print separately."""
    target, hp, air, threshold, ratio, attack, release = CHAINS[slug]
    info = d.snapshot()
    print(info["text"], flush=True)
    save = d("project", "save", "session.cdz")
    if save.get("warnings"):
        raise RuntimeError(save["warnings"])
    region = ["--end", end, "--sample-rate", 48000, "--strict"]
    mix = d("render", "mix.wav", "--bit-depth", 32, *region)
    print(mix["text"], flush=True)
    state = d("snapshot")
    tempo = state["bpm"]
    d("project", "new", title + " • Master", "--tempo", tempo, "--meter", state["meter"])
    d("audio", "import", "mix.wav", "--at", 0)
    eq = d("fx", "add", "master", "builtin:eq")["device"]
    comp = d("fx", "add", "master", "builtin:compressor")["device"]
    d.apply([f"fx set {eq} hp_freq {hp}", f"fx set {eq} hp_slope 1",
             f"fx set {eq} high_shelf_gain {air}", f"fx set {comp} threshold {threshold}",
             f"fx set {comp} ratio {ratio}", f"fx set {comp} attack {attack}",
             f"fx set {comp} release {release}", f"fx set {comp} key_hp 85"])
    result = d("master", "--target-lufs", target, "--true-peak", -1.25)
    print(result["text"], flush=True)
    d("project", "save", "master.cdz")
    master = d("render", "master.flac", "--bit-depth", 24, "--title", title, *region)
    print(master["text"], flush=True)
    if not (master["frames"] == mix["frames"] and master["file"]["clipped_samples"] == 0
            and master["file"]["true_peak_db"] <= -1
            and abs(master["file"]["lufs_integrated"] - target) <= 0.2):
        raise RuntimeError("Master verification failed")
    report = {"title": title, "slug": slug, "end_beat": end, "tempo": tempo,
              "snapshot": info["text"], "target_lufs": target, "calls": dict(d.calls),
              "protocol": d.info["protocolVersion"], "duration": master["duration_seconds"],
              "mix": mix["file"], "master": master["file"]}
    (out / "report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n",
                                     encoding="utf-8")
    return report


def produce(slug, title, build):
    parser = argparse.ArgumentParser(description=f"Produce {title} through MCP stdio")
    parser.add_argument("--out", type=Path, default=ROOT / "dist/lab" / slug)
    out = parser.parse_args().out.resolve()
    out.mkdir(exist_ok=True, parents=True)
    if any(out.iterdir()):
        parser.error(f"Choose an empty output folder: {out}")
    with Daw(out) as d:
        d._checked(d.tool("daw_help"))
        end = build(d, out)
        finish(d, out, slug, title, end)
