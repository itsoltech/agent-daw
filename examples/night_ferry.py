#!/usr/bin/env python3
"""Night Ferry, an original instrumental built through the agent-daw CLI.

    cargo build
    python3 examples/night_ferry.py --short
    python3 examples/night_ferry.py --out .local/ferry

The only audio input is a drum performance synthesized here. All pitched parts
remain editable MIDI in the saved project. Keep the drum WAV with the project.
"""

import argparse
import json
import os
import random
import subprocess
import sys
import tempfile
import wave
from array import array
from math import exp, sin, tanh, tau
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/debug/agent-daw"
RATE = 48_000
BPM = 100
BEAT = RATE * 60 // BPM

# F# minor. Bass plus four upper voices, low to high. The piano also
# supplies the missing root during the opening and the half-time break.
CHORDS = {
    "F#m9": (30, 52, 57, 61, 68),
    "E69": (28, 56, 59, 61, 66),
    "Dmaj9": (38, 54, 57, 61, 64),
    "C#7b9": (37, 53, 56, 59, 62),
    "Bm9": (35, 54, 57, 61, 62),
    "C#m7": (37, 52, 56, 59, 64),
    "Amaj9/C#": (37, 52, 57, 59, 68),
    "E9sus": (28, 50, 57, 59, 66),
}
CHORUS = "Dmaj9 E69 F#m9 Amaj9/C# Bm9 Dmaj9 E9sus C#7b9".split()
FORM = [
    ("Intro", "F#m9 E69 Dmaj9 C#7b9".split()),
    ("Verse", "F#m9 E69 Dmaj9 C#7b9 F#m9 E69 Bm9 C#7b9".split()),
    ("Chorus", CHORUS),
    ("Break", "Bm9 C#m7 Dmaj9 E9sus".split()),
    ("Reprise", CHORUS),
    ("Coda", ["F#m9", "F#m9"]),
]

# Each triple is a sixteenth, MIDI pitch and duration in sixteenths.
HOOK = [
    [(0, 78, 4), (5, 76, 1), (6, 73, 4), (12, 69, 2), (14, 73, 2)],
    [(0, 71, 5), (7, 68, 1), (8, 71, 2), (11, 73, 2), (14, 76, 2)],
    [(0, 78, 6), (7, 80, 1), (8, 81, 3), (12, 80, 2), (14, 76, 2)],
    [(0, 73, 8), (10, 71, 2), (12, 69, 3)],
    [(2, 78, 4), (7, 76, 1), (8, 74, 3), (12, 73, 2), (14, 71, 2)],
    [(0, 69, 5), (6, 71, 2), (9, 73, 1), (10, 76, 4)],
    [(0, 78, 4), (5, 76, 1), (6, 71, 4), (12, 69, 2), (14, 71, 2)],
    [(0, 68, 5), (6, 65, 2), (8, 68, 3), (12, 73, 2), (14, 77, 2)],
]


def beat(step):
    """Lay the odd sixteenths back 18 ms, keeping the eighths straight."""
    return step / 4 + (step % 2) * 0.03


def score(section, changes, next_chord):
    """One editable clip per playing instrument per section."""
    parts = {name: [] for name in ("Keys", "Bass", "Haze", "Glass", "Beacon")}
    loud = section in ("Chorus", "Reprise")
    sparse = section in ("Intro", "Break", "Coda")
    for bar, chord in enumerate(changes):
        root, *voices = CHORDS[chord]
        following = CHORDS[(changes + [next_chord])[bar + 1]][0]

        def note(part, step, pitch, length, velocity, lag=0):
            start = bar * 4 + beat(step) + lag
            parts[part].append((pitch, round(start, 3), round(length / 4, 3), velocity))

        # A soft rolled attack, then a short answer after the backbeat.
        if section == "Coda" and bar:
            for i, pitch in enumerate(voices[:3] + [66]):
                note("Keys", i, pitch + 12, 9 - i, 57 - 3 * i)
            stabs = []
        elif sparse:
            note("Keys", 0, root + 12, 12, 73)
            stabs = [(0, 13, 70)]
        elif bar % 2:
            stabs = [(0, 4, 81), (6, 6, 73), (14, 1, 62)]
        else:
            stabs = [(0, 6, 85), (7, 2, 64), (10, 4, 75)]
        for step, length, vel in stabs:
            for i, pitch in enumerate(voices):
                note("Keys", step, pitch, length, vel + (0, -6, -2, 5)[i], 0.009 * i)

        if not sparse:
            note("Bass", 0, root, 5 if loud else 6, 111)
            note("Bass", 6, root + 12, 1.5, 88)
            note("Bass", 8 if loud else 9, root, 3, 104)
            if bar % 2:
                note("Bass", 12, root + 7, 1.4, 89)
                note("Bass", 14, following - 1, 1.6, 79)
            else:
                note("Bass", 13, root + 7, 2, 91)
        elif section == "Coda" and bar == 0:
            note("Bass", 0, root, 12, 99)

        if (loud or sparse or bar >= 4) and not (section == "Coda" and bar):
            for pitch in voices[1:]:
                note("Haze", 0, pitch, 15, 73 if loud else 61)

        if section != "Coda":
            steps = (2, 5, 10, 14) if loud else (3, 6, 11, 14)
            for i, step in enumerate(steps):
                if section == "Verse" and bar < 4 and i < 2:
                    continue
                pitch = voices[(2, 0, 3, 1)[i]] + 12
                note("Glass", step, pitch, 1.5, (81, 59, 72, 65)[i])

        line = []
        if loud:
            line = HOOK[bar]
            if section == "Reprise" and bar == 3:
                line = [(0, 76, 3), (4, 80, 2), (6, 83, 4), (12, 81, 3)]
        elif section == "Verse" and bar % 2:
            line = HOOK[1 if bar % 4 == 1 else 7][1:]
        elif section == "Intro" and bar == 3:
            line = HOOK[7][-2:]
        elif section == "Coda" and bar == 0:
            line = [(0, 78, 5), (6, 73, 3), (10, 69, 2), (12, 66, 3)]
        for step, pitch, duration in line:
            note("Beacon", step, pitch, duration - 0.25, 99 if duration > 2 else 83)
    return parts


def drum_kit():
    """Make single hits with short envelopes, swept resonances and filtered noise."""
    rng = random.Random(173)
    kit = {k: array("f") for k in ("kick", "snare", "rim", "hat", "open", "wash")}
    low = prev = 0.0
    for i in range(BEAT * 2):
        t = i / RATE
        noise = rng.uniform(-1, 1)
        low += 0.31 * (noise - low)
        high = 0.5 * (noise - prev)
        prev = noise
        if t < 0.52:
            sweep = tau * (49 * t + 3.8 * (1 - exp(-t * 44)))
            thump = sin(sweep) * exp(-t * 11) + 0.21 * noise * exp(-t * 420)
            kit["kick"].append(tanh(1.7 * thump))

            body = sin(tau * (192 * t + 0.55 * (1 - exp(-t * 82)))) * exp(-t * 26)
            clap = sum(exp(-80 * (t - s)) for s in (0, 0.009, 0.019) if t >= s)
            kit["snare"].append(0.48 * body + low * (clap + 1.25 * exp(-t * 16)))
        if t < 0.13:
            rim = sin(tau * 521 * t) + 0.61 * sin(tau * 1432 * t)
            kit["rim"].append((rim + 0.6 * noise) * exp(-t * 67))
            kit["hat"].append(high * exp(-t * 78))
        if t < 0.32:
            kit["open"].append((high + 0.2 * low) * exp(-t * 20))
        kit["wash"].append((high + low) * (1 - exp(-85 * t)) * exp(-t * 5))
    return kit


def drums(path, form):
    kit = drum_kit()
    rng = random.Random(91)
    mix = array("f", [0]) * (8 * BEAT * sum(len(changes) for _, changes in form))
    bar = 0

    def hit(voice, step, level, pan=0, lag=0):
        offset = 2 * round((bar * 4 + beat(step) + lag) * BEAT)
        left, right = level * (1 - pan), level * (1 + pan)
        for i, value in enumerate(kit[voice], offset // 2):
            if 2 * i >= len(mix):
                break
            mix[2 * i] += left * value
            mix[2 * i + 1] += right * value

    for section, changes in form:
        for n in range(len(changes)):
            loud = section in ("Chorus", "Reprise")
            if loud or section == "Verse":
                kicks = (0, 6, 8, 13) if loud else (0, 6, 9)
                for step in kicks:
                    hit("kick", step, 0.91 if step in (0, 8) else 0.77)
                for step in (4, 12):
                    hit("snare", step, 0.65, lag=0.014)
                    hit("rim", step, 0.19, -0.2, 0.024)
                if n % 2:
                    hit("snare", 7, 0.17, 0.23)
                for step in range(16):
                    if step % 2 and not loud and step != 15:
                        continue
                    level = (0.18, 0.08, 0.28, 0.09)[step % 4] * rng.uniform(0.8, 1.06)
                    hit("open" if step == 14 else "hat", step, level, 0.28 if step % 2 else -0.18)
                if n == 0:
                    hit("wash", 0, 0.17, 0.32)
            elif section == "Coda":
                if n == 0:
                    hit("kick", 0, 0.8)
                    hit("wash", 0, 0.19, -0.3)
            elif n > 0 or section == "Break":
                hit("rim", 8, 0.31, 0.24)
                for step in (2, 6, 10, 14):
                    hit("hat", step, 0.16, -0.3)
            if n == len(changes) - 1 and section != "Coda":
                for step in (13, 14, 15):
                    hit("snare", step, 0.13 * (step - 12), 0.25 * (step - 14))
                hit("wash", 14, 0.18, -0.26)
            bar += 1

    # Taper the last fill if the excerpt ends before the kit rings out.
    for i in range(720):
        mix[-2 * i - 2] *= i / 720
        mix[-2 * i - 1] *= i / 720
    pcm = array("h", (round(32_767 * tanh(value)) for value in mix))
    if sys.byteorder == "big":
        pcm.byteswap()
    with wave.open(str(path), "wb") as wav:
        wav.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
        wav.writeframes(pcm)


# The bass has an octave of square wave for small speakers. Above it, the
# lead glides between pitches and the short glass notes answer from the right.
INSTRUMENTS = {
    "Keys": ("electric_piano", dict(
        brightness=37, bell=23, decay=4150, release=370, tremolo_depth=27, tremolo_rate=3.33,
    )),
    "Bass": ("poly_synth", dict(
        osc1_wave=3, osc2_wave=2, osc2_semitones=12, osc2_cents=0, osc_mix=21,
        amp_attack=5, amp_decay=320, amp_sustain=75, amp_release=64,
        filter_cutoff=390, filter_env_amount=18, filter_decay=145, filter_sustain=9,
    )),
    "Haze": ("poly_synth", dict(
        osc1_wave=1, osc2_wave=3, osc2_cents=8, unison=2, unison_detune=12,
        amp_attack=460, amp_decay=930, amp_sustain=72, amp_release=790,
        filter_cutoff=1050, filter_attack=700, filter_env_amount=8,
    )),
    "Glass": ("poly_synth", dict(
        osc1_wave=0, osc2_wave=3, osc2_semitones=19, osc2_cents=2, osc_mix=25,
        amp_attack=2, amp_decay=390, amp_sustain=6, amp_release=215,
        filter_cutoff=1800, filter_env_amount=17, filter_decay=80, filter_sustain=0,
    )),
    "Beacon": ("poly_synth", dict(
        osc1_wave=3, osc2_wave=1, osc2_cents=6, osc_mix=33, noise=2, glide=32,
        amp_attack=16, amp_decay=470, amp_sustain=56, amp_release=170,
        filter_cutoff=1370, filter_env_amount=11, filter_decay=210, filter_sustain=15,
    )),
}

# Fader (dB), balance, post-fader send to the room (dB).
MIX = {
    "Drums": (-9, 0, -18),
    "Keys": (-4, -0.27, -9),
    "Bass": (-2, 0, None),
    "Haze": (-11, 0.18, -11),
    "Glass": (-1, 0.52, -6),
    "Beacon": (0.5, -0.05, -6),
}
INSERTS = [
    ("Keys", "chorus", dict(rate=0.36, depth=31, mix=24)),
    ("Bass", "saturator", dict(drive=4, mix=31, output=-1)),
    ("Beacon", "delay", dict(sync=7, ping_pong=1, feedback=24, high_cut=3400, mix=19)),
    ("Room", "reverb", dict(mix=100, size=68, decay=2.35, pre_delay=25, low_cut=275)),
    ("master", "eq", dict(hp_slope=1, hp_freq=24, peak1_freq=310, peak1_gain=-0.65,
                          high_shelf_gain=0.7)),
    ("master", "compressor", dict(threshold=-17, ratio=1.65, attack=26, release=160,
                                  key_hp=85, makeup=0.6)),
    ("master", "limiter", dict(input_gain=4.4, ceiling=-1.5, oversample=1, release=105)),
]


class Session:
    """Run every command in a dedicated project history, including reads."""

    def __init__(self, binary, home):
        self.binary = binary
        self.env = dict(os.environ, AGENT_DAW_HOME=str(home))

    def __call__(self, *args):
        cmd = [self.binary, "--json", *map(str, args)]
        result = subprocess.run(cmd, env=self.env, capture_output=True, text=True, timeout=600)
        if result.returncode:
            raise RuntimeError(f"{cmd[:6]} failed ({result.returncode})\n"
                               f"{result.stdout}\n{result.stderr}")
        reply = json.loads(result.stdout)
        if not reply["ok"]:
            raise RuntimeError(reply)
        return reply["data"]

    def apply(self, operations):
        self("apply", "--atomic", *(arg for op in operations for arg in ("--op", op)))

    def patch(self, device, params):
        self.apply(f"fx set {device} {key} {value}" for key, value in params.items())


def arrange(daw, tracks, form):
    start = 0
    chorus_ids = {}
    for i, (section, changes) in enumerate(form):
        daw("marker", "add", section, "--at", start)
        following = form[i + 1][1][0] if i + 1 < len(form) else "F#m9"
        parts = score(section, changes, following)
        for name, notes in parts.items():
            if not notes:
                continue
            # Linked backing parts share edits. Lead and bass have new endings.
            if section == "Reprise" and name in ("Keys", "Haze", "Glass"):
                daw("clip", "duplicate", chorus_ids[name], "--at", start, "--linked")
                continue
            clip = daw("midi", "clip", "add", tracks[name], "--name", section,
                       "--start", start, "--length", 4 * len(changes))["clip"]
            values = [",".join(map(str, note)) for note in notes]
            daw("midi", "notes", "add", clip, *(a for v in values for a in ("--note", v)))
            if name == "Glass":
                daw("midi", "quantize", clip, "--grid", "1/16", "--strength", 0.4)
            if section == "Chorus":
                chorus_ids[name] = clip
        start += 4 * len(changes)

    # Bring the pad forward through the break, then fade out under the last chord.
    points = [(0, -18), (3, -11), (7.5, -12), (8, -20)] if len(form) == 1 else [
        (0, -24), (12, -9), (16, -16), (47, -13), (49, -10), (78, -12),
        (84, -7), (95, -14), (99, -10), (128, -9), (134, -36),
    ]
    daw("automation", "set", tracks["Haze"], "volume", "--unit", "dB",
        *(a for at, level in points for a in ("--point", f"{at},{level}")))


def build(daw, out, form):
    daw("project", "new", "Night Ferry", "--tempo", BPM, "--meter", "4/4")
    audio = out / "Drums.wav"
    drums(audio, form)
    tracks = {"master": "master", "Drums": daw("audio", "import", audio, "--at", 0)["track"]}
    for name, (instrument, params) in INSTRUMENTS.items():
        track = daw("track", "add", name, "--instrument", f"builtin:{instrument}")
        tracks[name] = track["track"]
        daw.patch(track["device"], params)
        if name == "Beacon":
            # A brighter answering phrase and a softer last note.
            curve = [(0, 980), (4, 1780), (8, 1180)] if len(form) == 1 else [
                (0, 870), (47, 1050), (53, 1470), (78, 1770), (96, 1230),
                (110, 2280), (124, 1660), (132, 750),
            ]
            daw("automation", "set", track["device"], "filter_cutoff",
                *(a for at, hz in curve for a in ("--point", f"{at},{hz}")))
    tracks["Room"] = daw("track", "add", "Room", "--type", "bus")["track"]
    for name, effect, params in INSERTS:
        fx = daw("fx", "add", tracks[name], f"builtin:{effect}")
        daw.patch(fx["device"], params)
    moves = []
    for name, (gain, pan, send) in MIX.items():
        target = tracks[name]
        moves.append(f"mix gain {target} {gain}dB")
        if pan:
            moves.append(f"mix pan {target} {pan}")
        if send is not None:
            moves.append(f"mix send {target} {tracks['Room']} {send}dB")
    daw.apply(moves)
    arrange(daw, tracks, form)
    return tracks


def finish(daw, out, tracks, form, short):
    before = daw("analyze", "mix", "--cache")
    bass = daw("analyze", "track", tracks["Bass"], "--from", before["id"])
    plan = daw("mix", "suggest", "--from", before["id"], "--target-lufs", -14,
               "--true-peak", -1.2)
    applied = daw("mix", "apply", plan["id"], "--atomic")
    comparison = daw("analyze", "compare", "--before", before["id"], "--after", "current")
    print(comparison["text"], flush=True)
    validation = daw("project", "validate", "--strict")
    daw("project", "save", out / "Night Ferry.cdz")

    # One extra bar for the delay and reverb. The Room return has its own stem.
    end = 4 * (sum(len(changes) for _, changes in form) + 1)
    encoding = ["--bit-depth", 16, "--dither", "none"] if short else ["--bit-depth", 24]
    options = ["--strict", "--sample-rate", RATE, "--end", end, *encoding]
    master = daw("render", out / "Night Ferry.wav", "--title", "Night Ferry", *options)
    stems = daw("export", "stems", out / "stems", "--format", "wav", "--stems", "buses", *options)
    report = dict(before=before, bass=bass, plan=plan, applied=applied, comparison=comparison,
                  validation=validation, master=master, stems=stems)
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(master["text"])
    print(stems["text"])


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bin", type=Path, default=BINARY, help="path to agent-daw")
    parser.add_argument("--out", type=Path, help="new or empty folder (default under .local/)")
    parser.add_argument("--short", action="store_true", help="two chorus bars at 16 bit for testing")
    args = parser.parse_args()
    if not args.bin.is_file():
        parser.error(f"Cannot find {args.bin}. Run cargo build or pass --bin.")
    if args.out:
        out = args.out.resolve()
        out.mkdir(parents=True, exist_ok=True)
        if any(out.iterdir()):
            parser.error(f"Choose an empty output folder. {out} contains files.")
    else:
        folder = ROOT / ".local"
        folder.mkdir(exist_ok=True)
        out = Path(tempfile.mkdtemp(dir=folder, prefix="night-ferry-"))
    print(f"Building Night Ferry in {out}", flush=True)
    daw = Session(args.bin.resolve(), out / ".session")
    form = [("Chorus", CHORUS[:2])] if args.short else FORM
    tracks = build(daw, out, form)
    print(daw("snapshot", "--compact")["text"], flush=True)
    finish(daw, out, tracks, form, args.short)


if __name__ == "__main__":
    main()
