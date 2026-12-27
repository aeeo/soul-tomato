//! 使用真实命令行进程，配置与计时状态只写入本次测试目录。
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TestHome(PathBuf);

impl Drop for TestHome {
    fn drop(&mut self) {
        let cleanup = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            cleanup.expect("CLI 退出后应可删除测试目录");
        }
    }
}

#[test]
fn timer_survives_cli_restarts() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("soul-tomato-cli-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let home = TestHome(path);
    let run = |args: &[&str]| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_soul-tomato"))
            .args(args)
            .arg("--json")
            .env("SOUL_TOMATO_HOME", home.0.to_str().unwrap())
            .output()
            .expect("启动 CLI");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).expect("CLI 应只输出 JSON");
        assert_eq!(reply["version"], 1);
        reply
    };

    assert_eq!(run(&["status"])["status"], "idle");
    run(&["config", "set", "--work", "17", "--notify", "off"]);
    let started = run(&["start"]);
    assert_eq!(started["status"], "running");
    assert_eq!(started["durationSeconds"], 17 * 60);
    let paused = run(&["pause"]);
    assert_eq!(paused["status"], "paused");
    let reopened = run(&["status"]);
    assert_eq!(reopened["status"], "paused");
    assert!(paused["remainingSeconds"].as_i64().is_some_and(|s| s > 0));
    assert_eq!(reopened["remainingSeconds"], paused["remainingSeconds"]);
    assert_eq!(reopened["app"]["running"], false);
    assert_eq!(run(&["resume"])["status"], "running");
    assert_eq!(run(&["reset"])["status"], "idle");
    assert_eq!(run(&["status"])["status"], "idle");
}
