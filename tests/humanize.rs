//! Humanization through the CLI and an MCP stdio server sharing one session.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use tempfile::TempDir;

struct Song(TempDir);

impl Song {
    fn new() -> Self {
        let song = Self(tempfile::tempdir().unwrap());
        song.cli("project new Pocket --tempo 120");
        song.cli(
            "apply --atomic --op 'track add Keys --instrument builtin:electric_piano' \
             --op 'midi clip add @t1 --length 4 --note 60,0.25,0.25,90 --note 64,0.75,0.25,80 \
             --note 60,1.25,0.25,100 --note 67,1.75,0.15,87' --op 'clip duplicate @c1 --at 4'",
        );
        song
    }

    fn process(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agent-daw"));
        cmd.current_dir(self.0.path())
            .env("AGENT_DAW_HOME", self.0.path());
        cmd
    }

    fn cli(&self, command: &str) -> Value {
        let out = self
            .process()
            .arg("--json")
            .args(shell_words::split(command).unwrap())
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(out.status.success(), "{command}: {reply}");
        reply
    }

    fn notes(&self, clip: &str) -> Value {
        self.cli(&format!("inspect {clip} --notes"))["data"]["notes"].take()
    }
}

struct Mcp {
    child: Child,
    output: BufReader<ChildStdout>,
    id: u32,
}

impl Mcp {
    fn start(song: &Song) -> Self {
        let mut child = song
            .process()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut server = Self {
            child,
            output,
            id: 0,
        };
        server.rpc(
            "initialize",
            json!({
                "protocolVersion":"2025-11-25","capabilities":{},
                "clientInfo":{"name":"humanize-test","version":"1"}
            }),
        );
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}});
        writeln!(server.child.stdin.as_mut().unwrap(), "{ready}").unwrap();
        server
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        loop {
            let mut line = String::new();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "{request}");
            let mut reply: Value = serde_json::from_str(&line).unwrap();
            if reply["id"] == self.id {
                assert!(reply.get("error").is_none(), "{request}: {reply}");
                return reply["result"].take();
            }
        }
    }

    fn call(&mut self, name: &str, arguments: &Value, code: u8) -> Value {
        let mut result = self.rpc("tools/call", json!({"name":name,"arguments":arguments}));
        assert_eq!(result["isError"], code != 0, "{name} {arguments}: {result}");
        let body = result["structuredContent"].take();
        assert_eq!(body["ok"], code == 0, "{body}");
        if code != 0 {
            assert_eq!(body["code"], code, "{body}");
        }
        body
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        // wait closes the request pipe, allowing the server to exit.
        let _ = self.child.wait();
    }
}

#[test]
fn expressive_profiles_match_across_cli_and_mcp_without_editing() {
    let song = Song::new();
    let original = song.notes("@c1");
    let profiles = song.cli("humanize profiles");
    let profiles = profiles["data"]["profiles"].as_array().unwrap();
    let mut mcp = Mcp::start(&song);
    for profile in [
        "strumming",
        "winds",
        "bowing",
        "club_drums",
        "sub_bass",
        "pulse",
        "pads",
        "lead",
        "percussion",
    ] {
        let preset = profiles.iter().find(|p| p["profile"] == profile).unwrap();
        assert_eq!(preset["expression"], 0.0);
        let cli = song.cli(&format!(
            "humanize preview @c1 --profile {profile} --seed 37"
        ));
        let reply = mcp.call(
            "daw_humanize",
            &json!({"action":"preview","clip":"@c1","profile":profile,"seed":37}),
            0,
        );
        assert!(cli["data"]["stats"]["changed"].as_u64().unwrap() > 0);
        assert_eq!(cli["data"]["stats"]["expression_changed"], 0);
        assert_eq!(cli["data"], reply["data"]);
    }
    assert_eq!(original, song.notes("@c1"));
}

#[test]
fn scoped_preview_and_apply_use_clip_local_beats() {
    let song = Song::new();
    let mut expected = song.notes("@c2");
    let history = song.cli("history");
    let settings = "--profile natural --amount 1 --timing-ms 0 --velocity 0 --length-pct 0 \
                    --swing 0 --accents 0 --bias-ms 25";
    let preview = song.cli(&format!(
        "humanize preview @c2 --pitch 60 --from 1 --to 2 {settings}"
    ));
    assert_eq!(preview["changed"], false);
    assert_eq!(preview["data"]["stats"]["selected"], 1);
    assert_eq!(preview["data"]["stats"]["changed"], 1);
    assert!((preview["data"]["stats"]["max_shift_ms"].as_f64().unwrap() - 25.0).abs() < 1e-6);
    assert_eq!(song.notes("@c2"), expected);
    assert_eq!(song.cli("history"), history);
    let unchanged = song.cli("humanize apply @c2 --amount 0");
    assert_eq!(unchanged["changed"], false);
    assert_eq!(unchanged["data"]["stats"]["changed"], 0);

    let applied = song.cli(&format!(
        "humanize apply @c2 --id @n7 {settings} --epoch 1 --rev 1"
    ));
    assert_eq!(applied["data"]["changes"], preview["data"]["changes"]);
    // At 120 BPM +25 ms is exactly 48 ticks (+0.05 beat).
    expected[2]["start"] = json!(1.30);
    assert_eq!(song.notes("@c2"), expected);
}

#[test]
fn cli_help_lists_the_registered_humanize_profiles_without_a_session() {
    let song = Song(tempfile::tempdir().unwrap());
    let help = song.process().arg("--help").output().unwrap();
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    let profiles = text
        .split_once("Humanize MIDI")
        .unwrap()
        .1
        .split_once("Profiles:")
        .unwrap()
        .1
        .split_once("Scope:")
        .unwrap()
        .0;
    let registered = song.cli("humanize profiles");
    let names = registered["data"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["profile"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        profiles.split(',').map(str::trim).collect::<Vec<_>>(),
        names
    );
    let page = song.cli("humanize profiles --offset 15 --limit 3");
    assert_eq!(page["data"]["total"], names.len());
    assert_eq!(page["data"]["next_offset"], 18);
    assert_eq!(page["data"]["text"], "club_drums, sub_bass, pulse");
    let end = song.cli("humanize profiles --offset 18 --limit 3");
    assert!(end["data"]["next_offset"].is_null());
    assert_eq!(end["data"]["text"], "pads, lead, percussion");
}

#[test]
fn pocket_roles_round_trip_through_cli_and_mcp_and_undo_the_auditioned_take() {
    let song = Song::new();
    let profiles = song.cli("humanize profiles");
    let mut mcp = Mcp::start(&song);
    let tools = mcp.rpc("tools/list", json!({}));
    let schema = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "daw_humanize")
        .unwrap()["inputSchema"]
        .to_string();
    let before = song.notes("@c2");
    let mut choice = Value::Null;
    for role in [
        "pocket_drums",
        "pocket_keys",
        "pocket_bass",
        "pocket_melody",
    ] {
        assert!(schema.contains(role));
        let preset = profiles["data"]["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["profile"] == role)
            .unwrap();
        let preview = song.cli(&format!("humanize preview @c2 --profile {role} --pitch 60"));
        assert_eq!(preview["data"]["settings"], *preset);
        let comparison = mcp.call(
            "daw_humanize",
            &json!({
                "action":"compare","clip":"@c2","pitch":60,"profile":role,
                "amount":0.0,"b_profile":role,"b_seed":7
            }),
            0,
        );
        assert_eq!(comparison["data"]["a"]["stats"]["changed"], 0);
        let b = &comparison["data"]["b"];
        assert_eq!(b["stats"]["selected"], 2);
        assert_eq!(b, &preview["data"]);
        if role == "pocket_keys" {
            choice = b.clone();
        }
    }
    let custom = mcp.call(
        "daw_humanize",
        &json!({"action":"preview","clip":"@c2","profile":"pocket_drums",
                "snare_ms":-3.5,"protect_downbeat":false}),
        0,
    );
    assert_eq!(custom["data"]["settings"]["snare_ms"], -3.5);
    assert_eq!(custom["data"]["settings"]["protect_downbeat"], false);
    assert_eq!(song.notes("@c2"), before);
    let result = mcp.call("daw_humanize", &choice["apply"], 0);
    assert_eq!(result["data"]["changes"], choice["changes"]);
    assert_eq!(result["rev"], 2);
    let after = song.notes("@c2");
    assert_ne!(before, after);
    assert_eq!(before[1], after[1]);
    assert_eq!(before[3], after[3]);
    song.cli("undo");
    assert_eq!(song.notes("@c2"), before);
}

#[test]
fn legacy_humanize_retains_beat_timing_and_seed_sequence() {
    let song = Song::new();
    let old = song.cli("midi humanize @c1 --timing 0.1 --velocity 10 --seed 13");
    assert_eq!(old["data"]["seed"], 13);
    let notes = song.notes("@c1");
    assert_eq!(notes[0]["start"], 292.0 / 960.0);
    assert_eq!(notes[0]["velocity"], 87);
    assert_eq!(notes[3]["start"], 1723.0 / 960.0);
    assert_eq!(notes[3]["velocity"], 85);
}

#[test]
fn paging_preserves_the_plan_and_a_seed_only_comparison_keeps_all_controls() {
    let song = Song::new();
    let options = "@c1 --profile guitar --bias-ms -25 --seed 44 \
                   --anchor 0.75 --preserve 0.2 --phrase 0.5 --expression 0.3";
    let all = song.cli(&format!("humanize preview {options}"));
    let page = song.cli(&format!(
        "humanize compare {options} --b-seed 45 --limit 2 --offset 1"
    ));
    let a = &page["data"]["a"];
    let b = &page["data"]["b"];
    let changes = all["data"]["changes"].as_array().unwrap();
    assert_eq!(a["changes"], json!(&changes[1..3]));
    assert_eq!(a["next_offset"], 3);
    assert_eq!(a["stats"], all["data"]["stats"]);
    assert_eq!(a["apply"], all["data"]["apply"]);
    let mut settings = a["settings"].clone();
    settings["seed"] = json!(45);
    assert_eq!(b["settings"], settings);
    assert_ne!(a["changes"], b["changes"]);
    assert!(page["data"].get("audio").is_none());
}

#[test]
fn track_velocity_variation_is_visible_and_leaves_midi_intact() {
    let song = Song::new();
    let before = song.notes("@c1");
    let track = || song.cli("inspect @t1")["data"].take();
    let compact = || {
        song.cli("snapshot --compact")["data"]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(track().get("velocity_variation").is_none());
    assert!(!compact().contains("velocity_variation"));

    let update = song.cli("track update @t1 --velocity-variation 25");
    assert_eq!(update["changed"], true);
    assert_eq!(track()["velocity_variation"], 25);
    assert_eq!(
        song.cli("snapshot")["data"]["tracks"][0]["velocity_variation"],
        25
    );
    assert!(compact().contains("velocity_variation=25%"));
    let diff = song.cli("diff --since 1");
    assert_eq!(
        diff["data"]["changes"],
        json!([
            {"op":"change","ref":"@t1","fields":{"velocity_variation":25}}
        ])
    );
    assert_eq!(song.notes("@c1"), before);

    song.cli("track update @t1 --velocity-variation 0");
    assert!(track().get("velocity_variation").is_none());
    song.cli("undo");
    assert_eq!(track()["velocity_variation"], 25);
    song.cli("undo");
    assert!(track().get("velocity_variation").is_none());
    assert_eq!(song.notes("@c1"), before);
}

#[test]
fn timing_protection_keeps_beats_and_nudges_without_quantizing() {
    let song = Song::new();
    song.cli(
        "midi clip add @t1 --start 8 --length 4 --note 60,1,0.2,90 \
         --note 62,1.26,0.2,80 --note 64,1.5,0.2,92",
    );
    let before = song.notes("@c3");
    let edit = song.cli(
        "humanize apply @c3 --bias-ms 25 --timing-ms 0 --velocity 0 --length-pct 0 \
         --accents 0 --anchor 1 --preserve 1 --phrase 0 --expression 0",
    );
    assert_eq!(edit["data"]["stats"]["changed"], 1);
    let after = song.notes("@c3");
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
    assert_eq!(after[2]["start"], 1.55);
}

#[test]
fn cli_and_mcp_compare_support_independent_controls_and_explicit_zeroes() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let tools = mcp.rpc("tools/list", json!({}));
    let properties = &tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "daw_humanize")
        .unwrap()["inputSchema"]["properties"];
    let cli = song.cli(
        "humanize compare @c1 --profile pads --anchor 0.25 --preserve 0.5 --phrase 0.75 \
         --expression 1 --b-anchor 0 --b-preserve 0 --b-phrase 0 --b-expression 0",
    );
    let args = json!({
        "action":"compare","clip":"@c1","profile":"pads",
        "anchor":0.25,"preserve":0.5,"phrase":0.75,"expression":1.0,
        "b_anchor":0.0,"b_preserve":0.0,"b_phrase":0.0,"b_expression":0.0
    });
    let result = mcp.call("daw_humanize", &args, 0);
    assert_eq!(result["data"], cli["data"]);
    for field in ["anchor", "preserve", "phrase", "expression"] {
        assert!(properties.get(field).is_some());
        assert!(properties.get(format!("b_{field}")).is_some());
        assert_eq!(result["data"]["a"]["apply"][field], args[field]);
        assert_eq!(result["data"]["b"]["apply"][field], 0.0);
    }
    let b = &result["data"]["b"];
    let applied = mcp.call("daw_humanize", &b["apply"], 0);
    assert_eq!(applied["data"]["settings"], b["settings"]);
    assert_eq!(applied["data"]["changes"], b["changes"]);
}

#[test]
fn expression_only_pages_apply_the_full_take_and_leave_authored_curves_intact() {
    let song = Song::new();
    song.cli(
        "midi clip add @t1 --start 8 --length 12 --note 60,0,3,92 \
         --note 64,4,3,88 --note 67,8,3,92",
    );
    song.cli("midi notes set @c3 @n11 --pressure 0,0.82");
    let curves =
        || song.cli("midi notes list @c3 --fields id,bend,pressure,timbre")["data"]["notes"].take();
    let original = curves();
    let mut mcp = Mcp::start(&song);
    let comparison = mcp.call(
        "daw_humanize",
        &json!({
            "action":"compare","clip":"@c3","profile":"lead","timing_ms":0,"velocity":0,
            "length_pct":0,"accents":0,"phrase":0,"b_expression":0.8,"limit":1
        }),
        0,
    );
    assert_eq!(comparison["data"]["a"]["stats"]["changed"], 0);
    let b = &comparison["data"]["b"];
    assert_eq!(b["stats"]["selected"], 3);
    assert_eq!(b["stats"]["changed"], 2);
    assert_eq!(b["stats"]["expression_changed"], 2);
    assert_eq!(b["next_offset"], 1);
    assert_eq!(b["changes"].as_array().unwrap().len(), 1);
    let second = song.cli(
        "humanize preview @c3 --profile lead --seed 8 --timing-ms 0 --velocity 0 \
         --length-pct 0 --accents 0 --phrase 0 --expression 0.8 --offset 1 --limit 1",
    );
    let page = &second["data"];
    assert_eq!(page["stats"], b["stats"]);
    assert_eq!(page["apply"], b["apply"]);
    assert!(page["next_offset"].is_null());
    assert_eq!(curves(), original);

    let applied = mcp.call("daw_humanize", &page["apply"], 0);
    let changes = &applied["data"]["changes"];
    assert_eq!(changes, &json!([b["changes"][0], page["changes"][0]]));
    let edited = curves();
    for i in 0..2 {
        let change = &changes[i];
        assert_eq!(change["id"], edited[i]["id"]);
        for field in ["start", "length", "velocity"] {
            assert_eq!(change["before"][field], change["after"][field]);
        }
        for field in ["bend", "pressure", "timbre"] {
            assert_eq!(change["before"][field], json!([]));
            assert!(!change["after"][field].as_array().unwrap().is_empty());
            assert_eq!(change["after"][field], edited[i][field]);
        }
    }
    assert_eq!(edited[2], original[2]);
    song.cli("undo");
    assert_eq!(curves(), original);
}

#[test]
fn typed_overrides_keep_zero_false_and_negative_values_and_never_expand_empty_scopes() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let before = song.notes("@c1");
    for bad in [
        json!({"clip":"@c1","ids":[],"action":"apply","epoch":1,"rev":1}),
        json!({"clip":"--home=unexpected","action":"preview"}),
        json!({"clip":"@c1","action":"apply","epoch":1,"rev":1,"b_velocity":0}),
        json!({"clip":"@c1","action":"compare","b_amount":-0.1}),
        json!({"clip":"@c1","action":"compare","b_anchor":-0.1}),
        json!({"clip":"@c1","action":"compare","b_preserve":1.01}),
        json!({"clip":"@c1","action":"compare","b_phrase":-1}),
        json!({"clip":"@c1","action":"compare","b_expression":2}),
        json!({"clip":"@c1","action":"preview","b_expression":0}),
        json!({"clip":"@c1","action":"compare","b_profile":"keys","b_snare_ms":12}),
        json!({"clip":"@c1","action":"compare","end":8}),
    ] {
        mcp.call("daw_humanize", &bad, 2);
    }
    let reply = mcp.call(
        "daw_humanize",
        &json!({
            "action":"compare","clip":"@c1","profile":"boom_bap","amount":0.0,
            "b_seed":0,"b_amount":1.0,"b_timing_ms":0,"b_velocity":0,"b_bias_ms":-25,
            "b_swing":0,"b_accents":0,"b_length_pct":0,"b_strum_ms":0,"b_snare_ms":0,
            "b_protect_downbeat":false,"b_group_chords":false,
            "pitch":60,"from":0.25,"to":1.25
        }),
        0,
    );
    assert_eq!(song.notes("@c1"), before);
    assert_eq!(reply["data"]["a"]["stats"]["changed"], 0);
    let b = &reply["data"]["b"];
    assert_eq!(b["settings"]["seed"], 0);
    assert_eq!(b["settings"]["protect_downbeat"], false);
    assert_eq!(b["stats"]["changed"], 1);
    assert_eq!(b["changes"][0]["after"]["start"], 0.2);
    let applied = mcp.call("daw_humanize", &b["apply"], 0);
    assert_eq!(applied["data"]["changes"], b["changes"]);
    assert_eq!(applied["data"]["settings"], b["settings"]);
}

#[test]
fn malformed_controls_and_nonfinite_values_are_refused_before_saving() {
    let song = Song::new();
    let before = song.cli("history");
    for flags in [
        "--amount NaN",
        "--from inf",
        "--to 0",
        "--velocity 41",
        "--limit 0",
        "--timing-ms 61",
        "--anchor NaN",
        "--preserve 1.01",
        "--phrase -0.01",
        "--expression inf",
        "--anchor 0 --anchor 1",
        "--b-phrase 0.5",
        "--profile percussion --snare-ms 1",
        "--profile sub_bass --snare-ms 1",
        "--profile keys --profile guitar",
        "--snare-ms 1",
        "--profile drums",
        "--pitch 128",
        "--group-chords 0",
    ] {
        let result = song
            .process()
            .args(["--json", "humanize", "apply", "@c1"])
            .args(flags.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{flags}");
    }
    assert_eq!(song.cli("history"), before);
}

#[test]
fn mcp_compare_then_apply_returned_settings_with_preconditions() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let tools = mcp.rpc("tools/list", json!({}));
    assert!(
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "daw_humanize")
    );
    let before = song.notes("@c1");
    let history = song.cli("history");
    let settings = json!({
        "profile":"boom_bap","seed":7,"amount":0.85,"timing_ms":4.0,"velocity":5,
        "snare_ms":15.0,"swing":0.22,"bias_ms":-2.0,"length_pct":3.0,"accents":0.5,
        "strum_ms":10.0,"group_chords":true,"protect_downbeat":true
    });
    let mut args = settings.clone();
    args["action"] = json!("preview");
    args["clip"] = json!("@c1");
    args["ids"] = json!(["@n1", "@n3"]);
    let preview = mcp.call("daw_humanize", &args, 0);
    assert_eq!(mcp.call("daw_humanize", &args, 0), preview);
    // Requests produced before the four new controls were introduced still
    // resolve to the original performance without any additional variation.
    let mut resolved = settings;
    for field in ["anchor", "preserve", "phrase", "expression"] {
        resolved[field] = json!(0.0);
    }
    assert_eq!(preview["data"]["settings"], resolved);
    assert_eq!(preview["data"]["stats"]["selected"], 2);
    assert_eq!(preview["data"]["stats"]["changed"], 2);
    assert_eq!(preview["data"]["changes"].as_array().unwrap().len(), 2);
    args["action"] = json!("compare");
    args["b_profile"] = json!("tight");
    args["b_seed"] = json!(77);
    let comparison = mcp.call("daw_humanize", &args, 0);
    let a = &comparison["data"]["a"];
    let b = &comparison["data"]["b"];
    assert_eq!(a["changes"], preview["data"]["changes"]);
    assert_eq!(a["settings"], preview["data"]["settings"]);
    assert_ne!(a["changes"], b["changes"]);
    assert_eq!(b["settings"]["profile"], "tight");
    assert_eq!(b["settings"]["seed"], 77);
    assert_eq!(comparison["changed"], false);
    assert_eq!(song.notes("@c1"), before);
    assert_eq!(song.cli("history"), history);

    // Submit the exact request returned for B, including its scope and revision.
    let mut edit = b["apply"].clone();
    assert_eq!(edit["ids"], args["ids"]);
    assert_eq!(edit["epoch"], comparison["epoch"]);
    assert_eq!(edit["rev"], comparison["rev"]);
    for key in ["epoch", "rev"] {
        let mut missing = edit.clone();
        missing.as_object_mut().unwrap().remove(key);
        mcp.call("daw_humanize", &missing, 2);
    }
    let mut empty = edit.clone();
    empty["ids"] = json!([]);
    mcp.call("daw_humanize", &empty, 2);
    edit["request_id"] = json!("choose-b");
    let applied = mcp.call("daw_humanize", &edit, 0);
    assert_eq!(applied["rev"], 2);
    assert_eq!(applied["data"]["settings"], b["settings"]);
    assert_eq!(applied["data"]["changes"], b["changes"]);
    assert_eq!(applied["data"]["stats"], b["stats"]);
    assert_eq!(mcp.call("daw_humanize", &edit, 0), applied);
    edit["rev"] = applied["rev"].clone();
    edit["seed"] = json!(78);
    mcp.call("daw_humanize", &edit, 12); // reused key, different arguments
    edit["request_id"] = json!("another");
    edit["epoch"] = json!(0);
    mcp.call("daw_humanize", &edit, 11);
    edit["epoch"] = comparison["epoch"].clone();
    edit["rev"] = comparison["rev"].clone();
    mcp.call("daw_humanize", &edit, 12); // stale revision
    let mut expected = before;
    for change in b["changes"].as_array().unwrap() {
        let note = expected
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["ref"] == change["id"])
            .unwrap();
        assert!(note["ref"] == "@n1" || note["ref"] == "@n3");
        for field in ["start", "length", "velocity"] {
            assert_eq!(note[field], change["before"][field]);
            note[field] = change["after"][field].clone();
        }
    }
    assert_eq!(song.notes("@c1"), expected);
    assert_eq!(song.cli("history")["rev"], 2);
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn cli_and_mcp_publish_complete_exports_and_refuse_reuse() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let folder = song.0.path().join("Sesja łódzka");
    let take = "Sesja łódzka/A B";
    let args = json!({"action":"compare","clip":"@c1","out":take,"start":0,"end":2});
    let result = mcp.call("daw_humanize", &args, 0);
    assert_eq!(
        result["data"]["audio"]["files"].as_array().unwrap().len(),
        3
    );
    let stems = song.cli("export stems 'Sesja łódzka/Stems' --include-mixdown --end 2");
    assert_eq!(stems["data"]["files"].as_array().unwrap().len(), 2);
    let flac = mcp.call(
        "daw_command",
        &json!({"argv":[
            "export","stems","Sesja łódzka/Flac","--format","flac","--name","NUL","--end","2"
        ]}),
        0,
    );
    let file = song
        .0
        .path()
        .join(flac["data"]["files"][0]["path"].as_str().unwrap());
    assert_eq!(file.extension().unwrap(), "flac");
    assert!(file.is_file());
    song.cli("humanize compare @c1 --start 0 --end 2 --out 'Sesja łódzka/CLI'");
    song.cli("render 'Sesja łódzka/Mix.wav' --end 2");
    let mix = folder.join("Mix.wav");
    let original = std::fs::read(&mix).unwrap();
    mcp.call(
        "daw_command",
        &json!({"argv":["render","Sesja łódzka/Mix.wav","--end","1"]}),
        30,
    );
    assert_eq!(std::fs::read(mix).unwrap(), original);
    mcp.call(
        "daw_command",
        &json!({"argv":["export","stems","Sesja łódzka/Stems"]}),
        30,
    );
    mcp.call("daw_humanize", &args, 30);
    assert_eq!(folder.join("Stems").read_dir().unwrap().count(), 2);
    assert_eq!(folder.join("A B").read_dir().unwrap().count(), 3);
    assert_eq!(folder.join("CLI").read_dir().unwrap().count(), 3);
    assert_eq!(folder.read_dir().unwrap().count(), 5);
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn compare_publishes_three_distinct_level_matched_takes_without_editing() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let before = song.cli("inspect @c1 --notes");
    let args = json!({"argv":[
        "humanize","compare","@c1","--profile","natural","--timing-ms","0","--bias-ms","40",
        "--b-profile","tight","--b-seed","77","--start","0","--end","2","--out","Takes"
    ]});
    let comparison = mcp.call("daw_command", &args, 0);
    let audio = &comparison["data"]["audio"];
    assert_eq!(audio["frames"], 48_000);
    assert_eq!(audio["files"].as_array().unwrap().len(), 3);
    let target = audio["target_lufs"].as_f64().unwrap();
    let [original, a, b] = ["original", "a", "b"].map(|variant| {
        let report = audio["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["variant"] == variant)
            .unwrap();
        let file = song.0.path().join(format!("Takes/{variant}.wav"));
        let mut wav = hound::WavReader::open(file).unwrap();
        assert_eq!(wav.spec().sample_rate, 48_000);
        assert_eq!(wav.spec().channels, 2);
        assert_eq!(wav.duration(), 48_000);
        let pcm: Vec<_> = wav.samples::<f32>().map(Result::unwrap).collect();
        let (frames, remainder) = pcm.as_chunks::<2>();
        assert!(remainder.is_empty());
        let (left, right): (Vec<_>, Vec<_>) = frames.iter().map(|&[l, r]| (l, r)).unzip();
        let mut analyzer = cadenza_analysis::Analyzer::new(48_000);
        analyzer.push(&left, &right);
        let levels = analyzer.finish();
        assert!((f64::from(levels.lufs_integrated) - target).abs() <= 0.051);
        assert!(levels.true_peak_db <= -1.0);
        assert_eq!(report["clipped_samples"], 0);
        assert!(
            (report["lufs_integrated"].as_f64().unwrap() - f64::from(levels.lufs_integrated)).abs()
                < 0.001
        );
        pcm
    });
    assert!(a != b && original != a && original != b);
    // At 120 BPM the first attack is at 125 ms. Only A delays it another 40 ms.
    let attack = |take: &[f32]| take.iter().position(|v| v.abs() > 0.0001).unwrap() / 2;
    assert!(attack(&a).abs_diff(attack(&original) + 1_920) < 48);
    assert!(attack(&b).abs_diff(attack(&original)) < 240);
    mcp.call("daw_command", &args, 30);
    assert_eq!(song.cli("inspect @c1 --notes"), before);
}

#[test]
fn multi_clip_batch_is_atomic_and_undoable() {
    let song = Song::new();
    let mut mcp = Mcp::start(&song);
    let clips = || [song.notes("@c1"), song.notes("@c2")];
    let before = clips();
    let mut batch = json!({"epoch":1,"rev":1,"operations":[
        "humanize apply @c1 --profile keys --seed 10 --id @n1 --id @n2",
        "humanize apply @c2 --profile guitar --seed 11 --id @n1"
    ]});
    // Independent clip copies may share internal note IDs. Short refs stay clip-scoped.
    let error = mcp.call("daw_apply", &batch, 11);
    assert!(error["error"].as_str().unwrap().contains("op=2"));
    assert_eq!(clips(), before);
    mcp.call(
        "daw_command",
        &json!({"argv":["humanize","apply","@c1","--pitch","42"]}),
        2,
    );
    assert_eq!(clips(), before);
    batch["operations"][1] = json!("humanize compare @c2 --out forbidden");
    mcp.call("daw_apply", &batch, 2);
    assert!(!song.0.path().join("forbidden").exists());
    batch["operations"][1] = json!("humanize apply @c2 --profile guitar --seed 11");
    let committed = mcp.call("daw_apply", &batch, 0);
    assert_eq!(committed["rev"], 2);
    let after = clips();
    assert_ne!(after[0], before[0]);
    assert_ne!(after[1], before[1]);
    assert_eq!(after[0][2], before[0][2]);
    assert_eq!(after[0][3], before[0][3]);
    song.cli("undo");
    assert_eq!(clips(), before);
    song.cli("redo");
    assert_eq!(clips(), after);
}
