"""Offline regression tests. All fixtures are synthetic."""
import base64
import json
import math
from pathlib import Path
import re
import shutil
import struct
import tempfile
import unittest
from unittest.mock import patch
import wave

if __package__:
    from . import build
else:
    import build


def sine(path, hz, amplitude, seconds=4, rate=48000, transient=False):
    data = bytearray()
    for i in range(rate * seconds):
        x = int(amplitude * math.sin(2 * math.pi * hz * i / rate))
        data.extend(struct.pack("<h", 31000 if transient and i == rate else x))
    with wave.open(str(path), "wb") as audio:
        audio.setparams((1, 2, rate, 0, "NONE", ""))
        audio.writeframes(data)
    # A WAV INFO tag must not reach the page even as embedded base64.
    tag = b"SECRET-SESSION-42\0"
    chunk = b"INFOINAM" + struct.pack("<I", len(tag)) + tag
    raw = bytearray(path.read_bytes()) + b"LIST" + struct.pack("<I", len(chunk)) + chunk
    struct.pack_into("<I", raw, 4, len(raw) - 8)
    path.write_bytes(raw)


@unittest.skipUnless(shutil.which("ffmpeg"), "ffmpeg not installed")
class ListeningTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.first = self.root / "private-render.wav"
        self.second = self.root / "private-reference.wav"
        sine(self.first, 400, 2400, rate=44100)
        sine(self.second, 800, 20000, seconds=3)

    def test_blind_assignment_and_measured_audio_in_both_modes(self):
        for swap in (0, 1):
            with self.subTest(swap=swap), patch.object(
                    build.secrets, "randbelow", return_value=swap) as draw:
                out = self.root / str(swap)
                build.build(self.first, self.second, out, cross_daw=bool(swap))
                draw.assert_called_once_with(2)
                key = json.loads((out / "key.json").read_text(encoding="utf-8"))
                page = (out / "test.html").read_text(encoding="utf-8")
                self.assertIn(key["trial"], page)
                self.assertNotIn("key.json", page)
                self.assertNotIn("private-", page)
                self.assertNotIn("SECRET-SESSION", page)
                self.assertNotIn("input_lufs", page)
                self.assertNotIn("Math.random", page)
                self.assertEqual('name="guess"' in page, bool(swap))
                self.assertEqual("Agent DAW" in page, bool(swap))
                self.assertEqual(key["frames"], 3 * build.RATE)
                self.assertEqual(key["inputs"][0]["slot"], "AB"[swap])
                for hz, item in zip((400, 800), key["inputs"]):
                    slot = item["slot"]
                    payload = re.search(f'id="pcm{slot}">([^<]+)<', page).group(1)
                    data = base64.b64decode(payload, validate=True)
                    self.assertEqual(len(data), key["frames"] * 8)
                    self.assertNotIn(b"SECRET-SESSION", data)
                    # Verify assignment against the actual audible frequencies.
                    left = [x for x, _ in struct.iter_unpack("<ff", data[:8 * build.RATE])]
                    count = sum(x <= 0 < y for x, y in zip(left, left[1:]))
                    self.assertAlmostEqual(count, hz, delta=1)
                    raw = out / (slot + ".pcm")
                    raw.write_bytes(data)
                    loudness, peak = build.levels(raw)
                    self.assertAlmostEqual(loudness, key["target_lufs"], delta=0.051)
                    self.assertLessEqual(peak, build.TP_LIMIT)
                    self.assertEqual((loudness, peak), (item["lufs"], item["dbtp"]))

    def test_transient_lowers_both_levels_without_limiting(self):
        sine(self.first, 400, 320, transient=True)
        key = build.build(self.first, self.second, self.root / "matched")
        self.assertLess(key["target_lufs"], -24)
        for item in key["inputs"]:
            self.assertLessEqual(item["dbtp"], build.TP_LIMIT)
            self.assertAlmostEqual(item["lufs"], key["target_lufs"], delta=0.051)
            self.assertAlmostEqual(item["dbtp"] - item["input_dbtp"], item["gain_db"], delta=0.02)

    def test_silence_rejected_and_existing_results_untouched(self):
        out = self.root / "keep"
        out.mkdir()
        (out / "key.json").write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            build.build(self.first, self.second, out)
        self.assertEqual((out / "key.json").read_bytes(), b"keep")
        sine(self.first, 400, 0)
        with self.assertRaises(ValueError):
            build.build(self.first, self.second, self.root / "silent")
        self.assertFalse((self.root / "silent").exists())


if __name__ == "__main__":
    unittest.main()
