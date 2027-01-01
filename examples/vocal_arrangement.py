"""Try P110 in a temporary MIDI project, compare with A and undo the trial."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def exercise(binary, folder):
    def daw(*args):
        # Both session history and any relative file writes stay in this fixture.
        command = [binary, "--home", folder, "--json", *args]
        result = subprocess.run(command, cwd=folder, capture_output=True, encoding="utf-8")
        if result.returncode:
            raise RuntimeError(result.stdout or result.stderr)
        return json.loads(result.stdout)

    def part(name, device, notes):
        track = daw("track", "add", name, "--instrument", "builtin:" + device)["data"]["track"]
        args = [arg for note in notes for arg in ("--note", ",".join(map(str, note)))]
        return daw("midi", "clip", "add", track, "--length", "16", *args)["data"]["clip"]

    def inspect(clip):
        return daw("inspect", clip, "--notes")["data"]

    daw("project", "new", "Verse", "--tempo", "120", "--meter", "4/4")
    # MIDI stands in for phrasing. There is no recorded voice or inferred diction.
    lead = part("Lead cue", "poly_synth", [
        (60, 0.5, 0.5, 75), (62, 1.5, 1, 84), (60, 4, 1, 80),
        (60, 7.5, 0.5, 70), (64, 9, 1, 96), (62, 11.5, 0.5, 72), (60, 12, 1, 85),
    ])
    keys = part("Keys", "electric_piano", [
        (pitch, beat, 0.5, 64) for beat in (1, 5, 9, 13) for pitch in (55, 59, 64)
    ])
    drums = part("Pulse", "drum_machine", [
        (pitch, bar * 4 + beat, 0.25, 72) for bar in range(4)
        for pitch, beat in [(36, 0), (38, 1), (36, 2.5), (38, 3)]
    ])
    before = daw("snapshot")
    hits = daw("knowledge", "search", "rap vocal pocket", "--kind", "guide", "--limit", "3")
    guide = daw("knowledge", "get", hits["data"]["results"][0]["id"])["data"]
    print(guide["id"], guide["review"])
    assert guide["id"] == "G041" and daw("snapshot") == before

    a = {clip: inspect(clip) for clip in (lead, keys, drums)}
    if a[keys]["linked"] or a[keys]["start"] != 0:
        raise RuntimeError("Expected an independent keys clip starting at beat zero")
    chord = [n for n in a[keys]["notes"] if n["start"] == 9]
    assert len(chord) == 3 and any(n["start"] == 9 for n in a[lead]["notes"])
    print("B omits the keys on bar 3, beat 2. MIDI pitches", [n["pitch"] for n in chord])
    daw("render", "a.wav", "--sample-rate", "48000", "--strict")
    ids = [arg for n in chord for arg in ("--id", n["ref"])]
    b = daw("midi", "notes", "remove", keys, *ids,
            "--epoch", str(before["epoch"]), "--rev", str(before["rev"]))
    assert inspect(keys)["notes"] == [n for n in a[keys]["notes"] if n not in chord]
    assert inspect(lead) == a[lead] and inspect(drums) == a[drums]

    # Here both clocks start together and stay at 120 BPM. Use independent cues otherwise.
    for start in (0, 8):
        args = dict(file="a.wav", reference_start_seconds=start / 2, reference_seconds=4,
                    start_beat=start, end_beat=start + 8)
        report = daw("tool", "compare_to_reference", json.dumps(args))
        assert not report["changed"] and report["rev"] == b["rev"]
        comparison = report["data"]["comparison"]
        bands = comparison["octave_delta_db"]
        print(f"Beats {start}–{start + 8}, B minus A {comparison['lufs_delta']} LU, "
              f"63 Hz {bands[1]} dB, 1 kHz {bands[5]} dB (level-matched bands)")

    daw("undo", "--epoch", str(b["epoch"]), "--rev", str(b["rev"]))
    assert all(inspect(clip) == original for clip, original in a.items())
    print("Undo restored all three MIDI parts. A listener still needs to judge the gap.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=Path("target/debug/agent-daw"))
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        exercise(options.bin.resolve(strict=True), work)
