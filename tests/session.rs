//! Black-box tests. Every command (except MCP messages) runs in a fresh process.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use tempfile::TempDir;

struct Studio(TempDir);

impl Studio {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agent-daw"));
        cmd.current_dir(self.0.path())
            .env("AGENT_DAW_HOME", self.0.path())
            .arg("--json");
        cmd
    }
    fn expect(&self, argv: &[&str], code: i32) -> Value {
        let result = self.cli().args(argv).output().unwrap();
        let reply = String::from_utf8_lossy(&result.stdout);
        let err = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(code), "{argv:?} {reply} {err}");
        let obj: Value = serde_json::from_str(&reply).unwrap_or_else(|_| panic!("{reply} {err}"));
        assert_eq!(obj["ok"], code == 0);
        if code != 0 {
            assert_eq!(obj["code"], code)
        }
        obj
    }
    fn ok(&self, argv: &[&str]) -> Value {
        self.expect(argv, 0)
    }
    fn start(&self) {
        self.ok(&["project", "new", "Blue", "--tempo", "124", "--meter", "3/4"]);
    }
}

#[test]
fn transaction_is_one_step_and_retries_are_idempotent() {
    let s = Studio::new();
    s.expect(&["snapshot"], 10);
    s.start();
    let ops = [
        "apply",
        "--atomic",
        "--op",
        "track add 'Bass part' --type midi",
        "--op",
        "midi clip add @t1 --start 0 --length 4",
        "--op",
        "midi notes add @c1 --note 36,0,1,100",
        "--op",
        "gain @t1 -7dB",
        "--request-id",
        "op1",
        "--rev",
        "0",
    ];
    let result = s.ok(&ops);
    assert_eq!(result["rev"], 1);
    assert_eq!(s.ok(&ops), result);
    s.expect(&["track", "add", "Other", "--request-id", "op1"], 12);
    let snap = s.ok(&["snapshot"]);
    assert_eq!(snap["data"]["track_count"], 1);
    assert_eq!(
        s.ok(&["inspect", "@c1", "--notes"])["data"]["notes"][0]["pitch"],
        36
    );
    let failed = s.expect(
        &[
            "apply",
            "--atomic",
            "--op",
            "gain @t1 -24dB",
            "--op",
            "track add Lost",
            "--op",
            "send @t1 @b1 -6dB",
        ],
        11,
    );
    assert!(failed["error"].as_str().unwrap().contains("op=3"));
    assert_eq!(s.ok(&["snapshot"]), snap);
    s.expect(
        &[
            "apply",
            "--atomic",
            "--op",
            "marker add X --at 2",
            "--op",
            "project save impossible.cdz",
        ],
        2,
    );
    assert!(!s.0.path().join("impossible.cdz").exists());
    assert_eq!(s.ok(&["snapshot"]), snap);
    s.ok(&["undo"]);
    s.expect(&["inspect", "@t1"], 11);
    s.ok(&["redo"]);
    assert_eq!(s.ok(&["inspect", "@t1"])["data"]["name"], "Bass part");
    s.ok(&["undo"]);
    assert_eq!(s.ok(&["track", "add", "Other"])["data"]["track"], "@t2");
    s.expect(&["inspect", "@t1"], 11);
    s.expect(&["redo"], 2);
    assert!(
        !s.ok(&["diff", "--since", "1"])["data"]["text"]
            .as_str()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn competing_writers_cannot_clobber_a_revision() {
    let s = Studio::new();
    s.start();
    let children: Vec<_> = (0..8)
        .map(|i| {
            s.cli()
                .args(["track", "add", &format!("Part {i}"), "--rev", "0"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut codes: Vec<_> = children
        .into_iter()
        .map(|mut c| c.wait().unwrap().code().unwrap())
        .collect();
    codes.sort();
    assert_eq!(codes, [0, 12, 12, 12, 12, 12, 12, 12]);
    assert_eq!(s.ok(&["snapshot"])["data"]["track_count"], 1);
}

#[test]
fn session_recovery_and_stale_epoch() {
    let s = Studio::new();
    s.start();
    s.ok(&["track", "add", "A"]);
    s.ok(&["project", "save", "Blue.cdz"]);
    s.ok(&["marker", "add", "Refrain", "--at", "8"]);
    s.ok(&["project", "tempo", "138", "--at", "8"]);
    s.ok(&["project", "meter", "6/8", "--bar", "3"]);
    s.ok(&["project", "open", "Blue.cdz"]);
    s.expect(&["mix", "gain", "@t1", "-3dB", "--epoch", "1"], 11);
    assert_eq!(
        s.ok(&["project", "list"])["data"]["sessions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(s.ok(&["marker", "list"])["data"], json!([]));
    s.ok(&["project", "restore", "1"]);
    assert_eq!(s.ok(&["marker", "list"])["data"][0]["name"], "Refrain");
    s.expect(&["project", "save", "Blue.cdz"], 2);
    s.ok(&["project", "restore", "1", "--at-rev", "0"]);
    assert_eq!(s.ok(&["snapshot"])["data"]["track_count"], 0);
}

#[test]
fn delegated_engine_edits_share_history() {
    let s = Studio::new();
    s.start();
    s.ok(&["tools", "set_tempo"]);
    s.ok(&["tool", "set_tempo", r#"{"bpm":142.0}"#]);
    assert_eq!(s.ok(&["snapshot"])["data"]["bpm"], 142.0);
    s.ok(&["undo"]);
    assert_eq!(s.ok(&["snapshot"])["data"]["bpm"], 124.0);
    s.expect(&["tool", "render", r#"{"path":"bypass.wav"}"#], 2);
    assert!(!s.0.path().join("bypass.wav").exists());
}

#[test]
fn vocal_tune_inserts_first_and_updates_the_same_effect_in_one_step() {
    let s = Studio::new();
    s.start();
    s.ok(&["track", "add", "Vocal"]);
    s.ok(&["fx", "add", "@t1", "builtin:compressor"]);
    let tune = [
        "vocal",
        "tune",
        "@t1",
        "--style",
        "Modern Pop",
        "--key",
        "A",
        "--scale",
        "minor",
        "--live",
        "on",
    ];
    let first = s.ok(&tune);
    assert_eq!(first["rev"], 3);
    assert_eq!(first["data"]["inserted"], true);
    assert_eq!(first["data"]["device"], "@f2");
    let params = &first["data"]["params"];
    assert_eq!(params["key"], 9.0);
    assert_eq!(params["scale"], 2.0);
    assert_eq!(params["live"], 1.0);
    assert_eq!(params["retune"], 15.0);
    assert_eq!(params["humanize"], 20.0);
    let chain = s.ok(&["inspect", "@t1", "--fx"]);
    let inserts = chain["data"]["inserts"].as_array().unwrap();
    assert_eq!(inserts[0]["kind"], "builtin:pitch_correct");
    assert_eq!(inserts[1]["ref"], "@f1");
    assert_eq!(s.ok(&tune)["changed"], false);
    let bad = s.expect(
        &["vocal", "tune", "@t1", "--key", "D", "--tolerance", "51"],
        2,
    );
    assert_eq!(bad["rev"], 3);
    assert_eq!(s.ok(&["vocal", "tune", "@t1"])["data"]["params"], *params);

    let edit = s.ok(&[
        "vocal",
        "tune",
        "@t1",
        "--tolerance",
        "12",
        "--formant",
        "-2",
        "--humanize",
        "32",
    ]);
    assert_eq!(edit["rev"], 4);
    assert_eq!(edit["data"]["device"], "@f2");
    let mut expected = params.clone();
    expected["tolerance"] = json!(12.0);
    expected["formant"] = json!(-2.0);
    expected["humanize"] = json!(32.0);
    assert_eq!(edit["data"]["params"], expected);
    assert_eq!(s.ok(&["inspect", "@t1", "--fx"])["data"], chain["data"]);
    s.ok(&["undo"]);
    assert_eq!(s.ok(&["vocal", "tune", "@t1"])["data"]["params"], *params);
    s.ok(&["undo"]);
    s.expect(&["inspect", "@f2"], 11);
}

fn with_mcp(s: &Studio, test: impl FnOnce(&mut dyn FnMut(u32, &str, Value) -> Value)) {
    let mut child = s
        .cli()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    {
        let mut rpc = |id: u32, method: &str, params: Value| -> Value {
            let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
            if id > 0 {
                msg["id"] = json!(id)
            }
            writeln!(writer, "{msg}").unwrap();
            writer.flush().unwrap();
            if id == 0 {
                return Value::Null;
            }
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                let out: Value = serde_json::from_str(&line).unwrap();
                if out["id"] == id {
                    assert!(out.get("error").is_none(), "{out}");
                    return out["result"].clone();
                }
            }
        };
        let info = rpc(
            1,
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
        );
        assert!(info["capabilities"]["tools"].is_object());
        assert_eq!(info["serverInfo"]["name"], "agent-daw");
        assert_eq!(info["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        rpc(0, "notifications/initialized", json!({}));
        test(&mut rpc);
    }
    drop(writer);
    assert!(child.wait().unwrap().success());
}

#[test]
fn knowledge_cli_and_stdio_work_without_opening_a_session() {
    let s = Studio::new();
    let search = s.ok(&[
        "knowledge",
        "search",
        "kick bass sidechain",
        "--kind",
        "technique",
        "--limit",
        "1",
    ]);
    assert_eq!(search["changed"], false);
    let results = search["data"]["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["id"], "T001");
    assert!(results[0].get("body").is_none());
    let entry = s.ok(&["knowledge", "get", "T001"]);
    assert_eq!(entry["changed"], false);
    assert_eq!(entry["data"]["title"], results[0]["title"]);
    assert!(entry["data"]["body"].is_string());
    assert!(entry["data"]["source"].is_string());
    with_mcp(&s, |rpc| {
        let list = rpc(2, "tools/list", json!({}));
        let tools = list["tools"].as_array().unwrap();
        for name in ["daw_knowledge_search", "daw_knowledge_get"] {
            let tool = tools.iter().find(|t| t["name"] == name).unwrap();
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
            assert_eq!(tool["annotations"]["openWorldHint"], false);
        }
        let found = rpc(
            3,
            "tools/call",
            json!({
                "name":"daw_knowledge_search",
                "arguments":{"query":"kick bass sidechain","kind":"technique","limit":1}
            }),
        );
        assert_eq!(found["structuredContent"], search);
        let fetched = rpc(
            4,
            "tools/call",
            json!({
                "name":"daw_knowledge_get","arguments":{"id":"T001"}
            }),
        );
        assert_eq!(fetched["structuredContent"], entry);
        let generic = rpc(
            5,
            "tools/call",
            json!({
                "name":"daw_command","arguments":{"argv":["knowledge","get","T001"]}
            }),
        );
        assert_eq!(generic["structuredContent"], entry);
        let unknown = rpc(
            6,
            "tools/call",
            json!({
                "name":"daw_knowledge_get","arguments":{"id":"T99999"}
            }),
        );
        assert_eq!(unknown["isError"], true);
        assert_eq!(
            unknown["structuredContent"],
            s.expect(&["knowledge", "get", "T99999"], 2)
        );
    });
    assert!(!s.0.path().join("studio.sqlite3").exists());
}

#[test]
fn knowledge_cli_and_stdio_read_the_verse_guide_without_editing_the_project() {
    let s = Studio::new();
    s.ok(&[
        "project", "new", "Verse", "--tempo", "120", "--meter", "4/4",
    ]);
    s.ok(&[
        "apply",
        "--atomic",
        "--op",
        "track add Pulse --type midi",
        "--op",
        "midi clip add @t1 --length 4 --note 48,0,1,90 --note 48,2,0.5,75",
    ]);
    let project = || (s.ok(&["snapshot"]), s.ok(&["inspect", "@c1", "--notes"]));
    let before = project();

    let query = "monotonous rap verse";
    let search = s.ok(&["knowledge", "search", query, "--kind=guide", "--limit=3"]);
    assert_eq!(search["changed"], false);
    let results = search["data"]["results"].as_array().unwrap();
    assert!(results.len() <= 3);
    assert!(results.iter().all(|hit| hit["kind"] == "guide"));
    let index = results
        .iter()
        .position(|hit| hit["id"] == "G040")
        .expect("expected G040 among the top three guides");
    let hit = &results[index];
    assert!(hit.get("body").is_none());
    let entry = s.ok(&["knowledge", "get", hit["id"].as_str().unwrap()]);
    assert_eq!(entry["changed"], false);
    let data = &entry["data"];
    assert_eq!(data["id"], hit["id"]);
    assert!(data["body"].is_string());
    assert!(data.get("round").is_none());
    assert_eq!(project(), before);

    with_mcp(&s, |rpc| {
        let found = rpc(
            2,
            "tools/call",
            json!({
                "name":"daw_knowledge_search",
                "arguments":{"query":query,"kind":"guide","limit":3}
            }),
        );
        assert_ne!(found["isError"], true);
        assert_eq!(found["structuredContent"], search);
        let id = &found["structuredContent"]["data"]["results"][index]["id"];
        let fetched = rpc(
            3,
            "tools/call",
            json!({"name":"daw_knowledge_get","arguments":{"id":id}}),
        );
        assert_ne!(fetched["isError"], true);
        assert_eq!(fetched["structuredContent"], entry);
    });
    assert_eq!(project(), before);
}

#[test]
fn knowledge_terminal_reads_the_full_entry_only_on_get() {
    let s = Studio::new();
    let home = s.0.path().join("unused");
    let read = |action| {
        let output = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
            .env("AGENT_DAW_HOME", &home)
            .args(["knowledge", action, "T001"])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let summary = read("search");
    let entry = read("get");
    assert!(!home.exists());
    let data = &s.ok(&["knowledge", "get", "T001"])["data"];
    for field in ["id", "title", "review"] {
        let value = data[field].as_str().unwrap();
        assert!(summary.contains(value) && entry.contains(value), "{field}");
    }
    for field in ["body", "source"] {
        let value = data[field].as_str().unwrap();
        assert!(!summary.contains(value) && entry.contains(value), "{field}");
    }
    assert!(data.get("bibliography").is_none());
    assert!(!entry.contains("://"));
}

#[test]
fn knowledge_engine_tools_are_discoverable_before_the_first_project() {
    let s = Studio::new();
    let names = s.ok(&["tools"]);
    for (name, field) in [("knowledge_search", "query"), ("knowledge_get", "id")] {
        assert!(names["data"].as_array().unwrap().iter().any(|n| n == name));
        let schema = s.ok(&["tools", name]);
        assert!(schema["data"]["inputSchema"]["properties"][field].is_object());
    }
    let found = s.ok(&["tool", "knowledge_search", r#"{"query":"T001"}"#]);
    let entry = s.ok(&["tool", "knowledge_get", r#"{"id":"T001"}"#]);
    assert_eq!(found["changed"], false);
    assert_eq!(entry["changed"], false);
    assert_eq!(
        found["data"],
        s.ok(&["knowledge", "search", "T001"])["data"]
    );
    assert_eq!(entry["data"], s.ok(&["knowledge", "get", "T001"])["data"]);
}

#[test]
fn knowledge_kind_filter_and_input_errors_leave_the_project_untouched() {
    let s = Studio::new();
    s.start();
    let before = s.ok(&["snapshot"]);
    let found = s.ok(&["knowledge", "search", "--kind=technique"]);
    let results = found["data"]["results"].as_array().unwrap();
    assert_eq!(results.len(), 5);
    assert!(results.iter().all(|hit| hit["kind"] == "technique"));
    for args in [
        &["knowledge", "search"][..],
        &["knowledge", "search", "--kind", "unknown"],
        &["knowledge", "search", "kick", "--limit", "many"],
        &["knowledge", "search", "kick", "--limit", "11"],
        &["knowledge", "get"],
        &["knowledge", "get", "T001", "--kind", "technique"],
    ] {
        assert_eq!(s.expect(args, 2)["changed"], false);
    }
    assert_eq!(s.ok(&["snapshot"]), before);
}

#[test]
fn stdio_mcp_shares_state_with_cli() {
    let s = Studio::new();
    with_mcp(&s, |rpc| {
        let list = rpc(2, "tools/list", json!({}));
        assert!(
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "daw_command")
        );
        let new = rpc(
            3,
            "tools/call",
            json!({"name":"daw_command","arguments":{"argv":["project","new","Moon"]}}),
        );
        assert_eq!(new["structuredContent"]["ok"], true, "{new}");
        s.ok(&["track", "add", "Piano"]);
        let edited = rpc(
            4,
            "tools/call",
            json!({"name":"daw_apply","arguments":{"operations":["gain @t1 -4dB","pan @t1 0.1"],"rev":1,"epoch":1}}),
        );
        assert_eq!(edited["structuredContent"]["rev"], 2, "{edited}");
        let stale = rpc(
            5,
            "tools/call",
            json!({"name":"daw_command","arguments":{"argv":["undo"],"rev":1}}),
        );
        assert_eq!(stale["isError"], true, "{stale}");
        assert_eq!(stale["structuredContent"]["code"], 12);
        let snap = rpc(
            6,
            "tools/call",
            json!({"name":"daw_snapshot","arguments":{}}),
        );
        assert!(
            snap["structuredContent"]["data"]["text"]
                .as_str()
                .unwrap()
                .contains("Piano")
        );
        s.ok(&["undo", "--rev", "2"]);
        let tuned = rpc(
            7,
            "tools/call",
            json!({"name":"daw_command","arguments":{"argv":["vocal","tune","@t1"],"rev":3,"epoch":1}}),
        );
        let data = &tuned["structuredContent"]["data"];
        assert_eq!(data["params"]["retune"], 50.0, "{tuned}");
        assert_eq!(data["params"]["humanize"], 40.0);
        assert_eq!(
            s.ok(&["inspect", "@f1"])["data"]["key"],
            "builtin:pitch_correct"
        );
    });
}

#[test]
fn catalog_before_first_session_and_repeatable_desktop_merge() {
    let s = Studio::new();
    let devices = s.ok(&[
        "plugin",
        "list",
        "--format",
        "builtin",
        "--query",
        "Poly Synth",
    ]);
    let device = devices["data"]["devices"][0]["id"].as_str().unwrap();
    assert!(
        s.ok(&["project", "list"])["data"]["sessions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    s.start();
    s.ok(&["track", "add", "Lead", "--instrument", device]);
    s.ok(&["project", "save", "working.cdz"]);
    s.ok(&["mix", "mute", "@t1", "on"]);
    s.expect(
        &[
            "project",
            "replace",
            "working.cdz",
            "--rev",
            "1",
            "--epoch",
            "1",
        ],
        12,
    );
    s.ok(&[
        "project",
        "replace",
        "working.cdz",
        "--rev",
        "2",
        "--epoch",
        "1",
    ]);
    assert_eq!(s.ok(&["inspect", "@t1"])["data"]["mute"], false);
    s.ok(&["undo"]);
    assert_eq!(s.ok(&["inspect", "@t1"])["data"]["mute"], true);
}

#[test]
fn snapshot_during_uncommitted_edit_and_recovery() {
    let s = Studio::new();
    s.start();
    let original = s.ok(&["snapshot"]);
    {
        let conn = rusqlite::Connection::open(s.0.path().join("studio.sqlite3")).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM sessions; DELETE FROM revisions;")
            .unwrap();
        assert_eq!(s.ok(&["snapshot"]), original);
        let entry = s.ok(&["tool", "knowledge_get", r#"{"id":"T001"}"#]);
        assert_eq!(entry["rev"], original["rev"]);
        assert_eq!(entry["changed"], false);
        // Closing the connection before COMMIT must leave all tables intact.
    }
    assert_eq!(s.ok(&["snapshot"]), original);
    s.ok(&["track", "add", "Lead", "--rev", "0"]);
}

#[test]
fn unicode_working_directory_allows_reads_and_idempotent_edits() {
    // Include a combining accent and spaces, as in paths returned by macOS.
    check_working_directory("Pro\u{301}ba 音 01".as_ref());
}

// APFS rejects invalid UTF-8 at mkdir, before the CLI can run.
#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn non_utf8_working_directory_allows_reads_and_idempotent_edits() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    check_working_directory(OsStr::from_bytes(b"take-\xff"));
}

fn check_working_directory(name: &std::ffi::OsStr) {
    let s = Studio::new();
    s.start();
    let dir = s.0.path().join(name);
    std::fs::create_dir(&dir).unwrap();
    let run = |argv: &[&str]| {
        let output = s.cli().current_dir(&dir).args(argv).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let args = ["track", "add", "Vocal", "--request-id", "my-recording"];
    assert_eq!(run(&args), run(&args));
    assert_eq!(run(&["snapshot"])["data"]["track_count"], 1);
    s.expect(&args, 12);
}
