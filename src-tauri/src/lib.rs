//! 菜单栏番茄钟：业务核心、CLI、MCP 与 GUI 共用同一份 `state.json`。

pub mod cli;
pub mod config;
pub mod control;
pub mod core;
pub mod fsutil;
pub mod state;
pub mod timer;
pub mod tray;

#[cfg(target_os = "windows")]
pub mod float;
#[cfg(target_os = "windows")]
pub mod ipc;
#[cfg(target_os = "windows")]
pub mod console;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod mcp;

use std::sync::Arc;

use tauri::Manager;

#[tauri::command]
fn ui_get_config(app: tauri::AppHandle) -> Result<config::Config, String> {
    let gui = app.state::<tray::Gui>();
    let (config, warning) = gui.app.config();
    if let Some(warning) = warning {
        eprintln!("[soul-tomato] {warning}");
    }
    Ok(config)
}

#[tauri::command]
fn ui_set_config(app: tauri::AppHandle, config: config::Config) -> Result<config::Config, String> {
    let gui = app.state::<tray::Gui>();
    let saved = gui.app.save_config(config).map_err(|err| err.message())?;
    // 配置里的 showFloat 与轮数影响浮窗显隐/托盘文案，保存后立即投影。
    tray::update_ui(&app);
    Ok(saved)
}

#[tauri::command]
fn ui_hide(window: tauri::WebviewWindow) {
    let _ = window.hide();
}

#[tauri::command]
fn ui_platform() -> &'static str {
    std::env::consts::OS
}

/// 小浮窗加载完成后主动拉当前状态（不依赖 Rust 首次 eval 是否早于页面加载）。
#[tauri::command]
fn ui_float_state(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let gui = app.state::<tray::Gui>();
    let state = gui.app.snapshot(false).map_err(|err| err.message())?;
    let (config, _) = gui.app.config();
    Ok(core::float_payload(&state, &config, gui.app.clock()))
}

#[tauri::command]
fn ui_float_drag(window: tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        if let Err(err) = float::start_drag(&window) {
            eprintln!("[soul-tomato] {err}");
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = &window;
}

/// 浮窗关闭按钮 / 设置窗开关 / 托盘菜单共用：写 `config.showFloat` 并立即显隐。
#[tauri::command]
fn ui_set_show_float(app: tauri::AppHandle, visible: bool) -> Result<(), String> {
    let gui = app.state::<tray::Gui>();
    let (mut config, warning) = gui.app.config();
    if let Some(warning) = warning {
        eprintln!("[soul-tomato] {warning}");
    }
    config.show_float = visible;
    gui.app.save_config(config).map_err(|err| err.message())?;
    tray::update_ui(&app);
    Ok(())
}

#[tauri::command]
fn ui_hide_reminder(app: tauri::AppHandle) {
    #[cfg(target_os = "windows")]
    crate::float::dismiss_reminder(&app);
    #[cfg(not(target_os = "windows"))]
    let _ = &app;
}

/// 提醒页加载完成后拉当前提醒；提醒已过期/被关闭时返回 null。
#[tauri::command]
fn ui_reminder_state(app: tauri::AppHandle) -> Option<serde_json::Value> {
    #[cfg(target_os = "windows")]
    {
        crate::float::reminder_payload(&app)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = &app;
        None
    }
}

/// 普通启动：只开菜单栏/托盘与（隐藏的）设置窗，不启动 MCP、不监听端口、不弹终端。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().invoke_handler(tauri::generate_handler![
        ui_get_config,
        ui_set_config,
        ui_hide,
        ui_platform,
        ui_float_state,
        ui_float_drag,
        ui_set_show_float,
        ui_hide_reminder,
        ui_reminder_state
    ]);

    let app = builder
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                // 没有 Dock 图标；`.app` 里还有 Info.plist 的 LSUIElement 兜底。
                let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            let store = match state::Store::open() {
                Ok(store) => store,
                Err(err) => {
                    eprintln!("[soul-tomato] {err}");
                    app.handle().exit(3);
                    return Ok(());
                }
            };
            let gui_lock = match store.try_gui_lock() {
                Ok(Some(lock)) => lock,
                Ok(None) => {
                    // 已有实例：macOS 把现有 App 带到前台；Windows 让现有实例打开设置窗后退出。
                    eprintln!("[soul-tomato] 已有实例在运行");
                    #[cfg(target_os = "macos")]
                    {
                        let _ = control::open_app();
                    }
                    #[cfg(target_os = "windows")]
                    {
                        // 注意不能在这里调 open_app：Windows 上它会再拉起一个进程导致循环。
                        if let Err(err) = control::signal_settings(store.dir(), 0) {
                            eprintln!("[soul-tomato] 通知已有实例失败：{err}");
                        }
                    }
                    app.handle().exit(0);
                    return Ok(());
                }
                Err(err) => {
                    eprintln!("[soul-tomato] {err}");
                    app.handle().exit(3);
                    return Ok(());
                }
            };
            let app_state = state::App::with_parts(store, Arc::new(timer::SystemClock), false);
            let current = match app_state.snapshot(false) {
                Ok(state) => state,
                Err(state::AppError::UnsupportedVersion(version)) => {
                    eprintln!(
                        "[soul-tomato] state.json version={version} 高于本程序支持的 {}，不覆盖",
                        core::STATE_VERSION
                    );
                    app.handle().exit(3);
                    return Ok(());
                }
                Err(_) => match app_state.recover_state(false) {
                    Ok(state) => state,
                    Err(err) => {
                        eprintln!("[soul-tomato] 重建状态失败：{err}");
                        app.handle().exit(3);
                        return Ok(());
                    }
                },
            };
            if let Err(err) = app_state.set_gui_pid(std::process::id() as i32) {
                eprintln!("[soul-tomato] 写入 guiPid 失败：{err}");
            }

            if let Err(err) = tray::setup(app.handle(), app_state, gui_lock, &current) {
                eprintln!("[soul-tomato] 初始化托盘失败：{err}");
                app.handle().exit(1);
                return Ok(());
            }
            tray::update_ui(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("启动 SoulTomato 失败");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            #[cfg(target_os = "windows")]
            float::flush_position(handle);
            if let Some(gui) = handle.try_state::<tray::Gui>() {
                let _ = gui.app.set_gui_pid(0);
            }
        }
    });
}
