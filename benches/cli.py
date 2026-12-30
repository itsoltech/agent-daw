#!/usr/bin/env python3
"""Measure the actual CLI, including process startup and persistent sessions."""
import argparse
import json
import math
import os
from pathlib import Path
import resource
import subprocess
import tempfile
import time
import wave

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary", type=Path, default=ROOT / "target/release/agent-daw")
parser.add_argument("--tracks", type=int, nargs="+", default=[8, 24, 64, 128])
parser.add_argument("--repeats", type=int, default=30)
parser.add_argument("--seconds", type=int, default=30)
parser.add_argument("--rate", type=int, default=48000)
parser.add_argument("--effects", type=int, default=0)
parser.add_argument("--renders", type=int, default=1)
parser.add_argument("--tokens", action="store_true", help="requires tiktoken, uses o200k_base")
args = parser.parse_args()
binary = args.binary.resolve()
encoder = None
if args.tokens:
    import tiktoken
    encoder = tiktoken.get_encoding("o200k_base")


def run(*words):
    start = time.perf_counter_ns()
    proc = subprocess.run([binary, *map(str, words)], check=True, stdout=subprocess.PIPE,
                          text=True, env=env, timeout=600)
    return proc.stdout, (time.perf_counter_ns() - start) * 1e-6


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def series(n, func):
    start_cpu = cpu()
    values = sorted(func(i) for i in range(n))
    percentiles = {f"p{p}_ms": round(values[math.ceil(n*p/100)-1], 3) for p in (50, 95, 99)}
    return dict(n=n, cpu_seconds=round(cpu()-start_cpu, 3), **percentiles)


def create(n):
    run("project", "new", "Meter", "--tempo", 120)
    for start in range(0, n, 16):
        batch = ["apply", "--atomic"]
        for i in range(start+1, min(n+1, start+17)):
            ops = [f"track add Part{i} --instrument builtin:poly_synth",
                   f"mix gain @t{i} -45dB",
                   f"midi clip add @t{i} --start 0 --length {2*args.seconds}",
                   f"midi notes add @c{i} --note {36+i%36},0,{2*args.seconds},100"]
            ops += [f"fx add @t{i} builtin:gain"] * args.effects
            for op in ops:
                batch.extend(["--op", op])
        run(*batch)


def render(i):
    path = Path(home) / f"song{i}.wav"
    _, elapsed = run("render", path, "--strict", "--bit-depth", 16, "--dither", "none",
                     "--sample-rate", args.rate, "--end", 2*args.seconds)
    with wave.open(str(path)) as wav:
        if (wav.getnchannels(), wav.getframerate(), wav.getnframes()) != (2, args.rate, args.rate*args.seconds):
            raise ValueError(f"invalid render {wav.getparams()}")
        if not any(wav.readframes(args.rate)):
            raise ValueError("silent render")
    path.unlink()
    return elapsed


for tracks in args.tracks:
    with tempfile.TemporaryDirectory() as home:
        env = dict(os.environ, AGENT_DAW_HOME=home)
        create(tracks)
        snap = ("snapshot", "--compact", "--limit", tracks)
        text, _ = run(*snap)
        edit, _ = run("mix", "gain", "@t1", "-44dB")
        data = dict(tracks=tracks, seconds=args.seconds, rate=args.rate, effects=args.effects,
                    snapshot_bytes=len(text.encode()), edit_bytes=len(edit.encode()))
        if encoder:
            data.update(snapshot_tokens=len(encoder.encode(text)), edit_tokens=len(encoder.encode(edit)))
        data["snapshot"] = series(args.repeats, lambda i: run(*snap)[1])
        data["edit"] = series(args.repeats, lambda i: run("mix", "gain", "@t1", i%2 - 45)[1])
        if args.renders:
            data["render"] = series(args.renders, render)
            analysis = ("--json", "analyze", "mix", "--cache", "--sample-rate", args.rate)
            cold, ms = run(*analysis)
            warm, hit = run(*analysis)
            if not json.loads(warm)["data"]["cache_hit"] or json.loads(cold)["data"]["cache_hit"]:
                raise ValueError("unexpected analysis cache state")
            data.update(analysis_ms=round(ms, 3), cached_ms=round(hit, 3))
        data["max_child_rss_kib_so_far"] = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        print(json.dumps(data), flush=True)
