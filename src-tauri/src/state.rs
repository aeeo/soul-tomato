//! `state.json` / `state.lock` / `gui.lock`：跨进程唯一事实源。
//!
//! 写入协议（GUI / CLI / MCP 共用）：
//! 1. 文件锁（Unix `flock` / Windows `LockFileEx`），最多等 500ms（超时 CLI 退出 4）；
//! 2. 持锁读，读-改-写，禁止盲写；
//! 3. 临时文件 + fsync + rename + chmod 0600（仅 Unix；Windows 依赖用户目录 ACL）+ fsync(dir)，
//!    `revision += 1`；
//! 4. 释放锁；GUI 存活时 Unix 发 `SIGUSR1`，Windows 置位命名事件让它重读。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fs2::FileExt;

use crate::config::{self, Config};
use crate::core::{self, Completion, State, STATE_VERSION};
use crate::fsutil;
use crate::timer::{self, Clock, SystemClock};

pub const APP_DIR: &str = "soul-tomato";
const LOCK_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum AppError {
    /// 参数或配置非法 → 退出码 2
    Config(String),
    /// 状态不可读 / 损坏 / 版本不支持 → 退出码 3
    State(String),
    UnsupportedVersion(u32),
    /// 锁超时 → 退出码 4
    LockTimeout,
    Io(String),
}

impl AppError {
    pub fn code(&self) -> i32 {
        match self {
            AppError::Config(_) => 2,
            AppError::State(_) | AppError::UnsupportedVersion(_) | AppError::Io(_) => 3,
            AppError::LockTimeout => 4,
        }
    }

    pub fn message(&self) -> String {
        match self {
            AppError::Config(m)
            | AppError::State(m)
            | AppError::Io(m) => m.clone(),
            AppError::UnsupportedVersion(version) => format!(
                "state.json 的 version={version}，本程序只支持 {STATE_VERSION}；不覆盖更高版本的状态"
            ),
            AppError::LockTimeout => "等待 state.lock 超过 500ms；另一个进程正在写状态".into(),
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for AppError {}

impl From<io::Error> for AppError {
    fn from(value: io::Error) -> Self {
        AppError::Io(value.to_string())
    }
}

/// Windows 上 fs2 的锁冲突返回 `ERROR_LOCK_VIOLATION`，标准库不一定映射成
/// `WouldBlock`；用 fs2 自己的“争用错误”做比较，Unix 的 `flock` 也走同一条路。
fn is_lock_contended(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::WouldBlock {
        return true;
    }
    match (err.raw_os_error(), fs2::lock_contended_error().raw_os_error()) {
        (Some(actual), Some(contended)) => actual == contended,
        _ => false,
    }
}

pub fn data_dir() -> Result<PathBuf, AppError> {
    if let Ok(value) = std::env::var("SOUL_TOMATO_HOME") {
        if !value.trim().is_empty() {
            return Ok(PathBuf::from(value));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = std::env::var("HOME") {
            return Ok(PathBuf::from(home)
                .join("Library/Application Support")
                .join(APP_DIR));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Ok(PathBuf::from(appdata).join(APP_DIR));
            }
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return Ok(PathBuf::from(profile)
                    .join("AppData")
                    .join("Roaming")
                    .join(APP_DIR));
            }
        }
    }
    Err(AppError::Io(
        "找不到用户数据目录：设置 SOUL_TOMATO_HOME 后重试".into(),
    ))
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open() -> Result<Self, AppError> {
        // 不在这里建目录：`--mcp-list` 只导出声明，不应要求写用户数据目录。
        Ok(Self { dir: data_dir()? })
    }

    pub fn at(dir: PathBuf) -> Result<Self, AppError> {
        fsutil::create_private_dir(&dir)
            .map_err(|e| AppError::Io(format!("创建数据目录 {} 失败：{e}", dir.display())))?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join("state.lock")
    }

    fn gui_lock_path(&self) -> PathBuf {
        self.dir.join("gui.lock")
    }

    fn open_lock(&self, path: &Path) -> Result<fs::File, AppError> {
        fsutil::create_private_dir(&self.dir)
            .map_err(|e| AppError::Io(format!("创建数据目录 {} 失败：{e}", self.dir.display())))?;
        fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .map_err(|e| AppError::Io(format!("打开锁文件 {} 失败：{e}", path.display())))
    }

    fn lock_exclusive(&self, file: &fs::File) -> Result<(), AppError> {
        let start = Instant::now();
        loop {
            match file.try_lock_exclusive() {
                Ok(()) => return Ok(()),
                Err(err) if is_lock_contended(&err) => {
                    if start.elapsed() >= LOCK_TIMEOUT {
                        return Err(AppError::LockTimeout);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) => return Err(AppError::Io(format!("获取 state.lock 失败：{err}"))),
            }
        }
    }

    /// 持锁读；损坏或更高版本如实报错，不静默重建。
    fn read_locked(&self) -> Result<State, AppError> {
        let path = self.state_path();
        if !path.exists() {
            return Err(AppError::State("state.json 不存在".into()));
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| AppError::State(format!("读取 {} 失败：{e}", path.display())))?;
        let value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| AppError::State(format!("{} 不是合法 JSON：{e}", path.display())))?;
        let version = value
            .get("version")
            .and_then(|v| v.as_u64())
            .unwrap_or(STATE_VERSION as u64);
        if version > STATE_VERSION as u64 {
            return Err(AppError::UnsupportedVersion(version as u32));
        }
        serde_json::from_value(value)
            .map_err(|e| AppError::State(format!("{} 结构不合法：{e}", path.display())))
    }

    fn write_locked(&self, state: &State) -> Result<(), AppError> {
        let path = self.state_path();
        let text = serde_json::to_string_pretty(state)
            .map_err(|e| AppError::Io(format!("序列化状态失败：{e}")))?;
        let tmp = self.dir.join(format!(
            "state.json.tmp.{}.{}",
            std::process::id(),
            timer::SystemClock.now_wall_ms()
        ));
        {
            let mut file = fs::File::create(&tmp)
                .map_err(|e| AppError::Io(format!("写入 {} 失败：{e}", tmp.display())))?;
            file.write_all(text.as_bytes())
                .map_err(|e| AppError::Io(format!("写入 {} 失败：{e}", tmp.display())))?;
            file.write_all(b"\n")
                .map_err(|e| AppError::Io(format!("写入 {} 失败：{e}", tmp.display())))?;
            fsutil::restrict_file(&tmp)
                .map_err(|e| AppError::Io(format!("收紧文件权限失败：{e}")))?;
            file.sync_all()
                .map_err(|e| AppError::Io(format!("同步 {} 失败：{e}", tmp.display())))?;
        }
        fsutil::replace_file(&tmp, &path)
            .map_err(|e| AppError::Io(format!("替换 {} 失败：{e}", path.display())))?;
        fsutil::sync_dir(&self.dir);
        Ok(())
    }

    /// 读-改-写。`changed=false` 时不写盘、不递增 revision。
    /// 返回写盘后的最终状态（含新的 revision），调用方不需要再读一次。
    pub fn update(
        &self,
        clock: &dyn Clock,
        body: impl FnOnce(&mut State, &Config, &dyn Clock) -> bool,
    ) -> Result<(State, bool), AppError> {
        let lock = self.open_lock(&self.lock_path())?;
        self.lock_exclusive(&lock)?;

        let (config, warning) = config::load_or_default(&self.dir);
        if let Some(warning) = warning {
            eprintln!("[soul-tomato] {warning}");
        }
        let mut state = if self.state_path().exists() {
            self.read_locked()?
        } else {
            State::new(clock, &config)
        };
        if state.version != STATE_VERSION {
            return Err(AppError::UnsupportedVersion(state.version));
        }

        let changed = body(&mut state, &config, clock);
        if changed {
            state.revision = state.revision.saturating_add(1);
            state.updated_at = timer::iso_from_ms(clock.now_wall_ms());
            self.write_locked(&state)?;
        }
        let _ = lock.unlock();
        Ok((state, changed))
    }

    /// 只读快照；不存在时返回默认状态。需要校正时走 `App::snapshot`。
    pub fn read_raw(&self, clock: &dyn Clock) -> Result<State, AppError> {
        let lock = self.open_lock(&self.lock_path())?;
        self.lock_exclusive(&lock)?;
        let config = config::load_or_default(&self.dir).0;
        let state = if self.state_path().exists() {
            self.read_locked()?
        } else {
            State::new(clock, &config)
        };
        let _ = lock.unlock();
        Ok(state)
    }

    /// GUI 独占 `gui.lock`；拿不到说明已有实例在跑。
    pub fn try_gui_lock(&self) -> Result<Option<fs::File>, AppError> {
        let file = self.open_lock(&self.gui_lock_path())?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(file)),
            Err(err) if is_lock_contended(&err) => Ok(None),
            Err(err) => Err(AppError::Io(format!("获取 gui.lock 失败：{err}"))),
        }
    }

    /// 不用 pid 判断 GUI（pid 会复用）：`gui.lock` 被占用就是 GUI 活着。
    pub fn gui_running(&self) -> bool {
        match self.open_lock(&self.gui_lock_path()) {
            Ok(file) => match file.try_lock_exclusive() {
                Ok(()) => {
                    let _ = file.unlock();
                    false
                }
                Err(err) if is_lock_contended(&err) => true,
                Err(_) => false,
            },
            Err(_) => false,
        }
    }

    /// 用给定状态覆盖（仅 GUI 处理损坏状态时使用）：持锁直接写，不读旧文件。
    pub fn replace(&self, state: &State) -> Result<(), AppError> {
        let lock = self.open_lock(&self.lock_path())?;
        self.lock_exclusive(&lock)?;
        let mut state = state.clone();
        state.updated_at = timer::iso_from_ms(timer::SystemClock.now_wall_ms());
        self.write_locked(&state)?;
        let _ = lock.unlock();
        Ok(())
    }

    pub fn corrupt_backup(&self) -> Result<PathBuf, AppError> {
        let source = self.state_path();
        if !source.exists() {
            return Ok(source);
        }
        let target = self.dir.join(format!(
            "state.json.corrupt.{}",
            timer::SystemClock.now_wall_ms()
        ));
        fs::rename(&source, &target)
            .map_err(|e| AppError::Io(format!("备份损坏状态 {} 失败：{e}", source.display())))?;
        Ok(target)
    }
}

/// GUI / CLI / MCP 共用的入口；每次操作都持锁重读，内存里没有第二份事实。
pub struct App {
    store: Store,
    clock: Arc<dyn Clock>,
    signal_gui: bool,
}

impl App {
    pub fn open() -> Result<Self, AppError> {
        Ok(Self {
            store: Store::open()?,
            clock: Arc::new(SystemClock),
            signal_gui: true,
        })
    }

    pub fn open_for_gui() -> Result<Self, AppError> {
        Ok(Self {
            store: Store::open()?,
            clock: Arc::new(SystemClock),
            signal_gui: false,
        })
    }

    pub fn with_parts(store: Store, clock: Arc<dyn Clock>, signal_gui: bool) -> Self {
        Self {
            store,
            clock,
            signal_gui,
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    pub fn config(&self) -> (Config, Option<String>) {
        config::load_or_default(self.store.dir())
    }

    pub fn save_config(&self, config: Config) -> Result<Config, AppError> {
        config.validate().map_err(AppError::Config)?;
        config::save(self.store.dir(), &config).map_err(AppError::Config)?;
        Ok(config)
    }

    /// 读状态并做跨天/重启校正。`settle=true` 时，到点的段会被任何入口推进到下一阶段，
    /// 并落一个待通知标记；通知仍只由 tray tick 消费发送。
    pub fn snapshot(&self, settle: bool) -> Result<State, AppError> {
        let (state, _) = self.store.update(&*self.clock, |state, config, clock| {
            core::normalize(state, config, clock, settle)
        })?;
        Ok(state)
    }

    /// GUI 的每秒 tick：结算到点的段，并消费一个待通知标记。
    /// 返回 `Some` 时调用方负责发送一次通知；无 GUI 时标记留在磁盘上。
    pub fn tick(&self) -> Result<Option<Completion>, AppError> {
        let mut pending = None;
        let (_, changed) = self.store.update(&*self.clock, |state, config, clock| {
            let mut changed = core::normalize(state, config, clock, true);
            if !state.pending_notifications.is_empty() {
                // 每次 tick 只消费一条；队列里还有时 tray 会继续唤醒。
                pending = Some(state.pending_notifications.remove(0));
                changed = true;
            }
            changed
        })?;
        if changed {
            self.signal_gui();
        }
        Ok(pending)
    }

    pub fn start(&self) -> Result<State, AppError> {
        self.action(|state, config, clock| core::start(state, config, clock))
    }

    pub fn pause(&self) -> Result<State, AppError> {
        self.action(|state, _config, clock| core::pause(state, clock))
    }

    pub fn resume(&self) -> Result<State, AppError> {
        self.action(|state, config, clock| core::resume(state, config, clock))
    }

    pub fn skip(&self) -> Result<State, AppError> {
        self.action(|state, config, clock| core::skip(state, config, clock))
    }

    pub fn reset(&self) -> Result<State, AppError> {
        self.action(|state, config, clock| core::reset(state, config, clock))
    }

    fn action<F>(&self, body: F) -> Result<State, AppError>
    where
        F: FnOnce(&mut State, &Config, &dyn Clock) -> bool,
    {
        let (state, changed) = self.store.update(&*self.clock, |state, config, clock| {
            // 到点后的任意命令都先幂等结算，再执行动作；避免 start 卡在 running 00:00。
            let mut changed = core::normalize(state, config, clock, true);
            changed |= body(state, config, clock);
            changed
        })?;
        if changed {
            self.signal_gui();
        }
        Ok(state)
    }

    /// 打开 App：已经在跑就让它弹设置窗，否则按 bundle 启动。
    pub fn open_app(&self) -> Result<(), AppError> {
        if self.store.gui_running() {
            if let Ok(state) = self.store.read_raw(&*self.clock) {
                if state.gui_pid > 0 {
                    return crate::control::signal_settings(self.store.dir(), state.gui_pid)
                        .map_err(AppError::Io);
                }
            }
        }
        crate::control::open_app().map_err(AppError::Io)
    }

    pub fn status_json(&self, state: &State) -> serde_json::Value {
        let (config, warning) = self.config();
        if let Some(warning) = warning {
            eprintln!("[soul-tomato] {warning}");
        }
        core::status_json(
            state,
            &config,
            &*self.clock,
            self.store.gui_running(),
            state.gui_pid,
        )
    }

    /// 写 GUI 自己的 pid。
    pub fn set_gui_pid(&self, pid: i32) -> Result<State, AppError> {
        let (state, changed) = self.store.update(&*self.clock, |state, _config, _clock| {
            let changed = state.gui_pid != pid;
            state.gui_pid = pid;
            changed
        })?;
        if changed {
            self.signal_gui();
        }
        Ok(state)
    }

    /// 启动时遇到损坏/更高版本：备份坏文件后重建为 idle，不越权覆盖证据。
    pub fn recover_state(&self, unsupported: bool) -> Result<State, AppError> {
        if unsupported {
            // 更高版本不自动覆盖，交给调用方报错退出。
            return self.snapshot(false);
        }
        let backup = self.store.corrupt_backup()?;
        if backup.exists() {
            eprintln!("[soul-tomato] 状态损坏，已备份为 {}", backup.display());
        }
        let (config, _) = self.config();
        let state = State::new(&*self.clock, &config);
        self.store.replace(&state)?;
        Ok(state)
    }

    fn signal_gui(&self) {
        if !self.signal_gui {
            return;
        }
        let state = match self.store.read_raw(&*self.clock) {
            Ok(state) => state,
            Err(_) => return,
        };
        if state.gui_pid <= 0 || !self.store.gui_running() {
            return;
        }
        #[cfg(unix)]
        unsafe {
            // ESRCH 当没有 GUI，不重试；不因为 pid 复用去猜。
            libc::kill(state.gui_pid, libc::SIGUSR1);
        }
        #[cfg(target_os = "windows")]
        {
            // 命名事件按数据目录隔离；GUI 没起来时 OpenEvent 失败，忽略。
            let _ = crate::ipc::signal_wake(self.store.dir());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timer::FakeClock;
    use std::sync::atomic::{AtomicU64, Ordering};

    const WALL: i64 = 1_795_790_400_000;
    const UPTIME: i64 = 5_000;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "soul-tomato-state-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::SeqCst)
            ));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn app(dir: &Path, clock: Arc<FakeClock>) -> App {
        App::with_parts(Store::at(dir.to_path_buf()).unwrap(), clock, false)
    }

    #[test]
    fn writes_0600_and_increments_revision_only_on_change() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        let first = app.start().unwrap();
        assert_eq!(first.revision, 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.0.join("state.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(fs::metadata(dir.0.join("state.json")).unwrap().is_file());
        let again = app.start().unwrap();
        assert_eq!(again.revision, 1, "running 再 start 不写盘");
        let paused = app.pause().unwrap();
        assert_eq!(paused.revision, 2);
    }

    #[test]
    fn rejects_higher_version() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        fs::write(
            dir.0.join("state.json"),
            r#"{"version":2,"phase":"work","status":"idle"}"#,
        )
        .unwrap();
        let app = app(&dir.0, clock);
        match app.snapshot(false) {
            Err(AppError::UnsupportedVersion(2)) => {}
            other => panic!("应报版本不支持，实际 {other:?}"),
        }
    }

    #[test]
    fn corrupt_state_is_reported_not_silently_replaced() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        fs::write(dir.0.join("state.json"), b"{broken").unwrap();
        let app = app(&dir.0, clock);
        assert!(matches!(app.snapshot(false), Err(AppError::State(_))));
        assert_eq!(fs::read(dir.0.join("state.json")).unwrap(), b"{broken");
    }

    #[test]
    fn corrupt_state_can_be_backed_up_and_rebuilt() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        fs::write(dir.0.join("state.json"), b"{broken").unwrap();
        let app = app(&dir.0, clock);
        let state = app.recover_state(false).unwrap();
        assert_eq!(state.status, crate::core::Status::Idle);
        let backups: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("state.json.corrupt.")
            })
            .collect();
        assert_eq!(backups.len(), 1);
    }

    #[test]
    fn multiple_pending_notifications_are_not_lost() {
        use crate::core::Phase;
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);
        app.snapshot(true).unwrap(); // work 完成，队列 1
        clock.advance(300_000);
        app.snapshot(true).unwrap(); // 短休完成，队列 2
        assert_eq!(app.snapshot(false).unwrap().pending_notifications.len(), 2);

        let first = app.tick().unwrap().expect("第一条");
        assert_eq!(first.phase, Phase::Work);
        let second = app.tick().unwrap().expect("第二条不得丢");
        assert_eq!(second.phase, Phase::ShortBreak);
        assert!(app.tick().unwrap().is_none());
        assert!(app
            .snapshot(false)
            .unwrap()
            .pending_notifications
            .is_empty());
    }

    #[test]
    fn legacy_state_without_new_fields_migrates() {
        use crate::core::Status;
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let first = app(&dir.0, clock.clone());
        first.start().unwrap();
        let mut value = serde_json::to_value(first.snapshot(false).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("bootSession");
        object.remove("pendingNotifications");
        fs::write(
            dir.0.join("state.json"),
            serde_json::to_string(&value).unwrap(),
        )
        .unwrap();

        let reopened = app(&dir.0, clock.clone());
        let state = reopened.snapshot(false).unwrap();
        assert_eq!(state.status, Status::Running);
        assert!(
            !state.boot_session.is_empty(),
            "旧 state 应补写 bootSession"
        );
        assert!(state.pending_notifications.is_empty());
    }

    #[test]
    fn gui_running_is_false_without_lock() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock);
        assert!(!app.store().gui_running());
    }

    #[test]
    fn status_settles_expired_work_exactly_once() {
        use crate::core::{Phase, Status};
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);

        let first = app.snapshot(true).unwrap();
        assert_eq!(first.status, Status::Running);
        assert_eq!(
            first.phase,
            Phase::ShortBreak,
            "无 GUI 时 status 也要推进阶段"
        );
        assert_eq!(first.completed_today, 1);
        assert!(
            !first.pending_notifications.is_empty(),
            "结算必须留下待通知标记"
        );
        assert_eq!(first.remaining_seconds, 300);

        let again = app.snapshot(true).unwrap();
        assert_eq!(again.completed_today, 1, "重复 status 不得重复计数");
        assert_eq!(again.phase, Phase::ShortBreak);
    }

    #[test]
    fn pending_notification_survives_without_gui_then_tick_sends_once() {
        use crate::core::Phase;
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);

        let settled = app.snapshot(true).unwrap();
        assert!(!settled.pending_notifications.is_empty());
        let completion = app.tick().unwrap().expect("GUI 起来后必须补发一次");
        assert_eq!(completion.phase, Phase::Work);
        assert_eq!(completion.completed_today, 1);
        assert!(
            app.snapshot(false)
                .unwrap()
                .pending_notifications
                .is_empty(),
            "消费后必须清除标记"
        );
        assert!(app.tick().unwrap().is_none(), "同一段不得重复发");
    }

    #[test]
    fn start_after_expiry_is_usable() {
        use crate::core::{Phase, Status};
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);

        let state = app.start().unwrap();
        assert_eq!(state.status, Status::Running);
        assert_eq!(state.phase, Phase::ShortBreak, "start 先结算到下一阶段");
        assert!(
            core::remaining_seconds(&state, &*clock) > 0,
            "不得再停在 running 00:00"
        );
        assert_eq!(state.completed_today, 1);
    }

    #[test]
    fn expired_break_settles_back_to_work() {
        use crate::core::{Phase, Status};
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);
        app.snapshot(true).unwrap(); // 进入短休
        clock.advance(300_000);

        let state = app.snapshot(true).unwrap();
        assert_eq!(state.status, Status::Running);
        assert_eq!(state.phase, Phase::Work);
        assert_eq!(state.completed_today, 1, "休息结束不再加完成数");
        assert!(!state.pending_notifications.is_empty());
    }

    #[test]
    fn pending_notification_is_cleared_by_tick_even_when_paused() {
        use crate::core::Status;
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);
        app.snapshot(true).unwrap();
        app.pause().unwrap();
        let state = app.snapshot(false).unwrap();
        assert_eq!(state.status, Status::Paused);
        assert!(!state.pending_notifications.is_empty());
        assert!(app.tick().unwrap().is_some(), "暂停态也要把待通知发出去");
        assert!(app
            .snapshot(false)
            .unwrap()
            .pending_notifications
            .is_empty());
    }

    #[test]
    fn tray_tick_emits_completion_exactly_once() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        app.start().unwrap();
        clock.advance(1_500_000);

        let first = app.tick().unwrap();
        assert!(first.is_some(), "到点后的第一次 tick 必须发完成事件");
        let key = first.unwrap().key;
        assert_eq!(
            app.snapshot(false).unwrap().last_completion_key.as_deref(),
            Some(key.as_str())
        );
        assert!(
            app.tick().unwrap().is_none(),
            "同一段只发一次，第二次 tick 不得重复"
        );
    }

    #[test]
    fn lock_is_released_between_writes_and_times_out_when_held() {
        let dir = TempDir::new();
        let clock = FakeClock::new(WALL, UPTIME);
        let app = app(&dir.0, clock.clone());
        // 同一进程连续两次写都必须拿到锁：Windows 的 LockFileEx 也不可重入。
        app.start().unwrap();
        app.pause().unwrap();
        assert_eq!(app.snapshot(false).unwrap().revision, 2);

        let held = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.0.join("state.lock"))
            .unwrap();
        held.try_lock_exclusive().unwrap();
        let started = Instant::now();
        let locked = app.resume();
        assert!(matches!(locked, Err(AppError::LockTimeout)), "锁被占用时必须超时");
        assert!(started.elapsed() >= Duration::from_millis(450));
        drop(held);
        assert!(app.resume().is_ok(), "持锁方释放后必须能重新获取");
    }
}
