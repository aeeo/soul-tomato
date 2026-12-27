//! `config.json`：校验、原子写（Unix 0600，Windows 依赖用户目录 ACL）、最近 10 份备份。
//!
//! 配置只影响「下一段」；正在跑的段用启用时解析出的时长，不热改。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil;

pub const CONFIG_VERSION: u32 = 1;
pub const BACKUP_COUNT: usize = 10;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    pub work_minutes: u32,
    pub short_break_minutes: u32,
    pub long_break_minutes: u32,
    pub rounds_per_long_break: u32,
    pub notify: bool,
    /// Windows 小浮窗显隐；macOS 无小浮窗，该字段保留但不起作用。旧配置缺省为 true。
    pub show_float: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            work_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            rounds_per_long_break: 4,
            notify: true,
            show_float: true,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != CONFIG_VERSION {
            return Err(format!("version 只支持 {CONFIG_VERSION}"));
        }
        for (name, value) in [
            ("workMinutes", self.work_minutes),
            ("shortBreakMinutes", self.short_break_minutes),
            ("longBreakMinutes", self.long_break_minutes),
        ] {
            if !(1..=180).contains(&value) {
                return Err(format!("{name} 必须是 1..180 的整数：{value}"));
            }
        }
        if !(1..=12).contains(&self.rounds_per_long_break) {
            return Err(format!(
                "roundsPerLongBreak 必须是 1..12 的整数：{}",
                self.rounds_per_long_break
            ));
        }
        Ok(())
    }

    pub fn work_seconds(&self) -> i64 {
        self.work_minutes as i64 * 60
    }

    pub fn short_break_seconds(&self) -> i64 {
        self.short_break_minutes as i64 * 60
    }

    pub fn long_break_seconds(&self) -> i64 {
        self.long_break_minutes as i64 * 60
    }
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("config.json")
}

/// 读到坏配置不覆盖、不崩溃：返回默认值并给出警告文本，坏文件留在原地作为证据。
pub fn load_or_default(dir: &Path) -> (Config, Option<String>) {
    let path = config_path(dir);
    if !path.exists() {
        return (Config::default(), None);
    }
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Config>(&raw) {
            Ok(config) => match config.validate() {
                Ok(()) => (config, None),
                Err(err) => (
                    Config::default(),
                    Some(format!(
                        "{} 配置非法（{err}），本次用默认值；未覆盖原文件",
                        path.display()
                    )),
                ),
            },
            Err(err) => (
                Config::default(),
                Some(format!(
                    "{} 不是合法 JSON（{err}），本次用默认值；未覆盖原文件",
                    path.display()
                )),
            ),
        },
        Err(err) => (
            Config::default(),
            Some(format!(
                "{} 读取失败（{err}），本次用默认值",
                path.display()
            )),
        ),
    }
}

/// 设置窗会把读取结果写回磁盘，只有首次使用且没有配置文件时才允许默认值。
pub fn load_for_settings(dir: &Path) -> Result<Config, String> {
    let path = config_path(dir);
    match path.try_exists() {
        Ok(false) => Ok(Config::default()),
        Ok(true) => load(dir),
        Err(err) => Err(format!("检查 {} 失败：{err}", path.display())),
    }
}

pub fn load(dir: &Path) -> Result<Config, String> {
    let path = config_path(dir);
    let raw =
        fs::read_to_string(&path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let config: Config =
        serde_json::from_str(&raw).map_err(|e| format!("{} 不是合法 JSON：{e}", path.display()))?;
    config.validate()?;
    Ok(config)
}

pub fn save(dir: &Path, config: &Config) -> Result<(), String> {
    config.validate()?;
    fsutil::create_private_dir(dir)
        .map_err(|e| format!("创建配置目录 {} 失败：{e}", dir.display()))?;
    let path = config_path(dir);
    if path.exists() {
        rotate_backups(dir)?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| format!("序列化配置失败：{e}"))?;
    let tmp = dir.join(format!("config.json.tmp.{}", std::process::id()));
    {
        let mut file =
            fs::File::create(&tmp).map_err(|e| format!("写入 {} 失败：{e}", tmp.display()))?;
        file.write_all(text.as_bytes())
            .map_err(|e| format!("写入 {} 失败：{e}", tmp.display()))?;
        file.write_all(b"\n")
            .map_err(|e| format!("写入 {} 失败：{e}", tmp.display()))?;
        fsutil::restrict_file(&tmp).map_err(|e| format!("收紧文件权限失败：{e}"))?;
        file.sync_all()
            .map_err(|e| format!("同步 {} 失败：{e}", tmp.display()))?;
    }
    fsutil::replace_file(&tmp, &path).map_err(|e| format!("替换 {} 失败：{e}", path.display()))?;
    fsutil::sync_dir(dir);
    Ok(())
}

fn rotate_backups(dir: &Path) -> Result<(), String> {
    let current = config_path(dir);
    let oldest = dir.join(format!("config.json.bak.{BACKUP_COUNT}"));
    if oldest.exists() {
        fs::remove_file(&oldest).map_err(|e| format!("删除 {} 失败：{e}", oldest.display()))?;
    }
    for index in (1..BACKUP_COUNT).rev() {
        let from = dir.join(format!("config.json.bak.{index}"));
        if from.exists() {
            let to = dir.join(format!("config.json.bak.{}", index + 1));
            fs::rename(&from, &to).map_err(|e| format!("轮转 {} 失败：{e}", from.display()))?;
        }
    }
    let first = dir.join("config.json.bak.1");
    fs::copy(&current, &first).map_err(|e| format!("备份 {} 失败：{e}", first.display()))?;
    fsutil::restrict_file(&first).map_err(|e| format!("收紧备份权限失败：{e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "soul-tomato-config-{}-{}",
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

    #[test]
    fn settings_only_default_when_config_is_missing() {
        let dir = TempDir::new();
        let path = config_path(&dir.0);
        assert_eq!(load_for_settings(&dir.0).unwrap(), Config::default());
        fs::write(&path, r#"{"workMinutes":30}"#).unwrap();
        assert_eq!(load_for_settings(&dir.0).unwrap().work_minutes, 30);
        for bad in ["{", r#"{"workMinutes":0}"#, r#"{"version":2}"#] {
            fs::write(&path, bad).unwrap();
            assert!(load_for_settings(&dir.0).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(load_for_settings(&dir.0).is_err());
    }

    #[test]
    fn rejects_out_of_range() {
        let mut config = Config::default();
        config.work_minutes = 0;
        assert!(config.validate().unwrap_err().contains("workMinutes"));
        config.work_minutes = 181;
        assert!(config.validate().is_err());
        config.work_minutes = 25;
        config.rounds_per_long_break = 13;
        assert!(config
            .validate()
            .unwrap_err()
            .contains("roundsPerLongBreak"));
        config.rounds_per_long_break = 4;
        config.version = 2;
        assert!(config.validate().is_err());
    }

    #[test]
    fn saves_0600_and_round_trips() {
        let dir = TempDir::new();
        let mut config = Config::default();
        config.work_minutes = 30;
        config.notify = false;
        save(&dir.0, &config).unwrap();
        assert_eq!(load(&dir.0).unwrap(), config);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(config_path(&dir.0))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn legacy_config_without_show_float_defaults_to_true() {
        let dir = TempDir::new();
        let legacy = serde_json::json!({
            "version": 1,
            "workMinutes": 30,
            "shortBreakMinutes": 6,
            "longBreakMinutes": 20,
            "roundsPerLongBreak": 3,
            "notify": false,
        });
        fs::write(config_path(&dir.0), serde_json::to_string(&legacy).unwrap()).unwrap();
        let config = load(&dir.0).unwrap();
        assert!(config.show_float, "旧配置缺 showFloat 时默认显示浮窗");
        assert_eq!(config.work_minutes, 30);
    }

    #[test]
    fn show_float_round_trips() {
        let dir = TempDir::new();
        let mut config = Config::default();
        config.show_float = false;
        save(&dir.0, &config).unwrap();
        let raw = fs::read_to_string(config_path(&dir.0)).unwrap();
        assert!(raw.contains("\"showFloat\": false"), "写入字段应为 showFloat：{raw}");
        assert!(!load(&dir.0).unwrap().show_float);
    }

    #[test]
    fn rotates_at_most_ten_backups() {
        let dir = TempDir::new();
        for minute in 1..=13u32 {
            let mut config = Config::default();
            config.work_minutes = minute;
            save(&dir.0, &config).unwrap();
        }
        for index in 1..=BACKUP_COUNT {
            assert!(dir.0.join(format!("config.json.bak.{index}")).exists());
        }
        assert!(!dir.0.join("config.json.bak.11").exists());
    }

    #[test]
    fn bad_config_falls_back_without_overwriting() {
        let dir = TempDir::new();
        let path = config_path(&dir.0);
        fs::write(&path, b"{not-json").unwrap();
        let (config, warning) = load_or_default(&dir.0);
        assert_eq!(config, Config::default());
        assert!(warning.unwrap().contains("不是合法 JSON"));
        assert_eq!(fs::read(&path).unwrap(), b"{not-json");
    }
}
