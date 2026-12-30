#!/usr/bin/env python3
"""Neon Relay — autorskie electro disco w c-moll, 122 BPM.

Synkopowany bas, cięte akordy i motyw Surge XT (CLAP) ustępują w przerwie
szerokiemu padowi. Po narastającym werblu wraca refren z kontrapunktem.
Skrypt syntezuje dwa ślady perkusji, łączy je przez LSP Compressor Stereo
(VST3) i steruje kompresją basu oraz pada sygnałem stopy. Partie melodyczne
pozostają w MIDI. Wtyczki instaluje tests/plugins/setup.sh.
"""
from array import array
from math import exp, sin, tanh, tau
from random import Random
import sys
import wave

from daw_mcp import ROOT, produce


BPM = 122
SR = 48000
BEAT = SR * 60 / BPM
SURGE = "clap:org.surge-synth-team.surge-xt"
LSP = "vst3:647370206B31732020202020756E7363"

# Bas, górne głosy (zachowane wspólne dźwięki przy zmianach akordów).
VOICES = {
    "Cm9":   (36, 51, 55, 58, 62),
    "Cm7/Bb": (34, 51, 55, 60, 63),
    "Abmaj9":  (32, 51, 55, 58, 60),
    "Bb6":   (34, 53, 55, 58, 62),
    "Fm9":   (29, 51, 55, 56, 60),
    "Eb/G":  (31, 51, 55, 58, 65),
    "Dm7b5": (38, 53, 56, 60, 62),
    "G7":    (31, 53, 55, 59, 62),
    "Cm6":   (36, 51, 55, 57, 60),
}
REFRAIN = "Abmaj9 Bb6 Cm9 Cm7/Bb Abmaj9 Fm9 Dm7b5 G7".split()
FORM = [
    ("Pilot", "Cm9 Cm7/Bb Abmaj9 G7".split()),
    ("Drive", "Cm9 Cm9 Fm9 G7 Cm9 Cm7/Bb Fm9 G7".split()),
    ("Relay", REFRAIN),
    ("Orbit", "Fm9 Eb/G Abmaj9 Bb6".split()),
    ("Lift", "Cm9 Cm7/Bb Abmaj9 G7".split()),
    ("Relay II", REFRAIN),
    ("Brake", ["Cm6"]),
]
BARS = sum(len(changes) for _, changes in FORM)

# Pozycja, nuta, długość w szesnastkach. Odpowiedź w drugim czterotakcie
# odchodzi w górę, a H na końcu prowadzi z powrotem do C.
HOOK = [
    [(0, 75, 2), (3, 75, 2), (6, 79, 3), (10, 77, 1.5), (12, 75, 3)],
    [(1, 74, 3), (6, 70, 5), (12, 72, 2), (14, 74, 2)],
    [(0, 75, 2), (3, 75, 2), (6, 79, 4), (11, 77, 2), (14, 75, 2)],
    [(0, 72, 7), (9, 70, 1), (10, 72, 2), (13, 74, 2)],
    [(0, 75, 2), (3, 75, 2), (6, 79, 3), (10, 82, 2), (13, 84, 3)],
    [(0, 80, 5), (6, 79, 2), (9, 77, 4), (14, 75, 2)],
    [(0, 74, 2), (3, 74, 2), (6, 77, 3), (10, 80, 2), (13, 77, 2)],
    [(0, 79, 5), (6, 74, 2), (9, 71, 4)],
]


def swing(step):
    return step / 4 + 0.024 * (step % 2)


def drums(out):
    """Stopa z opadającą wysokością, warstwowy werbel z klaskaniem, talerze i tomy."""
    rng = Random(4226)
    kit = {k: array("f") for k in ("kick", "clap", "tick", "hat", "air", "hi", "mid", "lo")}
    low = body = old = 0
    for i in range(round(2 * BEAT)):
        t = i / SR
        noise = rng.uniform(-1, 1)
        low += 0.43 * (noise - low)
        body += 0.094 * (low - body)
        fizz = (noise - old) * 0.55
        old = noise
        if t < 0.42:
            phase = tau * (49 * t + 2.7 * (1 - exp(-t * 49)) + 0.68 * (1 - exp(-t * 290)))
            snap = 0.44 * fizz * exp(-420 * t)
            kit["kick"].append(tanh(1.95 * (sin(phase) * exp(-12 * t) + snap)) * exp(-25*t*t))
            pops = sum(exp(-155 * (t - u)) for u in (0, .008, .016, .027) if t >= u)
            skin = sin(tau * (193 * t + .74 * (1 - exp(-84*t)))) * exp(-27*t)
            kit["clap"].append(tanh(0.63 * skin + (low - body) * (pops + .92 * exp(-14*t))))
            for voice, hz in (("hi", 196), ("mid", 147), ("lo", 98)):
                tone = sin(tau * (hz * t + 1.43 * (1 - exp(-60 * t))))
                kit[voice].append((tone + .45 * low * exp(-140*t)) * exp(-15 * t))
        if t < .09:
            kit["tick"].append(fizz * exp(-78 * t))
        if t < .24:
            metal = sin(42857*t) * sin(13570*t) + sin(59773*t) * sin(7870*t)
            kit["hat"].append((fizz + .12 * metal) * exp(-19*t) * min(1, (.24-t)*50))
        kit["air"].append((.51*fizz + low - body) * exp(-4.15*t))
    kit["rush"] = kit["air"][::-1]
    frames = round(BARS * 4 * BEAT)
    kick = array("f", [0]) * frames
    tops = array("f", [0]) * (frames * 2)

    def hit(voice, step, gain, pan=0, lag=0):
        pos = round((bar * 4 + swing(step) + lag) * BEAT)
        if voice == "kick":
            for j, v in enumerate(kit[voice], pos):
                kick[j] += v * gain
        else:
            for j, v in enumerate(kit[voice], pos):
                tops[2*j] += v * gain * (1 - pan)
                tops[2*j+1] += v * gain * (1 + pan)

    for bar in range(BARS):
        chorus = 12 <= bar < 20 or 28 <= bar < 36
        if bar in (0, 4, 12, 20, 28, 36):
            hit("air", 0, .24, .24)
        if bar in (3, 11, 19, 27, 35):
            hit("rush", 8, .23, -.28)
        if bar == 36:
            hit("kick", 0, .9)
            break
        if 20 <= bar < 24:
            if bar in (20, 22):
                hit("kick", 0, .72)
            hit("clap", 8, .26, lag=.022)
            for s in (3, 6, 11, 14):
                hit("tick", s, .12, .32)
            continue
        kicks = (0, 4, 8, 12)
        if bar in (0, 1):
            kicks = (0, 7, 10)
        if bar in (3, 11, 19, 35):
            kicks = (0, 4, 8)
        if bar == 27:
            kicks = (0, 4)
        for s in kicks:
            hit("kick", s, (.91 if s % 8 == 0 else .86) * (.68 if bar < 2 else 1))
        if bar in (7, 15, 31):
            hit("kick", 15, .55)
        for s in (4, 12):
            if bar != 27 and not (s == 12 and bar in (11, 19, 35)):
                hit("clap", s, .62 if bar >= 2 else .32, lag=.013)
                hit("clap", s, .17, -.37, lag=.038)
        if bar == 27:
            for s in range(13):
                hit("clap", s, .14 + s*.029, .21 * sin(s))
            continue
        for s in range(16):
            if s % 4 == 2:
                hit("hat", s, rng.uniform(.26, .32), -.15, lag=-.006)
            elif chorus or s % 4 == 0 or s in (7, 15):
                hit("tick", s, rng.uniform(.06, .13) + .05*(s % 4 == 0), .33, lag=.01)
        if bar in (3, 11, 19, 35):
            for j, (s, v) in enumerate([(10, "hi"), (11, "hi"), (13, "mid"), (14, "lo")]):
                hit(v, s, (.42, .24, .43, .56)[j], -.38 + j*.24)
        elif bar % 2 and bar >= 5:
            hit("clap", 7, .14, .26)
            hit("hi", 15, .23, -.35)
    for name, mix, channels in (("Kick", kick, 1), ("Tops", tops, 2)):
        pcm = array("h", (round(32760 * (tanh(x) if channels == 2 else x)) for x in mix))
        if sys.byteorder == "big":
            pcm.byteswap()
        with wave.open(str(out / f"{name}.wav"), "wb") as file:
            file.setparams((channels, 2, SR, 0, "NONE", ""))
            file.writeframes(pcm.tobytes())


def score(section, changes, next_root):
    parts = {k: [] for k in PATCHES}
    chorus = section.startswith("Relay")
    for bar, chord in enumerate(changes):
        root, *upper = VOICES[chord]
        target = VOICES[changes[bar + 1]][0] if bar+1 < len(changes) else next_root

        def add(track, step, pitch, length, velocity, lag=0):
            start = bar*4 + swing(step) + lag
            duration = min(length/4 - .047, (bar+1)*4 - start - .01)
            parts[track].append(f"{pitch},{start:.3f},{duration:.3f},{velocity}")

        if section == "Brake":
            add("Motor", 0, root, 6, 118)
            add("Pulse", 0, 72, 6, 116)
            for p in upper:
                add("Chrome", 0, p, 5, 95)
                add("Halo", 0, p, 6, 81)
            continue

        # Skoki oktawowe, wyciszone szesnastki i chromatyczne dojścia do prymy.
        fifth = 6 if chord == "Dm7b5" else 7
        groove = [(0, 0, 2, 116), (2, 12, 1, 96), (3, 0, 1, 74), (5, 0, 2, 110),
                  (7, fifth, 1, 85), (8, 12, 2, 105), (10, 0, 2, 115), (13, fifth, 1, 96)]
        if bar % 2:
            groove = [(0, 0, 3, 118), (3, 12, 1, 94), (5, fifth, 1, 88), (6, 0, 3, 112),
                      (10, 12, 1, 102), (11, 0, 1, 76), (12, 0, 2, 108)]
        if section == "Pilot":
            groove = [] if bar < 2 else groove[:6]
        elif section == "Orbit":
            groove = [(0, 0, 9, 92)]
        elif section == "Lift" and bar == 3:
            groove = [(0, 0, 3, 115), (4, 0, 3, 106), (8, 12, 3, 100)]
        else:
            groove.append((14, target-root-1, 1.7, 89))
        for step, interval, length, vel in groove:
            add("Motor", step, root + interval, length, vel)

        if section != "Orbit":
            chops = (2, 6, 11, 14) if bar % 2 == 0 else (2, 5, 10, 13)
            for j, step in enumerate(chops):
                if section == "Lift" and bar == 3 and step > 8:
                    break
                for i, p in enumerate(upper):
                    add("Chrome", step, p, (1.7, 1.1, 1, 1.6)[j], (97, 81, 72, 88)[j], .006*i)
        if section != "Drive" or bar >= 4:
            for p in upper:
                add("Halo", 0, p, 10 if section == "Lift" and bar == 3 else 15.6, 79)

        # W przerwie arpeggio wychodzi na pierwszy plan i potem odpowiada głównej melodii.
        if section in ("Pilot", "Orbit", "Lift", "Relay II") or (section == "Drive" and bar > 3):
            for i, voice in enumerate((0, 2, 3, 1, 2, 0, 1, 3)):
                if section == "Lift" and bar == 3 and i >= 6:
                    break
                if section == "Relay II" and i not in (2, 5, 7):
                    continue
                add("Prism", 2*i, upper[voice] + 12, 1.5, (85, 60, 79, 71)[i%4])
        line = []
        if chorus:
            line = HOOK[bar]
            if section == "Relay II" and bar in (3, 7):
                line = ([(0, 72, 5), (6, 75, 2), (9, 79, 2), (12, 82, 3)] if bar == 3 else
                        [(0, 79, 3), (3, 77, 2), (6, 74, 3), (10, 71, 2), (13, 67, 2)])
        elif section == "Drive" and bar % 2:
            line = {
                1: [(1, 67, 2), (4, 70, 2), (7, 72, 4)],
                3: [(1, 67, 2), (4, 71, 2), (7, 74, 3), (12, 71, 2)],
                5: [(1, 70, 2), (4, 74, 2), (7, 77, 4), (12, 74, 3)],
                7: [(0, 67, 3), (4, 71, 3), (8, 74, 4)],
            }[bar]
        elif section == "Pilot" and bar == 3:
            line = [(10, 67, 1.5), (12, 71, 1.5), (14, 74, 1.5)]
        elif section == "Lift":
            line = [[(0, 67, 2), (3, 67, 2), (6, 72, 4)],
                    [(0, 70, 2), (3, 70, 2), (6, 74, 4)],
                    HOOK[0], [(0, 74, 8), (12, 71, 1), (14, 74, 1)]][bar]
        for s, p, length in line:
            add("Pulse", s, p, length, 113 if s in (0, 6) else 102)
    return parts


# Parametry Surge XT są znormalizowane w CLAP. Stała faza oscylatora
# pozwala powtórzyć brzmienie po zapisaniu stanu i wczytaniu sesji.
PATCHES = {
    "Pulse": {
        "A Osc 1 Retrigger": 1, "A Osc 1 Shape": .687, "A Osc 1 Width 1": .27,
        "A Osc 1 Sub Mix": .12, "A Amp EG Attack": .165, "A Amp EG Sustain": .77,
        "A Amp EG Release": .43, "A Amp EG Decay": .64, "A Filter 1 Type": .026,
        "A Filter 1 Cutoff": .58, "A Filter 1 FEG Mod Amount": .65,
        "A Filter 1 Resonance": .18, "A Filter EG Decay": .43, "A Filter EG Sustain": .23,
    },
    "Motor": dict(osc1_wave=1, osc2_wave=0, osc2_cents=0, osc_mix=43,
                  filter_cutoff=320, filter_env_amount=30, filter_key_track=21,
                  filter_decay=121, filter_resonance=27, filter_sustain=6,
                  amp_attack=3, amp_release=37, amp_decay=191, amp_sustain=81),
    "Chrome": dict(osc1_wave=1, osc2_wave=2, osc2_semitones=12, osc2_cents=-5,
                   osc_mix=23, amp_attack=3, amp_decay=178, amp_sustain=29, amp_release=72,
                   filter_cutoff=1180, filter_env_amount=24, filter_decay=68, filter_sustain=5),
    "Halo": dict(osc1_wave=1, osc2_wave=1, osc2_cents=9, unison=3, unison_detune=10,
                 filter_cutoff=1240, filter_attack=260, filter_env_amount=9, filter_sustain=42,
                 amp_attack=156, amp_decay=1020, amp_sustain=82, amp_release=345),
    "Prism": dict(osc1_wave=0, osc2_wave=4, osc2_table=3, osc2_position=.42, osc_mix=36,
                  osc2_semitones=12, osc2_cents=3, amp_attack=2, amp_decay=208,
                  amp_sustain=12, amp_release=105, filter_cutoff=2930, filter_env_amount=12),
}

# Poziom, panorama i wysyłka do wspólnego pogłosu.
MIX = {
    "Kick": (-3, 0, None),
    "Tops": (-3.1, 0, -17),
    "Kit": (-6.5, 0, None),
    "Motor": (-1.5, 0, None),
    "Pulse": (4.4, 0, -10),
    "Chrome": (-6.5, -.19, -14),
    "Halo": (-10, .09, -12),
    "Prism": (-3.5, .34, -9),
}


def build(d, out):
    d("project", "new", "Neon Relay", "--tempo", BPM)
    d("plugin", "scan", "--path", ROOT / ".plugins/clap/Surge XT.clap",
      "--path", ROOT / ".plugins/vst3/lsp-plugins.vst3")
    for fmt, name, key in [("clap", "Surge XT", SURGE), ("vst3", "Compressor Stereo", LSP)]:
        devices = d("plugin", "list", "--format", fmt, "--query", name)["devices"]
        if not any(item["key"] == key for item in devices):
            raise RuntimeError(f"Nie znaleziono {key}. Uruchom tests/plugins/setup.sh")

    def patch(device, values):
        d.apply([f'fx set {device} "{key}" {value}' for key, value in values.items()])

    def insert(name, kind, **settings):
        key = LSP if kind == LSP else "builtin:" + kind
        device = d("fx", "add", tracks[name], key)["device"]
        patch(device, settings)
        return device

    def automate(target, param, points):
        d("automation", "set", target, param,
          *(a for beat, value in points for a in ("--point", f"{beat},{value},smooth")))

    drums(out)
    tracks = {name: d("audio", "import", f"{name}.wav", "--at", 0)["track"]
              for name in ("Kick", "Tops")}
    synths = {}
    for name, params in PATCHES.items():
        key = SURGE if name == "Pulse" else "builtin:poly_synth"
        t = d("track", "add", name, "--instrument", key)
        tracks[name], synths[name] = t["track"], t["device"]
        patch(t["device"], params)
    for name in ("Kit", "Plate"):
        tracks[name] = d("track", "add", name, "--type", "bus")["track"]

    moves = [f"mix route {tracks[name]} {tracks['Kit']}" for name in ("Kick", "Tops")]
    for name, (gain, pan, send) in MIX.items():
        target = tracks[name]
        moves.append(f"mix gain {target} {gain}dB")
        if pan:
            moves.append(f"mix pan {target} {pan}")
        if send is not None:
            moves.append(f"mix send {target} {tracks['Plate']} {send}dB")
    d.apply(moves)

    insert("Tops", "eq", high_shelf_freq=9800, high_shelf_gain=-4.5, lp_slope=1, lp_freq=16300)
    insert("Kit", LSP, **{"Attack threshold": "-14dB", "Attack time": 18,
                          "Release time": 91, "Ratio": 2.45, "Makeup gain": "1dB"})
    insert("Plate", "reverb", size=57, decay=1.83, low_cut=360, pre_delay=32, mix=100, duck=3)
    insert("Motor", "saturator", drive=6, output=-1.2, mix=41)
    insert("Halo", "eq", hp_slope=2, hp_freq=185, peak1_freq=490, peak1_gain=-1.2)
    for name, threshold in (("Motor", -9), ("Halo", -15)):
        comp = insert(name, "compressor", threshold=threshold, attack=2, release=112, ratio=3.5)
        d("fx", "sidechain", comp, tracks["Kick"], "--pre")
    insert("Chrome", "chorus", rate=.51, delay=8, depth=26, mix=26)
    insert("Prism", "delay", sync=4, ping_pong=1, feedback=32, mix=25, high_cut=5400)
    insert("Pulse", "chorus", rate=.34, delay=16, depth=31, mix=28)
    echo = insert("Pulse", "delay", sync=7, ping_pong=1, feedback=27,
                  low_cut=320, high_cut=4100, mix=17)

    beat = 0
    for i, (section, changes) in enumerate(FORM):
        d("marker", "add", section, "--at", beat)
        following = FORM[(i+1) % len(FORM)][1][0]
        parts = score(section, changes, VOICES[following][0])
        for name, notes in parts.items():
            if notes:
                clip = d("midi", "clip", "add", tracks[name], "--start", beat, "--name", section,
                         "--length", 4*len(changes))["clip"]
                d("midi", "notes", "add", clip, *(a for note in notes for a in ("--note", note)))
        beat += 4 * len(changes)

    automate(synths["Chrome"], "filter_cutoff",
             [(0, 170), (8, 460), (15, 1630), (17, 845), (45, 1220), (50, 2010),
              (78, 1570), (96, 330), (110, 2330), (120, 1460), (141, 2180), (145, 540)])
    automate(synths["Motor"], "filter_cutoff",
             [(0, 190), (16, 325), (46, 425), (76, 385), (80, 144), (95, 160),
              (109, 600), (112, 372), (142, 495), (146, 174)])
    automate(synths["Halo"], "filter_cutoff",
             [(0, 280), (14, 1470), (45, 740), (54, 1520), (79, 1810), (81, 390),
              (91, 1580), (96, 685), (110, 2450), (128, 1240), (143, 1790), (146, 375)])
    automate(echo, "mix", [(0, 21), (45, 24), (48, 14), (76, 16), (79, 40),
                           (96, 21), (110, 34), (112, 14), (141, 16), (146, 33)])
    automate(tracks["Prism"], "pan",
             [(0, .35), (14, -.25), (40, .37), (80, .16), (86, -.42), (93, .53),
              (96, -.31), (110, .4), (143, .25)])
    return beat + 4


if __name__ == "__main__":
    produce("neon_relay", "Neon Relay", build)
