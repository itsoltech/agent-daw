#!/usr/bin/env python3
"""MCP vocal inserts. Run tests/lab/setup_voice.sh first.

Needs Python 3.10+, numpy, scipy, soundfile, pyloudnorm and the release DAW.
"""
import json
import sys
import tempfile
from pathlib import Path

import numpy as np
import pyloudnorm as pyln
import soundfile as sf
from scipy import signal

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples/lab"))
from daw_mcp import Daw

PLUGINS = ROOT / ".plugins/lab/voice"
WORK = ROOT / ".local/lab/voice"
DEST = ROOT / "dist/lab"
RATE = 48000
SECONDS = 4
CASES = {
    "QPitch": ("2.1.1", "QPitch.clap", {
        "Correction On": 1, "Retune Speed": 0, "Note Transition": 0,
        "Formant On": 1, "T-Pain": .66}),
    "ZL Spectrum Equalizer": ("0.1.2", "VST3/ZL Spectrum Equalizer.vst3", {
        "Filter Status0": 1, "Freq0": .68, "Dynamic ON0": 1, "Target Gain0": .25,
        "Threshold Band (dB)0": .28, "Q0": .54}),
    "This Is The Voice": ("1.0.0", "ThisIsTheVoice.clap", {
        "Compress": 54, "Tone Air": 3, "De-Ess": 50, "Plate": 30, "Saturate": 15,
        "Double": 30}),
    "ADT": ("0.2.2", "adt.clap", {
        "Pan Spread": 85, "Lowpass": 6500, "Delay Spread": 27, "Pitch Spread": 18, "Wet": -3}),
    "TAL-Vocoder-2": ("3.0.3", "TAL-Vocoder-2/TAL-Vocoder-2.vst3", {"inputmode": .75}),
}


def fade(t, attack, release):
    a = np.minimum(t / attack, (t[-1] - t) / release)
    return np.sin(np.pi / 2 * a.clip(0, 1)) ** 2


def synthesize(folder):
    """Original vowel melody, pitched a little off concert tuning on purpose."""
    rng = np.random.default_rng(20261230)
    voice = np.zeros(SECONDS * RATE)
    vowels = {"a": (770, 1240, 2800), "e": (530, 1850, 2550),
              "i": (310, 2220, 2980), "o": (540, 940, 2580),
              "u": (350, 810, 2400)}
    for onset, length, note, phones, volume in [
        (.23, .51, 55.34, "oa", .82), (.73, .27, 59.78, "ei", .65),
        (1., .77, 63.23, "ae", 1.), (1.97, .44, 62.27, "ou", .73),
        (2.43, .30, 59.66, "ia", .8), (2.72, .89, 55.31, "ao", .86),
    ]:
        start = round(onset * RATE)
        t = np.arange(round(length * RATE)) / RATE
        vibrato = .19 * np.sin(2 * np.pi * 5.2 * t) * (1 - np.exp(-5 * t))
        pitch = note + vibrato - 1.3 * np.exp(-44 * t) - .55 * (t / length) ** 9
        f0 = 440 * 2 ** ((pitch - 69) / 12)
        phase = np.cumsum(2 * np.pi * f0 / RATE)
        x = .46 * np.sin(phase)
        blend = np.sin(np.pi / 2 * (t / length * 1.35).clip(0, 1)) ** 2
        formants = [(1 - blend) * a + blend * b
                    for a, b in zip(vowels[phones[0]], vowels[phones[1]])]
        for harmonic in range(1, 21):
            freq = harmonic * f0
            gain = sum(level * np.exp(-.5 * ((freq - center) / width) ** 2)
                       for center, level, width in zip(formants, (1, .49, .15), (90, 116, 165)))
            x += gain * np.sin(harmonic * phase) / harmonic ** .45
        x += .007 * rng.standard_normal(len(t))
        x *= fade(t, .047, .14) * (1 - .29 * t / length)
        voice[start:start + len(t)] += volume * x / np.sqrt(np.mean(x ** 2))
    for onset, lower in [(.085, 5200), (1.82, 3600)]:
        t = np.arange(round(.16 * RATE)) / RATE
        start = round(onset * RATE)
        sos = signal.butter(4, [lower, 8800], "bandpass", fs=RATE, output="sos")
        hiss = signal.sosfilt(sos, rng.standard_normal(len(t)))
        voice[start:start + len(t)] += .92 * fade(t, .065, .083) * hiss
    sf.write(folder / "vowels.wav", voice * (.36 / np.max(abs(voice))), RATE, "FLOAT")

    # Detuned saw chords for the external carrier input of TAL-Vocoder.
    carrier = np.zeros_like(voice)
    for offset, end, notes in [(0, 1.86, (48, 55, 58, 62, 63)),
                               (1.82, 2.76, (44, 51, 55, 60, 63)),
                               (2.72, 3.88, (43, 50, 53, 58, 62))]:
        begin = round(offset * RATE)
        stop = round(end * RATE)
        t = np.arange(stop - begin) / RATE
        for note in notes:
            freq = 440 * 2 ** ((note - 69 + rng.uniform(-.045, .045)) / 12)
            carrier[begin:stop] += signal.sawtooth(2 * np.pi * freq * t) * fade(t, .023, .06)
    sf.write(folder / "carrier.wav", carrier * (.65 / np.max(abs(carrier))), RATE, "FLOAT")


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def rms(samples):
    return float(np.sqrt(np.mean(samples ** 2)))


def render(d, label):
    path = d.folder / (label + ".wav")
    report = d("render", path, "--bit-depth", 32, "--sample-rate", RATE, "--strict", "--no-tail")
    require(not report["warnings"] and not report["file"]["clipped_samples"], "Unsafe render")
    samples, sr = sf.read(path, always_2d=True)
    require(sr == RATE and samples.shape == (RATE * SECONDS, 2), "Wrong duration or channel count")
    require(np.isfinite(samples).all() and np.max(abs(samples)) < 1, "Invalid samples")
    return samples


def scan(d, name, path):
    result = d("plugin", "scan", "--path", path)
    require(result["files_scanned"] == 1 and not result["blocked"], "Scan failed")
    devices = d("plugin", "list", "--format", path.suffix[1:], "--role", "effect")["devices"]
    require(len(devices) == 1 and devices[0]["name"] == name, "Wrong effect")
    return devices[0]["key"]


def first_pitch(x):
    segment = x[int(.32 * RATE):int(.59 * RATE), 0]
    f, p = signal.periodogram(segment, RATE, window="hann", nfft=262144)
    band = (f > 180) & (f < 216)
    return float(f[band][p[band].argmax()])


def describe(name, dry, wet, metrics):
    def decimal(value, digits=1):
        return f"{value:.{digits}f}".replace(".", ",")

    if name == "QPitch":
        before, after = first_pitch(dry), first_pitch(wet)
        require(abs(after - 196) < abs(before - 196), "Pitch did not move closer to G3")
        metrics.update(first_pitch_hz=before, corrected_pitch_hz=after)
        return ("Dla pierwszej samogłoski szczyt widma w pobliżu G3 przesunął się "
                f"z {decimal(before)} na {decimal(after)} Hz.")
    if name == "ZL Spectrum Equalizer":
        sos = signal.butter(6, [5000, 9000], "bandpass", fs=RATE, output="sos")

        def hiss(x):
            return rms(signal.sosfilt(sos, x[4800:11040, 0]))

        change = 20 * np.log10(hiss(wet) / hiss(dry))
        require(change < -3, "First sibilant did not attenuate")
        metrics["sibilant_change_db"] = float(change)
        return f"Poziom RMS pierwszego „s” w paśmie 5–9 kHz spadł o {decimal(-change)} dB."
    if name == "TAL-Vocoder-2":
        return ("Po odłączeniu nośnika z drugiej ścieżki wyjście zamilkło. "
                "Test obejmuje VST3 z wejściem sidechain przed tłumikiem, bez chorusa.")
    corr = np.corrcoef(wet.T)[0, 1]
    require(corr < .95, "Expected stereo spread")
    metrics["stereo_correlation"] = float(corr)
    comment = f"Korelacja L/R zmieniła się z 1,00 na {decimal(corr, 2)}."
    if name == "This Is The Voice":
        percent = decimal(100 * metrics["reopen_relative_rms"], 2)
        comment += f" Po ponownym otwarciu RMS różnicy wyniósł {percent}% RMS sygnału."
    return comment


def test_effect(folder, result, path):
    name = result["name"]
    edits = result["edits"]
    project = folder / "insert.cdz"
    with Daw(folder) as d:
        d("project", "new", name, "--tempo", 120)
        key = scan(d, name, path)
        track = d("audio", "import", folder.parent / "vowels.wav")["track"]
        bare = render(d, "bare")
        fx = d("fx", "add", track, key)["device"]
        if name == "TAL-Vocoder-2":
            side = d("audio", "import", folder.parent / "carrier.wav")["track"]
            d("mix", "gain", side, "-144dB")
            d("fx", "sidechain", fx, side, "--pre")
        d("fx", "bypass", fx, "on")
        dry = render(d, "bypass")
        d("fx", "bypass", fx, "off")
        if name == "QPitch":
            d("fx", "set", fx, "Correction On", 0)
        # TAL's default MIDI mode has no carrier, hence a silent control.
        control = render(d, "control")
        d.apply([f'fx set {fx} "{p}" {v}' for p, v in edits.items()])
        wet = render(d, "wet")
        require(not d("project", "save", project)["warnings"], "State capture warning")
    with Daw(folder / "fresh") as d:
        require(scan(d, name, path) == key, "Changed plug-in ID")
        require(not d("project", "open", project)["missing"], "Missing media")
        info = d("inspect", "@f1", "--params", "--limit", 500)
        require(info["key"] == key and info["has_state"] and not info["bypass"], "Lost insert")
        require(not info["version"] or info["version"] == result["version"], "Wrong version")
        params = {p["name"]: p["value"] for p in info["params"]}
        for param, value in edits.items():
            require(np.isclose(params[param], value, atol=1e-6), f"Lost edit to {param}")
        if name == "TAL-Vocoder-2":
            require(info["sidechain"] == {"pre_fader": True, "track": "@t2"}, "Lost carrier feed")
        recalled = render(d, "reopened")
        if name == "TAL-Vocoder-2":
            d("fx", "sidechain", "@f1", "none")
            no_carrier = rms(render(d, "no_carrier"))
            result["measurement"]["no_carrier_rms"] = no_carrier
            require(no_carrier < 1e-6, "Unexpected output without carrier")
    require(min(rms(dry), rms(wet), rms(recalled)) > .001, "Silent output")
    metrics = result["measurement"]
    metrics.update(bypass_rms=rms(dry), wet_rms=rms(wet), delta_rms=rms(wet - dry),
                   edit_delta_rms=rms(wet - control), latency_samples=info["latency_samples"],
                   bypass_max_error=float(np.max(abs(dry - bare))),
                   reopen_max_error=float(np.max(abs(recalled - wet))),
                   reopen_relative_rms=rms(recalled - wet) / rms(wet))
    require(metrics["bypass_max_error"] < 1e-6, "Bypass changed audio")
    require(min(metrics["delta_rms"], metrics["edit_delta_rms"]) > .001, "No clear edit")
    require(metrics["reopen_relative_rms"] < .01, "Recalled output differs by over 1% RMS")
    result["comment"] = describe(name, dry, wet, metrics)
    return dry, recalled


def demo(folder, excerpts):
    meter = pyln.Meter(RATE)
    segments = []
    for x in excerpts:
        # Fade the plate before cutting to the next take.
        x = x * fade(np.arange(len(x)) / RATE, .01, .1)[:, None]
        level = meter.integrated_loudness(x)
        segments.append(x * 10 ** ((-19 - level) / 20))
    audio = np.vstack(segments)
    require(np.max(abs(audio)) < 1, "Demo overload")
    wav = folder / "voice-demo.wav"
    sf.write(wav, audio, RATE, "PCM_24")
    encoded, rate = sf.read(wav)
    require(rate == RATE and encoded.shape == audio.shape, "Truncated demo")
    for take in np.split(encoded, len(segments)):
        require(abs(meter.integrated_loudness(take) + 19) < .05, "Level mismatch")
        require(np.max(abs(signal.resample_poly(take, 4, 1, axis=0))) < .89, "High true peak")
    wav.replace(DEST / wav.name)


def main():
    WORK.mkdir(exist_ok=True, parents=True)
    DEST.mkdir(exist_ok=True, parents=True)
    folder = Path(tempfile.mkdtemp(prefix="run-", dir=WORK))
    synthesize(folder)
    results, excerpts = [], []
    for name, (version, file, edits) in CASES.items():
        path = PLUGINS / file
        result = dict(name=name, version=version, format=path.suffix[1:], edits=edits,
                      measurement={}, status="pass")
        try:
            dry, wet = test_effect(folder / name, result, path)
            if not excerpts:
                excerpts.append(dry)
            result["demo_start_s"] = SECONDS * len(excerpts)
            excerpts.append(wet)
        except Exception as exc:
            print(f"{name}: {exc}", file=sys.stderr)
            result["status"] = "fail"
            result["comment"] = str(exc) if isinstance(exc, AssertionError) else type(exc).__name__
        results.append(result)
        print(json.dumps(result, ensure_ascii=False), flush=True)
    if len(excerpts) >= 3:
        demo(folder, excerpts)
    (DEST / "voice.json").write_text(json.dumps(results, indent=2, ensure_ascii=False,
                                                 allow_nan=False) + "\n", encoding="utf-8")
    return int(any(r["status"] != "pass" for r in results))


if __name__ == "__main__":
    sys.exit(main())
