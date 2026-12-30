#!/usr/bin/env python3
"""Run four isolated MCP effect tests on Linux x86-64.

Build agent-daw in release mode and install numpy and soundfile for Python 3.10+.
Run python3 tests/lab/zl_fire.py --setup to download the official releases and
test them. Omit --setup for repeat offline runs. Only the pinned VST3 and CLAP
binaries in .plugins/lab/zl are loaded. Results go to dist/lab/zl.json.

The main ZL Limiter case checks Output Ceiling alone. A separate two-control
probe records the intermittent start-up mismatch observed with 0.1.1 and
0.1.0. A mismatch after 250 ms fails the main test too.
"""
import argparse
import hashlib
import json
import math
import os
import platform
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple
from urllib.request import urlopen
from zipfile import ZipFile

import numpy as np
import soundfile as sf

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

CACHE = ROOT / ".plugins/lab/zl"
WORK = ROOT / ".local/lab/zl"
REPORT = ROOT / "dist/lab/zl.json"
RATE = 48_000


class Effect(NamedTuple):
    name: str
    version: str
    fmt: str
    release: str
    digest: str
    edits: dict[str, float]


# SHA-256 from the official GitHub release assets. Values are in the normalized
# units returned by inspect. Fire exposes several parameters named Drive, so
# address the first band by its stable CLAP key.
EFFECTS = [
    Effect("ZL Equalizer 2", "1.4.2", "vst3",
           "ZL-Audio/ZLEqualizer/releases/download/1.4.2/ZL.Equalizer.2-1.4.2-Linux-x86-64.zip",
           "2484e7c6037c1e2d2409e5c6cc37c7ae4bbeadc8ec5ab6d1fbbb4084002a5963",
           {"Filter Status0": 1, "Gain0": 0.30}),
    Effect("ZL Compressor", "0.6.1", "vst3",
           "ZL-Audio/ZLCompressor/releases/download/0.6.1/ZL.Compressor-0.6.1-Linux-x86-64.zip",
           "00d7201fc9643f7b7c49d9791d1e5fc73528835a5dba40a3866fd4a274767ae6",
           {"Threshold (dB)": 0.38, "Ratio": 0.65}),
    Effect("ZL Limiter", "0.1.1", "vst3",
           "ZL-Audio/ZLLimiter/releases/download/0.1.1/ZL.Limiter-0.1.1-Linux-x86-64.zip",
           "d2653c2a9c2778584693a2e5a2d0d8c8cc3adc89f99a313006390a23467529e3",
           {"Output Ceiling": 0.40}),
    Effect("Fire", "2.1.1", "clap",
           "jerryuhoo/Fire/releases/download/v2.1.1/Fire-2.1.1-Linux.zip",
           "f03b6cfe40d839d56e1ea040116212f4722ba658b82480970cb5f49f3f0eab62",
           {"2971441127": 0.40}),
]


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def prepare(effect, setup):
    archive = CACHE / Path(effect.release).name
    if not archive.exists():
        check(setup, "Brak archiwum. Uruchom test z --setup")
        with urlopen("https://github.com/" + effect.release, timeout=60) as response:
            data = response.read()
        check(hashlib.sha256(data).hexdigest() == effect.digest, "Błędna suma SHA-256")
        CACHE.mkdir(parents=True, exist_ok=True)
        with archive.open("xb") as file:
            file.write(data)
    check(hashlib.sha256(archive.read_bytes()).hexdigest() == effect.digest,
          f"Błędna suma SHA-256 dla {archive.name}")
    bundle = Path(effect.fmt.upper()) / f"{effect.name}.{effect.fmt}"
    members = [bundle] if effect.fmt == "clap" else [
        bundle / "Contents/Resources/moduleinfo.json",
        bundle / f"Contents/x86_64-linux/{effect.name}.so",
    ]
    with ZipFile(archive) as source:
        for member in members:
            path = CACHE / member
            data = source.read(member.as_posix())
            if setup and not path.exists():
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as file:
                    file.write(data)
            check(path.is_file() and path.read_bytes() == data, f"Sprawdź plik {member}")
    return CACHE / bundle


def stimulus(path):
    # Alternate quiet/loud every 500 ms with 10 ms fades. All three tones
    # complete an integer number of cycles in each 200 ms measurement window.
    t = np.arange(2 * RATE) / RATE
    fade = np.minimum(1, np.minimum(t % 0.5, 0.5 - t % 0.5) * 100)
    level = np.where(t % 1 < 0.5, 0.08, 0.70)
    x = fade * level * sum(a * np.sin(math.tau * hz * t)
                           for hz, a in [(130, 0.27), (1000, 0.60), (7130, 0.13)])
    sf.write(path, np.column_stack((x, 0.8 * x)), RATE, subtype="PCM_24")


def rms(x):
    return math.sqrt(np.mean(x * x))


def render(d, label, metrics):
    path = d.folder / f"{label}.wav"
    result = d("render", path, "--strict", "--sample-rate", RATE, "--end", 4, "--bit-depth", 32)
    check(not result["warnings"], result["warnings"])
    if label == "edited":
        metrics["latency_samples"] = result["latency_samples"]
        metrics["edited_dbtp"] = round(result["file"]["true_peak_db"], 3)
    x, rate = sf.read(path)
    check(rate == RATE and x.shape == (2 * RATE, 2), f"{label} – błędny format lub długość")
    check(np.isfinite(x).all() and np.max(np.abs(x)) < 1 and rms(x) > 0.001,
          f"{label} – cisza, nieprawidłowe próbki lub przesterowanie")
    return x


def response(name, dry, wet):
    quiet = slice(9600, 19200)
    loud = slice(33600, 43200)

    def tone(x, hz):
        samples = x[loud, 0]
        return 2 * abs(np.fft.rfft(samples)[hz // 5]) / len(samples)

    def contrast(x):
        return 20 * math.log10(rms(x[loud]) / rms(x[quiet]))

    if name == "ZL Equalizer 2":
        cut = 20 * math.log10(tone(wet, 1000) / tone(dry, 1000))
        check(abs(cut + 12) < 0.1 and tone(wet, 130) > 0.90 * tone(dry, 130),
              "Korektor nie wyciął selektywnie 1 kHz")
        return f"Zmiana poziomu 1 kHz wyniosła {cut:.2f} dB."
    if name == "Fire":
        harmonic = tone(wet, 3000)
        check(tone(dry, 3000) < 1e-5 and harmonic > 0.01, "Brak nowej składowej 3 kHz")
        return f"Po zwiększeniu Drive składowa 3 kHz osiągnęła {20 * math.log10(harmonic):.2f} dBFS."
    before, after = contrast(dry), contrast(wet)
    check(before - after > 3, "Brak redukcji dynamiki")
    if name == "ZL Limiter":
        check(np.max(np.abs(wet)) < np.max(np.abs(dry))
              and np.max(np.abs(wet[quiet] - dry[quiet])) < 1e-6,
              "Ogranicznik nie obniżył szczytów lub zmienił ciche fragmenty")
    return f"Różnica poziomów RMS głośnego i cichego fragmentu spadła z {before:.2f} do {after:.2f} dB."


def scan(d, path):
    result = d("plugin", "scan", "--path", path)
    check(result["files_scanned"] == result["effects"] == 1 and not result["blocked"], result)


def limiter_probe(path, work, record):
    """Keep the original two-control test separate from the ceiling-only check."""
    project = work / "dual.cdz"
    edits = {"Input Gain": 0.40, "Output Ceiling": 0.68}
    trials = []
    probe = record["dual_parameter_probe"] = dict(edits=edits, trials=trials)
    with Daw(work / "dual") as d:
        d("project", "new", "Limiter", "--tempo", 120)
        scan(d, path)
        device, = d("plugin", "list", "--format", "vst3", "--role", "effect")["devices"]
        track = d("audio", "import", work / "input.wav", "--at", 0)["track"]
        fx = d("fx", "add", track, device["id"])["device"]
        for param, value in edits.items():
            d("fx", "set", fx, param, value)
        wet = render(d, "dual", {})
        check(not d("project", "save", project)["warnings"], "Błąd zapisu stanu limitera")

    for i in range(6):
        with Daw(work / f"trial-{i}") as d:
            scan(d, path)
            check(not d("project", "open", project)["missing"], "Niepełny projekt limitera")
            info = d("inspect", "@f1", "--params")
            params = {p["name"]: p["value"] for p in info["params"]}
            check(info["has_state"] and all(math.isclose(params[k], v, abs_tol=1e-6)
                                            for k, v in edits.items()), "Utracone ustawienia limitera")
            # Reproduce the same validate-then-render sequence as the main case.
            check(d("project", "validate", "--strict")["valid"], "Błąd walidacji limitera")
            error = np.abs(render(d, "reopen", {}) - wet)
            changed = np.flatnonzero(error.max(axis=1))
            trials.append(dict(different_samples=int(np.count_nonzero(error)),
                               last_frame=int(changed[-1]) if len(changed) else None,
                               max_error=float(error.max()),
                               after_250ms_max_error=float(error[RATE // 4:].max())))
    count = sum(t["different_samples"] > 0 for t in trials)
    probe["full_render_mismatches"] = count
    probe["status"] = "mismatch" if count else "pass"
    check(all(t["after_250ms_max_error"] == 0 for t in trials),
          "Po zmianie dwóch parametrów limitera próbki różniły się też po pierwszych 250 ms")
    record["comment"] += (f" Po zmianie dwóch parametrów wykryto różnice w pierwszych 250 ms"
                          f" w {count} z {len(trials)} prób. Dalej próbki były identyczne."
                          " We wcześniejszych testach wersji 0.1.1 i 0.1.0 zaobserwowano"
                          " sporadyczny błąd początku sygnału do 0,074516 FS.")


def test_effect(effect, path, work, record):
    project = work / "test.cdz"
    metrics = record["measurement"]
    stimulus(work / "input.wav")
    with Daw(work) as d:
        d("project", "new", effect.name, "--tempo", 120)
        scan(d, path)
        device, = d("plugin", "list", "--format", effect.fmt, "--role", "effect")["devices"]
        check(device["name"] == effect.name and device["format"] == effect.fmt, device)
        track = d("audio", "import", "input.wav", "--at", 0)["track"]
        clean = render(d, "clean", metrics)
        fx = d("fx", "add", track, device["id"])["device"]
        initial = render(d, "default", metrics)
        for param, value in effect.edits.items():
            d("fx", "set", fx, param, value)
        wet = render(d, "edited", metrics)
        d("fx", "bypass", fx, "on")
        dry = render(d, "bypass", metrics)
        d("fx", "bypass", fx, "off")
        # Match color.py's relative residuals as well as recording absolute RMS.
        metrics.update(bypass_rms=rms(dry), wet_rms=rms(wet), delta_rms=rms(wet - dry),
                       edited_vs_bypass=rms(wet - dry) / rms(dry),
                       edited_vs_default=rms(wet - initial) / rms(initial),
                       bypass_vs_bare=rms(clean - dry) / rms(clean),
                       bypass_max_error=float(np.max(np.abs(clean - dry))))
        saved = d("project", "save", project)
        check(not saved["warnings"], saved["warnings"])

    # A new MCP process with an empty session must restore the saved insert.
    with Daw(work / "reopened") as d:
        scan(d, path)
        opened = d("project", "open", project)
        check(not opened["missing"], opened["missing"])
        info = d("inspect", "@f1", "--params", "--limit", 30)
        metrics["parameter_count"] = info["param_count"]
        check(info["key"] == device["key"] and info["version"] == effect.version
              and info["has_state"] and not info["bypass"], "Nie odtworzono stanu wtyczki")
        for param, value in effect.edits.items():
            item, = (p for p in info["params"] if param in (p["name"], p["key"]))
            check(math.isclose(item["value"], value, abs_tol=1e-6), f"Błędna wartość {param}")
        validation = d("project", "validate", "--strict")
        check(validation["valid"] and not validation["warnings"]
              and validation["plugin_files"] == validation["audio_files"] == 1,
              "Błąd walidacji po otwarciu")
        restored = render(d, "restored", metrics)
        metrics["reopened_vs_edited"] = rms(wet - restored) / rms(wet)
        metrics["reopen_max_error"] = float(np.max(np.abs(wet - restored)))
        check(max(metrics["bypass_max_error"], metrics["reopen_max_error"]) <= 1e-6,
              "Niezgodne próbki po obejściu efektu lub otwarciu projektu")
        check(min(metrics["edited_vs_bypass"], metrics["edited_vs_default"]) > 0.01,
              "Brak mierzalnej zmiany po edycji lub włączeniu wtyczki")
        record["comment"] = response(effect.name, dry, wet)
    if effect.name == "ZL Limiter":
        limiter_probe(path, work, record)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--setup", action="store_true", help="Download and verify missing plugins")
    args = parser.parse_args()
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        parser.error("Linux x86-64 required")
    WORK.mkdir(parents=True, exist_ok=True)
    REPORT.parent.mkdir(parents=True, exist_ok=True)
    records = []
    for effect in EFFECTS:
        record = dict(name=effect.name, version=effect.version, format=effect.fmt,
                      edits=effect.edits, status="fail", measurement={})
        try:
            path = prepare(effect, args.setup)
            with tempfile.TemporaryDirectory(dir=WORK) as folder:
                os.environ.update(TMPDIR=folder, XDG_CACHE_HOME=str(Path(folder) / ".cache"))
                test_effect(effect, path, Path(folder), record)
            record["status"] = "pass"
        except Exception as exc:
            print(f"{effect.name}: {exc}", file=sys.stderr)
            record["comment"] = str(exc).replace(str(ROOT), ".")[:500] if isinstance(
                exc, (AssertionError, RuntimeError)) else type(exc).__name__
        print(json.dumps(record, ensure_ascii=False), flush=True)
        records.append(record)
    REPORT.write_text(json.dumps(records, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return int(any(r["status"] != "pass" for r in records))


if __name__ == "__main__":
    sys.exit(main())
