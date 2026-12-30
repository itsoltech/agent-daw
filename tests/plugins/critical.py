#!/usr/bin/env python3
"""Headless CLI test using genuine Surge XT CLAP and LSP VST3 binaries."""

import argparse
import base64
import json
import math
import os
import shutil
import subprocess
import tempfile
import wave
from array import array
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
PLUGINS = ROOT / ".plugins"
SURGE = "org.surge-synth-team.surge-xt"
LSP = "64737020766131732020202071707772"  # Delay Compensator Stereo
GAIN = "409613204"  # Output gain, linear amplitude
GAIN_DB = -6.0206
RATE = 48_000
# At 120 BPM, beats [0, 8) contain only MIDI, [8, 10) the audio fixture.
SPLIT = 4 * RATE * 2  # interleaved stereo samples
WAV = ("--strict", "--sample-rate", str(RATE), "--bit-depth", "16",
       "--dither", "none", "--start", "0", "--end", "10")


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def write_tone(path):
    pcm = array("h", (round(4096 * math.sin(math.tau * 440 * i / RATE)) for i in range(RATE)))
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, RATE, RATE, "NONE", "not compressed"))
        wav.writeframes(pcm.tobytes())


def read_pcm(path):
    with wave.open(str(path), "rb") as wav:
        check(wav.getparams()[:4] == (2, 2, RATE, 5 * RATE), f"{path}: {wav.getparams()}")
        samples = array("h", wav.readframes(wav.getnframes()))
    check(len(samples) == 10 * RATE, f"truncated WAV: {path}")
    check(max(map(abs, samples)) < 32767, f"clipped WAV: {path}")
    return samples


def rms(samples):
    return math.sqrt(sum(x * x for x in samples) / len(samples)) / 32768


def compare(name, reference, actual, target_db, tolerance_db):
    before, after = rms(reference), rms(actual)
    check(min(before, after) > 0.001, f"{name}: near silence ({before}, {after})")
    ratio = after / before
    change = 20 * math.log10(ratio)
    # Also null the two signals after compensating the measured gain. RMS
    # alone would miss e.g. a dropped note replaced by an unrelated signal.
    error = sum((x * ratio - y) ** 2 for x, y in zip(reference, actual, strict=True))
    residual = math.sqrt(error / len(actual)) / (32768 * after)
    print(f"{name}: RMS {before:.7f} -> {after:.7f}, ratio {ratio:.7f}, "
          f"{change:+.5f} dB, relative residual {residual:.6f}", flush=True)
    check(abs(change - target_db) <= tolerance_db, f"{name}: expected {target_db} ± {tolerance_db} dB")
    check(residual < 0.001, f"{name}: waveform changed")


def check_project(path):
    project = json.loads(path.read_text())
    tracks = {t["kind"]: t for t in project["tracks"]}
    check(len(project["tracks"]) == 2 and set(tracks) == {"audio", "instrument"},
          "expected one instrument and one audio track")
    check(not project["master"]["inserts"] and not tracks["audio"]["channel"]["inserts"],
          "unexpected insert on master or audio track")
    track = tracks["instrument"]
    instrument = track["instrument"]
    (effect,) = track["channel"]["inserts"]
    check(instrument["kind"]["type"] == "clap" and instrument["kind"]["plugin_id"] == SURGE,
          "saved instrument is not Surge XT CLAP")
    check(effect["kind"]["type"] == "vst3" and effect["kind"]["class_id"] == LSP,
          "saved insert is not the selected LSP VST3")
    check(math.isclose(effect["params"][GAIN], 0.5, abs_tol=1e-6), "wrong dB conversion")
    for device in (instrument, effect):
        check(not device["bypass"], f"{device['name']} saved bypassed")
        check(base64.b64decode(device["state"], validate=True), f"empty state for {device['name']}")


def scenario(binary, work):
    # Move only private copies during the missing-device tests. This also
    # prevents the scanner from seeing any unrelated system installations.
    plugins = work / "devices"
    plugins.mkdir()
    clap = plugins / "Surge XT.clap"
    vst3 = plugins / "lsp-plugins.vst3"
    shutil.copy2(PLUGINS / "clap" / clap.name, clap)
    shutil.copytree(PLUGINS / "vst3" / vst3.name, vst3)
    env = os.environ.copy()
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "CLAP_PATH", "VST3_PATH"):
        env.pop(key, None)
    home = work / "home"
    home.mkdir()
    env.update(HOME=str(home), TMPDIR=str(work), AGENT_DAW_HOME=str(work / "session"),
               XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"),
               XDG_DATA_HOME=str(home / ".local/share"))

    def daw(*args, missing=None):
        expected = 0 if missing is None else 21
        result = subprocess.run([binary, "--json", *args], cwd=work, env=env,
                                text=True, capture_output=True, timeout=120)
        details = f"{args}: exit {result.returncode}\n{result.stdout[-1500:]}\n{result.stderr[-1500:]}"
        check(result.returncode == expected, details)
        try:
            response = json.loads(result.stdout)
        except ValueError as exc:
            raise AssertionError(details) from exc
        check(response["ok"] is (expected == 0), details)
        if missing is None:
            return response["data"]
        check(response["code"] == 21 and missing.name in response["error"], details)

    def scan():
        report = daw("plugin", "scan", "--path", plugins)
        check(report["files_scanned"] == 2 and not report["blocked"], f"scan failed: {report}")

    def device(fmt, role, name, key):
        matches = daw("plugin", "list", "--format", fmt, "--query", name, "--role", role)["devices"]
        selected = [d for d in matches if d["format"] == fmt and d["role"] == role
                    and d["key"] == f"{fmt}:{key}"]
        check(len(selected) == 1, f"missing or ambiguous {fmt} {name}: {matches}")
        return selected[0]["id"]

    def render(name):
        path = work / f"{name}.wav"
        daw("render", path, *WAV)
        return read_pcm(path)[:SPLIT]

    daw("project", "new", "PluginTest", "--tempo", "120")
    scan()
    synth = device("clap", "instrument", "Surge XT", SURGE)
    delay = device("vst3", "effect", "Delay Compensator Stereo", LSP)
    track = daw("track", "add", "Surge", "--instrument", synth)
    # Force phase reset so independent Surge renders can be nulled.
    daw("fx", "set", track["device"], "A Osc 1 Retrigger", "1")
    clip = daw("midi", "clip", "add", track["track"], "--start", "0", "--length", "8")["clip"]
    daw("midi", "notes", "add", clip, "--note", "48,0,1.5,100", "--note", "52,2,1.5,100",
        "--note", "55,4,1.5,100", "--note", "60,6,1.5,100")
    audio = work / "Tone.wav"
    write_tone(audio)
    daw("audio", "import", audio, "--at", "8")
    dry = render("dry")

    fx = daw("fx", "add", track["track"], delay)["device"]
    params = daw("inspect", fx, "--params", "--query", "Output gain")["params"]
    (gain,) = (p for p in params if p["key"] == GAIN)
    check(gain["value"] == 1.0, f"unexpected initial gain: {gain}")
    daw("fx", "set", fx, gain["id"], str(GAIN_DB), "--unit", "dB")
    wet = render("wet")
    compare("LSP output gain", dry, wet, GAIN_DB, 0.10)
    daw("fx", "bypass", fx, "on")
    compare("bypass", dry, render("bypass"), 0, 0.01)
    daw("fx", "bypass", fx, "off")

    project = work / "PluginTest.cdz"
    saved = daw("project", "save", project)
    check(not saved.get("warnings"), f"state capture failed: {saved}")
    check_project(project)
    # Reopen using a new database and catalog, with no undo or session state.
    env["AGENT_DAW_HOME"] = str(work / "reopened")
    scan()
    daw("project", "open", project)
    report = daw("project", "validate", "--strict")
    check(report["valid"] and report["plugin_files"] == 2 and report["audio_files"] == 1
          and not report["warnings"], f"incomplete project: {report}")
    compare("reopen", wet, render("reopen"), 0, 0.01)
    files = daw("export", "stems", work / "stems", "--format", "wav", *WAV)["files"]
    check(len(files) == 2, f"expected two stems: {files}")
    stems = {f["name"]: read_pcm(f["path"]) for f in files}
    compare("instrument stem", wet, stems["Surge"][:SPLIT], 0, 0.01)
    check(not any(stems["Tone"][:SPLIT]) and rms(stems["Tone"][SPLIT:]) > 0.01,
          "audio stem missing, silent or overlapping the MIDI test window")

    # Keep the descriptors cached so a stale catalog cannot mask a missing binary.
    for plugin in (vst3, clap):
        hidden = work / plugin.name
        mix = work / f"missing-{plugin.suffix[1:]}.wav"
        stems_dir = mix.with_suffix("")
        plugin.rename(hidden)
        try:
            daw("project", "validate", "--strict", missing=plugin)
            daw("render", mix, *WAV, missing=plugin)
            daw("export", "stems", stems_dir, "--format", "wav", *WAV, missing=plugin)
            check(not mix.exists() and not stems_dir.exists(), "incomplete export published")
        finally:
            hidden.rename(plugin)
        print(f"missing {plugin.name}: rejected validation, mix and stems (exit 21)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/agent-daw")
    parser.add_argument("--keep", action="store_true", help="retain the test project and WAVs")
    args = parser.parse_args()
    if not args.binary.is_file():
        parser.error(f"build the CLI first: missing {args.binary}")
    if not (PLUGINS / "SurgeXTData").is_dir():
        parser.error("run tests/plugins/setup.sh first")
    work = Path(tempfile.mkdtemp(prefix="critical-", dir=PLUGINS))
    if args.keep:
        print(f"Artifacts: {work}", flush=True)
    try:
        scenario(args.binary.resolve(), work)
    finally:
        if not args.keep:
            shutil.rmtree(work)
    print("PASS: Surge XT CLAP -> LSP Delay Compensator Stereo VST3")


if __name__ == "__main__":
    main()
