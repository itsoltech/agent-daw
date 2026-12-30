#!/usr/bin/env python3
"""Verify recall through fresh MCP processes, then print a plug-in-free multitrack."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile

import numpy as np
import soundfile as sf

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

PLUGINS = {
    "glass_orchard": [".plugins/lab/dexed/Dexed.clap", ".local/ab/plugins/TAL-Reverb-4.clap"],
    "neon_relay": [".plugins/clap/Surge XT.clap", ".plugins/vst3/lsp-plugins.vst3"],
    "low_tide": [".local/ab/plugins/tape-echo-2.clap"],
    "prad": [".plugins/lab/voice/adt.clap", ".plugins/lab/zl/CLAP/Fire.clap",
             ".plugins/lab/zl/VST3/ZL Equalizer 2.vst3"],
}


def check(flag, why):
    if not flag:
        raise AssertionError(why)


def read(path, frames):
    x, rate = sf.read(path, dtype="float32")
    check(x.shape == (frames, 2) and rate == 48000, f"Format or duration: {path.name}")
    check(np.isfinite(x).all() and .001 < np.max(abs(x)) < 1, f"Signal level: {path.name}")
    return x


def relative_error(x, reference):
    return float(np.linalg.norm(x-reference) / np.linalg.norm(reference))


def external_meter(path, stats):
    result = subprocess.run(["ffmpeg", "-nostats", "-hide_banner", "-i", path, "-af",
                             "ebur128=peak=true:framelog=verbose", "-f", "null", "-"],
                            text=True, capture_output=True, check=True, timeout=120)
    summary = result.stderr.split("Summary:")[-1]
    measured = {}
    for key, word, tolerance in (("lufs_integrated", "I", .2), ("true_peak_db", "Peak", .3)):
        measured[key] = float(re.search(rf"(?m)^\s*{word}:\s*(-?\d+(?:\.\d+)?)", summary)[1])
        check(abs(measured[key] - stats[key]) <= tolerance, f"FFmpeg {word} disagrees with DAW")
    return measured


def package(song, temp):
    settings = json.loads((song/"report.json").read_text())
    slug = settings["slug"]
    title = settings["title"]
    check(slug in PLUGINS and title not in ("", ".", "..") and Path(title).name == title
          and "\\" not in title, "unexpected song or unsafe archive path")
    end = settings["end_beat"]
    count = round(settings["duration"]*48000)
    original = json.loads((song/"session.cdz").read_text())
    mastering = json.loads((song/"master.cdz").read_text())
    check(mastering["time_signature"] == original["time_signature"], "meter mismatch")
    out = temp / "Session"
    out.mkdir()
    mix = read(song/"mix.wav", count)
    master = read(song/"master.flac", count)
    report = {"slug": slug, "frames": count,
              "ffmpeg": external_meter(song/"master.flac", settings["master"])}
    fmt = ["--end", end, "--sample-rate", 48000, "--bit-depth", 32, "--strict"]
    with Daw(temp/"recall", timeout=600) as d:
        d("project", "open", song/"master.cdz")
        d("render", "check.wav", *fmt)
        exact = read(d.folder/"check.wav", count)
        report["master_recall_max_error"] = float(abs(exact-master).max())
        check(report["master_recall_max_error"] < 2e-7, "master recall changed beyond 24-bit dither")
        d("plugin", "scan", *(x for p in PLUGINS[slug] for x in ("--path", ROOT/p)))
        opened = d("project", "open", song/"session.cdz")
        check(not opened.get("missing"), opened.get("missing"))
        d("midi", "export", out/"Score.mid")
        print(slug, "Rendering groups through MCP", flush=True)
        result = d("export", "stems", "groups", "--stems", "buses", "--include-mixdown", *fmt)
        check(not result.get("warnings"), result.get("warnings"))
        printed = []
        total = np.zeros_like(mix)
        for f in result["files"]:
            audio = read(d.folder/f["path"], count)
            if not f.get("track"):
                report["mix_recall_relative_error"] = relative_error(audio, mix)
                continue
            total += audio
            name = f["name"] + ".flac"
            check(Path(name).name == name and "\\" not in name and name not in printed,
                  "unsafe or duplicate group name")
            sf.write(out/name, audio, 48000, subtype="PCM_24")
            printed.append(name)
        check("mix_recall_relative_error" in report, "missing mixdown")
        report["groups"] = printed
        report["sum_relative_error"] = relative_error(total, mix)
        check(printed and max(report["mix_recall_relative_error"],
                              report["sum_relative_error"]) < 1e-4,
              f"Recalled mix or sum of buses changed: {report}")
        print(slug, report, flush=True)
    with Daw(temp/"print") as d:
        meter = original["time_signature"]
        d("project", "new", title, "--tempo", settings["tempo"], "--meter",
          f"{meter['numerator']}/{meter['denominator']}")
        for marker in original["markers"]:
            d("marker", "add", marker["name"], "--at", marker["tick"]/960)
        for stem in printed:
            d("audio", "import", out/stem, "--at", 0)
        d("project", "save", out/"Mix.cdz")
    # Keep the original EQ, dynamics and limiter IDs and settings on the stereo sum.
    doc = json.loads((out/"Mix.cdz").read_text())
    doc["master"] = mastering["master"]
    (out/"Master.cdz").write_text(json.dumps(doc, ensure_ascii=False, indent=2)+"\n")
    with Daw(temp/"no-plugins") as d:
        data = d("project", "open", out/"Master.cdz")
        check(not data.get("missing"), "missing files in print")
        r = d("render", "test.wav", *fmt)
        reread = read(d.folder/"test.wav", count)
        report["portable_relative_error"] = relative_error(reread, master)
        report["portable_lufs"] = r["file"]["lufs_integrated"]
        check(report["portable_relative_error"] < .001, f"Printed audio changed: {report}")
        check(abs(report["portable_lufs"] - settings["master"]["lufs_integrated"]) <= .2,
              f"Printed master level differs: {report}")
    text = (f"{title} • Agent DAW\n\n"
            "Otwórz Master.cdz, aby posłuchać projektu z korekcją, kompresją i limiterem.\n"
            "W Mix.cdz suma jest pusta. Kanały FLAC zawierają już efekty, automatykę i panoramę.\n"
            "Ścieżki skierowane na wspólną grupę są zapisane razem po jej efektach.\n"
            "Score.mid zawiera partie MIDI, bez brzmień wtyczek. Otwieraj go oddzielnie.\n"
            "Oryginalną edycję parametrów i nut można odtworzyć skryptem z repozytorium.\n")
    (out/"README.txt").write_text(text, encoding="utf-8")
    (song/"recall.json").write_text(json.dumps(report, indent=2)+"\n")
    with zipfile.ZipFile(song/"session.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=2) as z:
        for path in sorted(out.iterdir()):
            if path.suffix == ".cdz":
                check(str(ROOT) not in path.read_text() and str(temp) not in path.read_text(),
                      "non-portable reference")
            z.write(path, f"{title}/{path.name}")
    print(slug, "PASS", report, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("songs", nargs="+", type=Path)
    for folder in parser.parse_args().songs:
        with tempfile.TemporaryDirectory() as work:
            package(folder.resolve(), Path(work))
