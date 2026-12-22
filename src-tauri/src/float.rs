//! Windows 小浮窗与完成提醒窗。
//!
//! 两个窗口都无边框、透明、置顶、不占任务栏，并在创建后用 Win32 样式强制
//! `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`，显示时不抢焦点（`focusable(false)` +
//! `focused(false)` 让 tao 用 `SW_SHOWNOACTIVATE`）。它们是进程内窗口，**不是**
//! Windows 通知中心 / 操作中心的通知；`notify=false` 时不显示提醒窗。
//!
//! 小浮窗显隐持久化在 `config.json` 的 `showFloat`，位置持久化在数据目录的
//! `float.json`（物理像素坐标；不属于 `state.json` 契约）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewWindow, WindowEvent};

use crate::config::Config;
use crate::core::{self, Phase, State};
use crate::timer::Clock;

const FLOAT_LABEL: &str = "float";
const REMINDER_LABEL: &str = "reminder";
const FLOAT_WIDTH: f64 = 192.0;
const FLOAT_HEIGHT: f64 = 64.0;
const REMINDER_WIDTH: f64 = 340.0;
const REMINDER_HEIGHT: f64 = 96.0;
const REMINDER_MS: u64 = 7000;
const EDGE_MARGIN: f64 = 14.0;
const POSITION_FILE: &str = "float.json";
const POSITION_SAVE_INTERVAL_MS: u64 = 250;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct FloatPosition {
    x: i32,
    y: i32,
}

/// Tauri managed state：提醒窗当前内容/代次，以及浮窗位置文件所在目录。
pub struct OverlayState {
    dir: PathBuf,
    message: Mutex<Option<serde_json::Value>>,
    generation: AtomicU64,
    active: AtomicBool,
    last_save_ms: AtomicU64,
}

impl OverlayState {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            message: Mutex::new(None),
            generation: AtomicU64::new(0),
            active: AtomicBool::new(false),
            last_save_ms: AtomicU64::new(0),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 创建小浮窗与（隐藏的）完成提醒窗；还原浮窗位置，按 `showFloat` 决定初始显隐。
pub fn setup(
    app: &AppHandle,
    dir: &Path,
    show_float: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(OverlayState::new(dir.to_path_buf()));

    let float = tauri::WebviewWindowBuilder::new(
        app,
        FLOAT_LABEL,
        tauri::WebviewUrl::App("float.html".into()),
    )
    .title("SoulTomato 小浮窗")
    .inner_size(FLOAT_WIDTH, FLOAT_HEIGHT)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focusable(false)
    .focused(false)
    .visible(false)
    .build()?;
    harden_overlay(&float);
    match read_position(dir) {
        Some(saved) if position_is_reachable(&float, saved) => {
            let _ = float.set_position(PhysicalPosition::new(saved.x, saved.y));
        }
        _ => place_in_work_area(&float, false),
    }
    let move_app = app.clone();
    float.on_window_event(move |event| match event {
        WindowEvent::Moved(position) => remember_position(&move_app, *position),
        WindowEvent::CloseRequested { api, .. } => {
            // 与浮窗 × 按钮一致：关闭即持久化 showFloat=false，防止下次刷新又显示。
            api.prevent_close();
            persist_float_hidden(&move_app);
        }
        _ => {}
    });

    let reminder = tauri::WebviewWindowBuilder::new(
        app,
        REMINDER_LABEL,
        tauri::WebviewUrl::App("reminder.html".into()),
    )
    .title("SoulTomato 完成提醒")
    .inner_size(REMINDER_WIDTH, REMINDER_HEIGHT)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focusable(false)
    .focused(false)
    .visible(false)
    .build()?;
    harden_overlay(&reminder);
    place_in_work_area(&reminder, true);
    let close_app = app.clone();
    reminder.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            dismiss_reminder(&close_app);
        }
    });

    if show_float {
        show_overlay(&float)?;
    }
    Ok(())
}

/// 托盘/浮窗刷新：把最新状态推给浮窗，并按 `showFloat` 显示或隐藏（不重启窗口）。
pub fn refresh(app: &AppHandle, state: &State, config: &Config, clock: &dyn Clock) {
    let Some(window) = app.get_webview_window(FLOAT_LABEL) else {
        return;
    };
    let payload = core::float_payload(state, config, clock);
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = window.eval(&format!(
            "window.__soulFloat && window.__soulFloat.update({json});"
        ));
    }
    let visible = window.is_visible().unwrap_or(false);
    if config.show_float {
        if !visible {
            if let Err(err) = show_overlay(&window) {
                eprintln!("[soul-tomato] 显示小浮窗失败：{err}");
            }
        }
    } else if visible {
        save_current_position(app);
        let _ = window.hide();
    }
}

/// 完成时浮窗高亮一次（即使浮窗隐藏也无害；可见时会闪一下）。
pub fn pulse(app: &AppHandle, phase: Phase) {
    if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
        if let Ok(title) = serde_json::to_string(core::completion_title(phase)) {
            let _ = window.eval(&format!(
                "window.__soulFloat && window.__soulFloat.pulse({title});"
            ));
        }
    }
}

/// 完成提醒窗：写入标题与消息、不抢焦点显示，7 秒后自动隐藏。
/// 返回错误时由调用方记 stderr（不静默失败、不重试避免重复提醒）。
pub fn show_reminder(app: &AppHandle, phase: Phase, message: &str) -> Result<(), String> {
    let window = app
        .get_webview_window(REMINDER_LABEL)
        .ok_or_else(|| "提醒窗未创建".to_string())?;
    let state = app
        .try_state::<OverlayState>()
        .ok_or_else(|| "提醒窗状态缺失".to_string())?;
    let payload = serde_json::json!({
        "title": core::completion_title(phase),
        "message": message,
        "glyph": phase.glyph(),
    });
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    *state.message.lock().unwrap() = Some(payload.clone());
    state.active.store(true, Ordering::SeqCst);
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    window
        .eval(&format!(
            "window.__soulReminder && window.__soulReminder.show({json});"
        ))
        .map_err(|e| format!("提醒窗脚本执行失败：{e}"))?;
    show_overlay(&window)?;

    let timer_app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(REMINDER_MS));
        let target = timer_app.clone();
        let _ = timer_app.run_on_main_thread(move || {
            if let Some(state) = target.try_state::<OverlayState>() {
                if state.generation.load(Ordering::SeqCst) == generation {
                    hide_reminder(&target, &state);
                }
            }
        });
    });
    Ok(())
}

/// 当前仍在显示的提醒内容；提醒页加载完成后主动拉一次，避免早于页面加载的事件丢失。
pub fn reminder_payload(app: &AppHandle) -> Option<serde_json::Value> {
    let state = app.try_state::<OverlayState>()?;
    if !state.active.load(Ordering::SeqCst) {
        return None;
    }
    let payload = state.message.lock().unwrap().clone();
    payload
}

pub fn dismiss_reminder(app: &AppHandle) {
    if let Some(state) = app.try_state::<OverlayState>() {
        hide_reminder(app, &state);
    }
}

fn hide_reminder(app: &AppHandle, state: &OverlayState) {
    state.active.store(false, Ordering::SeqCst);
    // 递增代次，取消尚未触发的自动隐藏线程。
    state.generation.fetch_add(1, Ordering::SeqCst);
    *state.message.lock().unwrap() = None;
    if let Some(window) = app.get_webview_window(REMINDER_LABEL) {
        let _ = window.hide();
    }
}

/// Alt+F4 等关闭动作：保存位置、把 `config.showFloat` 置 false 并隐藏，同步托盘菜单文案。
fn persist_float_hidden(app: &AppHandle) {
    if let Some(gui) = app.try_state::<crate::tray::Gui>() {
        let (mut config, warning) = gui.app.config();
        if let Some(warning) = warning {
            eprintln!("[soul-tomato] {warning}");
        }
        if config.show_float {
            config.show_float = false;
            match gui.app.save_config(config) {
                Ok(_) => {
                    let _ = gui.float_item.set_text("显示小浮窗");
                }
                Err(err) => eprintln!("[soul-tomato] 保存 showFloat=false 失败：{err}"),
            }
        }
    }
    save_current_position(app);
    if let Some(window) = app.get_webview_window(FLOAT_LABEL) {
        let _ = window.hide();
    }
}

pub fn start_drag(window: &WebviewWindow) -> Result<(), String> {
    window
        .start_dragging()
        .map_err(|e| format!("开始拖动失败：{e}"))
}

/// 退出前保存浮窗当前位置。
pub fn flush_position(app: &AppHandle) {
    save_current_position(app);
}

fn save_current_position(app: &AppHandle) {
    let Some(window) = app.get_webview_window(FLOAT_LABEL) else {
        return;
    };
    let Ok(position) = window.outer_position() else {
        return;
    };
    if let Some(state) = app.try_state::<OverlayState>() {
        write_position(
            &state.dir,
            FloatPosition {
                x: position.x,
                y: position.y,
            },
        );
    }
}

fn remember_position(app: &AppHandle, position: PhysicalPosition<i32>) {
    let Some(state) = app.try_state::<OverlayState>() else {
        return;
    };
    let now = now_ms();
    let last = state.last_save_ms.load(Ordering::Relaxed);
    if now.saturating_sub(last) < POSITION_SAVE_INTERVAL_MS {
        return;
    }
    state.last_save_ms.store(now, Ordering::Relaxed);
    write_position(
        &state.dir,
        FloatPosition {
            x: position.x,
            y: position.y,
        },
    );
}

fn read_position(dir: &Path) -> Option<FloatPosition> {
    let raw = fs::read_to_string(dir.join(POSITION_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_position(dir: &Path, position: FloatPosition) {
    let Ok(text) = serde_json::to_string(&position) else {
        return;
    };
    let tmp = dir.join(format!("{POSITION_FILE}.tmp.{}", std::process::id()));
    if fs::write(&tmp, format!("{text}\n")).is_err() {
        return;
    }
    if crate::fsutil::replace_file(&tmp, &dir.join(POSITION_FILE)).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn position_is_reachable(window: &WebviewWindow, position: FloatPosition) -> bool {
    let Ok(monitors) = window.available_monitors() else {
        return true;
    };
    if monitors.is_empty() {
        return true;
    }
    let Ok(size) = window.outer_size() else {
        return true;
    };
    monitors.iter().any(|monitor| {
        let origin = monitor.position();
        let area = monitor.size();
        position.x >= origin.x
            && position.y >= origin.y
            && position.x + size.width as i32 <= origin.x + area.width as i32
            && position.y + size.height as i32 <= origin.y + area.height as i32
    })
}

/// 默认位置：浮窗放工作区右上（避开任务栏与通知区），提醒窗放右下。
fn place_in_work_area(window: &WebviewWindow, bottom_right: bool) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let margin = (EDGE_MARGIN * scale) as i32;
    let size = window.outer_size().ok();
    let work_area = work_area_rect();
    let (x, y) = if let Some(rect) = work_area {
        let width = size.map(|s| s.width as i32).unwrap_or((FLOAT_WIDTH * scale) as i32);
        let height = size
            .map(|s| s.height as i32)
            .unwrap_or((FLOAT_HEIGHT * scale) as i32);
        let x = rect.2 - width - margin;
        let y = if bottom_right {
            rect.3 - height - margin
        } else {
            rect.1 + margin
        };
        (x, y)
    } else if let Ok(Some(monitor)) = window.primary_monitor() {
        let width = size
            .map(|s| s.width as i32)
            .unwrap_or((FLOAT_WIDTH * scale) as i32);
        let height = size
            .map(|s| s.height as i32)
            .unwrap_or((FLOAT_HEIGHT * scale) as i32);
        let origin = monitor.position();
        let area = monitor.size();
        let x = origin.x + area.width as i32 - width - margin;
        let y = if bottom_right {
            origin.y + area.height as i32 - height - margin
        } else {
            origin.y + margin
        };
        (x, y)
    } else {
        (margin, margin)
    };
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

/// 主显示器工作区 `(left, top, right, bottom)`（物理像素，已排除任务栏）。
fn work_area_rect() -> Option<(i32, i32, i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut rect = RECT::default();
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut rect as *mut RECT as *mut std::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
            return Some((rect.left, rect.top, rect.right, rect.bottom));
        }
    }
    None
}

fn show_overlay(window: &WebviewWindow) -> Result<(), String> {
    window
        .show()
        .map_err(|e| format!("显示窗口 {} 失败：{e}", window.label()))?;
    #[cfg(target_os = "windows")]
    {
        // `show()` 会让 tao 按窗口旗标重写 exstyle（含 WS_EX_APPWINDOW），
        // 这里重新强制无激活/工具窗口样式，确保不抢焦点也不进任务栏。
        harden_overlay(window);
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
        };
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    Ok(())
}

/// 强制无激活/工具窗口样式并置顶，防止 WebView2/系统主题覆盖 tao 的设置。
fn harden_overlay(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            // 清掉 WS_EX_APPWINDOW，否则它会压过 TOOLWINDOW 把窗口放进任务栏/Alt+Tab。
            let wanted = (style & !(WS_EX_APPWINDOW.0 as isize))
                | WS_EX_NOACTIVATE.0 as isize
                | WS_EX_TOOLWINDOW.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}
