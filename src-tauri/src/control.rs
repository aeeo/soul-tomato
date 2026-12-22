//! 跨进程的“叫醒 GUI”、系统通知与打开 App。
//!
//! 不监听端口：CLI/MCP 写完状态后只用本机信号 `SIGUSR1`。

use std::path::PathBuf;
use std::process::Command;

/// 打开已安装/已构建的 `SoulTomato.app`；MCP 的 `soultomato_open` 用。
pub fn open_app() -> Result<(), String> {
    if let Some(bundle) = bundle_path() {
        return run_open(&[bundle.display().to_string()]);
    }
    run_open(&["-a".into(), "SoulTomato".into()])
}

/// 已在运行时让 GUI 打开设置窗（SIGUSR2）；没有 GUI 时由调用方拉起 App。
pub fn signal_settings(pid: i32) {
    #[cfg(unix)]
    unsafe {
        if pid > 0 {
            libc::kill(pid, libc::SIGUSR2);
        }
    }
}

pub fn bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        if ancestor
            .extension()
            .map(|ext| ext == "app")
            .unwrap_or(false)
        {
            return Some(ancestor.to_path_buf());
        }
    }
    // 开发/MCP 入口在 src-tauri/target/release，不在 .app 里；回溯到项目根找组装产物。
    let mut dir = exe.parent()?;
    for _ in 0..4 {
        let candidate = dir.join("build/SoulTomato.app");
        if candidate.is_dir() {
            return Some(candidate);
        }
        dir = dir.parent()?;
    }
    None
}

fn run_open(args: &[String]) -> Result<(), String> {
    let status = Command::new("open")
        .args(args)
        .status()
        .map_err(|e| format!("调用 open 失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open 退出码 {:?}", status.code()))
    }
}

/// 完成提醒。`osascript` 的通知身份由系统设置里的“脚本编辑器/终端”决定；
/// 首版不引入离线不可得的通知插件，失败只记 stderr，不重试（方案 §3.5 / R3）。
pub fn notify(message: &str) -> Result<(), String> {
    let script = format!(
        "display notification \"{}\" with title \"SoulTomato\" sound name \"Glass\"",
        escape(&message)
    );
    let output = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| format!("调用 osascript 失败：{e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ")
}

pub fn completion_message(phase: crate::core::Phase, rounds: u32) -> String {
    match phase {
        crate::core::Phase::Work => format!("专注结束。休息一下（每 {rounds} 轮进入长休）"),
        crate::core::Phase::ShortBreak => "短休结束，开始下一轮专注".into(),
        crate::core::Phase::LongBreak => "长休结束，开始下一轮专注".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_applescript_strings() {
        assert_eq!(escape(r#"a"b\c"#), r#"a\"b\\c"#);
        assert_eq!(escape("a\nb"), "a b");
    }
}
