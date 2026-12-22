//! 托盘 / 菜单栏：标题、原生菜单、完成反馈、通知去重、设置窗、跨进程唤醒。
//!
//! 空闲/暂停不轮询：常驻线程在 `Condvar` 上等「running 或有待通知」，有事才每秒 tick。
//! macOS 用菜单栏标题与 `SIGUSR1` 自管道；Windows 托盘不支持标题文字，状态放进
//! 菜单项与 tooltip，跨进程唤醒用命名事件（见 `ipc` 模块）。

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

use crate::config::Config;
use crate::control;
use crate::core::{self, Completion, State, Status};
use crate::state::App;

pub struct Gui {
    pub app: App,
    pub start_item: MenuItem<tauri::Wry>,
    pub pause_item: MenuItem<tauri::Wry>,
    pub resume_item: MenuItem<tauri::Wry>,
    pub skip_item: MenuItem<tauri::Wry>,
    pub reset_item: MenuItem<tauri::Wry>,
    pub today_item: MenuItem<tauri::Wry>,
    #[cfg(target_os = "windows")]
    pub status_item: MenuItem<tauri::Wry>,
    #[cfg(target_os = "windows")]
    pub float_item: MenuItem<tauri::Wry>,
    _gui_lock: std::fs::File,
    active: Mutex<bool>,
    cv: Condvar,
}

impl Gui {
    /// 「有事可做」= running 或存在待通知；空闲且无待通知时不轮询。
    fn set_active(&self, value: bool) {
        let mut active = self.active.lock().unwrap();
        *active = value;
        if !value {
            self.cv.notify_all();
        }
    }

    fn wait_active(&self) {
        let mut active = self.active.lock().unwrap();
        while !*active {
            let (guard, _) = self
                .cv
                .wait_timeout(active, Duration::from_millis(500))
                .unwrap();
            active = guard;
        }
    }
}

/// 菜单项启用矩阵：纯函数，便于单测；建菜单与刷新共用同一份规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuEnabled {
    pub start: bool,
    pub pause: bool,
    pub resume: bool,
    pub skip: bool,
    pub reset: bool,
}

pub fn menu_enabled(status: Status) -> MenuEnabled {
    MenuEnabled {
        // paused 时「开始」等价于继续，保持可用。
        start: status != Status::Running,
        pause: status == Status::Running,
        resume: status == Status::Paused,
        // 跳过只在有正在进行的段时有意义；idle 时禁用。
        skip: status != Status::Idle,
        reset: true,
    }
}

#[cfg(target_os = "windows")]
fn float_item_text(show_float: bool) -> &'static str {
    if show_float {
        "隐藏小浮窗"
    } else {
        "显示小浮窗"
    }
}

/// 建菜单与托盘、管理 `Gui`、开设置窗、装唤醒监听、起 tick 线程。
pub fn setup(
    handle: &AppHandle,
    app: App,
    gui_lock: std::fs::File,
    state: &State,
) -> Result<(), Box<dyn std::error::Error>> {
    let (config, warning) = app.config();
    if let Some(warning) = warning {
        eprintln!("[soul-tomato] {warning}");
    }
    let store_dir = app.store().dir().to_path_buf();
    let enabled = menu_enabled(state.status);
    let start = MenuItem::with_id(handle, "start", "开始", enabled.start, None::<&str>)?;
    let pause = MenuItem::with_id(handle, "pause", "暂停", enabled.pause, None::<&str>)?;
    let resume = MenuItem::with_id(handle, "resume", "继续", enabled.resume, None::<&str>)?;
    let skip = MenuItem::with_id(handle, "skip", "跳过", enabled.skip, None::<&str>)?;
    let reset = MenuItem::with_id(handle, "reset", "重置", enabled.reset, None::<&str>)?;
    let today = MenuItem::with_id(
        handle,
        "today",
        format!("今日完成：{} 段", state.completed_today),
        false,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(handle, "settings", "设置…", true, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "quit", "退出", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(handle)?;

    #[cfg(target_os = "windows")]
    let status_item = MenuItem::with_id(
        handle,
        "status",
        core::tray_status_line(state, app.clock()),
        false,
        None::<&str>,
    )?;
    #[cfg(target_os = "windows")]
    let float_item = MenuItem::with_id(
        handle,
        "float",
        float_item_text(config.show_float),
        true,
        None::<&str>,
    )?;
    #[cfg(target_os = "windows")]
    let status_separator = PredefinedMenuItem::separator(handle)?;
    #[cfg(target_os = "windows")]
    let float_separator = PredefinedMenuItem::separator(handle)?;

    #[cfg(target_os = "windows")]
    let menu = Menu::with_items(
        handle,
        &[
            &status_item,
            &status_separator,
            &start,
            &pause,
            &resume,
            &skip,
            &reset,
            &separator,
            &today,
            &float_item,
            &float_separator,
            &settings,
            &quit,
        ],
    )?;
    #[cfg(not(target_os = "windows"))]
    let menu = Menu::with_items(
        handle,
        &[
            &start, &pause, &resume, &skip, &reset, &separator, &today, &separator, &settings,
            &quit,
        ],
    )?;

    #[cfg(not(target_os = "windows"))]
    let initial_tooltip = core::tray_tooltip(state, &config);
    #[cfg(target_os = "windows")]
    let initial_tooltip = core::tray_tooltip_with_remaining(state, &config, app.clock());
    let gui = Gui {
        app,
        start_item: start,
        pause_item: pause,
        resume_item: resume,
        skip_item: skip,
        reset_item: reset,
        today_item: today,
        #[cfg(target_os = "windows")]
        status_item,
        #[cfg(target_os = "windows")]
        float_item,
        _gui_lock: gui_lock,
        active: Mutex::new(
            state.status == Status::Running || !state.pending_notifications.is_empty(),
        ),
        cv: Condvar::new(),
    };
    handle.manage(gui);

    let builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .tooltip(initial_tooltip)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| handle_menu(app, event.id().as_ref()));
    #[cfg(target_os = "macos")]
    let builder = builder.title("").icon_as_template(true);
    builder
        .icon(tauri::include_image!("icons/tray.png"))
        .build(handle)?;

    create_settings_window(handle)?;
    #[cfg(target_os = "windows")]
    if let Err(err) = crate::float::setup(handle, &store_dir, config.show_float) {
        // 浮窗/提醒窗失败不拖垮托盘；CLI/MCP 与托盘菜单仍可用，错误写 stderr。
        eprintln!("[soul-tomato] 初始化小浮窗/提醒窗失败（托盘继续运行）：{err}");
    }
    #[cfg(unix)]
    install_signal_handler(handle.clone());
    #[cfg(target_os = "windows")]
    crate::ipc::install_listener(handle.clone(), &store_dir)?;
    spawn_ticker(handle.clone());
    Ok(())
}

fn create_settings_window(handle: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let builder = tauri::WebviewWindowBuilder::new(
        handle,
        "settings",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("SoulTomato 设置")
    .inner_size(320.0, 420.0)
    .resizable(false)
    .maximizable(false)
    .visible(false);
    // Windows 设置窗多一行「显示小浮窗」开关，窗口高一点避免滚动。
    #[cfg(target_os = "windows")]
    let builder = builder.inner_size(320.0, 464.0);
    let window = builder.build()?;
    let hide_target = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            // 关窗只隐藏，不退出进程。
            api.prevent_close();
            let _ = hide_target.hide();
        }
    });
    Ok(())
}

pub fn open_settings(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("settings") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn handle_menu(handle: &AppHandle, id: &str) {
    let Some(gui) = handle.try_state::<Gui>() else {
        return;
    };
    match id {
        "start" => report(handle, gui.app.start()),
        "pause" => report(handle, gui.app.pause()),
        "resume" => report(handle, gui.app.resume()),
        "skip" => report(handle, gui.app.skip()),
        "reset" => report(handle, gui.app.reset()),
        "float" => toggle_float(handle),
        "settings" => open_settings(handle),
        "quit" => handle.exit(0),
        _ => {}
    }
}

fn toggle_float(handle: &AppHandle) {
    let Some(gui) = handle.try_state::<Gui>() else {
        return;
    };
    let (mut config, warning) = gui.app.config();
    if let Some(warning) = warning {
        eprintln!("[soul-tomato] {warning}");
    }
    config.show_float = !config.show_float;
    match gui.app.save_config(config) {
        Ok(_) => update_ui(handle),
        Err(err) => eprintln!("[soul-tomato] {err}"),
    }
}

fn report(handle: &AppHandle, result: Result<State, crate::state::AppError>) {
    match result {
        Ok(_) => update_ui(handle),
        Err(err) => eprintln!("[soul-tomato] {err}"),
    }
}

/// 把磁盘状态投影到菜单、托盘 tooltip 与（Windows）小浮窗；只在主线程调用。
pub fn update_ui(handle: &AppHandle) {
    let Some(gui) = handle.try_state::<Gui>() else {
        return;
    };
    let state = match gui.app.snapshot(false) {
        Ok(state) => state,
        Err(err) => {
            eprintln!("[soul-tomato] {err}");
            return;
        }
    };
    let (config, warning) = gui.app.config();
    if let Some(warning) = warning {
        eprintln!("[soul-tomato] {warning}");
    }
    gui.set_active(state.status == Status::Running || !state.pending_notifications.is_empty());
    let enabled = menu_enabled(state.status);
    let _ = gui.start_item.set_enabled(enabled.start);
    let _ = gui.pause_item.set_enabled(enabled.pause);
    let _ = gui.resume_item.set_enabled(enabled.resume);
    let _ = gui.skip_item.set_enabled(enabled.skip);
    let _ = gui.reset_item.set_enabled(enabled.reset);
    let _ = gui
        .today_item
        .set_text(format!("今日完成：{} 段", state.completed_today));
    #[cfg(target_os = "windows")]
    {
        let _ = gui
            .status_item
            .set_text(core::tray_status_line(&state, gui.app.clock()));
        let _ = gui.float_item.set_text(float_item_text(config.show_float));
    }
    if let Some(tray) = handle.tray_by_id("main") {
        #[cfg(target_os = "macos")]
        {
            let title = core::tray_title(&state, gui.app.clock());
            if std::env::var_os("SOUL_TOMATO_DEBUG").is_some() {
                eprintln!("[tray] title={title:?} status={}", state.status.as_str());
            }
            let _ = tray.set_title(Some(&title));
        }
        #[cfg(target_os = "windows")]
        if std::env::var_os("SOUL_TOMATO_DEBUG").is_some() {
            eprintln!(
                "[tray] status={} remaining={}",
                state.status.as_str(),
                core::tray_title(&state, gui.app.clock())
            );
        }
        #[cfg(not(target_os = "windows"))]
        let _ = tray.set_tooltip(Some(&core::tray_tooltip(&state, &config)));
        #[cfg(target_os = "windows")]
        let _ = tray.set_tooltip(Some(&core::tray_tooltip_with_remaining(
            &state,
            &config,
            gui.app.clock(),
        )));
    }
    #[cfg(target_os = "windows")]
    crate::float::refresh(handle, &state, &config, gui.app.clock());
}

#[cfg(target_os = "macos")]
fn set_tray_title(handle: &AppHandle, title: &str) {
    if let Some(tray) = handle.tray_by_id("main") {
        let _ = tray.set_title(Some(title));
    }
}

#[cfg(target_os = "windows")]
fn set_tray_icon(handle: &AppHandle, done: bool) {
    if let Some(tray) = handle.tray_by_id("main") {
        let icon = if done {
            tauri::include_image!("icons/32x32.png")
        } else {
            tauri::include_image!("icons/tray.png")
        };
        let _ = tray.set_icon(Some(icon));
    }
}

/// 只 running 时每 1 秒推进；paused/idle 在 Condvar 上等，不写盘、不轮询。
fn spawn_ticker(handle: AppHandle) {
    std::thread::spawn(move || loop {
        {
            let Some(gui) = handle.try_state::<Gui>() else {
                return;
            };
            gui.wait_active();
        }
        std::thread::sleep(Duration::from_millis(1000));
        let outcome = match handle.try_state::<Gui>() {
            Some(gui) => gui.app.tick(),
            None => return,
        };
        match outcome {
            Ok(Some(completion)) => {
                let notify_handle = handle.clone();
                let _ =
                    handle.run_on_main_thread(move || on_completion(&notify_handle, completion));
            }
            Ok(None) => {
                let tick_handle = handle.clone();
                let _ = handle.run_on_main_thread(move || update_ui(&tick_handle));
            }
            Err(err) => eprintln!("[soul-tomato] tick 失败：{err}"),
        }
    });
}

fn on_completion(handle: &AppHandle, completion: Completion) {
    update_ui(handle);
    let (config, _) = match handle.try_state::<Gui>() {
        Some(gui) => gui.app.config(),
        None => (Config::default(), None),
    };
    let message = control::completion_message(completion.phase, config.rounds_per_long_break);
    if config.notify {
        #[cfg(target_os = "macos")]
        {
            std::thread::spawn(move || match control::notify(&message) {
                Ok(()) => eprintln!("[soul-tomato] [notify] sent"),
                Err(err) => eprintln!("[soul-tomato] 通知失败：{err}"),
            });
        }
        #[cfg(target_os = "windows")]
        {
            match crate::float::show_reminder(handle, completion.phase, &message) {
                Ok(()) => eprintln!("[soul-tomato] [notify] reminder window shown"),
                Err(err) => eprintln!("[soul-tomato] 通知失败：{err}"),
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = message;
    }
    flash(handle.clone(), completion.phase);
}

/// 完成反馈：macOS 交替托盘标题；Windows 用浮窗高亮 + 托盘图标闪烁
/// （Windows 不支持托盘标题，不能让 `set_title` 变成空操作）。
fn flash(handle: AppHandle, phase: core::Phase) {
    #[cfg(target_os = "macos")]
    {
        let _ = phase;
        // 完成时 `✅` 与正常标题交替 3 次（200ms）。
        std::thread::spawn(move || {
            for _ in 0..3 {
                let tick = handle.clone();
                let _ = handle.run_on_main_thread(move || set_tray_title(&tick, "✅"));
                std::thread::sleep(Duration::from_millis(200));
                let tick = handle.clone();
                let _ = handle.run_on_main_thread(move || update_ui(&tick));
                std::thread::sleep(Duration::from_millis(200));
            }
            let tick = handle.clone();
            let _ = handle.run_on_main_thread(move || update_ui(&tick));
        });
    }
    #[cfg(target_os = "windows")]
    {
        crate::float::pulse(&handle, phase);
        std::thread::spawn(move || {
            for _ in 0..3 {
                let done = handle.clone();
                let _ = handle.run_on_main_thread(move || set_tray_icon(&done, true));
                std::thread::sleep(Duration::from_millis(250));
                let normal = handle.clone();
                let _ = handle.run_on_main_thread(move || set_tray_icon(&normal, false));
                std::thread::sleep(Duration::from_millis(250));
            }
            let normal = handle.clone();
            let _ = handle.run_on_main_thread(move || set_tray_icon(&normal, false));
        });
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (handle, phase);
}

#[cfg(unix)]
use std::sync::atomic::{AtomicI32, Ordering};

#[cfg(unix)]
static SIGNAL_PIPE: AtomicI32 = AtomicI32::new(-1);

#[cfg(unix)]
extern "C" fn on_signal(signal: libc::c_int) {
    // 信号处理器里只做 async-signal-safe 的 write(1 byte)：SIGUSR1=重读，SIGUSR2=开设置窗。
    let fd = SIGNAL_PIPE.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = [signal as u8];
        unsafe {
            libc::write(fd, byte.as_ptr() as *const libc::c_void, 1);
        }
    }
}

#[cfg(unix)]
fn install_signal_handler(handle: AppHandle) {
    let mut fds = [0i32; 2];
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if rc != 0 {
        eprintln!(
            "[soul-tomato] 建信号管道失败：{}",
            std::io::Error::last_os_error()
        );
        return;
    }
    SIGNAL_PIPE.store(fds[1], Ordering::SeqCst);
    unsafe {
        libc::signal(libc::SIGUSR1, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGUSR2, on_signal as *const () as libc::sighandler_t);
    }
    let read_fd = fds[0];
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        loop {
            let read = unsafe { libc::read(read_fd, byte.as_mut_ptr() as *mut libc::c_void, 1) };
            if read <= 0 {
                break;
            }
            let command = handle.clone();
            if byte[0] == libc::SIGUSR2 as u8 {
                let _ = handle.run_on_main_thread(move || open_settings(&command));
            } else {
                let _ = handle.run_on_main_thread(move || update_ui(&command));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_enabled_matrix_by_status() {
        let idle = menu_enabled(Status::Idle);
        assert!(idle.start, "idle 可开始");
        assert!(!idle.pause);
        assert!(!idle.resume);
        assert!(!idle.skip, "idle 时跳过必须禁用");
        assert!(idle.reset);

        let running = menu_enabled(Status::Running);
        assert!(!running.start);
        assert!(running.pause);
        assert!(!running.resume);
        assert!(running.skip, "running 时跳过可点");
        assert!(running.reset);

        let paused = menu_enabled(Status::Paused);
        assert!(paused.start, "paused 时开始等价于继续");
        assert!(!paused.pause);
        assert!(paused.resume);
        assert!(paused.skip, "paused 时跳过可点");
        assert!(paused.reset);
    }
}
