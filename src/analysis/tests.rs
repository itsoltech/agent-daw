use std::fs;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::args::Request;

struct Song(TempDir);

fn write_signal(path: &Path, gain: f32, impulses: bool) {
    let mut wav = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for i in 0..48_000 {
        let sample = if impulses && i % 12_000 == 6000 {
            0.98
        } else {
            gain * (std::f32::consts::TAU * 220.0 * i as f32 / 48000.0).sin()
        };
        wav.write_sample(sample).unwrap();
        wav.write_sample(sample).unwrap();
    }
    wav.finalize().unwrap();
}

impl Song {
    async fn new(gain: f32, impulses: bool) -> Self {
        let song = Self(tempfile::tempdir().unwrap());
        let file = song.0.path().join("tone.wav");
        write_signal(&file, gain, impulses);
        song.ok("project new Test").await;
        song.ok(&format!("audio import {} --at 0", file.display()))
            .await;
        song
    }

    async fn expect(&self, cmd: &str, code: u8) -> Value {
        let request =
            Request::parse(cmd.split_ascii_whitespace().map(str::to_string).collect()).unwrap();
        let result = crate::request(self.0.path(), request).await;
        assert_eq!(result["ok"], code == 0, "{cmd} => {result}");
        if code != 0 {
            assert_eq!(result["code"], code, "{cmd} => {result}");
        }
        result
    }

    async fn ok(&self, cmd: &str) -> Value {
        self.expect(cmd, 0).await
    }
}

#[tokio::test]
async fn reuse_compare_and_stale_plan() {
    let song = Song::new(0.55, false).await;
    let first = song.ok("analyze mix --cache").await;
    assert_eq!(first["changed"], false);
    assert_eq!(first["data"]["id"], "@r1");
    assert_eq!(first["data"]["cache_hit"], false);
    let track = song.ok("analyze track @t1 --from @r1").await;
    assert_eq!(track["data"]["cache_hit"], true);
    assert_eq!(
        track["data"]["third_octave_db"].as_array().unwrap().len(),
        31
    );
    assert_eq!(
        track["data"]["lufs_integrated"],
        first["data"]["master"]["lufs_integrated"]
    );
    assert_eq!(
        song.ok("analyze mix --cache").await["data"]["cache_hit"],
        true
    );
    assert_eq!(
        song.ok("analyze mix --cache --sample-rate 44100").await["data"]["cache_hit"],
        false
    );
    let plan = song.ok("mix suggest --target-lufs -14").await;
    assert_eq!(plan["changed"], false);
    assert_eq!(plan["data"]["analysis"], "@r1");
    assert_eq!(plan["data"]["moves"].as_array().unwrap().len(), 1);
    let applied = song.ok("mix apply @plan1 --atomic").await;
    assert_eq!(applied["rev"], 2);
    song.expect("mix apply @plan1 --atomic", 31).await;
    song.expect("analyze track @t1 --from @r1", 31).await;
    let comparison = song
        .ok("analyze compare --before @r1 --after current")
        .await;
    assert_eq!(
        comparison["data"]["before"]["master"]["peak_db"],
        first["data"]["master"]["peak_db"]
    );
    assert!(
        (comparison["data"]["after"]["master"]["lufs_integrated"]
            .as_f64()
            .unwrap()
            + 14.0)
            .abs()
            < 0.1
    );
    assert!(
        comparison["data"]["delta"]["lufs_integrated"]
            .as_f64()
            .unwrap()
            < -6.0
    );
    song.ok("undo").await;
    song.expect("mix apply @plan1 --atomic", 31).await;
    song.ok("project new Another").await;
    song.expect("analyze compare --before @r1 --after current", 31)
        .await;
}

#[tokio::test]
async fn same_size_rewrite_with_restored_mtime_invalidates_reports_and_plans() {
    let song = Song::new(0.55, false).await;
    let file = song.0.path().join("tone.wav");
    let before = song.ok("analyze mix --cache").await;
    song.ok("mix suggest").await;
    let stamp = file.metadata().unwrap().modified().unwrap();
    write_signal(&file, 0.055, false);
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    song.expect("analyze track @t1 --from @r1", 31).await;
    song.expect("mix apply @plan1 --atomic", 31).await;
    let after = song.ok("analyze mix --cache").await;
    assert_eq!(before["rev"], after["rev"]);
    assert_eq!(after["data"]["cache_hit"], false);
    let lufs = |v: &Value| v["data"]["master"]["lufs_integrated"].as_f64().unwrap();
    assert!((lufs(&before) - lufs(&after) - 20.0).abs() < 0.1);
    fs::remove_file(file).unwrap();
    song.expect("analyze mix --cache", 20).await;
}

#[tokio::test]
async fn corrupted_plan_is_not_applied() {
    let song = Song::new(0.4, false).await;
    song.ok("mix suggest").await;
    let plan = fs::read_dir(song.0.path().join("analysis"))
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_string_lossy().starts_with("plan-"))
        .unwrap();
    let mut contents: Value = serde_json::from_slice(&fs::read(plan.path()).unwrap()).unwrap();
    contents["moves"][0]["db"] = serde_json::json!(12);
    fs::write(plan.path(), contents.to_string()).unwrap();
    song.expect("mix apply @plan1 --atomic", 31).await;
    assert_eq!(song.ok("snapshot").await["rev"], 1);
}

#[tokio::test]
async fn masking_cuts_are_opt_in_bounded_and_undoable() {
    let song = Song::new(0.65, false).await;
    let path = song.0.path().join("tone.wav");
    song.ok(&format!("audio import {} --at 0", path.display()))
        .await;
    let original = song.ok("analyze mix --cache").await;
    assert!(
        original["data"]["master"]["clipped_samples"]
            .as_u64()
            .unwrap()
            > 0
    );
    let pairs = song.ok("analyze masking @t1 @t2 --from @r1").await;
    assert_eq!(pairs["data"]["masking"].as_array().unwrap().len(), 1);
    let conservative = song.ok("mix suggest").await;
    assert_eq!(conservative["data"]["moves"].as_array().unwrap().len(), 1);
    let plan = song.ok("mix suggest --max-eq-change 0.75").await;
    let moves = plan["data"]["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[0]["move"], "eq");
    assert_eq!(moves[0]["gain_db"], -0.75);
    assert_eq!(moves[1]["move"], "gain");
    song.ok("mix apply @plan2 --atomic").await;
    assert_eq!(
        song.ok("analyze mix --cache").await["data"]["master"]["clipped_samples"],
        0
    );
    song.ok("undo").await;
    assert_eq!(
        song.ok("analyze mix --cache").await["data"]["master"],
        original["data"]["master"]
    );
}

#[tokio::test]
async fn master_verifies_full_render_and_undoes_in_one_step() {
    let song = Song::new(0.08, true).await;
    song.ok("mix gain master 3dB").await;
    let cmd = "master --target-lufs -14 --true-peak -1";
    let dry = song.ok(&format!("{cmd} --dry-run")).await;
    assert_eq!(dry["changed"], false);
    let result = song.ok(cmd).await;
    assert_eq!(result["data"]["target_met"], true);
    assert_eq!(result["data"]["after"], dry["data"]["after"]);
    assert_eq!(result["rev"], 3);
    let render = song.ok("analyze mix --cache").await;
    let stats = &render["data"]["master"];
    assert!((stats["lufs_integrated"].as_f64().unwrap() + 14.0).abs() <= 0.2);
    assert!(stats["true_peak_db"].as_f64().unwrap() <= -1.0);
    assert_eq!(stats["clipped_samples"], 0);
    assert_eq!(
        stats["true_peak_db"],
        result["data"]["after"]["true_peak_db"]
    );
    assert_eq!(song.ok(cmd).await["changed"], false);
    song.ok("undo").await;
    assert_eq!(
        song.ok("analyze mix --cache").await["data"]["master"]["lufs_integrated"],
        result["data"]["before"]["lufs_integrated"]
    );
}

#[tokio::test]
async fn unreachable_target_and_silence_leave_project_alone() {
    let song = Song::new(0.5, false).await;
    let failed = song
        .expect("master --target-lufs -1 --true-peak -12", 30)
        .await;
    assert_eq!(failed["rev"], 1);
    song.expect("master --target-lufs NaN", 2).await;
    song.expect("mix suggest --true-peak 2", 2).await;
    song.ok("mix mute @t1 on").await;
    song.expect("mix suggest", 20).await;
    song.expect("master", 20).await;
    assert_eq!(song.ok("snapshot").await["rev"], 2);
}

#[tokio::test]
async fn trim_and_limiter_are_reused_without_replacing_user_gain() {
    let song = Song::new(0.7, false).await;
    song.ok("fx add master builtin:gain").await;
    song.ok("fx set @f1 gain 1").await;
    let result = song.ok("master --target-lufs -18").await;
    assert!(result["data"]["trim_db"].as_f64().unwrap() < -6.0);
    assert_eq!(song.ok("master --target-lufs -18").await["changed"], false);
    song.ok("master --target-lufs -20").await;
    assert_eq!(
        song.ok("snapshot").await["data"]["master"]["inserts"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    song.ok("automation set master volume --point 0,-3 --point 2,-2 --unit dB")
        .await;
    song.expect("master", 2).await;
    song.expect("mix suggest", 2).await;
}

#[tokio::test]
async fn reference_uses_the_same_report_and_selects_metrics() {
    let song = Song::new(0.4, false).await;
    song.ok("analyze mix --cache").await;
    let file = song.0.path().join("tone.wav");
    let result = song
        .ok(&format!(
            "analyze reference {} --from @r1 --metrics loudness,spectrum,dynamics",
            file.display()
        ))
        .await;
    assert_eq!(result["data"]["cache_hit"], true);
    assert_eq!(result["data"]["comparison"]["lufs_delta"], 0.0);
    assert!(result["data"]["comparison"]["width_delta_pct"].is_null());
    assert_eq!(
        result["data"]["comparison"]["octave_delta_db"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
}

#[tokio::test]
async fn issues_follow_the_project_bar_map_without_restarting_at_the_boundary() {
    let song = Song::new(0.7, false).await;
    song.ok("clip duplicate @c1 --at 4").await;
    song.ok("automation set master volume --point 0,-3 --point 4,-3 --point 5,6 --unit dB")
        .await;
    let result = song
        .ok("analyze issues --resolution bar --severity high")
        .await;
    assert_eq!(result["changed"], false);
    let issues = result["data"]["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 1, "{result}");
    assert_eq!(issues[0]["bar"], 2);
    assert_eq!(issues[0]["kind"], "clipping");
}
