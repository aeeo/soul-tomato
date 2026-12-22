//! Windows 本地命名事件：CLI/MCP 写完状态后唤醒 GUI，以及请求打开设置窗。
//!
//! 不监听端口、不建网络服务。事件名由数据目录的 FNV-1a 哈希隔离，放在 `Local\`
//! 命名空间（同一登录会话内可见）；事件自动复位，多次唤醒合并成一次重读。

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, OpenEventW, SetEvent, WaitForMultipleObjects, EVENT_MODIFY_STATE, INFINITE,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fnv1a64(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 数据目录 → 稳定的 16 位十六进制作用域。Windows 路径大小写不敏感；
/// 目录存在时用 canonicalize 归一化，避免 `D:\a` / `d:\a\` 生成两套事件。
pub fn scope_key(dir: &Path) -> String {
    let normalized = match std::fs::canonicalize(dir) {
        Ok(path) => path.to_string_lossy().to_string(),
        Err(_) => dir.to_string_lossy().to_string(),
    };
    let normalized = normalized.trim_end_matches(['\\', '/']).to_lowercase();
    let hash = fnv1a64(normalized.encode_utf16().flat_map(|unit| unit.to_le_bytes()));
    format!("{hash:016x}")
}

fn event_name(dir: &Path, suffix: &str) -> String {
    format!("Local\\SoulTomato.{}.{suffix}", scope_key(dir))
}

fn create_event(name: &str) -> Result<HANDLE, String> {
    let wide_name = wide(name);
    unsafe { CreateEventW(None, false, false, PCWSTR(wide_name.as_ptr())) }
        .map_err(|e| format!("创建命名事件 {name} 失败：{e}"))
}

fn set_named_event(dir: &Path, suffix: &str) -> Result<(), String> {
    let name = event_name(dir, suffix);
    let wide_name = wide(&name);
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide_name.as_ptr())) }
        .map_err(|e| format!("打开命名事件 {name} 失败：{e}"))?;
    let result =
        unsafe { SetEvent(handle) }.map_err(|e| format!("置位命名事件 {name} 失败：{e}"));
    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

/// 让 GUI 重新读取 `state.json` 并刷新托盘/浮窗。
pub fn signal_wake(dir: &Path) -> Result<(), String> {
    set_named_event(dir, "wake")
}

/// 让 GUI 打开设置窗（或从托盘菜单唤起）。
pub fn signal_settings(dir: &Path) -> Result<(), String> {
    set_named_event(dir, "settings")
}

/// GUI 持有的两个自动复位事件句柄。
pub struct GuiEvents {
    wake: isize,
    settings: isize,
}

impl GuiEvents {
    pub fn create(dir: &Path) -> Result<Self, String> {
        let wake = create_event(&event_name(dir, "wake"))?;
        let settings = match create_event(&event_name(dir, "settings")) {
            Ok(handle) => handle,
            Err(err) => {
                unsafe {
                    let _ = CloseHandle(wake);
                }
                return Err(err);
            }
        };
        Ok(Self {
            wake: wake.0 as isize,
            settings: settings.0 as isize,
        })
    }

    fn handles(&self) -> [HANDLE; 2] {
        [
            HANDLE(self.wake as *mut std::ffi::c_void),
            HANDLE(self.settings as *mut std::ffi::c_void),
        ]
    }
}

impl Drop for GuiEvents {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(HANDLE(self.wake as *mut std::ffi::c_void));
            let _ = CloseHandle(HANDLE(self.settings as *mut std::ffi::c_void));
        }
    }
}

/// 起监听线程：等待唤醒/设置事件，再回到主线程刷新界面。
pub fn install_listener(handle: tauri::AppHandle, dir: &Path) -> Result<(), String> {
    let events = GuiEvents::create(dir)?;
    std::thread::spawn(move || {
        loop {
            let handles = events.handles();
            let result = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
            let code = result.0;
            if code == WAIT_OBJECT_0.0 {
                let target = handle.clone();
                let _ = handle.run_on_main_thread(move || crate::tray::update_ui(&target));
            } else if code == WAIT_OBJECT_0.0 + 1 {
                let target = handle.clone();
                let _ = handle.run_on_main_thread(move || crate::tray::open_settings(&target));
            } else {
                eprintln!(
                    "[soul-tomato] 等待唤醒事件失败：{}",
                    std::io::Error::last_os_error()
                );
                break;
            }
        }
        drop(events);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::Win32::Foundation::WAIT_TIMEOUT;
    use windows::Win32::System::Threading::WaitForSingleObject;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "soul-tomato-ipc-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn event_names_are_scoped_by_data_dir() {
        let a = temp_dir("a");
        let b = temp_dir("b");
        assert_eq!(scope_key(&a), scope_key(&a));
        assert_ne!(scope_key(&a), scope_key(&b));
        assert_eq!(event_name(&a, "wake"), event_name(&a, "wake"));
        assert_ne!(event_name(&a, "wake"), event_name(&a, "settings"));
        assert_ne!(event_name(&a, "wake"), event_name(&b, "wake"));
        let upper = PathBuf::from(a.to_string_lossy().to_uppercase());
        assert_eq!(scope_key(&a), scope_key(&upper), "存在目录按 canonicalize 归一化");
        let missing_a = Path::new("Z:\\soul-tomato-missing\\A");
        let missing_b = Path::new("z:\\SOUL-TOMATO-MISSING\\a");
        assert_eq!(scope_key(missing_a), scope_key(missing_b), "不存在目录仍大小写不敏感");
    }

    #[test]
    fn wake_and_settings_events_round_trip() {
        let dir = temp_dir("events");
        let events = GuiEvents::create(&dir).unwrap();
        let handles = events.handles();
        assert_eq!(
            unsafe { WaitForSingleObject(handles[0], 20) }.0,
            WAIT_TIMEOUT.0,
            "初始不应置位"
        );
        signal_wake(&dir).unwrap();
        assert_eq!(unsafe { WaitForSingleObject(handles[0], 1000) }.0, WAIT_OBJECT_0.0);
        assert_eq!(
            unsafe { WaitForSingleObject(handles[0], 20) }.0,
            WAIT_TIMEOUT.0,
            "自动复位：消费一次后重新等待"
        );
        signal_settings(&dir).unwrap();
        assert_eq!(unsafe { WaitForSingleObject(handles[1], 1000) }.0, WAIT_OBJECT_0.0);

        let missing = Path::new("Z:\\soul-tomato-no-such-dir-for-event-test");
        assert!(signal_wake(missing).is_err(), "没有 GUI 时如实报错，不静默成功");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
