//! 时钟与时间格式。
//!
//! 倒计时只信 `CLOCK_UPTIME_RAW`：合盖睡眠时它不前进，所以睡眠不计入番茄。
//! 墙钟只用于展示、跨天判断与「重启/改时钟」兜底。

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

/// 时间源。GUI 用系统时钟；测试注入 `FakeClock`，不睡真实时间。
pub trait Clock: Send + Sync {
    fn now_wall_ms(&self) -> i64;
    fn now_uptime_ms(&self) -> i64;
    /// 本次开机的稳定标识（macOS `kern.bootsessionuuid`）。
    /// 改墙钟不会改变它；取不到返回 None。
    fn boot_session(&self) -> Option<String> {
        None
    }

    /// 旧判据：`kern.boottime` 秒值。改墙钟会跟着变，只作为 boot_session 不可用时的兜底。
    fn boot_id(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_wall_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    fn now_uptime_ms(&self) -> i64 {
        #[cfg(target_os = "macos")]
        {
            // CLOCK_UPTIME_RAW：睡眠期间不前进。
            let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) };
            if rc == 0 {
                return ts.tv_sec as i64 * 1000 + ts.tv_nsec as i64 / 1_000_000;
            }
        }
        // 非 macOS 的测试/开发构建：单调时钟从进程启动起算。
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let start = START.get_or_init(std::time::Instant::now);
        start.elapsed().as_millis() as i64
    }

    fn boot_session(&self) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            return sysctl_string("kern.bootsessionuuid");
        }
        #[allow(unreachable_code)]
        None
    }

    fn boot_id(&self) -> i64 {
        #[cfg(target_os = "macos")]
        {
            // `kern.boottime` 是本次开机的墙钟时刻；重启后必然变化。
            // 只读它，不依赖 `wall - uptime` 的漂移（睡眠会让这个差变大）。
            let mut tv: libc::timeval = unsafe { std::mem::zeroed() };
            let mut size = std::mem::size_of::<libc::timeval>();
            let name = b"kern.boottime\0";
            let rc = unsafe {
                libc::sysctlbyname(
                    name.as_ptr() as *const libc::c_char,
                    &mut tv as *mut libc::timeval as *mut libc::c_void,
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc == 0 {
                return tv.tv_sec as i64;
            }
        }
        0
    }
}

fn sysctl_string(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut size: usize = 0;
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            buffer.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let value = String::from_utf8_lossy(&buffer[..size])
        .trim_matches(['\0', '\n', ' '])
        .to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// 测试用可控时钟：墙钟与 uptime 可以分别推进，用来模拟合盖与改时钟。
pub struct FakeClock {
    wall_ms: AtomicI64,
    uptime_ms: AtomicI64,
    boot_id: AtomicI64,
    boot_session: std::sync::Mutex<String>,
}

impl FakeClock {
    pub fn new(wall_ms: i64, uptime_ms: i64) -> Arc<Self> {
        Self::with_boot(wall_ms, uptime_ms, 1)
    }

    /// 指定开机标识；模拟重启时换一个值，uptime 同时归零。
    pub fn with_boot(wall_ms: i64, uptime_ms: i64, boot_id: i64) -> Arc<Self> {
        Arc::new(Self {
            wall_ms: AtomicI64::new(wall_ms),
            uptime_ms: AtomicI64::new(uptime_ms),
            boot_id: AtomicI64::new(boot_id),
            boot_session: std::sync::Mutex::new(format!("boot-{boot_id}")),
        })
    }

    pub fn advance(&self, ms: i64) {
        self.wall_ms.fetch_add(ms, Ordering::SeqCst);
        self.uptime_ms.fetch_add(ms, Ordering::SeqCst);
    }

    /// 合盖：墙钟前进，uptime 冻结。
    pub fn sleep_with_uptime_frozen(&self, wall_ms: i64) {
        self.wall_ms.fetch_add(wall_ms, Ordering::SeqCst);
    }

    pub fn set_wall(&self, wall_ms: i64) {
        self.wall_ms.store(wall_ms, Ordering::SeqCst);
    }

    pub fn set_boot_id(&self, boot_id: i64) {
        self.boot_id.store(boot_id, Ordering::SeqCst);
        *self.boot_session.lock().unwrap() = format!("boot-{boot_id}");
    }

    pub fn set_boot_session(&self, session: impl Into<String>) {
        *self.boot_session.lock().unwrap() = session.into();
    }

    /// 模拟只拿到旧判据（boot_session 不可读）。
    pub fn clear_boot_session(&self) {
        self.boot_session.lock().unwrap().clear();
    }
}

impl Clock for FakeClock {
    fn now_wall_ms(&self) -> i64 {
        self.wall_ms.load(Ordering::SeqCst)
    }

    fn now_uptime_ms(&self) -> i64 {
        self.uptime_ms.load(Ordering::SeqCst)
    }

    fn boot_session(&self) -> Option<String> {
        let value = self.boot_session.lock().unwrap().clone();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    }

    fn boot_id(&self) -> i64 {
        self.boot_id.load(Ordering::SeqCst)
    }
}

/// 剩余秒数向上取整：剩 0.2 秒仍显示 1 秒，归零才是 0。
pub fn seconds_from_ms(ms: i64) -> i64 {
    if ms <= 0 {
        0
    } else {
        (ms + 999) / 1000
    }
}

/// 固定 `MM:SS`；分钟超过两位时自然变成三位（如 `150:00`）。
pub fn format_remaining(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let minutes = seconds / 60;
    let secs = seconds % 60;
    if minutes >= 100 {
        format!("{minutes}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

/// UTC ISO-8601，精确到秒：`2026-11-27T14:05:00Z`。
pub fn iso_from_ms(ms: i64) -> String {
    let total_seconds = ms.div_euclid(1000);
    let days = total_seconds.div_euclid(86_400);
    let secs_of_day = total_seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// 本地日期 `YYYY-MM-DD`，用于跨天清零。
pub fn local_day(ms: i64) -> String {
    #[cfg(target_os = "macos")]
    {
        let seconds: libc::time_t = (ms.div_euclid(1000)) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::localtime_r(&seconds, &mut tm) };
        if !rc.is_null() {
            return format!(
                "{:04}-{:02}-{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday
            );
        }
    }
    // 兜底用 UTC，保证字段形状不变。
    let days = ms.div_euclid(1000).div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant 的 civil_from_days，避免为一个日期格式引入额外 crate。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_fixed_width() {
        assert_eq!(format_remaining(1500), "25:00");
        assert_eq!(format_remaining(59), "00:59");
        assert_eq!(format_remaining(0), "00:00");
        assert_eq!(format_remaining(9000), "150:00");
        assert_eq!(format_remaining(-3), "00:00");
    }

    #[test]
    fn rounds_remaining_up() {
        assert_eq!(seconds_from_ms(1), 1);
        assert_eq!(seconds_from_ms(1000), 1);
        assert_eq!(seconds_from_ms(1001), 2);
        assert_eq!(seconds_from_ms(0), 0);
        assert_eq!(seconds_from_ms(-100), 0);
    }

    #[test]
    fn formats_iso_utc() {
        assert_eq!(iso_from_ms(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_ms(1_795_790_400_000), "2026-11-27T14:40:00Z");
    }

    #[test]
    fn fake_clock_keeps_uptime_when_sleeping() {
        let clock = FakeClock::new(1_000_000, 5_000);
        clock.advance(2_000);
        assert_eq!(clock.now_wall_ms(), 1_002_000);
        assert_eq!(clock.now_uptime_ms(), 7_000);
        clock.sleep_with_uptime_frozen(120_000);
        assert_eq!(clock.now_wall_ms(), 1_122_000);
        assert_eq!(clock.now_uptime_ms(), 7_000);
        assert_eq!(clock.boot_id(), 1, "睡眠不改变开机标识");
        clock.set_boot_id(2);
        assert_eq!(clock.boot_id(), 2);
        assert_eq!(clock.boot_session().as_deref(), Some("boot-2"));
    }
}
