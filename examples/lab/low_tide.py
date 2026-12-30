#!/usr/bin/env python3
"""Low Tide Radio • dub w d-moll, 84 BPM.

Syntezowane tutaj bębny, szum fal i dęty głos z oddechem grają z basem,
pianem elektrycznym i organami MIDI. Automatyka wpuszcza końcówki fraz
i pojedyncze uderzenia werbla na taśmę Dusk Audio Tape Echo 2 (CLAP).
"""

from array import array
from math import exp, pi, sin, tanh, tau
from random import Random
import sys
import wave

from daw_mcp import ROOT, produce


BPM = 84
RATE = 48_000
BEAT = RATE * 60 / BPM
FORM = [
    ("Tuning", "Dm A7"),
    ("Low tide", "Dm G C A7 Dm G Bb A7"),
    ("Offshore", "Bb C6 Am Dm"),
    ("Dub cut", "Bb G Em7b5 A7"),
    ("High tide", "Dm G C A7 Dm G Bb A7"),
    ("Sign off", "Dm Dm"),
]
END = 4 * sum(len(changes.split()) for _, changes in FORM)
# Root for the bass, then the upper structure played on the offbeats.
CHORDS = {
    "Dm": (38, 53, 57, 60, 64),    # Dm9
    "G": (31, 53, 59, 62, 64),     # G13
    "C": (36, 52, 55, 59, 62),     # Cmaj9
    "A7": (33, 55, 58, 61, 64),    # A7b9
    "Bb": (34, 53, 57, 60, 62),    # Bbmaj9
    "C6": (36, 52, 57, 60, 62),
    "Am": (33, 52, 55, 60, 64),
    "Em7b5": (40, 52, 55, 58, 62),
}


def swing(step):
    return step / 4 + (0, .051, .009, .062)[step % 4]


def frame(bar, step=0):
    return round((4 * bar + swing(step)) * BEAT)


def buffer(channels=1):
    return array("f", [0]) * (channels * frame(END // 4))


def write_audio(path, samples, channels=1):
    scale = 29_000 / max(map(abs, samples))
    pcm = array("h", (round(x * scale) for x in samples))
    if sys.byteorder == "big":
        pcm.byteswap()
    with wave.open(str(path), "wb") as file:
        file.setparams((channels, 2, RATE, 0, "NONE", "not compressed"))
        file.writeframes(pcm)


def kit(seed):
    """Three slightly different stick positions, chosen afresh for each hit."""
    rng = Random(seed)
    hits = {k: array("f") for k in ("kick", "rim", "snare", "hat", "foot", "sand", "conga")}
    low = mid = prev = 0.
    tune = rng.uniform(.97, 1.04)
    for i in range(RATE // 2):
        t = i / RATE
        noise = rng.uniform(-1, 1)
        low += .105 * (noise - low)
        mid += .44 * (noise - mid)
        band = mid - low
        hiss = .5 * (noise - prev)
        prev = noise
        kick = sin(tau * (55 * t + 2.4 * (1 - exp(-t * 54)) + .3 * (1 - exp(-t * 510))))
        hits["kick"].append(tanh(1.65 * kick * exp(-t * 10) + 1.6 * band * exp(-t * 290)))
        ring = tau * tune * t
        tone = sin(188 * ring + 1.8 * (1 - exp(-t * 105))) + .35 * sin(341 * ring)
        wires = sum(exp(-(t - at) * 90) for at in (0, .008, .016, .027) if t >= at)
        hits["snare"].append(tanh(.76 * tone * exp(-t * 23)
                                  + band * (1.3 * wires + exp(-t * 14))))
        skin = sin(379 * ring + 4 * (1 - exp(-t * 50))) + .6 * sin(656 * ring)
        hits["conga"].append((skin * .53 + band * exp(-t * 63)) * exp(-t * 18))
        if t < .32:
            stick = sin(714 * ring) + .5 * sin(1178 * ring) + .42 * sin(1846 * ring)
            hits["rim"].append((.54 * stick + 1.1 * band) * exp(-t * 51))
            metal = hiss + .16 * sin(6327 * ring + 5.2 * sin(1814 * ring))
            hits["hat"].append(metal * exp(-t * 61))
            hits["foot"].append(metal * exp(-t * 19))
            hits["sand"].append((.8 * hiss + band) * min(1., t * 43) * exp(-t * 31))
    return hits


def breakers(tops):
    """Band-limited surf swells across the stereo field at section changes."""
    rng = Random(197)
    for bar, beats, level in [(0, 7, .33), (9, 4, .18), (14, 8, .26), (17, 4, .24),
                              (26, 7, .26)]:
        width, start = round(beats * BEAT), frame(bar)
        for side in range(2):
            low = high = 0.
            for i in range(width):
                position = i / width
                swell = sin(position * pi) ** 2
                flow = .027 + .085 * swell * (position if side else 1 - position)
                high += flow * (rng.uniform(-1, 1) - high)
                low += .015 * (high - low)
                tops[2 * (start + i) + side] += level * swell * (high - low)


def rhythm(out):
    kits = [kit(seed) for seed in range(3)]
    rng = Random(2301)
    kick, snare, tops = buffer(), buffer(), buffer(2)

    def hit(voice, step, strength, pan=0, lag=0):
        at = frame(bar, step) + round(RATE * (lag + rng.uniform(-.004, .004)))
        sound = rng.choice(kits)[voice]
        if voice in ("kick", "snare", "rim"):
            dest = kick if voice == "kick" else snare
            for i, x in enumerate(sound, at):
                dest[i] += x * strength
        else:
            for i, x in enumerate(sound, at):
                tops[i * 2] += x * strength * (1 - pan)
                tops[i * 2 + 1] += x * strength * (1 + pan)

    for bar in range(27):
        bridge = 10 <= bar <= 13
        fill = bar in (1, 9, 13, 17, 25)
        if bar == 26:
            hit("kick", 0, .96)
            hit("foot", 0, .6, -.15)
            break
        if bar in (0, 14, 17):
            hit("rim", 8, .83, lag=.018)
            hit("conga", 10, .45, .48)
        else:
            # One drop in the middle eight. A broken backbeat frames it.
            kicks = (6, 8, 15) if bridge else ((0, 7, 10) if bar % 2 else (0, 6, 8, 15))
            for step in kicks:
                if bar == 1 or (fill and step > 8):
                    continue
                hit("kick", step, {0: 1, 8: .95, 15: .62}.get(step, .84))
            for step in ((8,) if bridge or bar == 1 else (4, 12)):
                hit("rim", step, .8 if bridge else .47, lag=.016)
                hit("snare", step, .43 if bridge else .92, lag=.021)
            if bar % 2 == 0:
                hit("snare", 11, .16, lag=.007)
        if fill:
            for step, level in [(12, .36), (14, .6), (15, .84)]:
                hit("conga", step, level, .17 * (step - 14))
            hit("snare", 14, .44, lag=.02)
        elif bar % 2 == 1:
            hit("conga", 3, .44, .45)
            hit("rim", 9, .22)
        for step in range(16):
            if (bar < 2 or bar in (14, 17)) and step % 4 != 2:
                continue
            if (fill and step > 11) or (bar == 0 and step < 6):
                continue
            if step % 2:
                if bar >= 6:
                    hit("sand", step, rng.uniform(.3, .58), .46, -.012)
            else:
                level = (.54 if step % 4 else .33) * rng.uniform(.82, 1.09)
                hit("foot" if step == 14 or bridge and step == 6 else "hat", step, level, -.29)
    breakers(tops)
    write_audio(out / "Thump.wav", kick)
    write_audio(out / "Rim.wav", snare)
    write_audio(out / "Sand.wav", tops, 2)


# Each line is a bar of (sixteenth, MIDI pitch, length in sixteenths).
# The rising minor third in the pickup is answered by a falling fifth.
CALL = [
    [(0, 74, 4), (6, 69, 1), (7, 72, 1), (8, 74, 3), (11, 77, 2), (14, 76, 2)],
    [(0, 74, 3), (5, 71, 1), (6, 69, 4)],
    [(2, 67, 2), (5, 69, 1), (6, 71, 4), (12, 72, 1), (14, 71, 1)],
    [(0, 69, 5), (10, 64, 2), (13, 69, 1), (14, 73, 2)],
]
ANSWER = [
    CALL[0],
    [(0, 74, 3), (5, 71, 1), (6, 69, 2), (9, 67, 2), (12, 65, 3)],
    [(2, 62, 2), (5, 65, 1), (6, 69, 5), (12, 72, 2)],
    [(0, 70, 2), (3, 69, 1), (4, 64, 2), (6, 61, 4)],
]
BRIDGE = [
    [(0, 74, 6), (7, 76, 1), (8, 77, 5)],
    [(2, 76, 2), (4, 74, 1), (6, 72, 4), (12, 67, 2), (14, 69, 2)],
    [(0, 72, 4), (6, 76, 5), (13, 72, 1), (14, 69, 2)],
    [(0, 65, 2), (2, 69, 1), (4, 64, 2), (6, 62, 6)],
]


def reeds(out):
    """Breath pressure opens a second formant. Long notes bloom into vibrato."""
    rng = Random(623)
    lead = buffer()
    pickup = [(12, 69, 2), (14, 72, 2)]
    score = [[], pickup] + CALL + ANSWER + BRIDGE + [[], [], [], pickup] + CALL + ANSWER
    score[20] = [(2, 67, 2), (5, 69, 1), (6, 71, 3), (10, 74, 2), (12, 76, 3)]
    score[25] = [(0, 70, 2), (3, 69, 1), (4, 64, 3), (10, 69, 1), (12, 73, 3)]
    score.append([(0, 74, 7)])
    for bar, line in enumerate(score):
        for step, pitch, length in line:
            start = frame(bar, step) + round(rng.uniform(.012, .031) * RATE)
            duration = (frame(bar, step + length) - frame(bar, step)) / RATE - .036
            loud = rng.uniform(.86, 1.) if length > 1 else .7
            # At the return, a quiet lower reed joins the longer notes.
            voices = [(pitch, 1., 0.)]
            if bar >= 18 and length > 2:
                voices.append((pitch - 12, .36, .018))
            for note, level, lag in voices:
                freq = 440 * 2 ** ((note - 69) / 12)
                scoop = rng.uniform(.045, .117) if length > 2 else .025
                vib = tau * rng.uniform(4.5, 5.6)
                phase = breath = tone = 0.
                offset = start + round(lag * RATE)
                for i in range(round((duration + .115) * RATE)):
                    t = i / RATE
                    pressure = (1 - exp(-t * 89)) * exp(-max(0., t - duration) * 48)
                    pitch_mod = sin(t * vib) * min(.008, t * .026) - scoop * exp(-t * 47)
                    phase += tau * freq * (1 + pitch_mod) / RATE
                    noise = rng.uniform(-1, 1)
                    breath += .46 * (noise - breath)
                    tone += .064 * (breath - tone)
                    air = (breath - tone) * (.105 + .57 * exp(-t * 47))
                    reed = sin(phase + .36 * pressure * sin(phase))
                    reed += pressure * (.32 * sin(phase * 2) + .23 * sin(phase * 3 + .82)
                                        + .13 * sin(phase * 5 + .18))
                    amplitude = pressure * (.82 + .25 * exp(-t * 8) + .046 * sin(t * vib))
                    lead[offset + i] += level * loud * amplitude * (reed + air)
    write_audio(out / "Reed.wav", lead)


def play(d, tracks):
    rng = Random(1977)
    bar = 0
    for section, progression in FORM:
        start = bar
        d("marker", "add", section, "--at", 4 * bar)
        notes = {name: [] for name in ("Anchor", "Skank", "Bubble")}
        for chord in progression.split():
            if bar == 27:  # Leave the last bar for the returns.
                break
            root, *voices = CHORDS[chord]

            def note(part, step, pitch, length, velocity, lag=.0):
                at = (bar - start) * 4 + swing(step) + lag
                notes[part].extend(("--note", f"{pitch},{at:.3f},{length:.3f},{velocity}"))

            # Bass phrases start late and leave holes for the double kick.
            fifth = root + (6 if chord == "Em7b5" else 7)
            if bar in (0, 14):
                bass = []
            elif bar == 26:
                bass = [(0, root, 1.7, 111)]
            elif chord == "A7":
                bass = [(0, 33, .84, 106), (5, 40, .37, 92), (7, 45, .29, 86),
                        (9, 33, .65, 103), (13, 36, .16, 86), (14, 37, .39, 101)]
                if bar in (1, 17):
                    bass = bass[-2:]
                elif bar == 9:
                    bass = bass[:3] + [(10, 33, .94, 103)]
            elif 10 <= bar <= 13 or bar in (15, 16):
                bass = [(0, root, 1.33, 99), (6, fifth, .33, 86), (8, root, .57, 110),
                        (11, fifth, .22, 87), (12, root + 12, .68, 96)]
            elif bar % 2:
                bass = [(0, root, 1.54, 105), (7, fifth, .24, 85), (9, root + 12, .52, 94),
                        (12, root, .35, 101), (14, root + 5, .37, 95)]
            else:
                bass = [(0, root, .74, 112), (4, root, .23, 88), (6, fifth, .33, 99),
                        (9, root + 12, .75, 96), (14, root, .37, 113)]
                if bar in (6, 22):
                    bass[-2:] = [(9, 41, .32, 91), (11, 40, .19, 83), (12, 38, .68, 105)]
            for step, pitch, length, vel in bass:
                note("Anchor", step, pitch, length, vel, rng.uniform(.017, .033))

            if bar in (0, 14, 26):
                stabs = [(0, 2.7, 78)]
            elif bar in (1, 17):
                stabs = [(2, .3, 83), (6, .18, 77)]
            elif bar % 4 == 1:
                stabs = [(2, .19, 83), (6, .13, 73), (10, .29, 87)]
            elif 10 <= bar <= 13:
                stabs = [(2, .61, 81), (6, .21, 86), (14, .2, 72)]
            else:
                stabs = [(2, .18, 83), (6, .27, 86), (10, .14, 74), (14, .22, 82)]
            for step, length, vel in stabs:
                for j, pitch in enumerate(voices):
                    lag = .006 + (.052 if step == 0 else .009) * j
                    note("Skank", step, pitch, length, vel + rng.randint(-7, 5), lag)
            if bar in (0, 1, 10, 11, 14, 26):
                for pitch in voices[1:]:
                    note("Bubble", 0, pitch - 12, 2.74, 65, .025)
            elif bar in (15, 16, 17):
                for j, step in enumerate((2, 6, 7, 9, 14)):
                    note("Bubble", step, voices[(2, 1, 2, 3, 1)[j]] + 12, .23, 90)
            elif bar >= 4:
                for step in (1, 3, 7, 9, 11, 15):
                    for pitch in voices[:2] if step % 4 == 1 else voices[2:]:
                        note("Bubble", step, pitch, .123, 61 + rng.randrange(13), .009)
            bar += 1
        for part, events in notes.items():
            if events:
                d("midi", "clip", "add", tracks[part], "--name", section, "--start", 4 * start,
                  "--length", 4 * len(progression.split()), *events)


def build(d, out):
    d("project", "new", "Low Tide Radio", "--tempo", BPM)
    d("plugin", "scan", "--path", ROOT / ".local/ab/plugins/tape-echo-2.clap")
    rhythm(out)
    reeds(out)
    tracks = {}
    for part in ("Thump", "Rim", "Sand", "Reed"):
        tracks[part] = d("audio", "import", part + ".wav", "--at", 0)["track"]

    def patch(device, values):
        d.apply([f'fx set {device} "{key}" {value}' for key, value in values.items()])

    def midi(name, slug, **settings):
        lane = d("track", "add", name, "--instrument", "builtin:" + slug)
        tracks[name] = lane["track"]
        patch(lane["device"], settings)
        return lane["device"]

    midi("Anchor", "poly_synth", osc1_wave=0, osc2_wave=2, osc2_semitones=12,
         osc2_cents=0, osc_mix=24, amp_attack=8, amp_decay=450, amp_sustain=71,
         amp_release=69, filter_cutoff=285, filter_env_amount=24, filter_decay=145,
         filter_sustain=4, filter_key_track=25, filter_resonance=6, glide=19)
    midi("Skank", "electric_piano", brightness=64, bell=29, decay=2050,
         release=102, tremolo_depth=21, tremolo_rate=4.2)
    organ = midi("Bubble", "poly_synth", osc1_wave=0, osc2_wave=3, osc2_semitones=19,
                 osc2_cents=2, osc_mix=34, amp_attack=4, amp_decay=220, amp_sustain=66,
                 amp_release=55, filter_cutoff=1740, filter_env_amount=9, filter_decay=95)
    for name in ("Room", "Tape"):
        tracks[name] = d("track", "add", name, "--type", "bus")["track"]

    def insert(part, slug, **settings):
        target = d("fx", "add", tracks[part], "builtin:" + slug)["device"]
        patch(target, settings)
        return target

    insert("Anchor", "saturator", mode=1, drive=8, tone=-14, mix=57)
    insert("Skank", "chorus", rate=.61, depth=42, mix=25)
    keys_eq = insert("Skank", "eq", hp_freq=140, hp_slope=1, lp_freq=7300, lp_slope=1)
    insert("Bubble", "chorus", rate=2.15, depth=26, mix=35)
    insert("Reed", "eq", hp_freq=158, hp_slope=1, peak2_freq=1280, peak2_gain=-1.9,
           peak2_q=.82, high_shelf_freq=4100, high_shelf_gain=1.6)
    insert("Reed", "chorus", rate=.44, depth=23, mix=16)
    insert("Rim", "saturator", drive=4, tone=17, mix=32)
    insert("Room", "reverb", mix=100, size=55, decay=1.88, damping=62, low_cut=280,
           pre_delay=18, duck=2)
    tape = d("fx", "add", tracks["Tape"], "clap:com.duskaudio.tape-echo")["device"]
    patch(tape, {"Mode": 3, "Repeat Rate": .035, "Mix": 1, "Dry Level": 0, "Intensity": .34,
                 "Echo Volume": .72, "Bass": -.47, "Treble": -.23, "Wow & Flutter": .27,
                 "Echo Pan": .68, "Noise": 0})
    insert("Tape", "eq", hp_freq=178, hp_slope=1, lp_freq=5100, lp_slope=1)
    moves = []
    # Gain, pan, room send and tape send, all levels in dB.
    for name, gain, pan, room, echo in [
        ("Thump", -9.5, 0, None, None),
        ("Rim", -8.5, -.05, -9, -27),
        ("Sand", -9.5, 0, -15, None),
        ("Reed", -13.6, -.09, -5, -13),
        ("Anchor", -4.8, 0, None, None),
        ("Skank", -5.3, -.48, -9, -16),
        ("Bubble", -7, .55, -10, -20),
        ("Tape", 0, 0, -12, None),
    ]:
        track = tracks[name]
        moves.extend([f"mix gain {track} {gain}", f"mix pan {track} {pan}"])
        if room is not None:
            moves.append(f"mix send {track} {tracks['Room']} {room}")
        if echo is not None:
            moves.append(f"mix send {track} {tracks['Tape']} {echo}")
    d.apply(moves)
    play(d, tracks)

    def curve(target, param, points):
        d("automation", "set", target, param,
          *(arg for at, level in points for arg in ("--point", f"{at},{level},smooth")))

    def throws(part, floor, boost, windows):
        points = [(0, floor)]
        for start, stop in windows:
            points.extend([(start - .17, floor), (start, boost), (stop, boost), (stop + .16, floor)])
        curve(tracks[part], "send:" + tracks["Tape"], points)

    throws("Rim", -27, -2, [(2, 2.25), (23, 23.3), (39, 39.32), (58, 58.35),
                            (63, 63.32), (70, 70.31), (87, 87.35), (103, 103.34)])
    throws("Skank", -16, -2, [(5.5, 5.86), (19.5, 19.9), (24.5, 24.9), (38.5, 38.9),
                             (57, 57.8), (62.5, 62.86), (69.5, 69.85), (95.5, 95.95)])
    throws("Reed", -13, -2, [(13.5, 14.45), (21, 21.33), (31, 31.7), (37.5, 38.59),
                            (53.5, 55), (77.5, 78.45), (87, 87.42), (101, 101.66),
                            (104, 105.9)])
    curve(keys_eq, "lp_freq", [(0, 1140), (6, 1530), (8, 7300), (39, 6700), (41, 10600),
                               (55, 8200), (57, 1380), (71, 2840), (72, 8700), (107, 3100)])
    curve(organ, "filter_cutoff", [(0, 810), (9, 1530), (36, 1850), (54, 1250),
                                   (60, 3150), (69, 4100), (73, 1960), (107, 1210)])
    curve(tracks["Bubble"], "volume", [(0, -9), (16, -7), (55, -7), (60, -2),
                                       (71.75, -2), (72, -7), (104, -10), (107, -26)])
    curve(tracks["Tape"], "pan", [(0, .34), (23, -.42), (37, .26), (52, -.49),
                                  (60, .51), (65, -.59), (70, .31), (88, -.34), (105, .42)])
    curve(tracks["Tape"], "volume", [(0, 0), (55, 0), (59, 2), (70, 2), (72, 0),
                                     (108, 0), (112, -76)])
    return END


if __name__ == "__main__":
    produce("low_tide", "Low Tide Radio", build)
