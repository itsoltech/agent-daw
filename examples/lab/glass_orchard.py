#!/usr/bin/env python3
"""Glass Orchard — miniatura w 6/8. Dzwonki FM (własny program Dexed CLAP)
grają na tle falujących arpeggiów i syntetycznych smyczków. Wspólny pogłos TAL-Reverb-4
rozszerza się w kulminacji, a w kodzie odsłania pojedyncze uderzenia.
"""

from daw_mcp import ROOT, produce

DEXED = "clap:com.digital-suburban.dexed"
TAL = "clap:ch.toguaudioline.talreverb4"


def bell():
    """DX algorithm 5. Three carrier/modulator pairs, each with a separate decay."""
    patch = {"Algorithm": 4/31, "Feedback": 0, "Transpose": .5, "Osc Key Sync": 1,
             "Lfo Pm Depth": 0, "Lfo Amp Depth": 0}
    for step in range(1, 5):
        patch[f"Pitch Eg Level{step}"] = 50/99
    # Ratio, fine, detune, level, velocity sensitivity, envelope rates and levels.
    pairs = [
        (1, 0, 0, 97, 3, (85, 49, 27, 44), (99, 86, 47, 0)),
        (3, 0, 0, 75, 4, (98, 59, 34, 52), (99, 77, 32, 0)),
        (2, 0, 2, 83, 3, (87, 52, 33, 45), (99, 83, 40, 0)),
        (5, 0, 1, 67, 4, (95, 62, 41, 54), (99, 73, 28, 0)),
        (3, 19, -3, 83, 3, (94, 60, 36, 54), (99, 79, 45, 0)),
        (7, 3, 0, 74, 4, (98, 70, 32, 55), (99, 69, 25, 0)),
    ]
    for op, (ratio, fine, detune, level, velocity, rates, levels) in enumerate(pairs, 1):
        params = {"Mode": 0, "Frequency Coarse": ratio/31, "Frequency Fine": fine/99,
                  "Detune": (7+detune)/14, "Output Level": level/99, "Key Velocity": velocity/7,
                  "L Scale Depth": 0, "R Scale Depth": 0, "Rate Scaling": 1/7}
        for step, (rate, value) in enumerate(zip(rates, levels), 1):
            params[f"Eg Rate{step}"] = rate/99
            params[f"Eg Level{step}"] = value/99
        patch.update({f"OP{op} {name}": val for name, val in params.items()})
    return patch


def configure(d, device, params):
    d.apply([f'fx set {device} "{key}" {value:.8f}' for key, value in params.items()])


# Each row contains the cello bass, four notes of the broken chord and
# a moving upper voice for the string section.
HARMONY = {
    "Dm": (38, 50, 57, 64, 65, 69),
    "Dm/C": (36, 48, 57, 62, 65, 69),
    "Dm/A": (33, 50, 57, 62, 65, 69),
    "Bb": (34, 46, 53, 62, 65, 69),
    "Gm": (43, 50, 55, 58, 65, 70),
    "Gm/Bb": (34, 46, 55, 62, 67, 70),
    "Asus": (33, 45, 52, 62, 64, 67),
    "A7": (33, 45, 52, 61, 64, 67),
    "F": (41, 48, 53, 57, 65, 72),
    "F/A": (33, 48, 53, 60, 65, 69),
    "C/E": (40, 48, 55, 60, 64, 67),
    "C": (36, 48, 55, 60, 64, 72),
    "Eb": (39, 51, 58, 62, 67, 70),
    "Eø": (40, 52, 58, 62, 67, 70),
    "D": (38, 50, 57, 62, 66, 69),
}

# Eighth-note offsets and pitches. Short grace notes lean into the two
# highest points. The returning fifth is harmonised with a different bass.
SECTIONS = [
    ("I · Frost", "Dm Bb Gm Asus", [
        [(2, 74), (4.5, 76)], [(0, 77), (3, 69)], [(2, 70), (3, 69), (4, 67)],
        [(3.5, 64), (5, 69)],
    ]),
    ("II · Branches", "Dm Bb F C/E Gm Dm/A Eø A7", [
        [(0, 74), (2, 81), (3.5, 79), (4, 77)],
        [(1, 76), (2, 74), (4.5, 69)],
        [(0, 72), (2, 77), (3.5, 76), (4, 72)],
        [(0, 67), (3, 72), (5, 76)],
        [(0, 77), (1.85, 79), (2.12, 81), (3, 82), (5, 81)],
        [(0, 77), (3.5, 74), (4, 69)],
        [(0, 70), (1, 74), (3, 79), (4, 77), (5, 76)],
        [(0, 74), (3, 73)],
    ]),
    ("III · Under Glass", "Bb F/A Gm Dm Eb Gm/Bb Asus A7", [
        [(1, 62), (2, 65), (3, 69), (5, 72)],
        [(0, 69), (4, 65)], [(1, 62), (2, 67), (3, 70), (5, 74)],
        [(0, 69), (3, 64), (4, 65), (5, 69)],
        [(0, 70), (2, 75), (4, 74), (5, 70)],
        [(0, 67), (2.5, 70), (3, 74), (5, 77)],
        [(0, 76), (2, 79), (3, 81), (5, 82)],
        [(0, 81), (2, 79), (3, 76), (4, 73), (5, 69)],
    ]),
    ("IV · Blossom", "Dm Dm/C Bb C Gm Dm/A Eø A7", [
        [(0, 74), (2, 81), (3.5, 79), (4, 77)],
        [(1, 76), (2, 74), (4, 77), (5, 81)],
        [(0, 82), (1.8, 84), (2.07, 86), (3.5, 84), (4, 81)],
        [(0, 79), (3, 76), (4, 79), (5, 81)],
        [(0, 82), (2, 81), (3, 79), (4, 77), (5, 74)],
        [(0, 76), (1, 77), (3, 81)],
        [(0, 79), (2.5, 77), (3, 76), (5, 70)],
        [(0, 74), (3.25, 73)],
    ]),
    ("V · First Light", "Bb Gm Asus D", [
        [(0, 74), (2, 81), (3.5, 79), (4, 77)],
        [(1, 76), (2, 74), (4.6, 70)],
        [(0, 69), (2, 64), (3.3, 67)],
        [(0.2, 66), (1.4, 69), (3.3, 74)],
    ]),
]


def score(section, changes, melody):
    """Build one phrase per instrument, with a little space around the barlines."""
    parts = {k: [] for k in ("Crystal", "Tines", "Cello", "Violas", "Harp")}
    intensity = (-9, 0, -4, 5, -8)[section]
    for bar, (chord, line) in enumerate(zip(changes, melody, strict=True)):
        bass, *voices = HARMONY[chord]
        last = bar == len(changes) - 1
        cadence = last and section == 4
        rise = intensity + (bar if section == 2 else 0)

        def play(name, start, pitch, length, velocity):
            beat = round(3 * bar + start / 2, 3)
            parts[name].append(f"{pitch},{beat},{round(length/2, 3)},{velocity}")

        for i, (start, pitch) in enumerate(line):
            gap = line[i+1][0] - start if i + 1 < len(line) else 6 - start
            touch = 90 if start == 0 else 86 if gap >= 1.45 else 72 if gap > .5 else 58
            if cadence:
                touch -= 7 * i
            play("Crystal", start + (.03, .012, .04, .025)[i % 4], pitch,
                 min(4.5, .91 * gap), touch + rise)

        # Let the left hand ring over the second pulse. The bridge opens
        # into wider voicings, leaving room for the low-register melody.
        pattern = (0, 1, 2, 3, 1, 2) if bar % 2 == 0 else (0, 1, 3, 2, 1, 3)
        if section in (0, 4):
            pattern = (0, 1, 3, 2, 1) if bar % 2 == 0 else (0, 1, 2, 4)
        if section == 2 and bar < 4:
            pattern = (0, 1, None, 3, 2)
        if last and section != 2:
            pattern = pattern[:3]
        for i, ix in enumerate(pattern):
            if ix is None:
                continue
            start = (0, 1.03, 2.01, 3.04, 4.02, 4.97)[i]
            if cadence:
                start *= .21
            play("Tines", start, voices[ix], min(5.85 - start, 5.7 if i == 0 or cadence else 2.65),
                 (78, 64, 66, 74, 61, 54)[i] + rise)
        if cadence:
            play("Tines", .72, voices[3], 5, 53)

        if section or bar >= 2:
            moving = section in (1, 2, 3) and bar in (1, 3, 5)
            play("Cello", 0, bass, 3.64 if moving else 5.71, 84 + rise)
            if moving:
                play("Cello", 3.88, bass + 12, 1.89, 73 + rise)

        if section and not cadence:
            for i, ix in enumerate((2, 4)):
                play("Violas", .09 * i, voices[ix], 5.65 - .1 * i, 69 + rise - 4 * i)

        if section in (2, 3) or (section == 1 and bar in (1, 3, 5, 7)):
            # High answering figure, displaced by a sixteenth in the reprise.
            hand = (3, 2, 1) if bar % 2 else (1, 2, 3)
            for i, ix in enumerate(hand):
                start = (3, 4, 5)[i] if section != 3 else (1.5, 3.5, 4.5)[i]
                play("Harp", start + .05, voices[ix] + 12, .83, 73 + rise - 6 * i)
    return parts


def curve(d, target, param, points, unit="plain"):
    d("automation", "set", target, param, "--unit", unit,
      *(x for beat, value in points for x in ("--point", f"{beat},{value},smooth")))


def build(d, out):
    d("project", "new", "Glass Orchard", "--tempo", 84, "--meter", "6/8")
    d("plugin", "scan", "--path", ROOT / ".plugins/lab/dexed/Dexed.clap",
      "--path", ROOT / ".local/ab/plugins/TAL-Reverb-4.clap")
    ensemble = d("track", "add", "Chamber", "--type", "bus")["track"]
    hall = d("track", "add", "Orangery", "--type", "bus")["track"]
    tracks = {}
    devices = {}

    def add(name, instrument, gain, pan, send, params):
        track = d("track", "add", name, "--instrument", instrument, "--output", ensemble)
        t = tracks[name] = track["track"]
        devices[name] = track["device"]
        configure(d, track["device"], params)
        d.apply([f"mix gain {t} {gain}dB", f"mix pan {t} {pan}", f"mix send {t} {hall} {send}dB"])

    add("Crystal", DEXED, 6, .07, -1, bell())
    add("Tines", "builtin:electric_piano", -3, -.37, -5, dict(
        brightness=32, bell=18, decay=2750, release=385, tremolo_depth=9, tremolo_rate=2.8))
    add("Cello", "builtin:poly_synth", -4.6, -.05, -12, dict(
        osc1_wave=1, osc2_wave=3, osc2_cents=4, osc_mix=54,
        amp_attack=140, amp_decay=710, amp_sustain=73, amp_release=355,
        filter_cutoff=680, filter_env_amount=9, filter_attack=220, filter_decay=760))
    add("Violas", "builtin:poly_synth", -8, .32, -3, dict(
        osc1_wave=1, osc2_wave=1, osc2_cents=6, unison=3, unison_detune=12,
        amp_attack=475, amp_decay=980, amp_sustain=75, amp_release=695,
        filter_cutoff=975, filter_env_amount=7, filter_attack=530, filter_decay=1160))
    add("Harp", "builtin:poly_synth", -4, .44, -1, dict(
        osc1_wave=3, osc2_wave=0, osc2_semitones=12, osc_mix=19, osc2_cents=0,
        amp_attack=5, amp_decay=385, amp_sustain=4, amp_release=292,
        filter_cutoff=1420, filter_env_amount=27, filter_decay=98, filter_sustain=0))

    def insert(track, effect, **params):
        configure(d, d("fx", "add", track, effect)["device"], params)

    insert(tracks["Crystal"], "builtin:delay", sync=10, feedback=19, high_cut=3200, mix=13, ping_pong=1)
    insert(tracks["Violas"], "builtin:chorus", rate=.38, depth=36, mix=31)
    insert(tracks["Cello"], "builtin:eq", peak1_freq=265, peak1_gain=-1.9)
    insert(ensemble, "builtin:compressor", threshold=-18, ratio=1.4, attack=25, release=210, key_hp=88)
    insert(hall, "builtin:eq", hp_freq=240, hp_slope=2)
    insert(hall, TAL, Wet=1, Dry=0, Size=.6, Damp=.23)
    curve(d, ensemble, "volume", [(0, 0), (12, 1), (35, 1.4), (37, -.5), (57, 1),
                                  (66, 2.3), (81, 1.8), (86, 0), (96, -2)], "dB")
    curve(d, hall, "volume", [(0, -16), (12, -18), (34, -14), (39, -18), (64, -15),
                              (80, -13), (87, -17), (94, -15), (102, -55)], "dB")
    curve(d, tracks["Violas"], "volume", [(12, -24), (25, -12), (33, -9), (37, -17),
                                          (53, -8), (59, -14), (68, -6), (83, -9), (93, -30)], "dB")
    curve(d, devices["Violas"], "filter_cutoff",
          [(12, 670), (35, 1360), (43, 830), (58, 1430), (68, 2380), (85, 1100), (92, 580)])
    curve(d, tracks["Harp"], "pan", [(0, .45), (34, .66), (51, -.59), (68, .54), (83, .31)])

    start = 0
    for index, (title, harmony, melody) in enumerate(SECTIONS):
        d("marker", "add", title, "--at", start)
        length = len(melody) * 3
        for name, notes in score(index, harmony.split(), melody).items():
            if notes:
                d("midi", "clip", "add", tracks[name], "--name", title, "--start", start,
                  "--length", length, *(x for note in notes for x in ("--note", note)))
        start += length
    return start + 6


if __name__ == "__main__":
    produce("glass_orchard", "Glass Orchard", build)
