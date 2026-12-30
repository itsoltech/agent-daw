#!/usr/bin/env python3
"""All ten scenarios from section 8 of the design report, in one session.

Requires tests/plugins/setup.sh. All three mono inputs are synthetic fixtures.
Uses the stable attack threshold ID reported by the installed compressor.
"""
from array import array
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[2]
PLUGINS = ROOT / ".plugins"
BIN = Path(os.environ.get("AGENT_DAW_BIN", ROOT / "target/debug/agent-daw")).resolve()


def fixtures(folder):
    for name, hz, decay in [("Drums", 64, 18), ("Guitar", 196, 4), ("Vocal", 293.665, 1)]:
        def value(t):
            beat = (t * 124 / 60) % 1
            env = (1 - math.exp(-beat * 230)) * math.exp(-beat * decay)
            return round(5900 * env * math.sin(math.tau * t * hz))
        with wave.open(str(folder / f"{name}.wav"), "wb") as file:
            file.setparams((1, 2, 48000, 0, "NONE", "none"))
            file.writeframes(array("h", (value(i/48000) for i in range(96000))).tobytes())


def test(folder):
    env = dict(os.environ, HOME=str(folder), AGENT_DAW_HOME=str(folder / "state"))
    for key in ["DISPLAY", "WAYLAND_DISPLAY", "XDG_DATA_HOME", "XDG_CONFIG_HOME"]:
        env.pop(key, None)

    def cli(*argv, expected=0):
        proc = subprocess.run([BIN, "--json", *map(str, argv)], cwd=folder, env=env,
                              capture_output=True, text=True, timeout=180)
        assert proc.returncode == expected, (argv, proc.stdout, proc.stderr)
        result = json.loads(proc.stdout)
        assert result["epoch"] == 1, result
        return result.get("data")

    cli("project", "new", "Midnight", "--tempo", 124, "--meter", "4/4")
    assert "124bpm" in cli("snapshot", "--compact")["text"]
    print("1. Project and snapshot")
    fixtures(folder)
    for i, name in enumerate(["Drums", "Guitar", "Vocal"], 1):
        assert cli("audio", "import", f"{name}.wav", "--at", 0)["track"] == f"@t{i}"
    print("2. Imported three audio files")
    scan = cli("plugin", "scan", "--path", PLUGINS / "clap", "--path", PLUGINS / "vst3")
    assert not scan.get("blocked"), scan
    synths = cli("plugin", "list", "--format", "clap", "--query", "Surge XT")
    synth, = [d for d in synths["devices"] if d["key"] == "clap:org.surge-synth-team.surge-xt"]
    assert cli("track", "add", "Bass", "--instrument", synth["id"])["track"] == "@t4"
    # Require the oscillator to start each note at a repeatable phase.
    cli("fx", "set", "@i1", "A Osc 1 Retrigger", 1)
    print("3. Loaded Surge XT CLAP")
    assert cli("midi", "clip", "add", "@t4", "--start", 0, "--length", 16)["clip"] == "@c4"
    cli("midi", "notes", "add", "@c4", "--note", "36,0,1,100", "--note", "36,2,1,96",
        "--note", "43,4,1,105", "--note", "41,6,1,98")
    print("4. Added four MIDI notes")
    cli("midi", "quantize", "@c4", "--grid", "1/16", "--strength", 0.85)
    cli("clip", "duplicate", "@c4", "--at", 16, "--linked")
    linked = cli("inspect", "@c5", "--notes")
    assert "@c4" in linked["linked_clips"] and len(linked["notes"]) == 4
    print("5. Quantization and linked copy")
    comps = cli("plugin", "list", "--format", "vst3", "--query", "Compressor Stereo")
    compressor, = [d for d in comps["devices"] if d["key"] == "vst3:647370206B31732020202020756E7363"]
    assert cli("fx", "add", "@t3", compressor["id"])["device"] == "@f1"
    params = cli("inspect", "@f1", "--params", "--query", "Attack threshold")
    threshold, = [p for p in params["params"] if p["key"] == "420714220"]
    print("6. Loaded LSP Compressor Stereo VST3")
    cli("fx", "set", "@f1", threshold["id"], -18, "--unit", "dB")
    cli("automation", "set", "@t3", "volume", "--point", "0,-6", "--point", "16,-3",
        "--point", "32,-5", "--unit", "dB")
    print("7. Set threshold and vocal automation")
    cli("track", "add", "Reverb", "--type", "bus")
    cli("fx", "add", "@b1", "builtin:reverb")
    cli("mix", "gain", "@t1", "-6dB")
    cli("mix", "pan", "@t2", -0.25)
    cli("mix", "send", "@t3", "@b1", "-16dB")
    print("8. Gain, pan, send and bus")
    before = cli("analyze", "mix", "--cache")
    assert before["id"] == "@r1"
    assert cli("analyze", "track", "@t4", "--from", "@r1")["cache_hit"]
    plan = cli("mix", "suggest", "--target-lufs", -14)
    assert plan["cache_hit"] and plan["id"] == "@plan1"
    applied = cli("mix", "apply", "@plan1", "--atomic")
    for action in (plan, applied):
        assert action["preview"]["true_peak_db"] <= -1.0, action
        assert action["preview"]["clipped_samples"] == 0, action
    cli("mix", "apply", "@plan1", "--atomic", expected=31)
    diff = cli("analyze", "compare", "--before", "@r1", "--after", "current")
    print("9. Measured, adjusted and compared", diff["text"])
    assert diff["after"]["master"]["clipped_samples"] == 0, diff
    assert diff["after"]["master"]["true_peak_db"] <= -0.95, diff
    assert cli("project", "validate", "--strict")["valid"]
    saved = cli("project", "save", "Midnight.cdz")
    assert not saved.get("warnings"), saved
    project = json.loads((folder / "Midnight.cdz").read_text())
    assert len(project["automation"][0]["points"]) == 3
    assert math.isclose(project["tracks"][2]["channel"]["inserts"][0]["params"]["420714220"],
                        10 ** (-18/20), rel_tol=0.00001)
    mix = cli("render", "Midnight.wav", "--sample-rate", 48000, "--strict")
    stems = cli("export", "stems", "stems", "--format", "wav")
    assert len(stems["files"]) == 4
    assert mix["files"][0]["clipped_samples"] == 0 and mix["files"][0]["true_peak_db"] <= -0.95
    for audio in [*mix["files"], *stems["files"]]:
        assert audio["rms_db"] > -90 and (folder / audio["path"]).is_file(), audio
    print("10. Strict validation, save, WAV and four stems")
    print("PASS 10/10")
    # Keep the original gain-only render. Make a separate limited master and
    # verify the final encoded signal, then undo the complete mastering chain.
    result = cli("master", "--target-lufs", -14, "--true-peak", -1)
    assert result["target_met"] and result["applied"], result
    limited = cli("render", "Midnight-master.flac", "--bit-depth", 24, "--strict")["files"][0]
    assert abs(limited["lufs_integrated"] + 14) <= 0.2, limited
    assert limited["true_peak_db"] <= -1 and limited["clipped_samples"] == 0, limited
    cli("undo")
    print("Mastering and undo", limited["lufs_integrated"], "LUFS", limited["true_peak_db"], "dBTP")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as home:
        test(Path(home))
