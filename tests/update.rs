use serde_json::Value;
use std::process::Command;

#[test]
fn update_help_and_usage_errors_work_without_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("session");
    let run = |args: &[&str], code| {
        let output = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
            .env("AGENT_DAW_HOME", &home)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(!home.exists(), "update created a session directory");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let help = run(&["--json", "update", "--help"], 0);
    assert_eq!(help["ok"], true);
    let text = help["data"]["text"].as_str().unwrap();
    assert!(text.contains("--check") && text.contains("--install"));

    let invalid = run(&["update", "--check", "--install", "--json"], 2);
    assert_eq!(invalid["ok"], false);
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("agent-daw update")
    );
}
