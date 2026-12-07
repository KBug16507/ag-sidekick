//! Comprehensive unit & integration tests for `sidekick-core`.
//!
//! Note: All synthetic secret tokens are constructed dynamically at runtime so
//! static secret scanners (GitHub Push Protection) never raise false positives.

use serde_json::json;
use sidekick_core::capsule::arch_graph::extract_architecture_context;
use sidekick_core::capsule::builder::{build_capsule, count_words, CapsuleInput};
use sidekick_core::capsule::code_context::{
    build_targeted_code_context, extract_file_signatures, get_git_summary,
};
use sidekick_core::capsule::transcript::{
    discover_latest_transcript, extract_recent_trail, format_ask_question_payload,
};
use sidekick_core::capture::hook_handler::handle_hook_payload;
use sidekick_core::capture::log_watcher::TranscriptWatcher;
use sidekick_core::config::{load_config, save_default_model, LoadConfigOptions, SidekickConfig};
use sidekick_core::explain::agy_backend::{build_agy_settings, parse_agy_models_output};
use sidekick_core::explain::llm::{is_local_endpoint, normalize_gemini_model_id, stream_chat};
use sidekick_core::i18n::Lang;
use sidekick_core::prompts::{build_clipboard_prompt, ChatTurn};
use sidekick_core::redact::{is_sensitive_path, redact_text};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use tempfile::tempdir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn test_is_sensitive_path_rules() {
    assert!(is_sensitive_path(".env"));
    assert!(is_sensitive_path(".env.local"));
    assert!(is_sensitive_path(".env.production"));
    assert!(is_sensitive_path("prod.env"));
    assert!(is_sensitive_path(".envrc"));
    assert!(is_sensitive_path("certs/server.pem"));
    assert!(is_sensitive_path("secrets/private.key"));
    assert!(is_sensitive_path("secrets\\private.key"));
    assert!(is_sensitive_path("credentials.json"));
    assert!(is_sensitive_path("service-account-prod.json"));
    assert!(is_sensitive_path("service_account_prod.json"));
    assert!(is_sensitive_path("config/secrets.yaml"));
    assert!(is_sensitive_path(".npmrc"));

    assert!(!is_sensitive_path(".env.example"));
    assert!(!is_sensitive_path(".env.sample"));
    assert!(!is_sensitive_path("prod.env.example"));
    assert!(!is_sensitive_path("src/auth/jwt_service.rs"));
    assert!(!is_sensitive_path("README.md"));
}

#[test]
fn test_redact_text_major_secrets_and_idempotency() {
    let gemini_key = ["AIza", "SyDummySecretKeyValue1234567890abcd"].concat();
    let openai_key = ["sk", "proj", "1234567890abcdefghijklmnopqrstuvwx"].join("-");
    let anthropic_key = ["sk", "ant", "api03", "1234567890abcdefghijklmnop"].join("-");
    let stripe_key = ["sk", "live", "1234567890abcdef12345678"].join("_");
    let github_tok = ["ghp", "1234567890abcdefghijklmnopqrstuvwxyz"].join("_");
    let aws_key = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
    let jwt_tok = [
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
        "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
        "dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
    ]
    .join(".");
    let pem_block = [
        "-----BEGIN ".to_string() + "RSA PRIVATE KEY-----",
        "MIIEpAIBAAKCAQEAtestkeydata".to_string(),
        "-----END ".to_string() + "RSA PRIVATE KEY-----",
    ]
    .join("\n");

    let sample = [
        format!("GEMINI_API_KEY={gemini_key}"),
        format!("OPENAI_API_KEY={openai_key}"),
        format!("ANTHROPIC_API_KEY={anthropic_key}"),
        format!("STRIPE_KEY={stripe_key}"),
        format!("GITHUB_TOKEN={github_tok}"),
        format!("AWS_ACCESS_KEY_ID={aws_key}"),
        format!("Authorization: Bearer {jwt_tok}"),
        "DATABASE_URL=postgres://admin:super_secret_pw@db.internal:5432/app".to_string(),
        "DB_PASSWORD=\"my secret pass 123\"".to_string(),
        "WEBHOOK_SECRET='another secret value'".to_string(),
        pem_block,
    ]
    .join("\n");

    let (redacted, count) = redact_text(&sample);
    assert!(count >= 11, "expected >=11 redactions, got {count}");
    assert!(!redacted.contains(&gemini_key[..20]));
    assert!(!redacted.contains(&openai_key[..16]));
    assert!(!redacted.contains(&anthropic_key[..12]));
    assert!(!redacted.contains(&stripe_key[..16]));
    assert!(!redacted.contains(&github_tok[..14]));
    assert!(!redacted.contains(&aws_key));
    assert!(!redacted.contains(&jwt_tok[..30]));
    assert!(!redacted.contains("super_secret_pw"));
    assert!(!redacted.contains("my secret pass 123"));
    assert!(!redacted.contains("another secret value"));
    assert!(!redacted.contains("MIIEpAIBAAKCAQEAtestkeydata"));
    assert!(redacted.contains("[REDACTED:PRIVATE_KEY]"));

    // Idempotency
    let (redacted_again, second_count) = redact_text(&redacted);
    assert_eq!(redacted_again, redacted);
    assert_eq!(second_count, 0);
}

#[test]
fn test_redact_preserves_placeholders() {
    let sample = "GEMINI_API_KEY=your_api_key_here\nDB_PASSWORD=${DB_PASSWORD}\nTOKEN=<insert-token>";
    let (redacted, count) = redact_text(sample);
    assert_eq!(count, 0);
    assert_eq!(redacted, sample);
}

#[test]
fn test_code_context_signatures_and_git_leading_space() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();

    let py_file = root.join("auth.py");
    fs::write(
        &py_file,
        "class AuthService(Base):\n    \"\"\"Handles JWT.\"\"\"\n    timeout: int = 30\n    async def verify_token(self, token: str) -> bool:\n        secret_impl = 'HIDDEN_BODY_DETAIL'\n        return True\n",
    )
    .unwrap();
    let py_sigs = extract_file_signatures(&py_file, 30).join("\n");
    assert!(py_sigs.contains("class AuthService(Base):"));
    assert!(py_sigs.contains("async def verify_token(self, token: str) -> bool:"));
    assert!(!py_sigs.contains("HIDDEN_BODY_DETAIL"));

    let rs_file = root.join("lib.rs");
    fs::write(
        &rs_file,
        "pub struct Engine {\n    x: usize,\n}\npub async fn run_loop() -> Result<(), String> {\n    Ok(())\n}\n",
    )
    .unwrap();
    let rs_sigs = extract_file_signatures(&rs_file, 30).join("\n");
    assert!(rs_sigs.contains("pub struct Engine"));
    assert!(rs_sigs.contains("pub async fn run_loop()"));

    let env_file = root.join(".env");
    fs::write(&env_file, "SECRET_KEY=topsecret123456\n").unwrap();
    assert_eq!(
        extract_file_signatures(&env_file, 30),
        vec!["[SKIPPED: sensitive file]"]
    );

    // Git summary preserves leading space on unstaged modified file (` M src/payments.py`)
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    Command::new("git")
        .arg("init")
        .current_dir(&repo)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(&repo)
        .status()
        .unwrap();
    Command::new("git")
        .args(["config", "user.name", "Test User"])
        .current_dir(&repo)
        .status()
        .unwrap();
    let target = repo.join("src").join("payments.py");
    fs::write(&target, "def charge() -> bool:\n    return True\n").unwrap();
    Command::new("git")
        .args(["add", "src/payments.py"])
        .current_dir(&repo)
        .status()
        .unwrap();
    Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(&repo)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();

    fs::write(
        &target,
        "def charge(amount: int) -> bool:\n    return amount > 0\n",
    )
    .unwrap();
    let (status_out, _, modified) = get_git_summary(&repo);
    assert!(
        status_out.starts_with(" M "),
        "leading space was stripped: {status_out:?}"
    );
    assert!(modified.contains(&"src/payments.py".to_string()));

    let (md, files) = build_targeted_code_context(&repo, "Update src/payments.py?", &[], &[], 8);
    assert!(files.contains(&"src/payments.py".to_string()));
    assert!(md.contains("def charge(amount: int) -> bool:"));
}

#[cfg(unix)]
#[test]
fn test_extract_mentioned_files_blocks_symlink_escape() {
    use sidekick_core::capsule::code_context::extract_mentioned_files;
    let tmp = tempdir().unwrap();
    let outside = tmp.path().join("outside.py");
    fs::write(&outside, "SECRET = 1\n").unwrap();
    let ws = tmp.path().join("ws");
    fs::create_dir_all(ws.join("sub")).unwrap();
    let link = ws.join("sub").join("escape.py");
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    let found = extract_mentioned_files("Check escape.py please", &ws);
    assert!(found.is_empty());
}

#[test]
fn test_arch_graph_json_and_markdown_fallback() {
    let tmp = tempdir().unwrap();
    let out_dir = tmp.path().join("graphify-out");
    fs::create_dir_all(&out_dir).unwrap();
    let graph = json!({
        "nodes": [
            {"id": "n1", "label": "AuthService", "source_file": "src/auth.py", "community_name": "Auth Core"},
            {"id": "n2", "label": "TokenStore", "source_file": "src/store.py", "community_name": "Persistence"}
        ],
        "links": [
            {"source": "n1", "target": "n2", "relation": "calls"}
        ]
    });
    fs::write(out_dir.join("graph.json"), graph.to_string()).unwrap();

    let (md, source) = extract_architecture_context(
        tmp.path(),
        &["src/auth.py".to_string()],
        "Should AuthService cache tokens?",
        20,
    );
    assert_eq!(source, "graphify-out/graph.json");
    assert!(md.contains("Auth Core"));
    assert!(md.contains("--[calls]-->"));

    // Markdown fallback in a fresh dir
    let tmp2 = tempdir().unwrap();
    fs::write(
        tmp2.path().join("ARCHITECTURE.md"),
        "# Arch\n\n## Billing\nThe BillingEngine talks to webhooks.\n",
    )
    .unwrap();
    let (md2, source2) = extract_architecture_context(
        tmp2.path(),
        &["src/billing.py".to_string()],
        "How should BillingEngine handle retries?",
        20,
    );
    assert_eq!(source2, "ARCHITECTURE.md");
    assert!(md2.contains("BillingEngine"));
}

#[test]
fn test_capsule_builder_budget_and_workspace_isolation() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempdir().unwrap();
    let runtime = tmp.path().join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    std::env::set_var("XDG_RUNTIME_DIR", &runtime);
    std::env::remove_var("AG_SIDEKICK_CAPSULE");

    let ws_a = tmp.path().join("proj_a");
    let ws_b = tmp.path().join("proj_b");
    fs::create_dir_all(&ws_a).unwrap();
    fs::create_dir_all(&ws_b).unwrap();

    let mut inp_a = CapsuleInput::new(ws_a, "test");
    inp_a.question_text = "Question from Project A".to_string();
    let res_a = build_capsule(inp_a, None, 2400).unwrap();

    let mut inp_b = CapsuleInput::new(ws_b.clone(), "test");
    inp_b.question_text = "Question from Project B".to_string();
    let res_b = build_capsule(inp_b, None, 2400).unwrap();

    assert_ne!(res_a.capsule_path, res_b.capsule_path);
    assert!(fs::read_to_string(&res_a.capsule_path)
        .unwrap()
        .contains("Question from Project A"));
    assert!(fs::read_to_string(&res_b.capsule_path)
        .unwrap()
        .contains("Question from Project B"));
    let global_latest = runtime.join("ag_capsule.md");
    assert!(global_latest.is_file());
    assert!(fs::read_to_string(&global_latest)
        .unwrap()
        .contains("Question from Project B"));

    // Word budget strictly < 2500
    let mut big_inp = CapsuleInput::new(ws_b, "test");
    big_inp.question_text = vec!["option_detail"; 3000].join(" ");
    let explicit_cap = tmp.path().join("budget_cap.md");
    let big_res = build_capsule(big_inp, Some(&explicit_cap), 2400).unwrap();
    assert!(big_res.word_count <= 2400);
    assert!(count_words(&fs::read_to_string(&explicit_cap).unwrap()) < 2500);
}

#[test]
fn test_transcript_discovery_view_file_and_ask_question() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempdir().unwrap();
    let brain = tmp.path().join("brain");
    let conv_a = brain.join("conv-a").join(".system_generated").join("logs");
    fs::create_dir_all(&conv_a).unwrap();
    let ws_a = tmp.path().join("ws_alpha");
    let ws_b = tmp.path().join("ws_beta");
    fs::create_dir_all(&ws_a).unwrap();
    fs::create_dir_all(&ws_b).unwrap();

    let tr_a = conv_a.join("transcript.jsonl");
    fs::write(
        &tr_a,
        format!(
            "{}\n",
            json!({"type": "USER_INPUT", "content": format!("Working in {}", ws_a.display())})
        ),
    )
    .unwrap();
    std::env::set_var("AG_SIDEKICK_BRAIN_DIR", &brain);

    assert_eq!(discover_latest_transcript(Some(&ws_a), 25, false), Some(tr_a.clone()));
    assert_eq!(discover_latest_transcript(Some(&ws_b), 25, false), None);
    assert_eq!(discover_latest_transcript(None, 25, false), Some(tr_a));

    // view_file uses AbsolutePath
    let steps = vec![
        json!({
            "type": "PLANNER_RESPONSE",
            "tool_calls": [
                {"name": "view_file", "args": {"AbsolutePath": ws_a.join("engine.rs").to_string_lossy()}}
            ]
        }),
        json!({"type": "GENERIC", "status": "DONE", "content": "ok"}),
    ];
    let (trail, files) = extract_recent_trail(&steps, 5);
    assert!(trail.iter().any(|l| l.contains("engine.rs")));
    assert!(files.iter().any(|f| f.contains("engine.rs")));

    let args = json!({
        "questions": json!([{"question": "Use Redis or SQLite?", "options": ["Redis", "SQLite"], "is_multi_select": true}]).to_string()
    });
    let formatted = format_ask_question_payload(args.as_object());
    assert!(formatted.contains("Use Redis or SQLite?"));
    assert!(formatted.contains("**A.** Redis"));
    assert!(formatted.contains("multi-select"));
}

#[test]
fn test_hook_handler_contracts_and_loop_guard() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::remove_var("AG_SIDEKICK_INTERNAL");
    let tmp = tempdir().unwrap();
    let capsule = tmp.path().join("ag_capsule.md");

    let pre_payload = json!({
        "hookEventName": "PreToolUse",
        "cwd": tmp.path().to_string_lossy(),
        "toolCall": {
            "name": "ask_question",
            "args": {
                "questions": [{
                    "question": "Choose migration tool?",
                    "options": ["Alembic", "Manual SQL"]
                }]
            }
        }
    });
    let resp = handle_hook_payload(&pre_payload, Some(&capsule));
    assert_eq!(resp, json!({"decision": "allow"}));
    assert!(fs::read_to_string(&capsule)
        .unwrap()
        .contains("Choose migration tool?"));

    // Loop guard skips writes
    std::env::set_var("AG_SIDEKICK_INTERNAL", "1");
    let guarded_cap = tmp.path().join("should_not_exist.md");
    let resp_guard = handle_hook_payload(&pre_payload, Some(&guarded_cap));
    assert_eq!(resp_guard, json!({"decision": "allow"}));
    assert!(!guarded_cap.exists());
    std::env::remove_var("AG_SIDEKICK_INTERNAL");
}

#[test]
fn test_log_watcher_handles_partial_line_writes() {
    let tmp = tempdir().unwrap();
    let tr = tmp.path().join("transcript.jsonl");
    let cap = tmp.path().join("ag_capsule.md");
    fs::write(
        &tr,
        format!(
            "{}\n",
            json!({"type": "USER_INPUT", "content": "<USER_REQUEST>Check queue</USER_REQUEST>"})
        ),
    )
    .unwrap();

    let mut watcher = TranscriptWatcher::new(
        tmp.path().to_path_buf(),
        Some(tr.clone()),
        Some(cap.clone()),
        2400,
    );
    assert!(watcher.poll_once(true).is_none());

    let full_line = format!(
        "{}\n",
        json!({
            "type": "PLANNER_RESPONSE",
            "tool_calls": [{
                "name": "ask_question",
                "args": {"questions": [{"question": "Split write test?", "options": ["A", "B"]}]}
            }]
        })
    );
    let mid = full_line.len() / 2;

    {
        let mut f = OpenOptions::new().append(true).open(&tr).unwrap();
        f.write_all(&full_line.as_bytes()[..mid]).unwrap();
    }
    assert!(watcher.poll_once(true).is_none());

    {
        let mut f = OpenOptions::new().append(true).open(&tr).unwrap();
        f.write_all(&full_line.as_bytes()[mid..]).unwrap();
    }
    let res = watcher.poll_once(true).expect("should emit after newline completes");
    assert!(res.content.contains("Split write test?"));
}

#[test]
fn test_config_english_default_priority_and_toml_sections() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempdir().unwrap();
    std::env::set_var("XDG_CONFIG_HOME", tmp.path());
    std::env::set_var("APPDATA", tmp.path());
    std::env::remove_var("AG_SIDEKICK_LANG");
    std::env::remove_var("AG_SIDEKICK_CAPSULE");

    let cfg_path = tmp.path().join("ag-sidekick").join("config.toml");
    fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    fs::write(
        &cfg_path,
        "capsule_path = \"/from/toml.md\"\n\n[ui]\ntheme = \"dark\"\n",
    )
    .unwrap();

    // Default lang is English (`en`), and AG_SIDEKICK_CAPSULE overrides config.toml
    let env_cap = tmp.path().join("from_env.md");
    std::env::set_var("AG_SIDEKICK_CAPSULE", &env_cap);
    let loaded = load_config(LoadConfigOptions::default());
    assert_eq!(loaded.lang, Lang::En);
    assert_eq!(loaded.capsule_path, env_cap);
    assert!(loaded.capsule_explicit);

    // save_default_model inserts before `[ui]` table so it stays top-level
    save_default_model("gemini-4-neon-low", false, "agy", Some(&cfg_path)).unwrap();
    std::env::remove_var("AG_SIDEKICK_CAPSULE");
    let reloaded = load_config(LoadConfigOptions {
        lang_override: Some("vi"),
        ..Default::default()
    });
    assert_eq!(reloaded.agy_model, "gemini-4-neon-low");
    assert_eq!(reloaded.lang, Lang::Vi);
}

#[test]
fn test_agy_settings_models_and_llm_guards() {
    let fast: serde_json::Value = serde_json::from_str(&build_agy_settings(false)).unwrap();
    assert_eq!(fast["notifications"], false);
    assert!(fast["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "read_file(*)"));

    let deep: serde_json::Value = serde_json::from_str(&build_agy_settings(true)).unwrap();
    assert!(deep["permissions"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "read_file(*)"));

    let parsed = parse_agy_models_output(
        "Fetching available models...\ngemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\ngemini-4-carbon-low\tGemini 4 Carbon (Low)\n",
    );
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "gemini-4-hydrogen-low");

    assert!(is_local_endpoint("http://localhost:11434/v1"));
    assert!(is_local_endpoint("http://127.0.0.1:8080/v1"));
    assert!(is_local_endpoint("http://[::1]:11434/v1"));
    assert!(!is_local_endpoint("https://notlocalhost.evil.com/v1"));
    assert_eq!(
        normalize_gemini_model_id("models/gemini-2.5-flash-lite"),
        "gemini-2.5-flash-lite"
    );

    let cfg_agy = SidekickConfig {
        provider: "agy".to_string(),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let err = stream_chat(
        &[ChatTurn {
            role: "user".into(),
            content: "hi".into(),
        }],
        "sys",
        &cfg_agy,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.0.contains("AgyStreamSession"));

    // Verify English & Vietnamese clipboard prompts
    let en_prompt = build_clipboard_prompt("# Cap", Lang::En);
    assert!(en_prompt.contains("Software Architecture Interpreter"));
    let vi_prompt = build_clipboard_prompt("# Cap", Lang::Vi);
    assert!(vi_prompt.contains("Phiên dịch viên Kiến trúc Phần mềm"));
    let _ = Path::new(".");
}
