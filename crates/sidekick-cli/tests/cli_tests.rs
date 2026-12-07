//! End-to-end CLI integration tests for `ag-sidekick` and `ag-sidekick-hook` binaries.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ag-sidekick")
}

fn hook_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ag-sidekick-hook")
}

#[test]
fn test_cli_build_status_copy_and_workspace_isolation() {
    let tmp = tempdir().unwrap();
    let runtime = tmp.path().join("runtime");
    let config = tmp.path().join("config");
    let brain = tmp.path().join("brain");
    fs::create_dir_all(&runtime).unwrap();
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&brain).unwrap();

    let ws_a = tmp.path().join("proj_a");
    let ws_b = tmp.path().join("proj_b");
    fs::create_dir_all(&ws_a).unwrap();
    fs::create_dir_all(&ws_b).unwrap();
    fs::write(ws_a.join("app.py"), "def start_server(port: int) -> None:\n    pass\n").unwrap();
    fs::write(ws_b.join("beta.py"), "def run_beta() -> None:\n    pass\n").unwrap();

    let run_cli = |args: &[&str]| {
        Command::new(cli_bin())
            .args(args)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("XDG_CONFIG_HOME", &config)
            .env("APPDATA", &config)
            .env("AG_SIDEKICK_BRAIN_DIR", &brain)
            .env_remove("AG_SIDEKICK_CAPSULE")
            .env_remove("AG_SIDEKICK_LANG")
            .output()
            .unwrap()
    };

    let out_a = run_cli(&[
        "build",
        "-w",
        ws_a.to_str().unwrap(),
        "-q",
        "Should app.py bind 127.0.0.1 or 0.0.0.0?",
    ]);
    assert!(out_a.status.success());
    assert!(String::from_utf8_lossy(&out_a.stdout).contains("Built capsule"));

    let out_b = run_cli(&[
        "build",
        "-w",
        ws_b.to_str().unwrap(),
        "-q",
        "Question for beta.py?",
    ]);
    assert!(out_b.status.success());

    // Status scoped to ws_a must inspect ws_a's capsule
    let st_a = run_cli(&["status", "--json", "-w", ws_a.to_str().unwrap()]);
    assert!(st_a.status.success());
    let st_json: Value = serde_json::from_slice(&st_a.stdout).unwrap();
    assert_eq!(st_json["capsule_exists"], true);
    assert_eq!(st_json["within_budget"], true);
    assert!(st_json["targeted_files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "app.py"));

    // Copy scoped to ws_a defaults to English prompt and reads ws_a (NOT ws_b)
    let cp_a = run_cli(&["copy", "-w", ws_a.to_str().unwrap(), "--stdout", "--no-notify"]);
    assert!(cp_a.status.success());
    let prompt_a = String::from_utf8_lossy(&cp_a.stdout);
    assert!(prompt_a.contains("Software Architecture Interpreter"));
    assert!(prompt_a.contains("def start_server(port: int) -> None:"));
    assert!(!prompt_a.contains("Question for beta.py?"));
}

#[test]
fn test_cli_install_hooks_merge_uninstall_and_reject_non_dict() {
    let tmp = tempdir().unwrap();
    let agents_dir = tmp.path().join(".agents");
    fs::create_dir_all(&agents_dir).unwrap();
    let hooks_file = agents_dir.join("hooks.json");
    fs::write(
        &hooks_file,
        serde_json::to_string_pretty(&json!({
            "desktop-notify": {"Stop": [{"type": "command", "command": "echo hi"}]}
        }))
        .unwrap(),
    )
    .unwrap();

    let inst = Command::new(cli_bin())
        .args([
            "install-hooks",
            "--project",
            tmp.path().to_str().unwrap(),
            "--command",
            "ag-sidekick-hook",
        ])
        .output()
        .unwrap();
    assert!(inst.status.success());
    let merged: Value = serde_json::from_str(&fs::read_to_string(&hooks_file).unwrap()).unwrap();
    assert!(merged.get("desktop-notify").is_some());
    assert!(merged.get("ag-sidekick-capsule").is_some());

    let uninst = Command::new(cli_bin())
        .args([
            "install-hooks",
            "--project",
            tmp.path().to_str().unwrap(),
            "--uninstall",
        ])
        .output()
        .unwrap();
    assert!(uninst.status.success());
    let after: Value = serde_json::from_str(&fs::read_to_string(&hooks_file).unwrap()).unwrap();
    assert!(after.get("desktop-notify").is_some());
    assert!(after.get("ag-sidekick-capsule").is_none());

    // Reject non-dict JSON without clobbering
    fs::write(&hooks_file, "[\"not\", \"a\", \"dict\"]\n").unwrap();
    let bad = Command::new(cli_bin())
        .args([
            "install-hooks",
            "--project",
            tmp.path().to_str().unwrap(),
            "--command",
            "ag-sidekick-hook",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("JSON object"));
    assert_eq!(
        fs::read_to_string(&hooks_file).unwrap().trim(),
        "[\"not\", \"a\", \"dict\"]"
    );
}

#[test]
fn test_standalone_hook_binary_stdin_stdout() {
    let tmp = tempdir().unwrap();
    let runtime = tmp.path().join("runtime");
    fs::create_dir_all(&runtime).unwrap();

    let payload = json!({
        "hookEventName": "PreToolUse",
        "cwd": tmp.path().to_string_lossy(),
        "toolCall": {
            "name": "ask_question",
            "args": {
                "questions": [{
                    "question": "Pick A or B?",
                    "options": ["Option A", "Option B"]
                }]
            }
        }
    });

    let mut child = Command::new(hook_bin())
        .env("XDG_RUNTIME_DIR", &runtime)
        .env_remove("AG_SIDEKICK_CAPSULE")
        .env_remove("AG_SIDEKICK_INTERNAL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();

    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let resp: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(resp, json!({"decision": "allow"}));
    assert!(runtime.join("ag_capsule.md").is_file());
    assert!(fs::read_to_string(runtime.join("ag_capsule.md"))
        .unwrap()
        .contains("Pick A or B?"));
}
