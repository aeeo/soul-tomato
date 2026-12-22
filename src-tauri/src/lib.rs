//! 菜单栏番茄钟：业务核心、CLI、MCP 与 GUI 共用同一份 `state.json`。

pub mod cli;
pub mod config;
pub mod control;
pub mod core;
pub mod state;
pub mod timer;
pub mod tray;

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
    gui.app.save_config(config).map_err(|err| err.message())
}

#[tauri::command]
fn ui_hide(window: tauri::WebviewWindow) {
    let _ = window.hide();
}

/// 普通启动：只开菜单栏与（隐藏的）设置窗，不启动 MCP、不监听端口、不弹终端。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().invoke_handler(tauri::generate_handler![
        ui_get_config,
        ui_set_config,
        ui_hide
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
                    // 已有实例：把现有 App 带到前台后退出本进程。
                    eprintln!("[soul-tomato] 已有实例在运行");
                    let _ = control::open_app();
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
                eprintln!("[soul-tomato] 初始化菜单栏失败：{err}");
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
            if let Some(gui) = handle.try_state::<tray::Gui>() {
                let _ = gui.app.set_gui_pid(0);
            }
        }
    });
}
