//! Each CLI call reloads the same isolated session in a new process.
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

struct Studio(TempDir);

impl Studio {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn expect(&self, args: &[&str], code: i32) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
            .current_dir(self.0.path())
            .args(["--json", "--home"])
            .arg(self.0.path().join("state"))
            .args(args)
            .output()
            .unwrap();
        let result: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{args:?} returned {output:?}"));
        assert_eq!(
            output.status.code(),
            Some(code),
            "{args:?} returned {result}"
        );
        assert_eq!(result["ok"], code == 0, "{result}");
        if code != 0 {
            assert_eq!(result["code"], code);
            assert_eq!(result["changed"], false);
        }
        result
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.expect(args, 0)
    }

    fn start(&self) {
        self.ok(&[
            "project", "new", "Fixture", "--tempo", "120", "--meter", "4/4",
        ]);
    }

    fn project(&self) -> Value {
        self.ok(&["tool", "get_project"])["data"].take()
    }

    // Both channels carry a 500 Hz tone, with different levels and polarity.
    fn tone(&self, name: &str, rate: u32, seconds: u32, amplitude: f32) {
        let spec = WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut wav = WavWriter::create(self.0.path().join(name), spec).unwrap();
        let period = rate / 500;
        for i in 0..rate * seconds {
            let x = amplitude * (std::f32::consts::TAU * (i % period) as f32 / period as f32).sin();
            wav.write_sample(x).unwrap();
            wav.write_sample(-0.5 * x).unwrap();
        }
        wav.finalize().unwrap();
    }
}

#[test]
fn production_inserts_are_discoverable_and_persist_in_order() {
    let s = Studio::new();
    let list = s.ok(&["plugin", "list", "--format", "builtin", "--role", "effect"]);
    let catalog = list["data"]["devices"].as_array().unwrap();
    s.start();
    s.ok(&["track", "add", "Percussion", "--type", "audio"]);
    let effects = [
        ("builtin:transient_shaper", "sustain"),
        ("builtin:rate_reducer", "rate"),
        ("builtin:amp_cab", "cab_on"),
        ("builtin:multiband_saturator", "high_drive"),
        ("builtin:resonant_saturator", "feedback"),
    ];
    for (key, control) in effects {
        let entry = catalog
            .iter()
            .find(|row| row["key"] == key)
            .unwrap_or_else(|| panic!("missing {key}"));
        let added = s.ok(&["fx", "add", "@t1", entry["id"].as_str().unwrap()]);
        let device = added["data"]["device"].as_str().unwrap();
        let info = s.ok(&["inspect", device, "--params"]);
        assert_eq!(info["data"]["key"], key);
        assert!(
            info["data"]["params"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["key"] == control && p["automatable"] == true),
            "{info}"
        );
    }
    let chain = s.ok(&["inspect", "@t1", "--fx"]);
    let inserts = chain["data"]["inserts"].as_array().unwrap();
    assert_eq!(inserts.len(), effects.len());
    for (insert, (key, _)) in inserts.iter().zip(effects) {
        assert_eq!(insert["kind"], key);
    }
}

#[test]
fn print_records_four_processed_bars_once_and_undo_keeps_the_file_for_redo() {
    let s = Studio::new();
    s.tone("part.wav", 24_000, 8, 0.5);
    s.start();
    s.ok(&["audio", "import", "part.wav", "--at", "4"]);
    s.ok(&["fx", "add", "master", "builtin:gain"]);
    let setup = s.ok(&["fx", "set", "@f1", "gain", "-6dB"]);
    let before = s.project();
    let rev = setup["rev"].to_string();
    let args = json!({
        "start_bar": 2, "end_bar": 5, "sample_rate": 24000,
        "output_dir": "prints", "name": "Processed copy"
    })
    .to_string();
    let print = [
        "tool",
        "print_mix",
        &args,
        "--request-id",
        "capture",
        "--rev",
        &rev,
    ];
    let result = s.ok(&print);
    assert_eq!(result["changed"], true);
    assert_eq!(result["rev"], setup["rev"].as_u64().unwrap() + 1);
    // The original revision is now stale. The stored receipt must win.
    assert_eq!(s.ok(&print), result);
    let data = &result["data"];
    assert_eq!(data["muted"], true);
    assert_eq!(data["start_beat"], 4.0);
    assert_eq!(data["length_beats"], 16.0);
    assert_eq!(data["frames"], 192_000);
    let path = Path::new(data["path"].as_str().unwrap());
    let folder = s.0.path().join("prints");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(
        path.parent().unwrap().canonicalize().unwrap(),
        folder.canonicalize().unwrap()
    );
    let mut wav = WavReader::open(path).unwrap();
    assert_eq!(wav.spec().sample_format, SampleFormat::Float);
    assert_eq!(wav.spec().sample_rate, 24_000);
    assert_eq!(wav.spec().channels, 2);
    assert_eq!(wav.duration(), 192_000);
    // The first crest after one second must include the master insert.
    wav.seek(24_012).unwrap();
    let mut samples = wav.samples::<f32>();
    let expected = 0.5 * 10.0_f32.powf(-6.0 / 20.0);
    assert!((samples.next().unwrap().unwrap() - expected).abs() < 1e-4);
    assert!((samples.next().unwrap().unwrap() + expected * 0.5).abs() < 1e-4);
    let after = s.project();
    assert_eq!(after["tracks"].as_array().unwrap().len(), 2);
    let track = &after["tracks"][1];
    assert_eq!(track["id"], data["track_id"]);
    assert_eq!(track["mute"], true);
    assert_eq!(track["clips"][0]["id"], data["clip_id"]);
    assert_eq!(track["clips"][0]["start_beats"], 4.0);
    assert_eq!(track["clips"][0]["length_beats"], 16.0);
    s.ok(&["undo"]);
    assert_eq!(s.project(), before);
    assert!(path.is_file());
    s.ok(&["redo"]);
    assert_eq!(s.project(), after);
}

#[test]
fn atomic_edits_reject_file_writers_before_any_output_and_roll_back() {
    let s = Studio::new();
    s.tone("part.wav", 48_000, 1, 0.25);
    s.start();
    s.ok(&["audio", "import", "part.wav"]);
    let before = s.ok(&["snapshot"]);
    for (tool, args) in [
        ("print_mix", json!({"output_dir":"out","end_beat":1})),
        (
            "analyze_album",
            json!({"output_dir":"out","paths":["part.wav"]}),
        ),
        (
            "preview_codec",
            json!({"output_dir":"out","path":"part.wav"}),
        ),
    ] {
        let op = format!("tool {tool} '{args}'");
        let failure = s.expect(
            &["apply", "--atomic", "--op", "gain @t1 -9dB", "--op", &op],
            2,
        );
        let error = failure["error"].as_str().unwrap();
        assert!(
            error.contains("op=2") && error.contains("cannot be batched"),
            "{error}"
        );
        assert!(!s.0.path().join("out").exists());
        assert_eq!(s.ok(&["snapshot"]), before);
    }
}

#[test]
fn album_analysis_needs_no_project_and_only_writes_a_new_directory_on_request() {
    let s = Studio::new();
    s.tone("quiet.wav", 24_000, 1, 0.1);
    s.tone("loud.wav", 48_000, 1, 0.4);
    let mut args = json!({
        "paths":["quiet.wav","loud.wav"], "target_lufs":-14.0, "true_peak_db":-2.0
    });
    let report = s.ok(&["tool", "analyze_album", &args.to_string()]);
    assert_eq!(report["epoch"], 0);
    assert_eq!(report["changed"], false);
    assert_eq!(report["data"]["outputs"], json!([]));
    let tracks = &report["data"]["tracks"];
    assert_eq!(tracks[0]["path"], "quiet.wav");
    assert_eq!(tracks[1]["path"], "loud.wav");
    assert_eq!(
        tracks[0]["shared"]["gain_db"],
        tracks[1]["shared"]["gain_db"]
    );
    assert_ne!(
        tracks[0]["independent"]["gain_db"],
        tracks[1]["independent"]["gain_db"]
    );
    let output = s.0.path().join("leveled");
    assert!(!output.exists());
    args["output_dir"] = json!("leveled");
    let payload = args.to_string();
    let write = ["tool", "analyze_album", &payload];
    let written = s.ok(&write);
    assert_eq!(written["changed"], false);
    let outputs = written["data"]["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 2);
    let shared_db = report["data"]["shared"]["gain_db"].as_f64().unwrap();
    let gain = 10.0_f64.powf(shared_db / 20.0);
    for (i, (rate, amplitude)) in [(24_000, 0.1), (48_000, 0.4)].into_iter().enumerate() {
        let path = s.0.path().join(outputs[i].as_str().unwrap());
        assert_eq!(
            path.canonicalize().unwrap(),
            output
                .join(format!("{:03}.wav", i + 1))
                .canonicalize()
                .unwrap()
        );
        let mut wav = WavReader::open(path).unwrap();
        assert_eq!(wav.spec().sample_rate, rate);
        assert_eq!(wav.duration(), rate);
        // Check the actual shared gain on both files at the first positive crest.
        wav.seek(rate / (4 * 500)).unwrap();
        let crest = wav.samples::<f32>().next().unwrap().unwrap();
        assert!((f64::from(crest) - amplitude * gain).abs() < 1e-5);
        let actual = &written["data"]["tracks"][i]["output"];
        assert_eq!(actual["gain_db"], tracks[i]["shared"]["gain_db"]);
        assert!(actual["measured"]["true_peak_db"].as_f64().unwrap() <= -2.0);
    }
    // Existing output directories cannot be reused, even when the names match.
    let protected = output.join("001.wav");
    fs::write(&protected, b"preserve").unwrap();
    let failed = s.expect(&write, 2);
    assert!(failed["error"].as_str().unwrap().contains("already exists"));
    assert_eq!(fs::read(protected).unwrap(), b"preserve");
    assert_eq!(s.ok(&["project", "list"])["data"]["sessions"], json!([]));
}

#[test]
fn supplied_transcripts_resolve_nested_clip_refs_and_preserve_take_timing() {
    let s = Studio::new();
    s.tone("voice.wav", 48_000, 1, 0.1);
    s.start();
    s.ok(&["audio", "import", "voice.wav", "--at", "4"]);
    let args = json!({
        "clip_ids":["@c1"], "word":"morning", "occurrence":2,
        "transcripts":[{"clip_id":"@c1","words":[
            {"word":"morning","start_seconds":0.1,"end_seconds":0.3,"confidence":0.95},
            {"word":"morning","start_seconds":0.5,"end_seconds":0.9,"confidence":0.9}
        ]}]
    });
    let report = s.ok(&["tool", "locate_words", &args.to_string()]);
    assert_eq!(report["changed"], false);
    let found = &report["data"]["matches"][0];
    assert_eq!(found["source"], "transcript");
    assert_eq!(found["status"], "located");
    assert_eq!(found["start_seconds"], 0.5);
    assert_eq!(found["song_start_seconds"], 2.5);
    assert_eq!(found["start_beat"], 5.0);
}

#[test]
fn stress_preview_and_approval_survive_process_boundaries_and_undo() {
    let s = Studio::new();
    s.start();
    s.ok(&["track", "add", "Guide", "--type", "midi"]);
    s.ok(&[
        "midi",
        "clip",
        "add",
        "@t1",
        "--length",
        "2",
        "--note",
        "60,0,0.5,80",
        "--note",
        "62,0.5,1.5,80",
    ]);
    let before = s.ok(&["midi", "notes", "list", "@c1"]);
    let mut args = json!({
        "clip_id":s.project()["tracks"][0]["clips"][0]["id"],
        "language":"en","text":"return","strength":0.25
    });
    let preview = s.ok(&["tool", "map_stress", &args.to_string()]);
    let mut short = args.clone();
    short["clip_id"] = json!("@c1");
    short["note_ids"] = json!(["@n1", "@n2"]);
    let scoped = s.ok(&["tool", "map_stress", &short.to_string()]);
    assert_eq!(scoped["data"]["syllables"], preview["data"]["syllables"]);
    assert_eq!(preview["changed"], false);
    assert_eq!(preview["data"]["applied"], false);
    assert_eq!(preview["data"]["proposed_changes"], 2);
    let proposed = &preview["data"]["syllables"];
    assert_eq!(proposed[0]["stressed"], false);
    assert_eq!(proposed[1]["stressed"], true);
    args["apply"] = json!(true);
    let missing = s.expect(&["tool", "map_stress", &args.to_string()], 2);
    assert!(missing["error"].as_str().unwrap().contains("preview_id"));
    assert_eq!(s.ok(&["midi", "notes", "list", "@c1"]), before);
    let preview_id = preview["data"]["preview_id"].as_str().unwrap();
    assert!(!preview_id.is_empty());
    args["preview_id"] = json!(preview_id);
    let payload = args.to_string();
    let apply = ["tool", "map_stress", &payload];
    let applied = s.ok(&apply);
    assert_eq!(applied["data"]["applied"], true);
    assert_eq!(applied["data"]["changed"], 2);
    let after = s.ok(&["midi", "notes", "list", "@c1"]);
    let mut expected = before["data"]["notes"].clone();
    for i in 0..2 {
        let velocity = proposed[i]["velocity_after"].as_f64().unwrap();
        expected[i]["velocity"] = json!((velocity * 127.0).round() as u8);
    }
    assert_eq!(after["data"]["notes"], expected);
    assert!(expected[0]["velocity"].as_u64().unwrap() < 80);
    assert!(expected[1]["velocity"].as_u64().unwrap() > 80);
    let stale = s.expect(&apply, 2);
    assert!(stale["error"].as_str().unwrap().contains("preview_id"));
    s.ok(&["undo"]);
    assert_eq!(
        s.ok(&["midi", "notes", "list", "@c1"])["data"],
        before["data"]
    );
}

#[test]
fn review_production_is_read_only_bounded_and_uses_markers_or_a_meter_grid() {
    let s = Studio::new();
    let schema = s.ok(&["tools", "review_production"]);
    assert!(
        schema["data"]["inputSchema"]["properties"]["bars_per_section"]["description"]
            .as_str()
            .unwrap()
            .contains("bars")
    );
    s.expect(&["tool", "review_production"], 10);
    s.start();
    s.tone("stereo.wav", 48000, 4, 0.3);
    s.ok(&["audio", "import", "stereo.wav", "--at", "0"]);
    s.ok(&["marker", "add", "Początek", "--at", "0"]);
    s.ok(&["marker", "add", "Wejście", "--at", "3"]);
    let before = s.ok(&["snapshot"]);
    let r = s.ok(&["tool", "review_production"]);
    assert_eq!(r["rev"], before["rev"]);
    assert_eq!(r["changed"], false);
    let review = &r["data"];
    assert_eq!(review["section_source"], "markers");
    assert_eq!(review["sections"][0]["end_beat"], 3.0);
    assert_eq!(review["sections"][1]["name"], "Wejście");
    assert!(
        review["translation"]["broadband_mono_loss_db"]
            .as_f64()
            .unwrap()
            > 9.9,
        "{r}"
    );
    assert!(
        review["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["kind"] == "mono_loss_db")
    );
    let args = [
        "tool",
        "review_production",
        r#"{"bars_per_section":1,"start_beat":1,"end_beat":6,"sample_rate":24000}"#,
        "--request-id",
        "read-1",
    ];
    let r = s.ok(&args);
    assert_eq!(r, s.ok(&args));
    assert_eq!(r["changed"], false);
    assert_eq!(r["data"]["frames"], 60_000);
    assert_eq!(r["data"]["sections"][0]["start_beat"], 1.0);
    assert_eq!(r["data"]["sections"][1]["start_beat"], 4.0);
    assert_eq!(r["data"]["tail_frames"], 0);
    assert_eq!(r["data"]["section_source"], "bars");
    for bad in [
        r#"{"bars_per_section":0}"#,
        r#"{"bars_per_section":33}"#,
        r#"{"start_beat":3,"end_beat":3}"#,
        r#"{"sample_rate":7000}"#,
        r#"{"end_beat":4,"tail":true}"#,
        r#"{"end_beat":5000}"#,
        r#"{"end_beat":68,"bars_per_section":1}"#,
        r#"{"output_dir":"oops"}"#,
    ] {
        s.expect(&["tool", "review_production", bad], 2);
    }
    assert_eq!(s.ok(&["snapshot"]), before);
    assert!(!s.0.path().join("oops").exists());
}
