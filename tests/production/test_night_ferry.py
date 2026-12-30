"""Run with python3 tests/production/test_night_ferry.py after cargo build."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
import wave
from array import array
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples"))
import night_ferry as song


class ProductionTest(unittest.TestCase):
    def test_full_score(self):
        """Check the sections outside the short excerpt without rendering them."""
        self.assertEqual(sum(len(changes) for _, changes in song.FORM), 34)
        for i, (section, changes) in enumerate(song.FORM):
            following = song.FORM[(i + 1) % len(song.FORM)][1][0]
            parts = song.score(section, changes, following)
            self.assertEqual(parts.keys(), song.INSTRUMENTS.keys())
            for name, notes in parts.items():
                ends = {}
                for pitch, start, duration, velocity in sorted(notes):
                    with self.subTest(section=section, instrument=name, at=start, pitch=pitch):
                        self.assertIn(pitch, range(128))
                        self.assertIn(velocity, range(1, 128))
                        self.assertGreaterEqual(start, ends.get(pitch, 0))
                        self.assertGreater(duration, 0)
                        self.assertLessEqual(start + duration, 4 * len(changes))
                        ends[pitch] = start + duration

    def pcm(self, path, beats):
        """Check the actual channel samples, including truncated or silent files."""
        frames = beats * 48_000 * 60 // 100
        with wave.open(str(path), "rb") as wav:
            self.assertEqual(wav.getnchannels(), 2)
            self.assertEqual(wav.getframerate(), 48_000)
            self.assertEqual(wav.getsampwidth(), 2)
            self.assertEqual(wav.getnframes(), frames)
            data = wav.readframes(frames)
        self.assertEqual(len(data), frames * 4)
        samples = array("h", data)
        if sys.byteorder == "big":
            samples.byteswap()
        for channel in (samples[0::2], samples[1::2]):
            self.assertGreater(sum(x * x for x in channel) / frames, 32**2, path.name)
        return data

    def check_meters(self, path, *reports):
        ffmpeg = shutil.which("ffmpeg")
        if not ffmpeg:
            print("FFmpeg unavailable. Skipped external meter comparison.")
            return
        result = subprocess.run(
            [ffmpeg, "-hide_banner", "-nostats", "-i", path, "-filter:a",
             "ebur128=peak=true:framelog=verbose", "-f", "null", "-"],
            check=True, capture_output=True, text=True, timeout=30,
        )
        summary = result.stderr.rsplit("Summary:", 1)[-1]
        for field, label, tolerance in (("lufs_integrated", "I", 0.2), ("true_peak_db", "Peak", 0.3)):
            match = re.search(rf"(?m)^\s*{label}:\s*(-?\d+(?:\.\d+)?)", summary)
            self.assertIsNotNone(match, summary)
            reference = float(match[1])
            print(f"{field}  agent-daw {reports[0][field]:.3f}  FFmpeg {reference:.1f}")
            for reading in reports:
                self.assertAlmostEqual(reading[field], reference, delta=tolerance, msg=field)

    def test_production(self):
        binary = Path(os.environ.get("AGENT_DAW_BIN", song.BINARY)).resolve()
        self.assertTrue(binary.is_file(), "Run cargo build or set AGENT_DAW_BIN")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "short mix"
            subprocess.run(
                [sys.executable, song.__file__, "--bin", binary, "--short", "--out", out],
                check=True, timeout=240,
            )
            report = json.loads((out / "report.json").read_text(encoding="utf-8"))
            self.assertTrue(report["validation"]["valid"])
            self.assertEqual(report["validation"]["plugin_files"], 0)
            self.assertTrue(report["bass"]["cache_hit"])
            self.assertEqual(report["bass"]["analysis"], report["before"]["id"])
            self.assertEqual(report["plan"]["id"], report["applied"]["id"])
            self.assertTrue(report["applied"]["applied"])
            self.assertEqual(report["comparison"]["before"]["id"], report["before"]["id"])

            self.pcm(out / "Drums.wav", 8)
            master_path = out / "Night Ferry.wav"
            audio = self.pcm(master_path, 12)
            samples = array("h", audio)
            self.assertNotEqual(samples[0::2], samples[1::2])
            measured = report["master"]["files"][0]
            self.assertEqual(measured["clipped_samples"], 0)
            self.assertLessEqual(measured["true_peak_db"], -1.0)
            self.assertAlmostEqual(measured["lufs_integrated"], -14.0, delta=0.2)
            self.check_meters(master_path, measured, report["comparison"]["after"]["master"])

            stems = report["stems"]["files"]
            names = {"Drums", "Bass", "Keys", "Haze", "Glass", "Beacon", "Room"}
            self.assertCountEqual([s["name"] for s in stems], names)
            self.assertCountEqual([Path(s["path"]) for s in stems], (out / "stems").glob("*.wav"))
            for stem in stems:
                with self.subTest(stem=stem["name"]):
                    self.pcm(Path(stem["path"]), 12)

            daw = song.Session(binary, out / ".session")
            snapshot = daw("snapshot")
            tracks = {t["name"]: t for t in snapshot["tracks"]}
            self.assertEqual(tracks.keys(), names)
            self.assertEqual(len(snapshot["master"]["inserts"]), 3)
            self.assertTrue(tracks["Haze"]["automation"])
            self.assertTrue(tracks["Beacon"]["automation"])
            self.assertEqual(tracks["Keys"]["sends"][0]["target"], tracks["Room"]["ref"])
            self.assertTrue(daw("history")["undo"])
            drum = tracks["Drums"]["ref"]
            daw("mix", "mute", drum, "on")
            self.assertTrue(daw("inspect", drum)["mute"])
            daw("undo")
            self.assertFalse(daw("inspect", drum)["mute"])
            self.assertTrue(daw("history")["redo"])
            daw("redo")
            self.assertTrue(daw("inspect", drum)["mute"])

            # Move only the saved project and its source into a fresh session.
            # The prior history and the original source path are unavailable.
            moved = Path(tmp) / "reopened"
            moved.mkdir()
            for file in ("Night Ferry.cdz", "Drums.wav"):
                (out / file).rename(moved / file)
            fresh = song.Session(binary, moved / ".session")
            opened = fresh("project", "open", moved / "Night Ferry.cdz")
            self.assertEqual(opened["missing"], [])
            self.assertFalse(fresh("history")["undo"])
            self.assertEqual(fresh("snapshot")["length_beats"], 8)
            rerender = moved / "reopened.wav"
            fresh("render", rerender, "--strict", "--end", 12, "--bit-depth", 16, "--dither", "none")
            self.assertTrue(audio == self.pcm(rerender, 12), "PCM changed after reopening")


if __name__ == "__main__":
    unittest.main(verbosity=2)
