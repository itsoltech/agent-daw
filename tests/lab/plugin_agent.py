#!/usr/bin/env python3
"""Prepare and verify a single external MCP edit of a live CLAP gain control.

Run prepare DIRECTORY, let the client edit --home DIRECTORY/session, then
run verify DIRECTORY. Verification undoes the edit and leaves the dry mix.
AGENT_DAW_BIN points to the CLI alongside libcadenza_test_plugins.so.
"""

import argparse
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import wave
from array import array


RATE = 48_000
PLUGIN = "dev.cadenza.test.gain"


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def write_probe(path):
    # One second per level. Scaling the same integer cycle gives exactly
    # 40 dB of contrast without changing pitch or crossing either detector limit.
    cycle = [round(160 * math.sin(math.tau * n / 64)) for n in range(64)]
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        for gain in (1, 100):
            wav.writeframes(struct.pack("<64h", *(x * gain for x in cycle)) * (RATE // 64))


def pcm(path, channels):
    with wave.open(str(path), "rb") as wav:
        check(wav.getparams()[:4] == (channels, 2, RATE, 2 * RATE),
              f"Unexpected format or duration for {path.name}")
        samples = array("h", wav.readframes(wav.getnframes()))
    if sys.byteorder != "little":
        samples.byteswap()
    check(len(samples) == channels * 2 * RATE, f"Truncated {path.name}")
    check(max(map(abs, samples)) < 32767, f"Clipping in {path.name}")
    return samples


def contrast(samples, channels, expected):
    # Measure a settled quarter-second away from attack, latency and edge fades.
    def power(second):
        start = (second * RATE + 32_000) * channels
        end = start + 12_000 * channels
        return sum(x * x for x in samples[start:end])

    quiet, loud = power(0), power(1)
    check(min(quiet, loud) > 0, "Silent measurement window")
    db = 10 * math.log10(loud / quiet)
    check(abs(db - expected) < 0.2, f"Expected {expected} dB contrast, measured {db:.3f} dB")
    return round(db, 3)


class Studio:
    def __init__(self, directory):
        self.root = directory.resolve()
        self.binary = Path(os.environ["AGENT_DAW_BIN"]).resolve(strict=True)

    def run(self, *args, position=None):
        command = [self.binary, "--json", "--home", self.root / "session"]
        if position:
            epoch, rev = position
            command.extend(["--epoch", str(epoch), "--rev", str(rev)])
        result = subprocess.run([*command, *args], cwd=self.root, timeout=120,
                                capture_output=True, text=True)
        check(result.returncode == 0, f"{args} failed\n{result.stdout}\n{result.stderr}")
        reply = json.loads(result.stdout)
        check(reply["ok"], reply)
        return reply

    def project(self, name, position):
        # State capture would create an extra revision on a fresh instance.
        path = self.root / f"{name}.cdz"
        result = self.run("project", "save", path, "--preserve-plugin-state", position=position)
        check(not result["changed"] and not result["data"]["warnings"], result)
        return json.loads(path.read_text(encoding="utf-8"))

    def render(self, name, position):
        path = self.root / f"{name}.wav"
        result = self.run("render", path, "--strict", "--no-tail", "--sample-rate", str(RATE),
                          "--bit-depth", "16", "--dither", "none", position=position)
        check(not result["changed"] and not result["data"]["warnings"], result)
        return pcm(path, 2)


def gain_device(project):
    track, = project["tracks"]
    check(track["name"] == "Probe" and track["kind"] == "audio", "Expected one Probe audio track")
    effect, = track["channel"]["inserts"]
    check(effect["kind"]["type"] == "clap" and effect["kind"]["plugin_id"] == PLUGIN,
          "Expected the test CLAP gain insert")
    check(not effect["bypass"] and effect["params"]["0"] == 0, "Gain must remain active at unity")
    return effect


def prepare(studio):
    root = studio.root
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    reserved = {"session", "plugins", "Probe.wav", "baseline.json"}
    reserved.update(f"{name}.{ext}" for name in ("dry", "wet", "restored") for ext in ("wav", "cdz"))
    check(reserved.isdisjoint(p.name for p in root.iterdir()), "Fixture files already exist")
    plugins = root / "plugins"
    plugins.mkdir()
    shutil.copy2(studio.binary.with_name("libcadenza_test_plugins.so"), plugins / "test.clap")
    source = root / "Probe.wav"
    write_probe(source)
    input_db = contrast(pcm(source, 1), 1, 40)
    studio.run("project", "new", "Envelope test", "--tempo", "120")
    scan = studio.run("plugin", "scan", "--path", plugins)["data"]
    check(scan["files_scanned"] == 1 and not scan["blocked"], scan)
    track = studio.run("audio", "import", source, "--at", "0")["data"]["track"]
    device = studio.run("fx", "add", track, f"clap:{PLUGIN}")["data"]["device"]
    result = studio.run("fx", "set", device, "0", "0")
    position = result["epoch"], result["rev"]
    baseline = studio.project("dry", position)
    check(not gain_device(baseline).get("modulators"), "Unexpected initial modulation")
    dry_db = contrast(studio.render("dry", position), 2, 40)
    metadata = dict(epoch=position[0], rev=position[1], track=track, device=device,
                    input_db=input_db, dry_db=dry_db)
    (root / "baseline.json").write_text(json.dumps(metadata) + "\n", encoding="utf-8")
    print(json.dumps(metadata))


def verify(studio):
    root = studio.root
    meta = json.loads((root / "baseline.json").read_text(encoding="utf-8"))
    baseline = json.loads((root / "dry.cdz").read_text(encoding="utf-8"))
    epoch, rev = meta["epoch"], meta["rev"]
    position = epoch, rev + 1
    # Guard each CLI operation, especially undo, against concurrent edits.
    wet = studio.project("wet", position)
    sources = gain_device(wet).pop("modulators", [])
    check(len(sources) == 1, f"Expected one modulator on the gain insert, found {len(sources)}")
    env = sources[0]
    check(env["type"] == "envelope" and env["source"] == "own_input"
          and env["attack_ms"] == 12 and env["release_ms"] == 160 and env.get("gain_db", 0) == 0,
          f"Unexpected envelope settings {env}")
    check(env["targets"] == [{"param": "0", "depth": -0.25}], f"Wrong target or depth {env}")
    check(wet == baseline, "Another project field changed alongside the envelope")
    dry = pcm(root / "dry.wav", 2)
    dry_db = contrast(dry, 2, 40)
    # The detector spans 60 dB. A quarter of the 72 dB gain range reduces
    # the 40 dB input contrast by 40 / 60 * 18 = 12 dB.
    wet_db = contrast(studio.render("wet", position), 2, 28)
    undo = studio.run("undo", position=position)
    check(undo["changed"] and undo["data"]["restored"] == rev, undo)
    restored = epoch, undo["rev"]
    check(studio.project("restored", restored) == baseline, "Undo did not restore the project")
    audio = studio.render("restored", restored)
    check(audio == dry, "Undo did not restore the original PCM samples")
    print(json.dumps(dict(dry_db=dry_db, wet_db=wet_db, restored_db=contrast(audio, 2, 40),
                          undo_steps=1, restored_pcm_identical=True)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["prepare", "verify"])
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    (prepare if args.action == "prepare" else verify)(Studio(args.directory))
