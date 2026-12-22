//! Windows CLI 的终端输出。
//!
//! release 二进制是 GUI 子系统（`windows_subsystem = "windows"`）：被管道、重定向或
//! MCP 客户端拉起时标准句柄有效，输出正常；但用户在 cmd / PowerShell 里直接运行时，
//! 进程没有控制台、stdout/stderr 句柄可能无效，`println!` 会看不到。
//! 这里在 CLI/`--mcp-list` 模式下附加父进程控制台并把 `CONOUT$` 接到无效的
//! stdout/stderr 上；已有有效句柄（管道/重定向）时绝不覆盖。

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE,
};

fn handle_is_valid(handle: Result<HANDLE, windows::core::Error>) -> bool {
    match handle {
        Ok(h) => {
            !h.0.is_null() && h.0 != (-1isize as *mut std::ffi::c_void)
        }
        Err(_) => false,
    }
}

/// 只在 stdout/stderr 至少一个无效时尝试附加父进程控制台（`ATTACH_PARENT_PROCESS`）。
pub fn ensure_parent_console() {
    let out_valid = handle_is_valid(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) });
    let err_valid = handle_is_valid(unsafe { GetStdHandle(STD_ERROR_HANDLE) });
    if out_valid && err_valid {
        return;
    }
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        // 双击/无父控制台时仍可能没有终端；保持原样，不影响管道/重定向路径。
        return;
    }
    let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
    let Ok(conout) = (unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            0x4000_0000, // GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }) else {
        return;
    };
    unsafe {
        if !out_valid {
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, conout);
        }
        if !err_valid {
            let _ = SetStdHandle(STD_ERROR_HANDLE, conout);
        }
    }
}
