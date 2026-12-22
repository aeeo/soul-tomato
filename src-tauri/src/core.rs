//! 状态机与纯函数：start / pause / resume / skip / reset / complete。
//!
//! 这里不碰文件、不碰 Tauri；`state::App` 负责加锁读写，GUI / CLI / MCP 共用同一套转移。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::Config;
use crate::timer::{self, Clock};

pub const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Work,
    ShortBreak,
    LongBreak,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Work => "work",
            Phase::ShortBreak => "shortBreak",
            Phase::LongBreak => "longBreak",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Phase::Work => "专注",
            Phase::ShortBreak => "短休",
            Phase::LongBreak => "长休",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Phase::Work => "🍅",
            Phase::ShortBreak => "☕",
            Phase::LongBreak => "🌿",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Idle,
    Running,
    Paused,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Running => "running",
            Status::Paused => "paused",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub version: u32,
    pub revision: u64,
    pub phase: Phase,
    pub status: Status,
    pub round: u32,
    pub completed_today: u32,
    pub day: String,
    pub duration_seconds: i64,
    pub remaining_seconds: i64,
    pub deadline_wall_ms: Option<i64>,
    pub deadline_uptime_ms: Option<i64>,
    /// 上次写入时的开机标识；重启后变化，用于区分「重启」与「合盖睡眠」。
    /// 旧版 state.json 没有这个字段，读入为 0，由 `normalize` 一次性补上。
    #[serde(default)]
    pub boot_id: i64,
    /// 本次开机的稳定标识（`kern.bootsessionuuid`）；旧 state 缺省为空，由 normalize 补。
    #[serde(default)]
    pub boot_session: String,
    /// 已结算但尚未被 tray 消费的通知队列；无 GUI 时保留，GUI 每次 tick 消费一条。
    #[serde(default)]
    pub pending_notifications: Vec<Completion>,
    /// 仅在旧版状态里用于识别重启；新逻辑改用 boot_session，保留字段只为兼容 v1。
    pub boot_anchor_wall_ms: i64,
    pub paused_remaining_seconds: Option<i64>,
    pub started_at: Option<String>,
    pub updated_at: String,
    pub last_completion_key: Option<String>,
    pub rebase_reason: Option<String>,
    pub gui_pid: i32,
}

impl State {
    pub fn new(clock: &dyn Clock, config: &Config) -> Self {
        let now = clock.now_wall_ms();
        let duration = config.work_seconds();
        Self {
            version: STATE_VERSION,
            revision: 0,
            phase: Phase::Work,
            status: Status::Idle,
            round: 1,
            completed_today: 0,
            day: timer::local_day(now),
            duration_seconds: duration,
            remaining_seconds: duration,
            deadline_wall_ms: None,
            deadline_uptime_ms: None,
            boot_id: clock.boot_id(),
            boot_session: clock.boot_session().unwrap_or_default(),
            pending_notifications: Vec::new(),
            boot_anchor_wall_ms: now - clock.now_uptime_ms(),
            paused_remaining_seconds: None,
            started_at: None,
            updated_at: timer::iso_from_ms(now),
            last_completion_key: None,
            rebase_reason: None,
            gui_pid: 0,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status == Status::Running
    }
}

/// 自然到点：返回给调用方决定是否发通知。通知键在建这一条时已经写进状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Completion {
    pub phase: Phase,
    pub key: String,
    pub completed_today: u32,
}

pub fn phase_seconds(phase: Phase, config: &Config) -> i64 {
    match phase {
        Phase::Work => config.work_seconds(),
        Phase::ShortBreak => config.short_break_seconds(),
        Phase::LongBreak => config.long_break_seconds(),
    }
}

/// 当前剩余秒数：running 只信 uptime 截止时刻，其余读冻结值。
pub fn remaining_seconds(state: &State, clock: &dyn Clock) -> i64 {
    match state.status {
        Status::Running => match state.deadline_uptime_ms {
            Some(deadline) => timer::seconds_from_ms(deadline - clock.now_uptime_ms()),
            None => state.remaining_seconds.max(0),
        },
        Status::Paused => state
            .paused_remaining_seconds
            .unwrap_or(state.remaining_seconds)
            .max(0),
        Status::Idle => state.remaining_seconds.max(0),
    }
}

pub fn round_for(completed_today: u32, config: &Config) -> u32 {
    let rounds = config.rounds_per_long_break.max(1);
    completed_today % rounds + 1
}

/// 从 idle 开始；paused 等价于继续；running 幂等。
pub fn start(state: &mut State, config: &Config, clock: &dyn Clock) -> bool {
    match state.status {
        Status::Running => false,
        Status::Paused => resume(state, config, clock),
        Status::Idle => {
            state.phase = Phase::Work;
            enter_phase(state, Phase::Work, config, clock);
            true
        }
    }
}

pub fn pause(state: &mut State, clock: &dyn Clock) -> bool {
    if state.status != Status::Running {
        return false;
    }
    let remaining = remaining_seconds(state, clock);
    state.status = Status::Paused;
    state.paused_remaining_seconds = Some(remaining);
    state.remaining_seconds = remaining;
    state.deadline_wall_ms = None;
    state.deadline_uptime_ms = None;
    true
}

pub fn resume(state: &mut State, config: &Config, clock: &dyn Clock) -> bool {
    if state.status != Status::Paused {
        return false;
    }
    let remaining = state
        .paused_remaining_seconds
        .unwrap_or(state.duration_seconds)
        .max(0);
    let now_wall = clock.now_wall_ms();
    let now_uptime = clock.now_uptime_ms();
    state.status = Status::Running;
    state.remaining_seconds = remaining;
    state.paused_remaining_seconds = None;
    state.deadline_wall_ms = Some(now_wall + remaining * 1000);
    state.deadline_uptime_ms = Some(now_uptime + remaining * 1000);
    state.boot_id = clock.boot_id();
    state.boot_session = clock.boot_session().unwrap_or_default();
    state.boot_anchor_wall_ms = now_wall - now_uptime;
    if state.started_at.is_none() {
        state.started_at = Some(timer::iso_from_ms(now_wall));
    }
    let _ = config;
    true
}

/// 跳过当前阶段：不增加今日完成数；work 跳到短休，休息跳回 work。
pub fn skip(state: &mut State, config: &Config, clock: &dyn Clock) -> bool {
    if state.status == Status::Idle {
        return false;
    }
    let next = match state.phase {
        Phase::Work => Phase::ShortBreak,
        _ => Phase::Work,
    };
    enter_phase(state, next, config, clock);
    true
}

/// 重置回 work 的 idle；保留今日完成数。
pub fn reset(state: &mut State, config: &Config, clock: &dyn Clock) -> bool {
    let duration = config.work_seconds();
    state.phase = Phase::Work;
    state.status = Status::Idle;
    state.duration_seconds = duration;
    state.remaining_seconds = duration;
    state.deadline_wall_ms = None;
    state.deadline_uptime_ms = None;
    state.paused_remaining_seconds = None;
    state.started_at = None;
    state.last_completion_key = None;
    state.round = round_for(state.completed_today, config);
    state.boot_id = clock.boot_id();
    state.boot_session = clock.boot_session().unwrap_or_default();
    state.boot_anchor_wall_ms = clock.now_wall_ms() - clock.now_uptime_ms();
    true
}

fn enter_phase(state: &mut State, phase: Phase, config: &Config, clock: &dyn Clock) {
    let duration = phase_seconds(phase, config);
    let now_wall = clock.now_wall_ms();
    let now_uptime = clock.now_uptime_ms();
    state.phase = phase;
    state.status = Status::Running;
    state.duration_seconds = duration;
    state.remaining_seconds = duration;
    state.deadline_wall_ms = Some(now_wall + duration * 1000);
    state.deadline_uptime_ms = Some(now_uptime + duration * 1000);
    state.boot_id = clock.boot_id();
    state.boot_session = clock.boot_session().unwrap_or_default();
    state.boot_anchor_wall_ms = now_wall - now_uptime;
    state.paused_remaining_seconds = None;
    state.started_at = Some(timer::iso_from_ms(now_wall));
    state.round = round_for(state.completed_today, config);
}

/// 自然完成：work 计入今日完成数；每 N 轮进入长休；休息结束回到 work。
fn complete(state: &mut State, config: &Config, clock: &dyn Clock) {
    let next = match state.phase {
        Phase::Work => {
            state.completed_today = state.completed_today.saturating_add(1);
            if state.completed_today % config.rounds_per_long_break.max(1) == 0 {
                Phase::LongBreak
            } else {
                Phase::ShortBreak
            }
        }
        _ => Phase::Work,
    };
    enter_phase(state, next, config, clock);
}

/// 读到状态时做的校正：
/// - 跨天清零（`day_rollover`）
/// - `boot_id` 变化（重启）→ 转 paused 保留剩余（`clock_reset`）
/// - `settle=true` 且 running 已到点 → 切换下一阶段并返回完成事件
///
/// 合盖睡眠或改墙钟都不改变 `boot_session`，也不改变 `CLOCK_UPTIME_RAW` 的截止时刻，
/// 因此不会被误判成重启。
pub fn normalize(state: &mut State, config: &Config, clock: &dyn Clock, settle: bool) -> bool {
    let mut changed = false;
    let now_wall = clock.now_wall_ms();
    let today = timer::local_day(now_wall);

    if state.day != today {
        state.day = today;
        state.completed_today = 0;
        state.round = 1;
        state.rebase_reason = Some("day_rollover".into());
        changed = true;
    }

    if state.status == Status::Running {
        // 主判据：本次开机的 bootsessionuuid。改墙钟、合盖都不变，只有重启才变。
        let session = clock.boot_session().filter(|value| !value.is_empty());
        let boot_id = clock.boot_id();
        match session {
            Some(session) => {
                if state.boot_session.is_empty() {
                    // 旧版 state：补写开机标识。只有旧 deadline 明显超出本段时长
                    // （不可能值）才按重启处理，避免升级时误暂停。
                    let stale = remaining_seconds(state, clock) > state.duration_seconds + 1;
                    state.boot_session = session;
                    state.boot_id = boot_id;
                    changed = true;
                    if stale {
                        mark_clock_reset(state, clock);
                    }
                } else if state.boot_session != session {
                    state.boot_session = session;
                    state.boot_id = boot_id;
                    mark_clock_reset(state, clock);
                    changed = true;
                }
            }
            None => {
                // 兜底：只有 kern.bootsessionuuid 不可读时才看 boottime 秒值。
                // 这条路径下改墙钟仍可能误判，日志里会保留原因；macOS 14+ 正常可读。
                let unknown = state.boot_id == 0 && boot_id != 0;
                let boot_changed = state.boot_id != 0 && boot_id != 0 && state.boot_id != boot_id;
                let stale = unknown && remaining_seconds(state, clock) > state.duration_seconds + 1;
                if unknown {
                    state.boot_id = boot_id;
                    changed = true;
                }
                if boot_changed || stale {
                    state.boot_id = boot_id;
                    mark_clock_reset(state, clock);
                    changed = true;
                }
            }
        }

        if state.status == Status::Running && settle && remaining_seconds(state, clock) <= 0 {
            let key = match (state.deadline_wall_ms, state.day.clone()) {
                (Some(deadline), day) => format!("{day}:{}:{deadline}", state.phase.as_str()),
                (None, day) => format!("{day}:{}", state.phase.as_str()),
            };
            let phase = state.phase;
            state.last_completion_key = Some(key.clone());
            complete(state, config, clock);
            // 通知不在结算进程里发：只入待通知队列，由 tray tick 逐条消费一次。
            // 队列而不是单值：长时间无 GUI 连续完成多段时也不会丢。
            state.pending_notifications.push(Completion {
                key,
                phase,
                completed_today: state.completed_today,
            });
            changed = true;
        }
    }

    changed
}

fn mark_clock_reset(state: &mut State, clock: &dyn Clock) {
    let remaining = state.remaining_seconds.max(0);
    state.status = Status::Paused;
    state.paused_remaining_seconds = Some(remaining);
    state.remaining_seconds = remaining;
    state.deadline_wall_ms = None;
    state.deadline_uptime_ms = None;
    state.rebase_reason = Some("clock_reset".into());
    state.boot_session = clock.boot_session().unwrap_or_default();
    state.boot_id = clock.boot_id();
}

pub fn status_json(
    state: &State,
    config: &Config,
    clock: &dyn Clock,
    app_running: bool,
    app_pid: i32,
) -> Value {
    let remaining = remaining_seconds(state, clock);
    json!({
        "version": STATE_VERSION,
        "revision": state.revision,
        "generatedAt": timer::iso_from_ms(clock.now_wall_ms()),
        "phase": state.phase.as_str(),
        "status": state.status.as_str(),
        "remainingSeconds": remaining,
        "remainingText": timer::format_remaining(remaining),
        "durationSeconds": state.duration_seconds,
        "round": round_for(state.completed_today, config),
        "completedToday": state.completed_today,
        "day": state.day,
        "startedAt": state.started_at,
        "deadlineAt": state.deadline_wall_ms.map(timer::iso_from_ms),
        "config": config,
        "app": { "running": app_running, "pid": if app_running { app_pid } else { 0 } },
        "clock": { "source": "uptime", "rebaseReason": state.rebase_reason },
    })
}

pub fn human_line(state: &State, config: &Config, clock: &dyn Clock) -> String {
    let remaining = timer::format_remaining(remaining_seconds(state, clock));
    match state.status {
        Status::Idle => format!(
            "{} 空闲 · {remaining} · 今日完成 {}",
            state.phase.label(),
            state.completed_today
        ),
        Status::Running => format!(
            "{} 运行中 · {remaining} · 今日完成 {} · 第 {}/{} 轮",
            state.phase.label(),
            state.completed_today,
            round_for(state.completed_today, config),
            config.rounds_per_long_break
        ),
        Status::Paused => format!(
            "{} 已暂停 · {remaining} · 今日完成 {}",
            state.phase.label(),
            state.completed_today
        ),
    }
}

pub fn tray_title(state: &State, clock: &dyn Clock) -> String {
    let remaining = timer::format_remaining(remaining_seconds(state, clock));
    match state.status {
        Status::Idle => String::new(),
        Status::Paused => format!("⏸ {remaining}"),
        Status::Running => format!("{} {remaining}", state.phase.glyph()),
    }
}

/// macOS 托盘 tooltip 的原格式（保持既有行为不变）。
pub fn tray_tooltip(state: &State, config: &Config) -> String {
    format!(
        "SoulTomato · {} · 今日完成 {}/{}",
        match state.status {
            Status::Idle => "空闲",
            Status::Running => state.phase.label(),
            Status::Paused => "已暂停",
        },
        state.completed_today,
        config.rounds_per_long_break
    )
}

/// Windows tooltip：阶段、剩余时间、运行状态与今日完成数。
pub fn tray_tooltip_with_remaining(state: &State, config: &Config, clock: &dyn Clock) -> String {
    let remaining = timer::format_remaining(remaining_seconds(state, clock));
    format!(
        "SoulTomato · {} · {} {} · 今日完成 {}/{}",
        match state.status {
            Status::Idle => "空闲",
            Status::Running => "运行中",
            Status::Paused => "已暂停",
        },
        state.phase.label(),
        remaining,
        state.completed_today,
        config.rounds_per_long_break
    )
}

/// Windows 托盘菜单顶部的状态行（Windows 托盘不支持标题文字，只能放进菜单项）。
pub fn tray_status_line(state: &State, clock: &dyn Clock) -> String {
    let remaining = timer::format_remaining(remaining_seconds(state, clock));
    match state.status {
        Status::Idle => format!("{} {} {remaining} · 空闲", state.phase.glyph(), state.phase.label()),
        Status::Running => format!(
            "{} {} {remaining} · 运行中",
            state.phase.glyph(),
            state.phase.label()
        ),
        Status::Paused => format!("⏸ {} {remaining} · 已暂停", state.phase.label()),
    }
}

/// Windows 小浮窗内容；字段只增不改，供 `float.js` 渲染。
pub fn float_payload(state: &State, config: &Config, clock: &dyn Clock) -> Value {
    let remaining = remaining_seconds(state, clock);
    json!({
        "phase": state.phase.as_str(),
        "phaseLabel": state.phase.label(),
        "phaseGlyph": state.phase.glyph(),
        "status": state.status.as_str(),
        "statusLabel": match state.status {
            Status::Idle => "空闲",
            Status::Running => "运行中",
            Status::Paused => "已暂停",
        },
        "remainingSeconds": remaining,
        "remainingText": timer::format_remaining(remaining),
        "completedToday": state.completed_today,
        "roundsPerLongBreak": config.rounds_per_long_break,
        "round": round_for(state.completed_today, config),
    })
}

pub fn completion_title(phase: Phase) -> &'static str {
    match phase {
        Phase::Work => "专注结束",
        Phase::ShortBreak => "短休结束",
        Phase::LongBreak => "长休结束",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timer::FakeClock;
    use std::sync::Arc;

    const WALL: i64 = 1_795_744_800_000; // 2026-11-27T02:00:00Z（本地上午，避免测试跨天）
    const UPTIME: i64 = 5_000;

    fn clock() -> Arc<FakeClock> {
        FakeClock::new(WALL, UPTIME)
    }

    fn state(clock: &FakeClock, config: &Config) -> State {
        State::new(clock, config)
    }

    #[test]
    fn start_uses_work_duration_and_running_deadline() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        assert!(start(&mut s, &config, &*clock));
        assert_eq!(s.status, Status::Running);
        assert_eq!(s.phase, Phase::Work);
        assert_eq!(s.duration_seconds, 1500);
        assert_eq!(remaining_seconds(&s, &*clock), 1500);
        assert_eq!(s.deadline_uptime_ms, Some(UPTIME + 1_500_000));
        assert!(!start(&mut s, &config, &*clock), "running 时重复开始是幂等");
    }

    #[test]
    fn pause_freezes_and_resume_keeps_remaining() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.advance(400_000);
        assert_eq!(remaining_seconds(&s, &*clock), 1100);
        assert!(pause(&mut s, &*clock));
        clock.advance(60_000);
        assert_eq!(remaining_seconds(&s, &*clock), 1100);
        assert!(resume(&mut s, &config, &*clock));
        clock.advance(100_000);
        assert_eq!(remaining_seconds(&s, &*clock), 1000);
        assert_eq!(s.status, Status::Running);
    }

    #[test]
    fn skip_enters_short_break_without_counting() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        assert!(skip(&mut s, &config, &*clock));
        assert_eq!(s.phase, Phase::ShortBreak);
        assert_eq!(s.duration_seconds, 300);
        assert_eq!(s.completed_today, 0);
    }

    #[test]
    fn fourth_work_completion_enters_long_break() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        for round in 1..=4 {
            s.phase = Phase::Work;
            s.status = Status::Running;
            s.completed_today = round - 1;
            clock.advance(1_500_000);
            // 直接构造到点状态，走 normalize 的真实切换。
            s.deadline_uptime_ms = Some(clock.now_uptime_ms());
            s.deadline_wall_ms = Some(clock.now_wall_ms());
            s.pending_notifications.clear();
            normalize(&mut s, &config, &*clock, true);
            assert!(!s.pending_notifications.is_empty());
            assert_eq!(s.completed_today, round);
            let expected = if round == 4 {
                Phase::LongBreak
            } else {
                Phase::ShortBreak
            };
            assert_eq!(s.phase, expected, "第 {round} 轮");
        }
        assert_eq!(s.duration_seconds, 900);
    }

    #[test]
    fn reset_keeps_completed_today() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        s.completed_today = 3;
        s.phase = Phase::ShortBreak;
        s.status = Status::Running;
        assert!(reset(&mut s, &config, &*clock));
        assert_eq!(s.phase, Phase::Work);
        assert_eq!(s.status, Status::Idle);
        assert_eq!(s.completed_today, 3);
        assert_eq!(s.remaining_seconds, 1500);
    }

    #[test]
    fn normalize_completes_once_and_writes_key_first() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.advance(1_500_000);
        let changed = normalize(&mut s, &config, &*clock, true);
        assert!(changed);
        let completion = s.pending_notifications.first().cloned().expect("应当到点");
        assert_eq!(completion.phase, Phase::Work);
        assert_eq!(
            s.last_completion_key.as_deref(),
            Some(completion.key.as_str())
        );
        assert_eq!(s.phase, Phase::ShortBreak);
        let again = normalize(&mut s, &config, &*clock, true);
        assert!(!again, "同一段不能重复完成");
    }

    #[test]
    fn reboot_pauses_and_keeps_remaining() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.advance(300_000);
        // 模拟重启：墙钟继续，uptime 归零，开机标识变化。
        let fake = FakeClock::with_boot(clock.now_wall_ms() + 700_000, 100, 2);
        let changed = normalize(&mut s, &config, &*fake, true);
        assert!(changed);
        assert!(s.pending_notifications.is_empty());
        assert_eq!(s.status, Status::Paused);
        assert_eq!(s.rebase_reason.as_deref(), Some("clock_reset"));
        assert_eq!(s.boot_id, 2);
        assert_eq!(s.boot_session, "boot-2");
        // 按最后一次落盘快照冻结（开始时的 1500），不从失效的 uptime 截止时刻瞎算。
        assert_eq!(s.paused_remaining_seconds, Some(1500));
    }

    #[test]
    fn lid_sleep_keeps_running_and_remaining() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.advance(300_000); // 已走 5 分钟，剩 1200
                                // 合盖：墙钟前进 5 分钟，uptime 冻结，开机标识不变。
        clock.sleep_with_uptime_frozen(300_000);
        let changed = normalize(&mut s, &config, &*clock, true);
        assert!(!changed, "同一次开机内的睡眠不应改状态/write");
        assert!(s.pending_notifications.is_empty());
        assert_eq!(s.status, Status::Running);
        assert_eq!(s.rebase_reason, None);
        assert_eq!(remaining_seconds(&s, &*clock), 1200);
    }

    #[test]
    fn wall_clock_change_does_not_pause() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.advance(60_000);
        let session = clock.boot_session().unwrap();
        // 真机改墙钟会同时改 kern.boottime；bootsessionuuid 不变。
        clock.set_wall(clock.now_wall_ms() + 3_600_000);
        clock.set_boot_id(99);
        clock.set_boot_session(session.clone());
        let changed = normalize(&mut s, &config, &*clock, true);
        assert!(!changed, "boottime 秒值变化不得触发重启判定");
        assert!(s.pending_notifications.is_empty());
        assert_eq!(s.status, Status::Running);
        assert_eq!(s.rebase_reason, None);
        assert_eq!(s.boot_session, session);
        assert_eq!(remaining_seconds(&s, &*clock), 1440);
    }

    #[test]
    fn legacy_state_without_boot_id_is_adopted() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        s.boot_id = 0; // 旧版 state.json
        s.boot_session.clear();
        clock.sleep_with_uptime_frozen(300_000);
        let changed = normalize(&mut s, &config, &*clock, true);
        assert!(changed, "补写 bootSession");
        assert!(s.pending_notifications.is_empty());
        assert_eq!(s.status, Status::Running);
        assert_eq!(s.boot_session, "boot-1");
        assert_eq!(remaining_seconds(&s, &*clock), 1500);
    }

    #[test]
    fn sleep_does_not_consume_pomodoro() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        start(&mut s, &config, &*clock);
        clock.sleep_with_uptime_frozen(600_000); // 合盖 10 分钟
        assert_eq!(remaining_seconds(&s, &*clock), 1500);
    }

    #[test]
    fn day_rollover_clears_count_and_sets_reason() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        s.completed_today = 3;
        clock.advance(86_400_000);
        let changed = normalize(&mut s, &config, &*clock, true);
        assert!(changed);
        assert!(s.pending_notifications.is_empty());
        assert_eq!(s.completed_today, 0);
        assert_eq!(s.rebase_reason.as_deref(), Some("day_rollover"));
    }

    #[test]
    fn tray_title_is_fixed_width_while_running() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        assert_eq!(tray_title(&s, &*clock), "");
        start(&mut s, &config, &*clock);
        assert_eq!(tray_title(&s, &*clock), "🍅 25:00");
        clock.advance(8_000);
        assert_eq!(tray_title(&s, &*clock), "🍅 24:52");
        pause(&mut s, &*clock);
        assert_eq!(tray_title(&s, &*clock), "⏸ 24:52");
    }

    #[test]
    fn windows_status_texts_carry_phase_remaining_and_state() {
        let clock = clock();
        let config = Config::default();
        let mut s = state(&clock, &config);
        assert_eq!(tray_tooltip(&s, &config), "SoulTomato · 空闲 · 今日完成 0/4");
        assert!(tray_tooltip_with_remaining(&s, &config, &*clock).contains("空闲"));
        start(&mut s, &config, &*clock);
        clock.advance(8_000);
        let tooltip = tray_tooltip_with_remaining(&s, &config, &*clock);
        assert!(
            tooltip.contains("运行中") && tooltip.contains("专注") && tooltip.contains("24:52"),
            "{tooltip}"
        );
        assert_eq!(tray_tooltip(&s, &config), "SoulTomato · 专注 · 今日完成 0/4");
        assert_eq!(tray_status_line(&s, &*clock), "🍅 专注 24:52 · 运行中");
        let payload = float_payload(&s, &config, &*clock);
        assert_eq!(payload["remainingText"], "24:52");
        assert_eq!(payload["phaseLabel"], "专注");
        assert_eq!(payload["statusLabel"], "运行中");
        pause(&mut s, &*clock);
        assert_eq!(tray_status_line(&s, &*clock), "⏸ 专注 24:52 · 已暂停");
        assert_eq!(completion_title(Phase::Work), "专注结束");
    }
}
