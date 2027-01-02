"""Private scoring from synthetic JSON files only."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import score
else:
    import score


class ScoreTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.key = dict(trial="example", cross_daw=False,
                        inputs=[dict(slot="A", file="private.wav"), dict(slot="B")])
        self.vote = dict(trial="example", preference="A", quality_A=5, quality_B=2,
                         notes="Private note", listening_modes={"A": ["stereo"], "B": ["stereo"]})

    def write(self, name, data):
        path = self.root / name
        path.write_text(json.dumps(data), encoding="utf-8")
        return path

    def test_equal_answers_in_separate_files_and_tie(self):
        key = self.write("key", self.key)
        first = self.write("one", self.vote)
        second = self.write("two", self.vote)
        tie = self.write("three", dict(self.vote, preference="tie", quality_A=2, quality_B=5))
        result = subprocess.run([sys.executable, "-B", score.__file__, key, first, second, tie],
                                capture_output=True, check=True)
        self.assertEqual(json.loads(result.stdout), {
            "responses": 3,
            "preferences": {"first": 2, "second": 0, "ties": 1},
            "mean_ratings": {"first": 4, "second": 3},
        })
        with self.assertRaises(ValueError):
            score.score(key, [first, first.resolve()])

    def test_cross_daw_reversed_order_and_independent_guess(self):
        key = self.write("key", dict(self.key, cross_daw=True, inputs=self.key["inputs"][::-1]))
        votes = [self.write(str(i), dict(self.vote, guess=g)) for i, g in enumerate("ABB")]
        self.assertEqual(score.score(key, votes), {
            "responses": 3,
            "preferences": {"first": 0, "second": 3, "ties": 0},
            "mean_ratings": {"first": 2, "second": 5},
            "identification": {"correct": 2, "share": 2 / 3},
        })

    def test_invalid_key_or_answer_rejects_entire_batch(self):
        good = self.write("one", self.vote)
        for change in (dict(inputs=[{"slot": "A"}] * 2), dict(inputs=[]),
                       dict(trial=""), dict(cross_daw=1)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                score.score(self.write("key", dict(self.key, **change)), [good])
        key = self.write("key", self.key)
        for change in (dict(trial="other"), dict(preference="both"), dict(quality_A=True),
                       dict(quality_B=0), dict(quality_A=6), dict(quality_B=4.5),
                       dict(quality_A="4"), dict(guess="B")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                score.score(key, [good, self.write("two", dict(self.vote, **change))])
        key = self.write("key", dict(self.key, cross_daw=True))
        for guess in ({}, dict(guess="tie"), dict(guess=None)):
            with self.subTest(guess=guess), self.assertRaises(ValueError):
                score.score(key, [self.write("one", dict(self.vote, **guess))])

    def test_invalid_json_produces_no_partial_output(self):
        key = self.write("key", self.key)
        valid = self.write("one", self.vote)
        invalid = self.root / "two"
        for text in ("{", json.dumps(self.vote).replace("{", '{"quality_A":4,', 1)):
            invalid.write_text(text, encoding="utf-8")
            result = subprocess.run([sys.executable, "-B", score.__file__, key, valid, invalid],
                                    capture_output=True)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, b"")
            self.assertNotIn(b"Private note", result.stderr)


if __name__ == "__main__":
    unittest.main()
