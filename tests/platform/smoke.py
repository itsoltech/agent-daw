"""Offline smoke test for an extracted Agent DAW package or desktop build.

Run with python tests/platform/smoke.py --bin target/debug/agent-daw
"""

import argparse
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import threading


SONG = "Łódź 音"
TAKES = "Odsłuch A B"
RATE = 48_000
# Two beats at 120 BPM. Disable random deviations since each new project gets
# fresh note UUIDs. The two fixed offsets are exact multiples of a MIDI tick.
HUMANIZE = dict(profile="tight", seed=7, b_seed=77, timing_ms=0, velocity=0,
                length_pct=0, accents=0, bias_ms=50, b_bias_ms=-25)


def check(condition, context):
    if not condition:
        raise AssertionError(context)


def mcp_session(cmd, work):
    """Use one real JSON-RPC session, including the initialization handshake."""
    server = subprocess.Popen([*cmd, "mcp"], cwd=work,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    serial = 0

    def rpc(method, params, notify=False):
        nonlocal serial
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            serial += 1
            message["id"] = serial
        server.stdin.write((json.dumps(message, ensure_ascii=False) + "\n").encode("utf-8"))
        server.stdin.flush()
        if notify:
            return
        while True:
            line = server.stdout.readline()
            check(line, f"MCP closed stdout during {method} (exit {server.poll()})")
            reply = json.loads(line)
            check(reply["jsonrpc"] == "2.0", reply)
            if "method" in reply and "id" not in reply:
                continue  # Server notification
            check(reply.get("id") == serial and "result" in reply, reply)
            return reply["result"]

    def call(name, **arguments):
        result = rpc("tools/call", {"name": name, "arguments": arguments})
        check(not result.get("isError") and result["structuredContent"]["ok"], (name, result))
        return result["structuredContent"]

    # select() on anonymous pipes is unavailable on Windows. Bound the whole
    # exchange, including the server's shutdown after EOF.
    timeout = threading.Timer(90, server.kill)
    timeout.start()
    try:
        with server:
            info = rpc("initialize", {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "platform-smoke", "version": "1"},
            })
            check(info["serverInfo"]["name"] == "agent-daw", info)
            check("tools" in info["capabilities"], info)
            rpc("notifications/initialized", {}, notify=True)
            tools = {t["name"] for t in rpc("tools/list", {})["tools"]}
            check({"daw_command", "daw_apply", "daw_snapshot", "daw_humanize",
                   "daw_knowledge_search", "daw_knowledge_get"} <= tools, tools)
            hits = call("daw_knowledge_search", kind="technique", limit=1)["data"]["results"]
            check(len(hits) == 1, hits)
            entry = call("daw_knowledge_get", id=hits[0]["id"])["data"]
            check(entry["title"] == hits[0]["title"] and entry["body"], entry["id"])
            project = call("daw_command", argv=["project", "new", SONG, "--tempo", "120"])
            edit = call("daw_apply", epoch=project["epoch"], rev=project["rev"], operations=[
                "track add Klawisze --instrument builtin:electric_piano",
                "gain @t1 -9dB",
                "midi clip add @t1 --length 2 --note 60,0.25,0.25,90 --note 64,0.75,0.25,80 "
                "--note 60,1.25,0.25,100 --note 67,1.75,0.15,87",
                "track add Dół --instrument builtin:electric_piano",
                "gain @t2 -12dB",
                "midi clip add @t2 --length 2 --note 36,0.5,0.5,99 --note 43,1.5,0.25,89",
            ])
            check(edit["changed"] and edit["rev"] == project["rev"] + 1, edit)
            comparison = call("daw_humanize", action="compare", clip="@c1", out=TAKES, **HUMANIZE)
            snapshot = call("daw_snapshot")
            check(SONG in snapshot["data"]["text"] and snapshot["rev"] == edit["rev"], snapshot)
            check(not comparison["changed"] and comparison["rev"] == edit["rev"], comparison)
    finally:
        timeout.cancel()
    check(server.returncode == 0, f"MCP exit {server.returncode}")
    return comparison["data"]


def samples(path):
    """Read one second of stereo float32, unsupported by older stdlib wave versions."""
    raw = path.read_bytes()
    riff, size, kind = struct.unpack_from("<4sI4s", raw)
    check((riff, size, kind) == (b"RIFF", len(raw) - 8, b"WAVE"), path)
    chunks = {}
    offset = 12
    while offset < len(raw):
        tag, size = struct.unpack_from("<4sI", raw, offset)
        offset += 8
        chunks[tag] = raw[offset:offset + size]
        check(len(chunks[tag]) == size, path)
        offset += size + size % 2
    fmt = chunks[b"fmt "]
    encoding, channels, hz, _, align, bits = struct.unpack_from("<HHIIHH", fmt)
    if encoding == 0xFFFE:  # WAVE_FORMAT_EXTENSIBLE
        encoding, = struct.unpack_from("<I", fmt, 24)
    check((encoding, channels, hz, align, bits) == (3, 2, RATE, 8, 32), path)
    pcm = struct.unpack(f"<{2 * RATE}f", chunks[b"data"])
    check(all(-1 < x < 1 for x in pcm), f"Invalid or clipped audio in {path}")
    for channel in (pcm[::2], pcm[1::2]):
        check(max(map(abs, channel)) > 0.001, f"Silent channel in {path}")
    return pcm


def fixture_lufs(pcm):
    """Measure the files independently using BS.1770 K-weighting at 48 kHz."""
    def biquad(signal, b0, b1, b2, a1, a2):
        x1 = x2 = y1 = y2 = 0.0
        for x in signal:
            y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2
            x2, x1, y2, y1 = x1, x, y1, y
            yield y

    def weighted(channel):
        shelf = biquad(channel, 1.53512485958697, -2.69169618940638, 1.19839281085285,
                       -1.69065929318241, 0.73248077421585)
        return biquad(shelf, 1, -2, 1, -1.99004745483398, 0.99007225036621)

    stereo = zip(weighted(pcm[::2]), weighted(pcm[1::2]))
    energy = [left * left + right * right for left, right in stereo]
    # Every 400 ms block in this short fixture is above both loudness gates.
    step = RATE // 10
    blocks = [sum(energy[i:i + 4 * step]) / (4 * step) for i in range(0, RATE - 3 * step, step)]
    return -0.691 + 10 * math.log10(sum(blocks) / len(blocks))


def check_takes(work, comparison):
    audio = comparison["audio"]
    for take in ("a", "b"):
        check(comparison[take]["stats"]["changed"] == 4, comparison[take])
    check(audio["frames"] == RATE and audio["target_lufs"] == -14, audio)
    # The first MIDI attack is at 125 ms. Check that the actual files have
    # the expected timing, including the sign and ordering of the offsets.
    onsets = {"original": 125, "a": 175, "b": 100}
    check(sorted(f["variant"] for f in audio["files"]) == sorted(onsets), audio)
    for item in audio["files"]:
        variant = item["variant"]
        path = work / TAKES / f"{variant}.wav"
        check(path.samefile(work / item["path"]), item)
        pcm = samples(path)
        attack = next(i // 2 for i, x in enumerate(pcm) if abs(x) > 0.0001)
        check(abs(attack / RATE * 1000 - onsets[variant]) < 1, (variant, attack))
        peak_db = 20 * math.log10(max(map(abs, pcm)))
        check(abs(peak_db - item["peak_db"]) < 0.001, (variant, peak_db, item))
        measured = fixture_lufs(pcm)
        check(abs(measured - audio["target_lufs"]) <= 0.05, (variant, measured, item))
        check(abs(item["lufs_integrated"] - measured) < 0.001, (variant, measured, item))
        check(item["true_peak_db"] <= -1 and item["clipped_samples"] == 0, item)


def smoke(binary, work):
    cmd = [binary, "--home", work / "Stan sesji"]

    def cli(*args, expected=0):
        result = subprocess.run([*cmd, "--json", *args], cwd=work, timeout=90,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        check(result.returncode == expected, (args, result.returncode, result.stdout))
        reply = json.loads(result.stdout)
        check(reply["ok"] == (expected == 0) and reply.get("code", 0) == expected, reply)
        return reply.get("data")

    hosts = cli("devices", "--hosts")
    native = {"linux": "ALSA", "darwin": "CoreAudio", "win32": "WASAPI"}[sys.platform]
    check(hosts["audio_host"] == hosts["default_audio_host"] == native, hosts)
    check(native in hosts["audio_hosts"] and not hosts["warnings"], hosts)
    check(hosts.keys().isdisjoint({"inputs", "outputs", "midi_inputs"}), hosts)
    print(f"Native audio host {native} detected without opening devices")

    check_takes(work, mcp_session(cmd, work))
    print("MCP stdio, atomic MIDI edits and level-matched Humanize A/B passed")
    midi = work / "Ścieżka 'A' 音.mid"
    exported = cli("midi", "export", midi, "--clip", "@c1")
    check(midi.samefile(exported["path"]) and midi.read_bytes()[:4] == b"MThd", exported)
    check(exported["notes"] == 4, exported)
    project = work / f"{SONG}.cdz"
    cli("project", "save", project)
    validation = cli("project", "validate", "--strict")
    check(validation["valid"] and validation["strict"] and validation["tracks"] == 2, validation)
    check(validation["plugin_files"] == 0 and not validation["warnings"], validation)

    flags = ["--strict", "--end", "2", "--sample-rate", str(RATE), "--bit-depth", "32"]
    mix = work / "Mój miks.wav"
    render = cli("render", mix, *flags)
    check(render["strict"] and render["frames"] == RATE and not render["warnings"], render)
    original = samples(mix)
    cli("render", mix, "--end", "1", "--strict", expected=30)
    check(samples(mix) == original, "Existing render was overwritten")

    folder = work / "Ścieżki 音"
    stems = cli("export", "stems", folder, "--include-mixdown", *flags)
    check(len(stems["files"]) == len(list(folder.glob("*.wav"))) == 3, stems)
    tracks = {f.get("track"): samples(work / f["path"]) for f in stems["files"]}
    check(tracks.keys() == {None, "@t1", "@t2"}, stems)
    check(tracks[None] == original, "Stem mixdown differs from strict render")
    error = max(abs(a + b - m) for a, b, m in zip(tracks["@t1"], tracks["@t2"], original))
    check(error < 1e-6, f"Stems do not sum to the master, max error {error}")
    print("Strict validation, render, overwrite protection and stems passed")

    # Use a fresh database so cached session state cannot mask a broken save.
    cmd = [binary, "--home", work / "Nowa sesja"]
    opened = cli("project", "open", project)
    check(opened["name"] == SONG and not opened["missing"], opened)
    reopened = work / "Ponowny miks.wav"
    cli("render", reopened, *flags)
    check(samples(reopened) == original, "Render changed after reopening")
    replay = work / "Powtórka"
    controls = []
    for key, value in HUMANIZE.items():
        controls.extend(["--" + key.replace("_", "-"), str(value)])
    cli("humanize", "compare", "@c1", "--out", replay, *controls)
    for name in ("original.wav", "a.wav", "b.wav"):
        check(samples(replay / name) == samples(work / TAKES / name),
              f"CLI/MCP mismatch for {name}")
    print("Fresh session reproduced the master and all three Humanize takes")
    imported = cli("midi", "import", midi, "--track", "@t1", "--at", "8", "--notes-only")
    notes = cli("midi", "notes", imported["clip"])
    check(len(notes["notes"]) == exported["notes"], notes)
    print("MIDI export and import using a native Unicode path passed")

    # Exercise the actual packaged FLACs, independent of the runner's installed library.
    factory = work / "First" / "samples" / "factory"
    os.environ["CADENZA_FACTORY_SAMPLES"] = str(factory)
    cmd = [binary, "--home", work / "First"]
    cli("project", "new", "Duo", "--tempo", "120")
    for track, preset, note in (("@t1", "Electric Guitar", "55,0,0.5,90"),
                                ("@t2", "Tenor Sax", "62,1,0.75,90")):
        cli("track", "add", preset, "--instrument", "builtin:sampler", "--preset", preset)
        cli("midi", "clip", "add", track, "--length", "2", "--note", note)
    cli("fx", "add", "@t1", "builtin:wah", "--preset", "Funk Envelope")
    cli("fx", "add", "@t1", "builtin:guitar_amp", "--preset", "Clean Combo")
    duo = work / "Duo.cdz"
    cli("project", "save", duo)
    cli("render", work / "Duo.wav", *flags)
    duo_pcm = samples(work / "Duo.wav")
    check(all(max(map(abs, part)) > 0.001 for part in (duo_pcm[:RATE], duo_pcm[RATE:])),
          "Expected both a guitar and a saxophone")
    factory.rename(factory.with_name("old"))
    os.environ["CADENZA_FACTORY_SAMPLES"] = str(work / "Second" / "samples" / "factory")
    cmd = [binary, "--home", work / "Second"]
    opened = cli("project", "open", duo)
    check(not opened["missing"], opened)
    cli("render", work / "Duo-2.wav", *flags)
    check(samples(work / "Duo-2.wav") == duo_pcm, "Factory instruments changed after relocation")
    print("Bundled guitar, Wah, amp and saxophone reproduced offline in a fresh factory folder")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", required=True, type=Path, help="Path to the Agent DAW CLI")
    binary = parser.parse_args().bin.resolve()
    suffix = ".exe" if os.name == "nt" else ""
    if suffix and not binary.suffix:
        binary = binary.with_suffix(suffix)
    gui = binary.with_name("agent-daw-gui" + suffix)
    check(binary != gui, "--bin must point to the CLI")
    for path in (binary, gui):
        check(path.is_file() and os.access(path, os.X_OK), f"Missing or non-executable {path}")
    os.environ.pop("AGENT_DAW_AUDIO_HOST", None)
    with tempfile.TemporaryDirectory(prefix="Agent DAW Łódź 音 ") as tmp:
        smoke(binary, Path(tmp))


if __name__ == "__main__":
    main()
