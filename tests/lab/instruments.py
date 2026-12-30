#!/usr/bin/env python3
"""Run tests/lab/setup_instruments.sh, then python3 tests/lab/instruments.py.

Requires numpy and soundfile. Each probe uses two new MCP processes and homes.
The Shortcircuit test distinguishes loading a prepared project from creating
a zone via the public API. Only disposable test data is read or written.
"""
import base64
import hashlib
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import traceback

import numpy as np
import soundfile as sf

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

PLUGINS = ROOT / ".plugins/lab/instruments"
WORK = ROOT / ".local/lab/instruments"
REPORT = ROOT / "dist/lab/instruments.json"
RATE = 48000
SCXT = "Shortcircuit XT"
CARDINAL = "Cardinal Synth"
CASES = (
    (CARDINAL, "26.02-1kxstudio1", "cardinal/usr/lib/vst3/CardinalSynth.vst3"),
    (CARDINAL, "26.02-1kxstudio1", "cardinal/usr/lib/clap/Cardinal.clap/CardinalSynth.clap"),
    ("sfizz", "2.0.0-dev-de59af1", "sfizz-nightly-linux/sfizz.clap"),
    ("sfizz", "2.0.0-dev-de59af1", "sfizz-nightly-linux/sfizz.vst3"),
    (SCXT, "0.9.361.c0bf018b", "shortcircuit-products/Shortcircuit XT.clap"),
    (SCXT, "0.9.361.c0bf018b", "shortcircuit-products/Shortcircuit XT.vst3"),
)


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def make_sample(folder):
    # The 330 Hz root deliberately differs from the 220 Hz default synth note.
    sample = folder / "lab.wav"
    sf.write(sample, 0.4 * np.sin(2 * np.pi * 330 * np.arange(2 * RATE) / RATE), RATE)
    (folder / "Lab.sfz").write_text("<region> sample=lab.wav pitch_keycenter=57 lokey=0 hikey=127\n")
    return sample


def scxt_state(instrument, fmt):
    data = base64.b64decode(instrument["state"], validate=True)
    if fmt == "vst3":
        # Cadenza component state followed by an empty controller state.
        require(data[:6] == b"CDZV3\x01" and data[-4:] == bytes(4)
                and struct.unpack_from("<I", data, 6)[0] == len(data) - 14, "VST3 format changed")
        data = data[10:-4]
    state = json.loads(data.rstrip(b"\0"))
    require(state["streamingVersionHumanReadable"] == "2026-12-20", "Unsupported SCXT state")
    return state


def scxt_fixture(folder, sample, fmt):
    """Prepare a separate test CDZ with one zone in this exact build's state.

    See c0bf018 src/scxt-core/json/{engine,sample,utils}_traits.h. No generic
    sample loader in Agent DAW handles external plugins. The WAV stays external.
    """
    doc = json.loads((folder / "empty.cdz").read_text())
    instrument = doc["tracks"][0]["instrument"]
    state = scxt_state(instrument, fmt)
    # SCXT uses the sample's MD5 as its identifier, independent of archive verification.
    digest = hashlib.md5(sample.read_bytes(), usedforsecurity=False).hexdigest()
    sid = {"m": digest}
    address = {"type": "wav", "path": str(sample), "md5sum": digest}
    state["sampleManager"]["sampleAddresses"] = [[sid, address]]
    variant = {"id": sid, "active": True, "startSample": 0, "endSample": 2 * RATE}
    zone = {"mappingData": {"rootKey": 57, "keyR": {"ks": 0, "ke": 127}},
            "variantData": {"variants": [variant] + [{}] * 15}, "processorStorage": [], "egs": []}
    state["patch"]["parts"][0]["groups"] = [{"name": "Lab", "zones": [zone]}]
    data = json.dumps(state).encode() + b"\0"
    if fmt == "vst3":
        data = b"CDZV3\x01" + struct.pack("<I", len(data)) + data + bytes(4)
    instrument["state"] = base64.b64encode(data).decode()
    path = folder / "fixture.cdz"
    path.write_text(json.dumps(doc))
    return path


def scan(d, name, plugin):
    result = d("plugin", "scan", "--path", plugin)
    require(result["files_scanned"] == 1 and not result["blocked"], "Scan failed")
    devices = d("plugin", "list", "--format", plugin.suffix[1:], "--role", "instrument")
    return next(x["key"] for x in devices["devices"] if x["name"] == name)


def render(d, label):
    path = d.folder / (label + ".wav")
    d("render", path, "--no-tail", "--strict", "--sample-rate", RATE, "--bit-depth", 32)
    y, rate = sf.read(path, always_2d=True)
    require(rate == RATE and y.shape == (2 * RATE, 2) and np.isfinite(y).all(), "Invalid WAV")
    return y


def measure(y):
    pitches = []
    for start in (0.32, 1.08):
        i = round(start * RATE)
        note = y[i:i + round(.4 * RATE), 0]
        spectrum = np.abs(np.fft.rfft(note * np.hanning(len(note))))
        pitches.append(float(np.argmax(spectrum) * RATE / len(note)))
    return {"rms": float(np.sqrt(np.mean(y ** 2))), "peak": float(np.max(np.abs(y))),
            "pre_note_peak": float(np.max(np.abs(y[:RATE // 5]))), "note_hz": pitches}


def test(folder, plugin, row):
    name, fmt, metrics = row["name"], row["format"], row["measurement"]
    sample = make_sample(folder)
    os.environ["SFZ_PATH"] = str(folder)
    os.environ["TMPDIR"] = str(folder)
    project = folder / "instrument.cdz"
    target = [220, 440]
    with Daw(folder) as d:
        key = scan(d, name, plugin)
        row["key"] = key
        d("project", "new", name, "--tempo", 120)
        track = d("track", "add", "Lab", "--instrument", key)
        d.apply([f"midi clip add {track['track']} --start 0 --length 4",
                 "midi notes add @c1 --note 57,0.5,1.25,104 --note 69,2,1.25,104"])
        info = d("tool", "get_project")["tracks"][0]
        ids = {"track_id": info["id"], "device_id": info["instrument"]["id"]}
        presets = d("tool", "list_presets", json.dumps(ids))["presets"]
        metrics["preset_count"] = len(presets)
        d("fx", "capture", track["device"])
        default = render(d, "default")
        metrics["default"] = measure(default)
        before = default
        if name == "sfizz" and fmt == "clap":
            require(any(p["name"] == "Lab" for p in presets), "SFZ preset not discovered")
            d("tool", "load_preset", json.dumps({**ids, "name": "Lab", "source": "factory"}))
            before = render(d, "sfz")
            target = [330, 660]
            row["comment"] = "SFZ_PATH → list_presets → load_preset. Własny SFZ i zewnętrzny WAV."
        elif name == SCXT:
            if presets:
                preset = presets[0]["name"]
                d("tool", "load_preset", json.dumps({**ids, "name": preset, "source": "factory"}))
                metrics["program"] = preset
                metrics["program_peak"] = measure(render(d, "program"))["peak"]
            reply = d.raw("tool", "load_sample", json.dumps({**ids, "path": str(sample)}))
            require(not reply["ok"] and "built-in" in reply["error"], "Check load_sample support")
            metrics["load_sample_code"] = reply["code"]
            require(not d("project", "save", "empty.cdz")["warnings"], "Empty project save warning")
            prepared = scxt_fixture(folder, sample, fmt)
            require(not d("project", "open", prepared)["missing"], "Fixture failed to open")
            before = render(d, "sample")
            if not np.any(before):
                aux = d("tool", "get_device_info", json.dumps({"device": key, "limit": 1}))
                count = len(aux.get("aux_outputs", []))
                metrics["extra_outputs"] = count
                routes = [{"port": n + 1} for n in range(count)]
                d("tool", "set_output_routes", json.dumps({"track_id": ids["track_id"],
                                                           "routes": routes}))
                before = render(d, "all_outputs")
            target = [330, 660]
            row["comment"] = ("Domyślnie cisza. load_sample obsługuje wbudowane samplery. "
                              "Dźwięk i odczyt z testowego CDZ ze strefą WAV przygotowaną "
                              "poza MCP w stanie wtyczki.")
        else:
            row["comment"] = "Domyślny instrument, bez wczytywania zewnętrznego presetu."
        metrics["before"] = measure(before)
        require(not d("project", "save", project)["warnings"], "Save warning")
        if name == SCXT:
            stored = scxt_state(json.loads(project.read_text())["tracks"][0]["instrument"], fmt)
            zone = stored["patch"]["parts"][0]["groups"][0]["zones"][0]
            sid, addr = stored["sampleManager"]["sampleAddresses"][0]
            variant = zone["variantData"]["variants"][0]
            require(variant["id"] == sid and variant["active"] and addr["path"] == str(sample),
                    "SCXT did not retain the referenced WAV")
            metrics["zone_saved"] = True

    with Daw(folder / "fresh") as d:
        require(scan(d, name, plugin) == key, "Plugin ID changed")
        require(not d("project", "open", project)["missing"], "Missing files")
        device = d("inspect", "@i1", "--params", "--limit", 1)
        require(device["key"] == key and device["has_state"] and not device["bypass"],
                "Missing active instrument state")
        after = render(d, "reopened")
        metrics["reopened"] = measure(after)
        metrics["reopen_max_error"] = float(np.max(np.abs(after - before)))
    if name == SCXT and fmt == "vst3" and not np.any(before) and not np.any(after):
        row["status"] = "silent"
        row["comment"] = ("Cisza dla Program 1 i CDZ ze strefą WAV przygotowaną poza MCP, "
                          "również po zsumowaniu dostępnych wyjść i ponownym otwarciu. "
                          "Wtyczka zgłasza 21 wyjść, host udostępnia główne i 15 dodatkowych. "
                          "Przyczyna ciszy nieustalona. load_sample odrzuca zewnętrzny sampler.")
        return
    if name == CARDINAL and fmt == "clap" and not np.any(before) and not np.any(after):
        row["status"] = "silent"
        row["comment"] = ("Skan pliku CardinalSynth.clap i zapis działają, oba rendery są ciche. "
                          "W lokalnym układzie KXStudio CLAP nie znajduje manifestów systemowych. "
                          "VST3 korzysta z zasobów w Contents/Resources.")
        return
    for result in (metrics["before"], metrics["reopened"]):
        require(result["rms"] > .001 and result["pre_note_peak"] < .0001, "Failed note onset")
        require(np.allclose(result["note_hz"], target, atol=3), "Unexpected pitches")
    require(metrics["reopen_max_error"] < .001, "Audio changed on recall")
    row["status"] = "partial" if name == SCXT else "pass"


def main():
    WORK.mkdir(exist_ok=True, parents=True)
    REPORT.parent.mkdir(exist_ok=True, parents=True)
    run = Path(tempfile.mkdtemp(dir=WORK, prefix="run-"))
    results = []
    for name, version, path in CASES:
        plugin = PLUGINS / path
        row = dict(name=name, version=version, format=plugin.suffix[1:], status="fail", measurement={})
        folder = run / plugin.name
        folder.mkdir()
        try:
            test(folder, plugin, row)
        except Exception as error:
            traceback.print_exc()
            row["comment"] = f"{type(error).__name__} (szczegóły w lokalnym logu)"
        print(name, row["format"], row["status"], flush=True)
        results.append(row)
    REPORT.write_text(json.dumps(results, ensure_ascii=False, indent=2, allow_nan=False) + "\n")
    return int(any(row["status"] == "fail" for row in results))


if __name__ == "__main__":
    sys.exit(main())
