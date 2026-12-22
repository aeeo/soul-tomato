// macOS 与 Windows 的包内可执行文件在 release 下不带控制台窗口。
// 被 MCP 客户端以子进程拉起时，stdio 仍走继承的管道。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Windows release 是 GUI 子系统：被直接输入到 cmd/PowerShell 时补接父控制台，
    // 让 CLI / `--mcp-list` 的输出可见；管道/重定向/MCP 已有有效句柄时不做改动。
    #[cfg(target_os = "windows")]
    {
        if soul_tomato_lib::mcp::list_requested() || soul_tomato_lib::cli::requested() {
            soul_tomato_lib::console::ensure_parent_console();
        }
    }

    // MCP 模式必须在创建窗口、初始化 GUI 事件循环、抢占单例锁之前分流。
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        if soul_tomato_lib::mcp::list_requested() {
            std::process::exit(soul_tomato_lib::mcp::print_declaration());
        }
        if soul_tomato_lib::mcp::requested() {
            std::process::exit(soul_tomato_lib::mcp::run());
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if std::env::args()
            .skip(1)
            .any(|a| a == "--mcp-stdio" || a == "--mcp-list")
        {
            eprintln!("[mcp] 本平台不集成 MCP；只有桌面产物带该入口");
            std::process::exit(2);
        }
    }

    // CLI 与 GUI 同一个二进制：带子命令时只跑命令行，不启动事件循环。
    if soul_tomato_lib::cli::requested() {
        std::process::exit(soul_tomato_lib::cli::run());
    }

    soul_tomato_lib::run()
}
