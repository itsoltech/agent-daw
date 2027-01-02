#!/usr/bin/env python3
"""Build a local, blind A/B listening page and a separate organizer key."""
import argparse
import base64
import json
import math
import os
from pathlib import Path
import secrets
import subprocess
import tempfile


RATE = 48000
FRAME = 2 * 4  # stereo, little-endian float32
TP_LIMIT = -1.0
PCM = ["-f", "f32le", "-ar", str(RATE), "-ac", "2"]


def ffmpeg(*args, measure=False):
    run = subprocess.run(
        ["ffmpeg", "-nostdin", "-hide_banner", "-nostats", "-n", "-xerror",
         "-loglevel", "info" if measure else "error", *args],
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, errors="replace",
    )
    if run.returncode:
        raise ValueError(f"ffmpeg: {run.stderr.strip()[-600:]}")
    return run.stderr


def levels(path):
    # Only use loudnorm's EBU R128 *input* meter and oversampled true peak.
    # The filter's processed audio is discarded.
    log = ffmpeg(*PCM, "-i", path, "-af", "loudnorm=print_format=json",
                 "-f", "null", "-", measure=True)
    try:
        report, _ = json.JSONDecoder().raw_decode(log[log.rindex("{"):])
        loudness, peak = float(report["input_i"]), float(report["input_tp"])
    except (ValueError, KeyError) as error:
        raise ValueError("Brak pomiaru EBU R128 w ffmpeg.") from error
    if not all(map(math.isfinite, (loudness, peak))):
        raise ValueError("Nie można zmierzyć głośności. Sprawdź ciszę i poziom nagrań.")
    return loudness, peak


def match(source, work, measured, target):
    loudness, peak = measured
    gain = target - loudness
    # Applying gain can change which quiet blocks pass the R128 absolute gate.
    # Always go back to the original and verify the actual listening samples.
    for attempt in range(3):
        path = work / f"{source.stem}-matched-{attempt}.pcm"
        ffmpeg(*PCM, "-i", source, "-af", f"volume={gain:.6f}dB:precision=double",
               *PCM, path)
        final, tp = levels(path)
        if path.stat().st_size != source.stat().st_size:
            raise ValueError("Nieoczekiwana zmiana długości nagrania.")
        if abs(final - target) <= 0.050001 and tp <= TP_LIMIT:
            return path, dict(input_lufs=loudness, input_dbtp=peak,
                              gain_db=round(gain, 6), lufs=final, dbtp=tp)
        path.unlink()
        gain += target - final
    raise ValueError("Nie udało się wyrównać głośności bez przekroczenia limitu szczytów.")


def page(stream, trial, frames, cross_daw, audio):
    template = Path(__file__).with_name("page.html").read_bytes()
    template = template.replace(b"__TRIAL__", trial.encode()).replace(
        b"__FRAMES__", str(frames).encode())
    before, optional = template.split(b"<!-- CROSS -->")
    question, after = optional.split(b"<!-- END CROSS -->")
    template = before + (question if cross_daw else b"") + after
    for side in ("A", "B"):
        head, template = template.split(f"__PCM_{side}__".encode())
        stream.write(head)
        with audio[side].open("rb") as pcm:
            while chunk := pcm.read(3 * 65536):
                stream.write(base64.b64encode(chunk))
    stream.write(template)


def build(first, second, out, cross_daw=False):
    if os.path.lexists(out):
        raise FileExistsError(f"Katalog docelowy już istnieje: {out}")
    paths = [first, second]
    if not all(path.is_file() for path in paths):
        raise ValueError("Podaj dwa lokalne pliki WAV.")
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        work = Path(temp).resolve()
        sources = [work / f"{i}.pcm" for i in range(2)]
        for path, src in zip(paths, sources):
            ffmpeg("-protocol_whitelist", "file", "-f", "wav", "-i", path.resolve(),
                   "-map", "0:a:0", *PCM, src)
        lengths = [src.stat().st_size // FRAME for src in sources]
        frames = min(lengths)
        if frames < RATE:
            raise ValueError("Potrzebna jest co najmniej sekunda wspólnego materiału.")
        for src in sources:
            with src.open("r+b") as pcm:
                pcm.truncate(frames * FRAME)
        readings = [levels(src) for src in sources]
        # Leave 0.2 dB of headroom for meter rounding and gate corrections.
        target = round(min(-18.0, *(i + TP_LIMIT - 0.2 - tp for i, tp in readings)), 2)
        trial = secrets.token_hex(12)
        order = "AB" if secrets.randbelow(2) == 0 else "BA"
        key = dict(trial=trial, cross_daw=cross_daw, rate=RATE, frames=frames,
                   target_lufs=target, inputs=[])
        audio = {}
        for i, slot in enumerate(order):
            audio[slot], info = match(sources[i], work, readings[i], target)
            key["inputs"].append(dict(slot=slot, file=paths[i].name,
                                      original_frames=lengths[i], **info))
        out.mkdir(mode=0o700)
        with (out / "test.html").open("xb") as stream:
            page(stream, trial, frames, cross_daw, audio)
        with open(out / "key.json", "x", encoding="utf-8",
                  opener=lambda p, flags: os.open(p, flags, 0o600)) as stream:
            json.dump(key, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
        return key


def main():
    parser = argparse.ArgumentParser(description="Lokalny, ślepy odsłuch dwóch plików WAV.")
    parser.add_argument("first", type=Path, help="pierwszy WAV (Agent DAW dla --cross-daw)")
    parser.add_argument("second", type=Path, help="drugi WAV (referencja dla --cross-daw)")
    parser.add_argument("--out", required=True, type=Path, help="nowy katalog wynikowy")
    parser.add_argument("--cross-daw", action="store_true", help="dodaj pytanie o pochodzenie")
    args = parser.parse_args()
    try:
        key = build(**vars(args))
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if any(item["original_frames"] != key["frames"] for item in key["inputs"]):
        print("Dłuższe nagranie przycięto do długości krótszego.")
    print(f'{key["frames"] / RATE:.2f} s • {key["target_lufs"]:.2f} LUFS • ≤ {TP_LIMIT} dBTP')
    print("Udostępnij wyłącznie test.html. Klucz key.json zachowaj do końca odsłuchów.")


if __name__ == "__main__":
    main()
