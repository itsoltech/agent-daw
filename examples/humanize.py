#!/usr/bin/env python3
"""Kalka — eight bars of boom bap for comparing two drum performances.

    python3 examples/humanize.py --bin target/release/agent-daw --out .local/kalka

The CDZ always contains the straight take. Listen for the ghost notes and the
space between hats and snare, especially in the breaks in bars four and eight.
Reopen that CDZ to repeat a seeded comparison. Rebuilding assigns new note IDs.
Use --project-only with older builds that lack the humanize compare command.
"""

import argparse
import json
import subprocess
import tempfile
from pathlib import Path


DEFAULT_BINARY = Path(__file__).resolve().parents[1] / "target/release/agent-daw"
BPM = 94

# Sixteenth positions in each bar, counted from zero. The eighth-note hats
# open on selected upbeats. The next closed hit chokes the open voice.
#       kicks             ghost snare    extra hats          open hat
KIT = [
    ((0, 6, 9),           (11,),         (3, 7, 13, 15),     None),
    ((0, 3, 7, 10),       (15,),         (1, 5, 9, 11),      14),
    ((0, 6, 9, 14),       (3,),          (5, 7, 11, 13),     6),
    ((0, 3, 10),          (7, 13, 15),   (1, 5, 9),          None),
    ((0, 6, 9),           (11,),         (3, 7, 13, 15),     None),
    ((0, 3, 7, 10, 15),   (5,),          (1, 9, 11, 13),     14),
    ((0, 6, 8, 11),       (3, 15),       (5, 7, 9, 13),      10),
    ((0, 7, 9),           (11, 13),      (1, 3, 5),          None),
]
BEATS = 4 * len(KIT)

# D minor. Each entry gives the bass root, a four-note piano voicing and
# the piano attacks (position, duration in sixteenths, velocity).
HARMONY = [
    (38, (53, 60, 64, 69), [(0, 5, 78), (7, 1, 61), (10, 3, 71)]),  # Dm9
    (31, (53, 59, 64, 69), [(2, 4, 76), (10, 2, 68)]),              # G13
    (34, (53, 57, 62, 72), [(0, 6, 79), (9, 2, 65), (14, 1, 60)]), # Bbmaj9
    (33, (52, 55, 61, 70), [(0, 3, 76), (6, 2, 67)]),              # A7b9
    (38, (53, 60, 64, 69), [(0, 5, 78), (7, 1, 61), (10, 3, 71)]),
    (31, (53, 59, 64, 69), [(2, 4, 76), (10, 3, 68), (14, 1, 60)]),
    (40, (55, 58, 62, 69), [(0, 5, 77), (6, 1, 64)]),              # Em7b5(add11)
    (38, (53, 60, 64, 69), [(0, 8, 80)]),
]

# A short rising call answered by a falling one. Let the delay fill the gaps.
# Each note is (bar index, sixteenth, MIDI pitch, length in sixteenths).
MOTIF = [
    (0, 11, 69, 2), (0, 14, 72, 1), (1, 0, 76, 4), (1, 6, 74, 2),
    (2, 6, 77, 3), (2, 10, 76, 1), (2, 11, 74, 2), (3, 0, 73, 3),
    (4, 11, 69, 2), (4, 14, 72, 1), (5, 0, 76, 4), (5, 6, 74, 2),
    (6, 3, 79, 2), (6, 6, 76, 1), (6, 10, 73, 3), (7, 0, 74, 4),
]


def score():
    parts = {name: [] for name in ("Drums", "Bass", "Keys", "Echo")}

    def note(part, bar, step, pitch, length, velocity):
        # All attacks stay on the grid, including the supporting parts.
        parts[part].append((pitch, bar * 4 + step / 4, length / 4, velocity))

    def stab(bar, chord, step, length, velocity):
        for pitch, accent in zip(chord, (0, -6, -3, 3)):
            note("Keys", bar, step, pitch, length, velocity + accent)

    for bar, (kicks, ghosts, extras, opened) in enumerate(KIT):
        for step in kicks:
            note("Drums", bar, step, 36, 0.6, 109 if step == 0 else 96)
        for step in (4, 12):
            note("Drums", bar, step, 38, 0.6, 102 if step == 4 else 106)
        for step in ghosts:
            note("Drums", bar, step, 38, 0.5, 47 if step != 15 else 57)
        if bar in (1, 5, 6):
            note("Drums", bar, 12, 39, 0.6, 72)
        for step in range(16):
            if bar in (3, 7) and step > 12:
                break
            if step % 2 and step not in extras:
                continue
            hat = 46 if step == opened else 42
            note("Drums", bar, step, hat, 0.5, (77, 60, 83, 64)[step % 4])
    note("Drums", 7, 14, 37, 0.5, 79)

    for bar, (root, chord, stabs) in enumerate(HARMONY):
        for attack in stabs:
            stab(bar, chord, *attack)
        note("Bass", bar, 0, root, 5.5, 107)
        if bar in (3, 7):
            continue  # Leave the end of each phrase to the kit.
        note("Bass", bar, 6, root + 12, 1.25, 82)
        if bar == 6:
            # Turn from the half-diminished chord to A7(b9,#5).
            note("Bass", bar, 8, 33, 5, 102)
            stab(bar, (55, 61, 65, 70), 8, 4, 75)
        else:
            note("Bass", bar, 9 if bar % 2 == 0 else 10, root, 3, 99)
        note("Bass", bar, 14, HARMONY[bar + 1][0] - 1, 1.5, 87)

    for bar, step, pitch, length in MOTIF:
        note("Echo", bar, step, pitch, length, 75 + length * 4)
    return parts


def build(daw):
    daw("project", "new", "Kalka", "--tempo", BPM, "--meter", "4/4")
    parts = score()
    moves = ["marker add Call --at 0", "marker add Fill --at 12",
             "marker add Reply --at 16", "marker add Rim --at 28"]

    def patch(device, params):
        moves.extend(f"fx set {device} {key} {value}" for key, value in params.items())

    def lane(name, synth, gain, pan, **params):
        track = daw("track", "add", name, "--instrument", f"builtin:{synth}")
        patch(track["device"], params)
        target = track["track"]
        moves.extend([f"mix gain {target} {gain}dB", f"mix pan {target} {pan}"])
        notes = sorted(parts[name], key=lambda n: (n[1], n[0]))
        args = [arg for n in notes for arg in ("--note", ",".join(map(str, n)))]
        clip = daw("midi", "clip", "add", target, "--name", name, "--length", BEATS, *args)
        return target, clip["clip"]

    def insert(target, effect, **params):
        patch(daw("fx", "add", target, f"builtin:{effect}")["device"], params)

    kit, drum_clip = lane("Drums", "drum_machine", -4, 0,
                          kick_tune=-1, kick_decay=335, kick_punch=75, snare_tune=2,
                          snare_decay=195, snare_snappy=48, snare_level=0, clap_level=-9,
                          hat_decay=83, open_hat_decay=295, hat_level=-4.5, tone=43)
    bass, _ = lane("Bass", "poly_synth", -5.25, 0, osc1_wave=3, osc2_wave=2, osc_mix=24,
                   osc2_semitones=12, osc2_cents=0, amp_attack=7, amp_decay=340,
                   amp_sustain=66, amp_release=75, filter_cutoff=400,
                   filter_env_amount=19, filter_decay=145, filter_sustain=5)
    keys, _ = lane("Keys", "electric_piano", -2, -0.41, brightness=41, bell=33,
                   decay=2900, release=270, tremolo_depth=39, tremolo_rate=BPM / 30)
    echo, _ = lane("Echo", "poly_synth", -0.5, 0.49, osc1_wave=0, osc2_wave=1,
                   osc2_semitones=12, osc2_cents=-5, osc_mix=28, noise=2, glide=27,
                   amp_attack=13, amp_decay=310, amp_sustain=35, amp_release=165,
                   filter_cutoff=1800, filter_env_amount=16, filter_decay=105)

    insert(kit, "saturator", drive=5, mix=45)
    insert(bass, "saturator", mode=1, drive=8, mix=45)
    insert(keys, "chorus", rate=0.28, depth=33, mix=37)
    insert(keys, "eq", hp_slope=3, hp_freq=193, peak1_freq=2450, peak1_gain=1.5)
    insert(echo, "delay", sync=7, feedback=20, high_cut=2900, ping_pong=1, mix=20)
    room = daw("track", "add", "Room", "--type", "bus")["track"]
    insert(room, "reverb", size=31, decay=0.85, pre_delay=18, low_cut=290, mix=100)
    for target, send in ((kit, -12), (keys, -2), (echo, 0)):
        moves.append(f"mix send {target} {room} {send}dB")
    insert("master", "limiter", input_gain=8.5, ceiling=-1.5, release=95)
    daw("apply", "--atomic", *(arg for op in moves for arg in ("--op", op)))
    daw("project", "validate", "--strict")
    return drum_clip


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bin", type=Path, default=DEFAULT_BINARY, help="path to agent-daw")
    parser.add_argument("--out", type=Path, required=True, help="new or empty folder")
    parser.add_argument("--project-only", action="store_true", help="skip humanize compare")
    args = parser.parse_args()
    binary = args.bin.resolve()
    if not binary.is_file():
        parser.error(f"Cannot find {binary}. Build agent-daw or pass --bin.")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error(f"Choose an empty output folder. {out} contains files.")

    with tempfile.TemporaryDirectory(prefix="kalka-") as home:
        def daw(*command):
            result = subprocess.run([binary, "--home", home, "--json", *map(str, command)],
                                    cwd=out, capture_output=True, text=True, timeout=600)
            if result.returncode:
                raise RuntimeError(result.stdout or result.stderr)
            return json.loads(result.stdout)["data"]

        clip = build(daw)
        project = out / "Kalka.cdz"
        daw("project", "save", project)
        print(f"{project}  •  {BPM} BPM  •  Drums {clip}", flush=True)
        if not args.project_only:
            # Keep the seed fixed to isolate differences between profiles.
            result = daw("humanize", "compare", clip, "--out", "compare", "--limit", 1024,
                         "--start", 0, "--end", BEATS, "--profile", "boom_bap", "--seed", 7,
                         "--b-profile", "tight", "--b-seed", 7)
            # The apply requests are valid only in this temporary session.
            for variant in ("a", "b"):
                result[variant].pop("apply", None)
                print(variant.upper(), result[variant]["text"])
            (out / "comparison.json").write_text(json.dumps(result, indent=2) + "\n",
                                                  encoding="utf-8")
            print(f"{out / 'compare'}  •  original.wav  •  a.wav (Boom Bap)  •  b.wav (Tight)")


if __name__ == "__main__":
    main()
