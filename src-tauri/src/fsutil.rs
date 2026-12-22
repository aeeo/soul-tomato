//! 跨平台原子写辅助：Unix 用 0600/0700 + 目录 fsync；Windows 依赖用户目录 ACL，
//! 替换目标文件时对短暂占用做有限重试。

use std::fs;
use std::io;
use std::path::Path;

/// 创建私有数据目录；Unix 收紧到 0700，Windows 依赖 `%APPDATA%` 的用户 ACL。
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// 收紧文件权限；Windows 没有 Unix mode，跳过（由用户目录 ACL 约束）。
pub fn restrict_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// 用临时文件原子替换目标。Windows 上杀毒/索引短暂占用目标时重试几次。
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let mut last = None;
        for attempt in 0..6u64 {
            match fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
                }
            }
        }
        return Err(last.unwrap_or_else(|| io::Error::other("替换文件失败")));
    }
    #[cfg(not(target_os = "windows"))]
    {
        fs::rename(from, to)
    }
}

/// 目录 fsync；Windows 不能通过 std 打开目录，临时文件在 rename 前已 sync_all。
pub fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(handle) = fs::File::open(dir) {
            let _ = handle.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "soul-tomato-fsutil-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        create_private_dir(&path).unwrap();
        path
    }

    #[test]
    fn replace_file_overwrites_existing() {
        let dir = temp_dir("replace");
        let target = dir.join("a.json");
        let tmp = dir.join("a.json.tmp");
        fs::write(&target, b"old").unwrap();
        fs::write(&tmp, b"new").unwrap();
        replace_file(&tmp, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restrict_file_keeps_content_readable() {
        let dir = temp_dir("restrict");
        let path = dir.join("b.json");
        fs::write(&path, b"{}").unwrap();
        restrict_file(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        let _ = fs::remove_dir_all(&dir);
    }
}
