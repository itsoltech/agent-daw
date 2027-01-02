#!/usr/bin/env python3
"""Scripted stdio peer for codex_session.rs. Each line is one app-server message."""

import base64
import itertools
import json
import re
import struct
import sys
import wave
from io import BytesIO
from pathlib import Path
from uuid import uuid4

root = Path(__file__).parent
sys.stderr = (root / "server-errors").open("a")
wire = (root / "wire").open("a", buffering=1)
ids = itertools.count()
audio_tools = {
    "listen_to_mix": set(),
    "listen_to_track": {"track_id"},
    "listen_to_clip": {"clip_id"},
    "listen_to_bus": {"bus_id"},
    "listen_to_selection": set(),
    "listen_to_reference": {"path"},
    "compare_audio": set(),
}


def send(**message):
    print(json.dumps(message), flush=True)


def request(method, **params):
    rpc_id = next(ids)
    send(id=rpc_id, method=method, params=params)
    reply = json.loads(input())
    assert reply["id"] == rpc_id, reply
    return reply


def catalog(message):
    # Discovery runs independently, before any thread/start on this process.
    params = message["params"]
    assert set(params) <= {"cursor", "limit", "includeHidden"}
    assert params["includeHidden"] is False and params["limit"] == 100
    print("catalog", file=wire)
    mode = (root / "catalog-mode").read_text()
    if mode == "oversized":
        sys.stdout.write("x" * (1024 * 1024))
        sys.stdout.flush()
        return
    if mode == "invalid":
        page = {"data": "missing"}
    elif mode == "cycle":
        page = dict(data=[], nextCursor="again")
    elif mode == "many":
        page = dict(data=[], nextCursor=str(uuid4()))
    elif mode == "empty":
        page = dict(data=[], nextCursor=None)
    elif "cursor" not in params:
        page = dict(data=[
            dict(id="picker-id", model="studio", displayName="Studio", isDefault=True,
                 supportedReasoningEfforts=[{"reasoningEffort": v} for v in
                                            ["low", "max", "persistent", "low"]],
                 defaultReasoningEffort="max"),
            dict(model="hidden", hidden=True),
        ], nextCursor="page two")
    else:
        assert params["cursor"] == "page two"
        page = dict(data=[dict(model="studio"), dict(id="no-default")], nextCursor=None)
    send(id=message["id"], result=page)


def start_thread(params):
    assert params["isolatedDynamicTools"] is True and params["ephemeral"] is True
    assert params["environments"] == [] and params["developerInstructions"].strip()
    assert params["sandbox"] == "read-only" and params["approvalPolicy"] == "never"
    assert "Agent DAW" in params["baseInstructions"] and "Private request" not in str(params)
    tools = params["dynamicTools"]
    assert all(t["type"] == "function" and t["inputSchema"]["type"] == "object" for t in tools)
    names = {t["name"] for t in tools}
    assert {"get_project", "knowledge_search", "knowledge_get"} <= names
    assert "knowledge_search" in params["baseInstructions"]
    assert names.isdisjoint({"new_project", "open_project", "save_project", "shell"})

    default_model = "text-only" if (root / "text-default").exists() else "audio-model"
    model = params.get("model", default_model)
    if model == "follow-ups":
        assert "DAW_NEXT:" in params["baseInstructions"]
    listening = model in {"audio-model", "text-only"} and "create_track" in names
    assert names & audio_tools.keys() == (audio_tools.keys() if listening else set())
    for name in names & audio_tools.keys():
        schema = next(t["inputSchema"] for t in tools if t["name"] == name)
        fields = {"start_beat", "end_beat"} | audio_tools[name]
        assert set(schema["properties"]) == fields
        assert set(schema["required"]) == (set() if name == "listen_to_selection" else fields - {"path"})
        assert schema["additionalProperties"] is False
    thread = {"id": str(uuid4()), "ephemeral": model != "persistent"}
    result = dict(thread=thread, model=model, modelProvider="openai", approvalPolicy="never",
                  sandbox={"type": "readOnly", "networkAccess": False})
    if model == "effort-aware":
        result["reasoningEffort"] = "low"
    if model == "unknown-effort":
        result["reasoningEffort"] = None
    if model != "legacy":
        result["isolatedDynamicTools"] = model != "unisolated"
    if model == "missing-ephemeral":
        del thread["ephemeral"]
    if model == "approvals":
        result["approvalPolicy"] = "on-request"
    if model == "writable":
        result["sandbox"]["type"] = "workspaceWrite"
    if model == "network":
        result["sandbox"]["networkAccess"] = True
    if model == "environment":
        thread["environments"] = [{"name": "local"}]
    if model == "missing-network":
        del result["sandbox"]["networkAccess"]
    print(model, file=wire)
    return result, names


def check_audio(item, args):
    prefix = "data:audio/wav;base64,"
    assert item["type"] == "inputAudio" and item["audioUrl"].startswith(prefix)
    data = base64.b64decode(item["audioUrl"][len(prefix):], validate=True)
    with wave.open(BytesIO(data), "rb") as wav:
        assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (2, 2, 44100)
        frames = int((args["end_beat"] - args["start_beat"]) * 44100 / 2)
        assert wav.getnframes() == frames <= 15 * 44100
        samples = wav.readframes(frames)
        assert len(samples) == frames * 4
        # A render starting at beat zero would be silent for the first second.
        assert any(samples[:44100]), "expected the synth at the requested start"
        return samples


def check_text(item):
    assert item["type"] == "inputText" and item["text"]
    assert "data:audio" not in item["text"] and "UklGR" not in item["text"]


def turn(message, thread_id, names, arrangement_queries):
    print("turn", file=wire)
    params = message["params"]
    assert params["threadId"] == thread_id
    assert all(part["type"] == "text" for part in params["input"])
    text = "".join(part["text"] for part in params["input"] if part["type"] == "text")
    if "Report effort" not in text:
        assert params["effort"] == "medium"
    assert "Current project (get_project)" in text and "Budget for this request" not in text
    current = dict(id=str(uuid4()), status="inProgress", items=[], error=None)
    scope = dict(threadId=thread_id, turnId=current["id"])
    send(id=message["id"], result={"turn": current})
    send(method="turn/started", params=dict(threadId=thread_id, turn=current))

    def tool(name, args, success=True):
        reply = request("item/tool/call", **scope, callId=str(uuid4()), namespace=None,
                        tool=name, arguments=args)
        result = reply["result"]
        assert result["success"] is success, name
        items = result["contentItems"]
        if name in audio_tools and success:
            item, *audio = items
            meta = json.loads(item["text"])
            assert meta["model"] == "audio-model" and meta["format"] == "WAV"
            for key, value in args.items():
                if key != "path":
                    assert meta[key] == value
            data = [check_audio(part, meta) for part in audio]
            if name == "compare_audio":
                assert meta["source"] == "comparison" and meta["loudness_match"] == "LUFS"
                assert meta["a"]["label"] == "A · Before" and meta["b"]["label"] == "B · After"
                a, b = [struct.unpack(f"<{len(s) // 2}h", s) for s in data]
                if "Compare the softer keys" in text:
                    assert max(abs(x - y) for x, y in zip(a, b)) > 100
                else:
                    assert abs(meta["a"]["gain_db"] + 12.0) < 0.01 and abs(meta["b"]["gain_db"]) < 0.01
                    assert max(abs(x - y) for x, y in zip(a, b)) <= 1
            else:
                assert len(audio) == 1
                assert meta["source"] == ("master" if name == "listen_to_mix" else name[10:])
                if name == "listen_to_reference":
                    assert "/private" not in item["text"] and str(root) not in item["text"]
                    expected = 4096 if "path" in args else 8192
                    assert struct.unpack_from("<hh", data[0]) == (expected, -expected)
            # The real app-server echoes the tool result to the client.
            completed = dict(type="dynamicToolCall", id=str(uuid4()), tool=name,
                             arguments=args, contentItems=items, success=True, status="completed")
            send(method="item/completed", params=dict(**scope, item=completed, completedAtMs=1))
        else:
            item, = items
        check_text(item)
        return item["text"]

    def interrupt(stop):
        assert stop["method"] == "turn/interrupt" and stop["params"].items() >= scope.items()
        print("interrupt", file=wire)
        current["status"] = "interrupted"
        send(method="turn/completed", params=dict(threadId=thread_id, turn=current))
        send(id=stop["id"], result={})

    def delta(fragment):
        send(method="item/agentMessage/delta", params=dict(**scope, itemId="reply", delta=fragment))

    bass = {"name": "Bass", "kind": "audio"}
    excerpt = {"start_beat": 2, "end_beat": 6}
    if "Your assignment (" in text:
        assert {"run_subagents", "update_plan", "listen_to_mix", "create_track"} <= names
        assert names.isdisjoint({"undo", "redo", "spawn_agent", "spawn_thread"})
        role = "Bass" if "Your assignment (Bass)" in text else "Drums"
        # Neither child can finish startup before the other starts.
        import time
        (root / role).touch()
        for _ in range(500):
            if (root / "Bass").exists() and (root / "Drums").exists():
                break
            time.sleep(.005)
        else:
            raise AssertionError("serialized provider calls")
        tool("update_plan", {"steps": [role], "completed": 0})
        tool("create_track", {"name": role, "kind": "audio"})
        tool("undo", {}, success=False)
        tool("spawn_agent", {}, success=False)
        tool("listen_to_mix", excerpt, success=False)
        chunks = [role + " ready."]
    elif "Parallel arrangement" in text:
        assert "run_subagents" in names and "spawn_agent" not in names
        batch = {"agents": [{"name": role, "task": "Add the " + role + " track."}
                            for role in ["Bass", "Drums"]]}
        reports = json.loads(tool("run_subagents", batch))["agents"]
        assert [r["report"] for r in reports] == ["Bass ready.", "Drums ready."]
        assert all(r["status"] == "completed" for r in reports)
        assert len(json.loads(tool("get_project", {}))["tracks"]) == 3
        tool("add_marker", {"name": "Intro", "beat": 0})
        chunks = ["Combined."]
    elif "Report effort" in text:
        if "Report effort and play" in text:
            tool("listen_to_mix", excerpt, success="play allowed" in text)
        chunks = [params.get("effort", "omitted")]
    elif "Add Bass and Intro" in text:
        assert {"create_track", "add_marker"} <= names
        assert json.loads(tool("create_track", bass))["track_id"]
        tool("add_marker", {"name": "Intro", "beat": 0})
        tool("shell", {}, success=False)
        tool("new_project", {"name": "Replacement"}, success=False)
        tool("listen_to_mix", excerpt, success=False)
        # Neither a malformed approval nor an unknown method can yield a decision.
        for method in ["item/commandExecution/requestApproval", "item/unknown/requestApproval"]:
            reply = request(method, **scope)
            assert "result" not in reply and isinstance(reply["error"]["code"], int), reply
            assert reply["error"]["message"]
        chunks = ["Added ", "both."]
    elif "Reconnect before tools" in text:
        if not (root / "retry").exists():
            (root / "retry").touch()
            sys.exit(0)
        assert "update_plan" in names
        tool("update_plan", {"steps": ["Add bass"], "completed": 0})
        tool("create_track", bass)
        tool("update_plan", {"steps": ["Add bass"], "completed": 1})
        chunks = ["Connected."]
    elif "Disconnect after edit" in text:
        call = dict(**scope, callId="one", namespace=None, tool="create_track", arguments=bass)
        for invalid in [dict(threadId="other"), dict(turnId="old"), dict(namespace="external")]:
            assert "error" in request("item/tool/call", **(call | invalid))
        assert request("item/tool/call", **call)["result"]["success"]
        assert not request("item/tool/call", **call)["result"]["success"]
        sys.exit(0)
    elif "Check the lead level" in text:
        chunks = ["Wokal jest czytelny.", "\nD", "AW_N", 'EXT: ["Sprawdź sybilanty","Porównaj refreny"]']
    elif "List the tracks" in text:
        tracks = json.loads(tool("get_project", {}))["tracks"]
        chunks = [track["name"] for track in tracks] or ["No tracks."]
    elif "duo" in text and "shared pocket" in text:
        tracks = json.loads(tool("get_project", {}))["tracks"]
        assert [t["name"] for t in tracks] == ["Kit", "Keys"]
        for query, term in [("humanize pocket shared seed", "pocket_drums"),
                            ("studio room shared return", "studio_room")]:
            hit = json.loads(tool("knowledge_search", dict(query=query, kind="guide")))["results"][0]
            assert term in json.loads(tool("knowledge_get", {"id": hit["id"]}))["body"]
        parts = [dict(clip_id=t["clips"][0]["id"], profile=p, amount=a)
                 for t, p, a in zip(tracks, ("pocket_drums", "pocket_keys"), (0.6, 0.5))]
        feel = dict(seed=41, parts=parts)
        bus = dict(kind="bus", name="Room")
        if "/advice" in text:
            assert names.isdisjoint({"humanize_notes", "create_track", "insert_device", "add_send"})
            tool("humanize_notes", feel, success=False)
            tool("create_track", bus, success=False)
            chunks = ["G059 and G058. Try one seed for both parts and quiet sends to a shared wet return."]
        else:
            for track, patch, control in zip(tracks, ("Organic Drums", "Room Keys"),
                                             ("drum_hands", "synth_sympathy")):
                page = json.loads(tool("get_device_info", dict(device="instrument_rack", param_query=control)))
                assert page["params"][0]["id"] == control and patch in str(page["presets"])
                tool("load_preset", dict(track_id=track["id"], device_id=track["instrument"]["id"],
                                         name=patch, source="factory"))
            def read(part):
                return json.loads(tool("get_clip_notes", dict(clip_id=part["clip_id"])))
            before = list(map(read, parts))
            tool("humanize_notes", feel)
            for old, new in zip(before, map(read, parts)):
                assert old != new and [n["id"] for n in old] == [n["id"] for n in new]
            room = json.loads(tool("create_track", bus))["track_id"]
            tool("insert_device", dict(track_id=room, device="studio_room",
                                       preset="Intimate Studio", params={"mix": 100}))
            for track, level in zip(tracks, (-18, -16)):
                tool("add_send", dict(track_id=track["id"], bus_track_id=room, level_db=level,
                                      pre_fader=False))
            tool("listen_to_bus", dict(bus_id=room, start_beat=2, end_beat=4))
            chunks = ["G059 and G058. Both MIDI parts use seed 41. The same room receives both sends."]
    elif "warm piano with subtle tape drift" in text:
        hits = json.loads(tool("knowledge_search", dict(query="warm piano tape", kind="guide")))
        assert hits["results"][0]["id"] == "G046"
        card = json.loads(tool("knowledge_get", {"id": "G046"}))
        assert "Warm Keys" in card["body"] and "Gentle Tape" in card["body"]
        keys, guide = json.loads(tool("get_project", {}))["tracks"]
        assert keys["name"] == "Keys" and guide["name"] == "Vocal guide"
        rack = {"device": "instrument_rack", "preset": "Warm Keys"}
        change = dict(track_id=keys["id"], replace_device_id=keys["instrument"]["id"], instrument=rack)
        if "/advice" in text:
            assert names.isdisjoint({"update_track", "save_preset", "load_preset", "run_subagents"})
            tool("update_track", change, success=False)
            tool("save_preset", {}, success=False)
            chunks = ["G046. Check the electric layer against the words. No changes."]
        else:
            assert "list_presets" not in names
            found = json.loads(tool("list_devices", {}))["devices"]
            assert {"vintage", "hybrid_synth", "instrument_rack", "drum_designer"} <= {d["id"] for d in found}
            page = json.loads(tool("get_device_info", {"device": "instrument_rack"}))
            assert page["next_offset"] == 32 and "Warm Keys" in str(page["presets"])
            level, = json.loads(tool("get_device_info", {"device": "instrument_rack", "param_query": "ep_level"}))["params"]
            assert level["unit"] == "dB" and level["macro_target_code"] > 0
            inst = json.loads(tool("update_track", change))["instrument_device_id"]
            tool("set_device_params", dict(track_id=keys["id"], device_id=inst, params={"ep_level": -18}))
            fx = json.loads(tool("insert_device", dict(track_id=keys["id"], device="vintage")))["device_id"]
            target = dict(track_id=keys["id"], device_id=fx, name="Gentle Tape")
            tool("load_preset", dict(target, source="user"), success=False)
            patch = json.loads(tool("load_preset", target))
            assert patch["source"] == "factory" and patch["params"]["wow"] > 0
            tool("listen_to_track", dict(excerpt, track_id=keys["id"]))
            chunks = ["G046. A uses Warm Keys and Gentle Tape. Try B with a quieter electric layer and less drift."]
    elif "Compare the softer keys" in text:
        keys, guide = json.loads(tool("get_project", {}))["tracks"]
        assert keys["name"] == "Keys" and guide["name"] == "Vocal guide"
        track = keys["id"]
        before = json.loads(tool("analyze_track", dict(excerpt, track_id=track)))
        tool("set_device_params", dict(track_id=track, device_id=keys["instrument"]["id"], params={"ep_level": -24, "macro4": 20}))
        tool("set_device_params", dict(track_id=track, device_id=keys["inserts"][0]["id"], params={"wow": 4}))
        after = json.loads(tool("analyze_track", dict(excerpt, track_id=track)))
        assert before["peak_db"] > -70 and after["peak_db"] > -70
        tool("listen_to_track", dict(excerpt, track_id=track))
        tool("compare_audio", excerpt)
        chunks = [f"A and B over beats 2–6. Peaks {before['peak_db']} and {after['peak_db']} dBFS. ",
                  "B lowers the electric layer, reduces drift and raises macro 4 to clear the low mids. Check the vocal in context."]
    elif "Save the chosen keys" in text:
        keys, guide = json.loads(tool("get_project", {}))["tracks"]
        assert keys["name"] == "Keys" and guide["name"] == "Vocal guide"
        assert "save_preset" in names and "list_presets" not in names
        for device, name in [(keys["instrument"], "Verse Keys"), (keys["inserts"][0], "Verse Tape")]:
            args = dict(track_id=keys["id"], device_id=device["id"], name=name)
            tool("save_preset", dict(args, overwrite=True), success=False)
            saved = json.loads(tool("save_preset", args))
            assert saved == {"name": name, "saved": True}
            # Even a newly saved user patch cannot be recalled without library access.
            tool("load_preset", args, success=False)
            tool("load_preset", dict(args, source="user"), success=False)
        chunks = ["Saved Verse Keys and Verse Tape separately."]
    elif arrangement_queries:
        # Exercise the actual examples sent to the model and the real tool bridge.
        # The scripted peer does no translation or musical reasoning of its own.
        query, = [query for intent, query in arrangement_queries if intent in text]
        assert query.isascii() and len(query.split()) <= 6
        args = dict(query=query, kind="guide", limit=3)
        hits = json.loads(tool("knowledge_search", args))["results"]
        card = json.loads(tool("knowledge_get", {"id": hits[0]["id"]}))
        assert card["kind"] == "guide" and card["body"] and "round" not in card
        chunks = [card["id"]]
    elif "Explain the mix" in text:
        assert "create_track" not in names and "run_subagents" not in names
        tool("run_subagents", {"agents": [{"name": "Mix", "task": "edit"}]}, success=False)
        hits = json.loads(tool("knowledge_search", dict(query="kick bass sidechain", kind="technique", limit=1)))
        hit, = hits["results"]
        assert hit["id"] == "T001" and hit["review"] and "body" not in hit
        card = json.loads(tool("knowledge_get", {"id": hit["id"]}))
        assert card["review"] == hit["review"] and card["body"] and card["source"]
        assert "bibliography" not in card and "://" not in json.dumps(card)
        tool("knowledge_get", {"id": "T070"}, success=False)
        assert json.loads(tool("get_project", {}))["tracks"] == []
        tool("create_track", bass, success=False)
        chunks = ["No tracks."]
    elif "Start a long edit" in text:
        tool("create_track", bass)
        delta("Working")
        interrupt(json.loads(input()))
        return
    elif "Compare two excerpts" in text:
        tool("listen_to_mix", excerpt)
        tool("listen_to_mix", {"start_beat": 6, "end_beat": 10}, success=False)
        chunks = ["Only the first excerpt was shared."]
    elif "Listen to individual sources" in text:
        keys, bus = json.loads(tool("get_project", {}))["tracks"]
        clip = keys["clips"][0]
        tool("listen_to_track", dict(excerpt, track_id=bus["id"]), success=False)
        tool("listen_to_bus", dict(excerpt, bus_id=keys["id"]), success=False)
        tool("listen_to_clip", dict(excerpt, clip_id=str(uuid4())), success=False)
        tool("listen_to_clip", dict(excerpt, clip_id=clip["id"], start_beat=1), success=False)
        tool("listen_to_selection", dict(excerpt, path="another.wav"), success=False)
        tool("listen_to_selection", {"start_beat": 2}, success=False)
        tool("listen_to_reference", dict(excerpt, path="../private/secret.wav"), success=False)
        tool("listen_to_reference", dict(excerpt, path=str(root / "private/secret.wav")), success=False)
        tool("listen_to_reference", dict(excerpt, path="link.wav"), success=False)
        tool("listen_to_reference", dict(excerpt, path="missing/sample.wav"), success=False)
        tool("listen_to_track", dict(excerpt, track_id=keys["id"]))
        tool("listen_to_clip", dict(excerpt, clip_id=clip["id"]))
        tool("listen_to_bus", dict(excerpt, bus_id=bus["id"]))
        tool("listen_to_selection", excerpt)
        tool("listen_to_reference", excerpt)
        tool("listen_to_reference", dict(excerpt, path="Audio/Imports/mix.wav"))
        chunks = ["Heard each source."]
    elif "Listen to the loop" in text:
        tool("listen_to_reference", excerpt, success=False)
        tool("listen_to_selection", dict(excerpt, end_beat=7), success=False)
        result = json.loads(tool("listen_to_selection", {}))
        assert result["label"] == "Loop" and result["end_beat"] == 6
        chunks = ["Heard the loop."]
    elif "Compare the change" in text or "Decline the comparison" in text:
        tool("compare_audio", excerpt, success=False)
        tool("set_channel", {"volume_db": -12.0})
        tool("compare_audio", dict(excerpt, end_beat=34), success=False)
        tool("compare_audio", excerpt, success="Compare the change" in text)
        chunks = ["Finished the comparison."]
    elif "Loop on blocked audio" in text:
        for _ in range(5):
            tool("listen_to_mix", excerpt, success=False)
        # A sixth identical request stops the turn, without another response.
        send(id=next(ids), method="item/tool/call",
             params=dict(**scope, callId=str(uuid4()), namespace=None,
                         tool="listen_to_mix", arguments=excerpt))
        sys.exit(0)
    elif "Check outdated mix" in text:
        tool("listen_to_mix", excerpt, success=False)
        chunks = ["Stale permission."]
    elif "Check blocked listening" in text or "Explain without audio" in text:
        assert ("listen_to_mix" in names) == ("Check blocked listening" in text)
        for name in audio_tools:
            tool(name, excerpt, success=False)
        chunks = ["No audio shared."]
    elif "Check listening limits" in text:
        tool("listen_to_mix", dict(excerpt, path="another.wav"), success=False)
        tool("listen_to_mix", dict(excerpt, end_beat=34), success=False)
        tool("listen_to_mix", dict(excerpt, end_beat=32))
        chunks = ["Heard 15 seconds."]
    elif "Stop before permission" in text:
        rpc_id = next(ids)
        send(id=rpc_id, method="item/tool/call",
             params=dict(**scope, callId=str(uuid4()), namespace=None,
                         tool="listen_to_mix", arguments=excerpt))
        stop = json.loads(input())
        if "result" in stop:
            assert stop["id"] == rpc_id and stop["result"]["success"] is False
            refusal, = stop["result"]["contentItems"]
            check_text(refusal)
            stop = json.loads(input())
        interrupt(stop)
        return
    else:
        raise AssertionError(text)

    for chunk in chunks:
        delta(chunk)
    item = dict(id="reply", type="agentMessage", phase="final_answer", text="".join(chunks))
    send(method="item/completed", params=dict(**scope, item=item, completedAtMs=1))
    current.update(status="completed", items=[item])
    send(method="turn/completed", params=dict(threadId=thread_id, turn=current))


init = json.loads(input())
assert init["method"] == "initialize"
assert init["params"]["capabilities"]["experimentalApi"] is True
send(id=init["id"], result=dict(userAgent="mock", codexHome=str(root),
                               platformFamily="unix", platformOs=sys.platform))
assert json.loads(input())["method"] == "initialized"
names = None
for line in sys.stdin:
    message = json.loads(line)
    if message["method"] == "thread/start":
        result, names = start_thread(message["params"])
        arrangement_queries = []
        if result["model"] == "arrangement":
            instructions = message["params"]["baseInstructions"]
            arrangement_queries = re.findall(r'"([^"]+)" → "([^"]+)"', instructions)
        send(id=message["id"], result=result)
    elif message["method"] == "model/list" and names is None:
        catalog(message)
    elif message["method"] == "model/list":
        assert "listen_to_mix" in names
        assert message["params"]["modelProvider"] == result["modelProvider"]
        print("model/list", file=wire)
        models = [
            dict(model="text-only", inputModalities=["text", "image"]),
            dict(model="audio-model", inputModalities=["text", "image", "audio"]),
        ]
        send(id=message["id"], result=dict(data=models, nextCursor=None))
    elif message["method"] == "turn/start":
        turn(message, result["thread"]["id"], names, arrangement_queries)
    else:
        raise AssertionError(message)
if names is None:
    print("catalog-closed", file=wire)
