use std::process::Command;

#[test]
fn three_arguments_with_an_audio_output_are_not_a_scanner_request() {
    let dir = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
        .env("AGENT_DAW_HOME", dir.path())
        .args(["play", "--output", "Speakers"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(10), "{result:?}");
}

#[test]
fn relinking_requires_a_session_and_does_not_change_an_empty_project() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_agent-daw"))
            .env("AGENT_DAW_HOME", dir.path())
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    assert_eq!(run(&["plugin", "relink"])["code"], 10);
    let initial = run(&["project", "new", "Łódź 音"]);
    for cmd in [
        &["plugin", "relink"][..],
        &["plugin", "relink", "--apply"],
        &["tool", "relink_plugins"],
    ] {
        let reply = run(cmd);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["rev"], initial["rev"]);
        assert_eq!(reply["changed"], false, "{reply}");
    }
}
