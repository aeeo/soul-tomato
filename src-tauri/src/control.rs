//! 跨进程的“叫醒 GUI”、系统通知与打开 App。
//!
//! 不监听端口：macOS 用本机信号 `SIGUSR1` / `SIGUSR2`；Windows 用按数据目录命名的
//! `Local\...` 事件（见 `ipc` 模块）。完成提醒在 macOS 走 `osascript`，在 Windows
//! 走进程内提示窗（见 `float` 模块），都不建网络服务。

use std::path::Path;
use std::process::Command;
#[cfg(target_os = "windows")]
use std::process::Stdio;

#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;

/// 打开已安装/已构建的 `SoulTomato.app`；MCP 的 `soultomato_open` 用。
#[cfg(not(target_os = "windows"))]
pub fn open_app() -> Result<(), String> {
    if let Some(bundle) = bundle_path() {
        return run_open(&[bundle.display().to_string()]);
    }
    run_open(&["-a".into(), "SoulTomato".into()])
}

/// Windows：拉起当前可执行文件的 GUI 模式（不带参数）。GUI/CLI/MCP 是同一个 exe，
/// 只有确认没有 GUI 在跑时才会走到这里，所以不会与已有实例互相拉起。
#[cfg(target_os = "windows")]
pub fn open_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("找不到当前可执行文件：{e}"))?;
    let mut command = Command::new(&exe);
    // 不让 GUI 子进程继承 CLI/MCP 的 stdio 管道（否则客户端等不到 EOF）。
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // 独立进程组，父进程（CLI/MCP）退出不影响 GUI；GUI exe 是 windows 子系统，不弹控制台。
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 {} 失败：{e}", exe.display()))
}

/// 已在运行时让 GUI 打开设置窗：macOS 发 SIGUSR2，Windows 置位设置事件。
/// 返回错误让调用方知道“已有实例但没能通知到”，避免静默失败。
pub fn signal_settings(dir: &Path, pid: i32) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let _ = pid;
        return crate::ipc::signal_settings(dir);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
        #[cfg(unix)]
        unsafe {
            if pid > 0 {
                libc::kill(pid, libc::SIGUSR2);
            }
        }
        let _ = pid;
        Ok(())
    }
}

#[cfg(not(target_os = "windows"))]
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

#[cfg(not(target_os = "windows"))]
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

/// 完成提醒（macOS）。`osascript` 的通知身份由系统设置里的“脚本编辑器/终端”决定；
/// 不引入离线不可得的通知插件，失败只记 stderr，不重试（方案 §3.5 / R3）。
/// Windows 不调用本函数，改由 `float::show_reminder` 显示进程内提示窗。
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
