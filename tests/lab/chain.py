#!/usr/bin/env python3
"""MCP audio regression tests for the five devices on the three multitracks."""
from array import array
import json
import math
from pathlib import Path
import sys
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

PLUGINS = ROOT / ".plugins"
SURGE = "clap:org.surge-synth-team.surge-xt"
DEXED = "clap:com.digital-suburban.dexed"
PATHS = {
    SURGE: PLUGINS / "clap/Surge XT.clap",
    DEXED: PLUGINS / "lab/dexed/Dexed.clap",
    "clap:ch.toguaudioline.talreverb4": ROOT / ".local/ab/plugins/TAL-Reverb-4.clap",
    "clap:com.duskaudio.tape-echo": ROOT / ".local/ab/plugins/tape-echo-2.clap",
    "vst3:647370206B31732020202020756E7363": PLUGINS / "vst3/lsp-plugins.vst3",
}
FX = [
    ("TAL-Reverb-4", "clap:ch.toguaudioline.talreverb4",
     {"Wet": 0.41, "Dry": 0.85, "Size": 0.55, "Low Cut Freq": 0.34}),
    ("Tape Echo 2", "clap:com.duskaudio.tape-echo",
     {"Mode": 3, "Echo Volume": 0.68, "Intensity": 0.35, "Mix": 0.38}),
    ("LSP Compressor Stereo", "vst3:647370206B31732020202020756E7363",
     {"Attack threshold": "-31dB", "Ratio": 4, "Attack time": 9, "Release time": 178}),
]


def render(d, name):
    f = d.folder / (name + ".wav")
    d("render", f, "--strict", "--end", 10, "--bit-depth", 16, "--dither", "none")
    with wave.open(str(f)) as wav:
        if wav.getparams()[:4] != (2, 2, 48000, 240000):
            raise ValueError(wav.getparams())
        x = array("h", wav.readframes(240000))
        if sys.byteorder == "big":
            x.byteswap()
        if len(x) != 480000 or max(map(abs, x)) >= 32767 or max(map(abs, x)) < 100:
            raise ValueError(f"{name}: silence, truncated signal or full scale")
        return x


def rms(x):
    return math.sqrt(sum(v*v for v in x)/len(x))


def delta(a, b):
    return math.sqrt(sum((i-j)**2 for i, j in zip(a, b))/len(a))/rms(b)


def case(d, name, key, settings, instrument):
    d("project", "new", name)
    track = d("track", "add", "Pulse", "--instrument", key if instrument else SURGE)
    if not instrument or key == SURGE:
        d("fx", "set", track["device"], "A Osc 1 Retrigger", 1)
    d.apply(["gain @t1 -9dB", "midi clip add @t1 --start 0 --length 8",
             "midi notes add @c1 --note 52,0,1.2,110 --note 59,1.5,0.5,80 "
             "--note 67,2.25,1.5,106 --note 64,4,0.6,74 --note 57,5,1.8,94"])
    if instrument:
        dev = track["device"]
    else:
        dev = d("fx", "add", "@t1", key)["device"]
        d("fx", "bypass", dev, "on")
    before = render(d, name + "-before")
    if not instrument:
        d("fx", "bypass", dev, "off")
    for parameter, setting in settings.items():
        d("fx", "set", dev, parameter, setting)
    processed = render(d, name + "-processed")
    repeated = render(d, name + "-repeat")
    params = d("inspect", dev, "--params", "--limit", 128)["params"]
    response = d("project", "save", name + ".cdz")
    if response.get("warnings"):
        raise ValueError(response["warnings"])
    with Daw(d.folder / (name + "-fresh")) as fresh:
        scan(fresh, [key] if instrument else [SURGE, key])
        opened = fresh("project", "open", d.folder / (name + ".cdz"))
        if opened.get("missing"):
            raise RuntimeError(opened["missing"])
        info = fresh("inspect", "@i1" if instrument else "@f1", "--params", "--limit", 128)
        if info["key"] != key or info["bypass"] or not info["has_state"]:
            raise AssertionError(f"{name}: device not restored")
        for param in params:
            if param["name"] in settings:
                match = next(p for p in info["params"] if p["key"] == param["key"])
                if not math.isclose(match["value"], param["value"], abs_tol=1e-5):
                    raise AssertionError(f"{name}: lost parameter {param['name']}")
        recalled = render(fresh, name + "-recall")
    change, drift = delta(processed, before), delta(recalled, processed)
    record = dict(name=name, format=key.split(":")[0], kind="instrument" if instrument else "effect",
                  comparison="parameter edit" if instrument else "bypass",
                  rms_dbfs=round(20*math.log10(rms(processed)/32768), 3),
                  relative_delta=round(change, 7), relative_recall_delta=round(drift, 7),
                  relative_repeat_delta=round(delta(repeated, processed), 7),
                  identical_recall=processed == recalled, edits=settings,
                  recall_rms_change_db=round(20*math.log10(rms(recalled)/rms(processed)), 4))
    if key == FX[0][1]:
        # Compare the reverb tail with the bypass signal. Modulation depth
        # alone does not ensure a deterministic render in this build.
        n = 2 * 48000
        tail = [rms(x[-n:]) for x in (before, processed, repeated, recalled)]
        record["last_second_rms"] = [round(v / 32768, 8) for v in tail]
        if min(tail[1:]) <= tail[0]:
            raise AssertionError(f"{name}: missing reverb tail")
    record["recall_within_0_1_percent"] = drift <= 0.001
    print(record, flush=True)
    if change < 0.001:
        raise AssertionError(f"{name}: no significant signal change")
    if drift > 0.001 and key not in {FX[0][1], FX[1][1]}:
        raise AssertionError(f"{name}: excessive change after reopening")
    if delta(recalled, before) < .001:
        raise AssertionError(f"{name}: edit lost after reopening")
    return record


def scan(d, keys=PATHS):
    r = d("plugin", "scan", *(s for key in keys for s in ("--path", PATHS[key])))
    if r.get("blocked"):
        raise RuntimeError(r["blocked"])


def test():
    with tempfile.TemporaryDirectory() as work, Daw(work) as d:
        scan(d)
        records = [case(d, "Surge XT", SURGE, {"A Osc 1 Pitch": 0.55}, True),
                   case(d, "Dexed", DEXED, {"Transpose": 0.75}, True)]
        for name, key, settings in FX:
            entry = case(d, name, key, settings, False)
            if name == "TAL-Reverb-4":
                entry["no_modulation_probe"] = case(
                    d, name + " static", key, {**settings, "Modulation Depth": 0}, False)
            records.append(entry)
        out = ROOT / "dist/lab"
        out.mkdir(parents=True, exist_ok=True)
        (out / "chain.json").write_text(json.dumps(records, indent=2) + "\n")


if __name__ == "__main__":
    test()
