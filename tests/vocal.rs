//! Vocal clip aliases use the same persistent session and atomic edits as MCP.
use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn cli(home: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
        .current_dir(home)
        .env("AGENT_DAW_HOME", home)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let reply: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{args:?}: {output:?}"));
    assert_eq!(output.status.code(), Some(code), "{args:?}: {reply}");
    reply
}

#[test]
fn vocal_edits_resolve_audio_and_midi_clips_and_undo_together() {
    let home = tempfile::tempdir().unwrap();
    let ok = |args: &[&str]| cli(home.path(), args, 0);
    // One sustained note just sharp of A4, with a MIDI guide aiming for B4.
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(home.path().join("take.wav"), spec).unwrap();
    for i in 0..spec.sample_rate {
        let phase = std::f64::consts::TAU * 445.0 * f64::from(i) / f64::from(spec.sample_rate);
        wav.write_sample((phase.sin() * 12_000.0) as i16).unwrap();
    }
    wav.finalize().unwrap();

    ok(&["project", "new", "Voice", "--tempo", "120"]);
    let setup = ok(&[
        "apply",
        "--atomic",
        "--op",
        "audio import take.wav",
        "--op",
        "vocal detect @c1",
        "--op",
        "track add Guide --type midi",
        "--op",
        "midi clip add @t2 --length 4 --note B4,0,4,100",
    ]);
    assert_eq!(setup["data"]["results"][1]["notes"], 1);
    let analysis = ok(&["vocal", "analyze", "@c1"]);
    assert_eq!(analysis["changed"], false);
    assert_eq!(analysis["data"]["notes"], 1);
    let guide = ["vocal", "notes", "@c1", r#"{"reference_clip_id":"@c2"}"#];
    let before = ok(&guide);
    assert_eq!(before["data"]["notes"][0]["reason"], "reference");
    assert_eq!(before["data"]["notes"][0]["target"], "B4");

    let edits = ok(&[
        "apply",
        "--atomic",
        "--op",
        r#"vocal correct @c1 '{"key":"A minor","reference_clip_id":"@c2"}'"#,
        "--op",
        r#"vocal edit @c1 '{"edits":[{"note":1,"gain_db":-2}]}'"#,
        "--op",
        "vocal notes @c1",
    ]);
    assert_eq!(edits["rev"], 2);
    let note = &edits["data"]["results"][2]["notes"][0];
    assert_eq!(note["now"], "B4 +0 c");
    assert_eq!(note["edits"], "gain -2.0 dB");
    ok(&["undo"]);
    assert_eq!(ok(&guide)["data"], before["data"]);

    let split = ok(&["vocal", "split", "@c1", r#"{"note":1,"at_beat":1}"#]);
    assert_eq!(split["data"]["notes"], 2);
    let merge = ok(&["vocal", "merge", "@c1", r#"{"note":1}"#]);
    assert_eq!(merge["data"]["notes"], 1);

    let notes = ok(&["vocal", "notes", "@c1"]);
    let movement = json!({
        "notes": [1], "notes_version": notes["data"]["notes_version"],
        "from_pct": 50, "pitch": "B4", "blend_ms": 40
    });
    let moved = ok(&["vocal", "move", "@c1", &movement.to_string()]);
    assert_eq!(moved["data"]["splits"], 1);
    let after = ok(&["vocal", "notes", "@c1"]);
    assert_eq!(after["data"]["notes"][1]["now"], "B4 +0 c");
    assert_eq!(
        after["data"]["notes_version"],
        moved["data"]["notes_version"]
    );
}

#[test]
fn vocal_rejects_clip_overrides_bad_json_and_stale_references() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str], code| cli(home.path(), args, code);
    run(&["project", "new", "Guard"], 0);
    run(&["track", "add", "Melody", "--type", "midi"], 0);
    run(&["midi", "clip", "add", "@t1", "--length", "4"], 0);
    for bad in [r#"{"clip_id":"@c2"}"#, r#"{"clip_id":null}"#] {
        let err = run(&["vocal", "correct", "@c1", bad], 2);
        assert!(err["error"].as_str().unwrap().contains("omit clip_id"));
    }
    for bad in ["[]", "null", "{"] {
        run(&["vocal", "detect", "@c1", bad], 2);
    }
    run(
        &["vocal", "notes", "@c1", r#"{"reference_clip_id":"@c9"}"#],
        11,
    );
    run(
        &["vocal", "move", "@t1", r#"{"notes":[1],"semitones":2}"#],
        11,
    );
}
