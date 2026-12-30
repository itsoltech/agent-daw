#!/usr/bin/env python3
"""Prąd • UK garage w f-moll. Syntetyczne samogłoski, ADT, Fire i ZL Equalizer 2.

Nie wymaga banku sampli. Partia głosu powstaje z harmonicznych i zmiennych
formantów. Pozostałe instrumenty grają z edytowalnych klipów MIDI.
"""
import numpy as np
import soundfile as sf

from daw_mcp import ROOT, produce

BPM = 132
RATE = 48000
SPB = 60 / BPM
FORM = [
    ("Szkło", "Fm Db Ab Eb"),
    ("Krok", "Fm Db Ab Eb Fm Db Bbm C"),
    ("Prąd", "Db Eb Fm Cm Db Bbm Fm Eb"),
    ("Oddech", "Bbm Db Ab C"),
    ("Iskra", "Db Eb Fm Cm Db Bbm Fm Eb"),
    ("Powrót", "Db Eb Fm Fm"),
]
VOICINGS = {
    "Fm": (29, 56, 60, 63, 67), "Db": (37, 53, 56, 60, 63),
    "Eb": (39, 55, 58, 62, 65), "Cm": (36, 55, 58, 62, 63),
    "Ab": (32, 55, 58, 60, 63), "Bbm": (34, 53, 56, 60, 61),
    "C": (36, 52, 55, 58, 61),
}
# Phrase fragments in swung sixteenths, MIDI keys and lengths.
CALL = [
    [(0, 72, 3), (3, 68, 1), (6, 65, 3), (10, 68, 2), (13, 72, 2)],
    [(0, 70, 5), (7, 67, 1), (9, 70, 2), (12, 72, 2), (14, 75, 2)],
    [(0, 77, 3), (4, 75, 1), (6, 72, 3), (11, 68, 1), (13, 65, 2)],
    [(2, 67, 6), (10, 63, 1), (12, 67, 3)],
    [(0, 72, 4), (6, 68, 2), (9, 72, 1), (11, 73, 1), (13, 72, 2)],
    [(0, 70, 3), (4, 68, 1), (6, 65, 2), (10, 61, 4)],
    [(0, 65, 2), (3, 68, 1), (5, 72, 2), (8, 75, 4), (13, 72, 2)],
    [(0, 70, 6), (8, 67, 2), (11, 63, 2), (14, 67, 1)],
]


def swing(step):
    return step / 4 + .041 * (step % 2)


def syllables(folder):
    rng = np.random.default_rng(108)
    vowels = [(770, 1190, 2690), (440, 885, 2350), (485, 1960, 2680), (300, 2030, 2960)]
    voice = np.zeros(round(RATE * 144 * SPB))
    for section, start in enumerate([12, 24]):
        for i, phrase in enumerate(CALL):
            for j, (step, key, length) in enumerate(phrase):
                t = np.arange(round((length * .25 - .055) * SPB * RATE)) / RATE
                pitch = key - 2.7*np.exp(-56*t) + .11*np.sin(32*t)
                if section and i == 3 and j == 0:
                    pitch += 5 * np.exp(-((t-.23)/.095)**2)
                freq = 440 * 2 ** ((pitch - 69) / 12)
                phase = (2*np.pi / RATE) * np.cumsum(freq)
                env = np.minimum(1, np.minimum(t/.014, (t[-1]-t)/.042))
                vowel = vowels[(i + 2*j + section) % 4]
                nxt = vowels[(i + 2*j + section + 1) % 4]
                formants = [a+(b-a)*np.minimum(t/.24, 1) for a,b in zip(vowel,nxt)]
                x = .47*np.sin(phase)
                for k in range(2, 15):
                    amp = sum(a*np.exp(-.5*((freq*k-f)/w)**2) for f,w,a in
                              zip(formants, (152, 165, 215), (1.1, .6, .3)))
                    x += amp*np.sin(k*phase)/k**.55
                noise = np.diff(rng.normal(size=len(t)+1))
                x = (x / np.max(abs(x)) + .07*noise*np.exp(-60*t)) * env**1.25
                onset = round((4*(start+i)+swing(step))*SPB*RATE)
                voice[onset:onset+len(x)] += x * (.54 if j == 0 else .44)
    # A reversed breath leads into each refrain.
    for bar in (12, 24):
        end = round(bar * 4 * SPB * RATE)
        n = round(.72*RATE)
        voice[end-n:end] += voice[end:end+n][::-1] * np.linspace(0, .32, n)**1.4
    sf.write(folder / "Sylaby.wav", voice, RATE, subtype="PCM_24")


def build(d, out):
    syllables(out)
    d("project", "new", "Prąd", "--tempo", BPM)
    plugins = ROOT / ".plugins/lab"
    d("plugin", "scan", "--path", plugins / "voice/adt.clap",
      "--path", plugins / "zl/CLAP/Fire.clap", "--path", plugins / "zl/VST3/ZL Equalizer 2.vst3")

    def program(dev, params):
        d.apply([f'fx set {dev} "{key}" {value}' for key, value in params.items()])

    def insert(track, key, params):
        fx = d("fx", "add", track, key)["device"]
        program(fx, params)
        return fx

    def lane(name, synth, gain, pan, params):
        track = d("track", "add", name, "--instrument", "builtin:"+synth)
        program(track["device"], params)
        tr = track["track"]
        d.apply([f"gain {tr} {gain}", f"pan {tr} {pan}"])
        return tr

    vox = d("audio", "import", "Sylaby.wav", "--at", 0)["track"]
    d("mix", "gain", vox, -12)
    insert(vox, "clap:de.chrisarndt.adt",
           {"Pitch Spread": 22, "Delay Spread": 26, "Wet": -8, "Highpass": 250, "Dry": -1})
    insert(vox, "vst3:ABCDEF019182FAEB5A6C697545717532", {"Filter Status0": 1, "Gain0": .455})
    insert(vox, "builtin:delay", dict(sync=7, feedback=32, mix=21, high_cut=3900, ping_pong=1))
    kit = lane("Break", "drum_machine", -9, 0,
               dict(kick_decay=255, kick_punch=72, snare_decay=136, hat_decay=39,
                    snare_snappy=77, hat_level=-8, open_hat_decay=158, tone=57))
    sub = lane("Rubber", "poly_synth", -4, 0,
               dict(osc1_wave=0, osc2_wave=1, osc2_semitones=12, osc_mix=23,
                    filter_cutoff=320, amp_release=60, amp_attack=3, glide=27))
    insert(sub, "clap:com.bluewingsmusic.Fire", {"2971441127": .295, "GlobalMix": .39})
    keys = lane("Velvet", "electric_piano", -5, -.28,
                dict(brightness=59, bell=40, decay=1730, tremolo_depth=13))
    insert(keys, "builtin:chorus", dict(rate=.25, mix=31, depth=42))
    pluck = lane("Wire", "poly_synth", -9, .38, dict(
        osc1_wave=3, osc2_wave=0, osc2_semitones=12, osc_mix=61, amp_attack=2,
        amp_decay=215, amp_sustain=4, amp_release=98, filter_cutoff=1900))
    hall = d("track", "add", "Space", "--type", "bus")["track"]
    insert(hall, "builtin:reverb", dict(pre_delay=29, decay=2.1, low_cut=360, mix=100))
    d.apply([f"send {tr} {hall} {level}" for tr, level in [(vox,-8),(keys,-9),(kit,-19),(pluck,-5)]])
    d("automation", "set", pluck, "pan", "--point", "0,0.2", "--point", "50,0.65",
      "--point", "84,-0.5", "--point", "96,0.4", "--point", "144,0.1")
    d("automation", "set", hall, "volume", "--point", "0,1", "--point", "14,-3",
      "--point", "76,-2", "--point", "91,4", "--point", "96,-3", "--point", "140,1")
    first = 0
    for part, chords in FORM:
        d("marker", "add", part, "--at", first)
        notes = {tr: [] for tr in (kit, sub, keys, pluck)}
        for bar, chord in enumerate(chords.split()):
            root, *upper = VOICINGS[chord]
            hook = part in ("Prąd","Iskra")
            last = part == "Powrót" and bar >= 2
            sparse = part in ("Oddech","Szkło") or last

            def note(tr, step, pitch, length, velocity, shift=0.):
                beat = bar*4 + swing(step) + shift
                notes[tr].extend(["--note", f"{pitch},{beat:.5f},{length},{velocity}"])

            if not last or bar == 2:
                for s in ([0] if sparse else ([0, 5, 11] if bar % 2 else [0, 3, 10])):
                    note(kit, s, 36, .12, 116 if s == 0 else 97)
                if not sparse:
                    for s in (4,12):
                        note(kit,s,38,.16,99,.012)
                        note(kit,s,39,.11,76,.028)
                    for s in (7,14) if bar%2 else (6,13):
                        note(kit,s,37,.08,68)
                for s in (range(2,16,4) if sparse else range(16)):
                    note(kit, s, 46 if s == 14 else 42, .07, (46,33,78,56)[s%4])
                if hook and bar == 7:
                    for s in (11,13,14,15):
                        note(kit,s,38,.09,55+(s-11)*9)
            if not sparse or (last and bar == 2):
                for s,n,l in ([(0,0,2.4)] if last else
                              [(1,0,.61),(6,12,.29),(8,0,.62),(11,7,.3),(14,0,.37)]):
                    note(sub,s,root+n,l,108)
            if not last or bar == 2:
                for s in ([0] if sparse else ([2,7,10] if bar%2 else [0,6,13])):
                    for j,n in enumerate(upper):
                        note(keys,s,n,2.4 if sparse else .31,78-4*j,.008*j)
            if not last:
                for j,s in enumerate([3,5,9,14] if not hook else [5,14]):
                    note(pluck,s,upper[(j+bar)%4]+12,.22,86 if j == 0 else 71)
        length = len(chords.split())*4
        for tr, events in notes.items():
            if events:
                d("midi", "clip", "add", tr, "--name", part, "--start", first,
                  "--length", length, *events)
        first += length
    return first+4


if __name__ == "__main__":
    produce("prad", "Prąd", build)
