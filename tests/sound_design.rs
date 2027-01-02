//! Public MCP and CLI clients share a revision-checked sound design session.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn with_studio(
    test: impl FnOnce(
        &std::path::Path,
        &dyn Fn(&str) -> Value,
        &mut dyn FnMut(&str, &Value, u8) -> Value,
    ),
) {
    let dir = tempfile::tempdir().unwrap();
    let presets = dir.path().join("presets");
    let process = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agent-daw"));
        cmd.current_dir(dir.path())
            .env("AGENT_DAW_HOME", dir.path())
            .env("CADENZA_PRESET_DIR", &presets)
            .env("CADENZA_FACTORY_SAMPLES", dir.path().join("factory"));
        cmd
    };
    let cli = |line: &str| {
        let output = process()
            .arg("--json")
            .args(shell_words::split(line).unwrap())
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{line}: {reply}");
        reply
    };
    let mut child = process()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    {
        let mut id = 0;
        let mut rpc = |method: &str, params: Value| {
            id += 1;
            let mut request = json!({"jsonrpc":"2.0","method":method,"params":params});
            if method == "notifications/initialized" {
                writeln!(writer, "{request}").unwrap();
                return Value::Null;
            }
            request["id"] = json!(id);
            writeln!(writer, "{request}").unwrap();
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0, "{request}");
                let mut out: Value = serde_json::from_str(&line).unwrap();
                if out["id"] == id {
                    assert!(out.get("error").is_none(), "{out}");
                    return out["result"].take();
                }
            }
        };
        rpc(
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},
            "clientInfo":{"name":"keys","version":"1"}}),
        );
        rpc("notifications/initialized", json!({}));
        let mut call = |tool: &str, args: &Value, code: u8| {
            let mut out = rpc("tools/call", json!({"name":tool,"arguments":args}));
            assert_eq!(out["isError"], code != 0, "{out}");
            let reply = out["structuredContent"].take();
            if code != 0 {
                assert_eq!(reply["code"], code, "{reply}");
            }
            reply
        };

        test(dir.path(), &cli, &mut call);
    }
    drop(writer);
    assert!(child.wait().unwrap().success());
}

#[test]
fn keep_the_selected_patch_across_clients() {
    with_studio(|dir, cli, call| {
        let presets = dir.join("presets");
        // No project yet. Both the CLI and the server can discover factory sounds.
        let devices =
            cli(r#"tool list_devices '{"query":"Warm Keys","source":"builtin","compact":true}'"#);
        assert!(devices["data"].to_string().contains("instrument_rack"));
        let info = call(
            "daw_command",
            &json!({"argv":["tool","get_device_info",
            r#"{"device":"vintage","param_query":"wow"}"#]}),
            0,
        );
        assert!(info["data"].to_string().contains("Gentle Tape"));
        cli("project new Verse");
        let applied = call(
            "daw_apply",
            &json!({"epoch":1,"rev":0,"operations":[
                "track add Keys --instrument builtin:instrument_rack --preset 'Warm Keys'",
                "fx add @t1 builtin:vintage --preset 'Gentle Tape'",
                "midi clip add @t1 --length 4 --note 60,0,1,80 --note 67,0,1,69",
                r#"tool set_device_params '{"track_id":"@t1","device_id":"@i1","params":{"ep_level":-18}}'"#
            ]}),
            0,
        );
        assert_eq!(applied["rev"], 1);
        let ep = || cli("inspect @i1 --params ep_level")["data"]["params"][0].take();
        assert!(ep()["macro_target_code"].is_u64());
        assert_eq!(ep()["value"], -18.0);
        assert_eq!(cli("fx set @f1 wow 8")["rev"], 2);

        // A stale client or a failed batch must not publish the wrong version.
        let args = json!({"track_id":"@t1","device_id":"@i1","name":"Verse Keys"}).to_string();
        let mut save = json!({"epoch":1,"rev":1,"argv":["tool","save_preset",args]});
        call("daw_command", &save, 12);
        call(
            "daw_apply",
            &json!({"epoch":1,"rev":2,"operations":[
                "fx set @i1 ep_level -24",format!("tool save_preset '{args}'")
            ]}),
            2,
        );
        assert!(!presets.exists());
        assert_eq!(ep()["value"], -18.0);

        save["rev"] = json!(2);
        save["request_id"] = json!("save-verse");
        let saved = call("daw_command", &save, 0);
        assert_eq!(saved["rev"], 2);
        assert_eq!(call("daw_command", &save, 0), saved);
        let render = |name| {
            cli(&format!(
                "render {name} --start 0 --end 4 --target-lufs -20 --strict"
            ));
            let mut file = hound::WavReader::open(dir.join(name)).unwrap();
            let samples: Vec<_> = file.samples::<f32>().map(Result::unwrap).collect();
            assert!(samples.iter().all(|v| v.is_finite() && v.abs() < 1.0));
            assert!(samples.iter().any(|v| v.abs() > 0.01));
            samples
        };
        let a = render("A.wav");
        cli("fx set @i1 ep_level -24");
        let b = render("B.wav");
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(b).any(|(x, y)| (x - y).abs() > 0.0001));
        cli(
            r#"tool load_preset '{"track_id":"@t1","device_id":"@i1","source":"user","name":"Verse Keys"}'"#,
        );
        assert_eq!(ep()["value"], -18.0);
        let recalled = render("Recall.wav");
        assert_eq!(a.len(), recalled.len());
        assert!(a.iter().zip(recalled).all(|(x, y)| (x - y).abs() < 0.00001));
        cli("undo");
        assert_eq!(ep()["value"], -24.0);
        cli("redo");
        assert_eq!(ep()["value"], -18.0);
        assert_eq!(
            cli("inspect @f1 --params wow")["data"]["params"][0]["value"],
            8.0
        );
    });
}

#[test]
fn pocket_and_shared_studio_room_are_one_public_edit() {
    with_studio(|_, cli, call| {
        cli("project new Quartet");
        let setup = call(
            "daw_apply",
            &json!({"epoch":1,"rev":0,"operations":[
                "track add Kit --instrument builtin:drum_designer --preset 'Live Pocket'",
                "track add Keys --instrument builtin:instrument_rack --preset 'Room Keys'",
                "track add Bass --instrument builtin:hybrid_synth --preset 'Finger Bass'",
                "track add Lead --instrument builtin:hybrid_synth --preset 'Felt Upright'",
                "midi clip add @t1 --length 4 --note 36,0,0.2,110 --note 42,0.5,0.1,56 --note 38,1,0.2,95",
                "midi clip add @t2 --length 4 --note 60,0,1,73 --note 64,0,1,66 --note 67,0,1,81",
                "midi clip add @t3 --length 4 --note 36,0,0.8,101 --note 43,1,0.5,75",
                "midi clip add @t4 --length 4 --note 72,0.5,0.25,85 --note 76,1,0.8,65"
            ]}),
            0,
        );
        assert_eq!(setup["rev"], 1);
        let project = || cli("tool get_project")["data"].take();
        let notes =
            || [1, 2, 3, 4].map(|i| cli(&format!("inspect @c{i} --notes"))["data"]["notes"].take());
        let before = (project(), notes());
        let batch = json!({"epoch":1,"rev":1,"operations":[
            "humanize apply @c1 --profile pocket_drums --seed 41 --amount 0.6",
            "humanize apply @c2 --profile pocket_keys --seed 41 --amount 0.55",
            "humanize apply @c3 --profile pocket_bass --seed 41 --amount 0.45",
            "humanize apply @c4 --profile pocket_melody --seed 41 --amount 0.65",
            "track add Room --type bus",
            "fx add @b1 builtin:studio_room --preset 'Intimate Studio'",
            "fx set @f1 mix 100",
            "mix send @t1 @b1 -18dB --post",
            "mix send @t2 @b1 -16dB --post",
            "mix send @t3 @b1 -26dB --post",
            "mix send @t4 @b1 -19dB --post"
        ]});
        // Even a stale last source must discard the preceding performances and routing.
        let mut bad = batch.clone();
        bad["operations"][10] = json!("mix send @t99 @b1 -19dB --post");
        let failed = call("daw_apply", &bad, 11);
        assert!(
            failed["error"].as_str().unwrap().contains("op=11"),
            "{failed}"
        );
        assert_eq!((project(), notes()), before);

        let applied = call("daw_apply", &batch, 0);
        assert_eq!(applied["rev"], 2);
        let after = (project(), notes());
        let tracks = after.0["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 5);
        let bus = &tracks[4];
        assert_eq!(bus["kind"], "bus");
        assert_eq!(bus["inserts"][0]["kind"], "builtin:studio_room");
        assert_eq!(bus["inserts"][0]["params"]["mix"], 100.0);
        for (i, source) in tracks[..4].iter().enumerate() {
            assert_ne!(before.1[i], after.1[i]);
            assert_eq!(
                before.1[i].as_array().unwrap().len(),
                after.1[i].as_array().unwrap().len()
            );
            assert_eq!(source["instrument"], before.0["tracks"][i]["instrument"]);
            assert_eq!(source["output"], "master");
            assert_eq!(source["sends"].as_array().unwrap().len(), 1);
            assert_eq!(source["sends"][0]["target"], bus["id"]);
            assert_eq!(source["sends"][0]["pre_fader"], false);
        }
        call("daw_apply", &batch, 12);
        cli("undo");
        assert_eq!((project(), notes()), before);
        cli("redo");
        assert_eq!((project(), notes()), after);
    });
}
