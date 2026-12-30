#!/usr/bin/env python3
"""MCP master inserts on Linux x86_64. Run python3 tests/lab/color.py --setup.

All *_vs_* values are RMS differences relative to the second signal.
The Airwindows Galactic waveform check uses Detune=0. At its default Detune
the test also measures variation between renders, after save, and on reopen.
"""

import argparse
from array import array
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

PLUGINS = ROOT / ".plugins/lab/color/devices"
WORK = ROOT / ".local/lab/color"
REPORT = ROOT / "dist/lab/color.json"
RATE = 48_000
CASES = {
    "master_me": ("1.3.1", {"Target": -14, "eq tilt gain": 2.5}),
    "Airwindows Consolidated": ("2026-12-23-3117e4a",
                                {"Bigness": 0.34, "Brightness": 0.65, "Dry/Wet": 0.3, "Detune": 0}),
    "ZaMultiCompX2": ("4.5", {"ZamComp 1 ON": 1, "Threshold 1": -30,
                               "ZamComp 2 ON": 1, "Threshold 2": -29,
                               "ZamComp 3 ON": 1, "Threshold 3": -34}),
    "ZaMaximX2": ("4.5", {"Input Gain": 4, "Threshold": -10, "Release": 45}),
}


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def fixture(folder):
    """Freeze a two-bar ii–V–I turnaround once so every run gets identical audio."""
    with Daw(folder) as d:
        d("project", "new", "Turnaround", "--tempo", 120)

        def part(name, instrument, gain, pan, notes):
            tr = d("track", "add", name, "--instrument", "builtin:" + instrument)["track"]
            clip = d("midi", "clip", "add", tr, "--start", 0, "--length", 8)["clip"]
            args = []
            for pitch, beat, length, velocity in notes:
                args.extend(["--note", f"{pitch},{beat},{length},{velocity}"])
            d("midi", "notes", "add", clip, *args)
            d.apply([f"gain {tr} {gain}dB", f"pan {tr} {pan}"])

        chords = [(0, (57, 62, 66, 73)), (1.5, (56, 62, 66, 73)),
                  (4, (56, 61, 64, 71)), (5.75, (54, 59, 61, 69))]
        part("Keys", "electric_piano", -7, 0.18,
             [(n, beat + i * 0.012, 1.24, 84 - i * 3)
              for beat, chord in chords for i, n in enumerate(chord)])
        part("Bass", "poly_synth", -10, 0,
             [(35, 0, 1.3, 104), (40, 1.5, 1.6, 95), (32, 3.5, 0.36, 76),
              (33, 4, 1.45, 99), (45, 5.75, 0.46, 80), (40, 6.5, 0.73, 83)])
        part("Kit", "drum_machine", -3, -0.07,
             [(36, beat, 0.25, 117) for beat in (0, 1.5, 2.75, 4, 5.75, 6.5)]
             + [(38, beat, 0.25, 94) for beat in (1, 3, 5, 7)]
             + [(42, i / 2 + 0.025 * (i % 2), 0.1, 54 + 20 * (i % 2)) for i in range(16)])
        d("render", "turnaround.wav", "--strict", "--end", 8, "--sample-rate", RATE,
          "--bit-depth", 32, "--normalize", "peak", "--peak-db", -7)
    return folder / "turnaround.wav"


def render(d, label, metrics):
    path = d.folder / (label + ".wav")
    report = d("render", path, "--strict", "--sample-rate", RATE, "--end", 8,
               "--bit-depth", 16, "--dither", "none")
    stats = report["file"]
    require(not report["warnings"] and not stats["clipped_samples"], "Unsafe render")
    require(stats["rms_db"] > -60, "Near silence")
    metrics[label + "_lufs"] = round(stats["lufs_integrated"], 3)
    if label == "edited":
        metrics["latency_samples"] = report["latency_samples"]
        metrics["edited_dbtp"] = round(stats["true_peak_db"], 3)
    with wave.open(str(path), "rb") as wav:
        require(wav.getparams()[:4] == (2, 2, RATE, 4 * RATE), "Unexpected PCM format")
        samples = array("h", wav.readframes(wav.getnframes()))
    require(len(samples) == 8 * RATE, "Truncated render")
    return samples


def residual(reference, other):
    """RMS(other - reference) / RMS(reference), including changes in gain."""
    error = sum((x - y) ** 2 for x, y in zip(reference, other, strict=True))
    return math.sqrt(error / sum(x * x for x in reference))


def scan(d, path):
    result = d("plugin", "scan", "--path", path)
    require(result["files_scanned"] == 1 and not result["blocked"], "Scan failed")
    devices = d("plugin", "list", "--format", path.suffix[1:], "--role", "effect")["devices"]
    require(len(devices) == 1 and devices[0]["name"] == path.stem, "Effect unavailable")
    return devices[0]["key"]


def check_insert(folder, source, plugin, edits, metrics, *, modulated=False):
    project = folder / "insert.cdz"
    with Daw(folder) as d:
        d("project", "new", plugin.stem, "--tempo", 120)
        key = scan(d, plugin)
        d("audio", "import", source, "--at", 0)
        bare = render(d, "bare", metrics)
        fx = d("fx", "add", "master", key)["device"]
        params = d("inspect", fx, "--params", "--limit", 500)["params"]
        ids = {p["name"]: p["id"] for p in params}
        metrics["parameter_count"] = len(params)
        defaults = render(d, "default", metrics)
        d.apply([f"fx set {fx} {ids[name]} {value}" for name, value in edits.items()])
        edited = render(d, "edited", metrics)
        if modulated:
            metrics["repeat_vs_edited"] = residual(edited, render(d, "repeat", metrics))
        d("fx", "bypass", fx, "on")
        bypass = render(d, "bypass", metrics)
        metrics["bypass_vs_bare"] = residual(bare, bypass)
        metrics["edited_vs_bypass"] = residual(bypass, edited)
        metrics["edited_vs_default"] = residual(defaults, edited)
        d("fx", "bypass", fx, "off")
        require(not d("project", "save", project)["warnings"], "State capture warning")
        if modulated:
            saved = render(d, "saved", metrics)
            metrics["saved_vs_edited"] = residual(edited, saved)

    # Separate MCP process, project database and catalog. Only one insert in this project.
    with Daw(folder / "fresh") as d:
        require(scan(d, plugin) == key, "Plugin ID changed")
        require(not d("project", "open", project)["missing"], "Missing media or plugin")
        info = d("inspect", "@f1", "--params", "--limit", 500)
        require(info["key"] == key and info["has_state"] and not info["bypass"],
                "Active insert or its saved state is missing")
        stored = {p["name"]: p["value"] for p in info["params"]}
        for name, value in edits.items():
            require(math.isclose(stored[name], value, abs_tol=1e-5), f"Lost edit to {name}")
        report = d("project", "validate", "--strict")
        require(report["valid"] and report["plugin_files"] == report["audio_files"] == 1
                and not report["warnings"], "Project validation failed")
        reopened = render(d, "reopened", metrics)
        metrics["reopened_vs_edited"] = residual(edited, reopened)
    require(metrics["edited_vs_bypass"] > 0.01, "No clear difference from bypass")
    require(metrics["edited_vs_default"] > 0.01, "No clear effect of edits")
    require(metrics["bypass_vs_bare"] < 0.001, "Bypass changed audio")
    if modulated:
        metrics["reopened_vs_saved"] = residual(saved, reopened)
        drift = metrics["reopened_lufs"] - metrics["edited_lufs"]
        metrics["reopen_drift_lu"] = round(drift, 3)
        require(abs(drift) < 0.5, "Loudness changed after reopening Galactic")
    else:
        require(metrics["reopened_vs_edited"] < 0.001, "Waveform changed after reopening")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--setup", action="store_true", help="Download and verify the plugins")
    if parser.parse_args().setup:
        subprocess.run(["bash", Path(__file__).with_name("setup_color.sh")], check=True)
    if not PLUGINS.is_dir():
        parser.error("Use --setup to prepare the official releases")
    WORK.mkdir(parents=True, exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="run-", dir=WORK))
    source = fixture(folder / "fixture")
    results = []
    for name, (version, edits) in CASES.items():
        for fmt in ("clap", "vst3"):
            result = {"name": name, "version": version, "format": fmt, "edits": edits,
                      "status": "pass", "measurement": {}}
            plugin = PLUGINS / f"{name}.{fmt}"
            try:
                check_insert(folder / plugin.name, source, plugin, edits, result["measurement"])
                if name == "Airwindows Consolidated":
                    result["comment"] = ("W Galactic porównujemy próbki przy Detune=0. Przy domyślnym "
                                         "Detune=0,5 sprawdzamy ustawienia i głośność (±0,5 LU), "
                                         "przebieg może się zmienić.")
                    result["detune_0.5"] = {}
                    check_insert(folder / plugin.name / "modulated", source, plugin,
                                 dict(edits, Detune=0.5), result["detune_0.5"], modulated=True)
            except Exception as exc:
                print(f"{plugin.name}: {exc}", file=sys.stderr)
                result["status"] = "fail"
                result["comment"] = str(exc) if isinstance(exc, AssertionError) else type(exc).__name__
            print(json.dumps(result), flush=True)
            results.append(result)
    REPORT.parent.mkdir(parents=True, exist_ok=True)
    REPORT.write_text(json.dumps(results, indent=2, allow_nan=False) + "\n")
    return int(any(r["status"] != "pass" for r in results))


if __name__ == "__main__":
    sys.exit(main())
