"""Integration with the official Python SDK. Tested with mcp==1.30.0."""
import asyncio
from contextlib import asynccontextmanager
import json
import os
from pathlib import Path
import random
import struct
import tempfile
import wave

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

ROOT = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("AGENT_DAW_BIN", ROOT / "target/release/agent-daw")).resolve()


def check(value, context):
    if not value:
        raise AssertionError(context)


@asynccontextmanager
async def connect(folder):
    config = StdioServerParameters(command=str(BIN), cwd=folder,
                                   args=["--home", str(folder / "state"), "mcp"])
    async with stdio_client(config) as (reader, writer):
        async with ClientSession(reader, writer) as session:
            init = await session.initialize()
            check(init.serverInfo.name == "agent-daw", init.serverInfo)
            check(init.capabilities.tools is not None, init.capabilities)
            tools = {t.name for t in (await session.list_tools()).tools}
            check(tools >= {"daw_command", "daw_help", "daw_apply", "daw_snapshot", "daw_humanize",
                            "daw_knowledge_search", "daw_knowledge_get"}, tools)
            print(init.protocolVersion, init.serverInfo.name, init.serverInfo.version, sorted(tools))
            yield session


async def call(client, tool, args=None, code=0):
    response = await client.call_tool(tool, args or {})
    body = response.structuredContent
    check(body and response.isError == (not body["ok"]), response)
    check(body.get("code", 0) == code, body)
    return body


async def command(client, *argv, code=0, **kwargs):
    return await call(client, "daw_command", {"argv": list(map(str, argv)), **kwargs}, code)


async def production(client, folder):
    async def tool(name, **args):
        return await command(client, "tool", name, json.dumps(args))

    await command(client, "project", "new", "Timing check", "--tempo", 120)
    rng = random.Random(37)
    samples = [rng.randrange(-8192, 8192) for _ in range(48000)]
    delayed = [0] * 37 + [-x for x in samples[:-37]]
    for name, frames in [("dry.wav", samples), ("late.wav", delayed)]:
        with wave.open(str(folder / name), "wb") as file:
            file.setparams((1, 2, 48000, 0, "NONE", ""))
            file.writeframes(struct.pack(f"<{len(frames)}h", *frames))
        await tool("import_audio", path=name)
    aligned = await tool("analyze_alignment", reference_track_id="@t1", track_id="@t2")
    check(not aligned["changed"] and aligned["data"]["lag_samples"] == 37
          and aligned["data"]["inverted"] is True, aligned)
    peaks = await tool("locate_peaks", max_events=2)
    check(len(peaks["data"]["events"]) == 2 and peaks["rev"] == aligned["rev"], peaks)
    review = await tool("review_production", end_beat=2)
    check(not review["changed"] and review["rev"] == peaks["rev"]
          and review["data"]["frames"] == 48000 and len(review["data"]["sections"]) == 1, review)
    printed = await tool("print_mix", output_dir="prints", start_beat=0, end_beat=2)
    check(printed["changed"] and printed["data"]["frames"] == 48000
          and printed["data"]["muted"], printed)
    await command(client, "undo")
    album = await tool("analyze_album", paths=["dry.wav", printed["data"]["path"]])
    check(len(album["data"]["tracks"]) == 2 and not album["changed"], album)
    print("Sample alignment, polarity, peak events, print, undo and album analysis passed")


async def run(folder):
    async with connect(folder) as c:
        check("midi" in (await call(c, "daw_help"))["data"]["text"], "incomplete help")
        search = await call(c, "daw_knowledge_search", dict(query="velocity accents", kind="technique", limit=1))
        hit, = search["data"]["results"]
        card = await call(c, "daw_knowledge_get", dict(id=hit["id"]))
        check(card["data"]["id"] == "T026" and card["data"]["review"] == hit["review"], hit)
        await call(c, "daw_knowledge_get", dict(id="T070"), code=2)
        await call(c, "daw_snapshot", code=10)
        await command(c, "project", "new", "Łódź łyżwiarzy", "--tempo", 100)
        engine = (await command(c, "tools"))["data"]
        check({"add_notes", "knowledge_search", "knowledge_get", "analyze_alignment",
               "analyze_distortion", "locate_peaks", "review_production", "locate_words", "edit_breaths",
               "map_stress", "analyze_harmony", "print_mix", "analyze_album",
               "preview_codec", "set_modulators"} <= set(engine)
              and "render" not in engine, engine)
        print("Engine adapter", len(engine), "operations")
        ops = ["track add Keys --instrument builtin:electric_piano",
               "midi clip add @t1 --start 0 --length 4",
               "midi notes add @c1 --note 60,0,1.5,91 --note 67,2,1.5,84",
               "clip duplicate @c1 --at 4 --linked", "gain @t1 -7dB"]
        batch = dict(epoch=1, rev=0, operations=ops, request_id="song-01")
        original = await call(c, "daw_apply", batch)
        check(original["rev"] == 1, original)
        await call(c, "daw_apply", dict(epoch=1, rev=1, operations=[
            "gain @t1 3dB", "send @t1 @b99 -5dB"]), code=11)
        state = await call(c, "daw_snapshot")
        check(state["rev"] == 1 and "-7dB" in state["data"]["text"], state)
        await command(c, "undo")
        check("@t1" not in (await call(c, "daw_snapshot"))["data"]["text"], "incomplete undo")
        await command(c, "redo")
        await command(c, "mix", "gain", "@t1", -1, rev=1, code=12)
        await call(c, "daw_apply", dict(batch, operations=["gain @t1 0"]), code=12)
        await command(c, "--home", "other", "snapshot", code=2)
        check(not (folder / "other").exists(), "unexpected state directory")
        print("Ordered edits, rollback, undo, redo, conflicts and fixed home passed")

    async with connect(folder) as c, connect(folder) as other:
        replay = await call(c, "daw_apply", batch)
        check(replay == original, "retry changed response after restart")
        s = await call(c, "daw_snapshot")
        check(s["rev"] == 3 and "Łódź" in s["data"]["text"], s)
        results = await asyncio.gather(*[
            conn.call_tool("daw_command", {"argv": ["mix", "pan", "@t1", pan],
                                           "epoch": 1, "rev": 3})
            for conn, pan in ((c, "0.12"), (other, "-0.12"))])
        check(sorted(x.structuredContent.get("code", 0) for x in results) == [0, 12], results)
        check((await call(other, "daw_snapshot"))["rev"] == 4, "concurrent edits clashed")
        # Audition with one client and commit with another. Both references
        # identify linked copies, so one edit must reach both performances.
        takes = await call(c, "daw_humanize", dict(action="compare", clip="@c1",
                           profile="keys", b_profile="tight", b_bias_ms=20, b_seed=7))
        a, b = (takes["data"][key] for key in ("a", "b"))
        check(takes["rev"] == 4 and b["linked_clips"] == ["@c2"], takes)
        edit = await call(other, "daw_humanize", b["apply"])
        check(edit["data"]["changes"] == b["changes"], edit)
        await call(c, "daw_humanize", a["apply"], code=12)
        linked = (await command(c, "inspect", "@c2", "--notes"))["data"]["notes"]
        check(linked[0]["start"] == b["changes"][0]["after"]["start"], linked)
        await command(c, "undo")
        print("Humanize A/B, linked clip, cross-client apply and stale take passed")
        await command(c, "automation", "set", "@t1", "volume", "--point", "0,-7",
                      "--point", "8,-14", "--unit", "dB")
        before = (await command(c, "analyze", "mix", "--cache"))["data"]
        track = (await command(c, "analyze", "track", "@t1", "--from", before["id"]))["data"]
        check(track["cache_hit"], track)
        await command(c, "fx", "add", "@t1", "builtin:chorus")
        await command(c, "analyze", "track", "@t1", "--from", before["id"], code=31)
        print("Reconnect, request replay, two clients, automation and cache invalidation passed")
        await command(other, "midi", "export", "score.mid")
        check((folder / "score.mid").read_bytes()[:4] == b"MThd", "no MIDI header")
        await command(c, "project", "save", "session.cdz")
        await command(other, "project", "open", "session.cdz")
        await command(c, "undo", epoch=1, code=11)
        await command(c, "project", "validate", "--strict")
        fmt = ["--end", "8", "--sample-rate", "48000", "--bit-depth", "16", "--dither", "none"]
        await command(c, "render", "mix.wav", *fmt)
        pcm = (folder / "mix.wav").read_bytes()
        await command(c, "render", "mix.wav", *fmt, code=30)
        check((folder / "mix.wav").read_bytes() == pcm, "existing output was changed")
        with wave.open(str(folder / "mix.wav")) as audio:
            check(audio.getnchannels() == 2 and audio.getnframes() == 230400, audio.getparams())
            check(any(audio.readframes(230400)), "silent output")
        stems = await command(c, "export", "stems", "stems", *fmt)
        check(len(stems["data"]["files"]) == 1, stems)
        await command(c, "master", "--target-lufs", "-16", "--true-peak", "-1.2")
        master = (await command(c, "render", "master.flac", "--bit-depth", 24))["data"]["file"]
        check(abs(master["lufs_integrated"] + 16) < 0.2 and master["true_peak_db"] <= -1
              and not master["clipped_samples"], master)
        print("SMF export, save/open, stale epoch, WAV, no overwrite, stems and FLAC passed")
        await production(c, folder)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        asyncio.run(run(Path(work)))
