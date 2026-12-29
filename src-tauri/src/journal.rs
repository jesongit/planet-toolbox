//! Durable user records live in Roaming, alongside the data covered by update rollback.
use crate::diagnostics::storage::{leaf, optional, pin_directory};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

static WRITER: Mutex<()> = Mutex::new(());

fn path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let (kind, uid) = name.split_once('-').unwrap_or((name, ""));
    if name == "journal-owner"
        || (matches!(kind, "journal" | "daily" | "reminder")
            && (kind == name || valid_account(uid)))
    {
        Ok(root.join("records").join(format!("{name}.json")))
    } else {
        Err("未知记录类型".into())
    }
}

fn valid_account(uid: &str) -> bool {
    (1..=20).contains(&uid.len()) && uid.bytes().all(|c| c.is_ascii_digit())
}

// Keep both directory handles open without delete sharing throughout the operation.
fn pin(file: &Path, create: bool) -> io::Result<(File, File)> {
    let dir = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let root = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // MoveFileEx requires write sharing on the target directory even for a same-dir rename.
    Ok((
        pin_directory(root, create, FILE_SHARE_READ)?,
        pin_directory(dir, create, FILE_SHARE_READ | FILE_SHARE_WRITE)?,
    ))
}

fn mark(file: &Path) -> io::Result<()> {
    leaf(
        &file.with_extension("initialized"),
        FILE_GENERIC_WRITE,
        true,
    )?
    .sync_all()
}

fn read_pinned(file: &Path) -> io::Result<Option<String>> {
    let marker = optional(leaf(
        &file.with_extension("initialized"),
        FILE_GENERIC_READ,
        false,
    ))?;
    let Some(mut input) = optional(leaf(file, FILE_GENERIC_READ, false))? else {
        if marker.is_some() {
            return Err(io::Error::other("记录文件丢失，请从备份恢复"));
        }
        return Ok(None);
    };
    let mut data = String::new();
    input.read_to_string(&mut data)?;
    if marker.is_none() {
        // Repair an interrupted first save without rewriting user data.
        let _ = mark(file);
    }
    Ok(Some(data))
}

fn read(file: &Path) -> io::Result<Option<String>> {
    let _guard = WRITER
        .lock()
        .map_err(|_| io::Error::other("记录读取已暂停"))?;
    let Some(_dirs) = optional(pin(file, false))? else {
        return Ok(None);
    };
    read_pinned(file)
}

fn write(file: &Path, expected: Option<&str>, data: &str) -> io::Result<()> {
    let _guard = WRITER
        .lock()
        .map_err(|_| io::Error::other("记录写入已暂停"))?;
    // A stale WebView, a delayed migration or a late request must never replace newer data.
    let _dirs = pin(file, true)?;
    if read_pinned(file)?.as_deref() != expected {
        return Err(io::Error::other("本机记录已变化，请重新打开工具箱"));
    }
    let record = serde_json::from_str::<serde_json::Value>(data)?;
    if !record.is_object() {
        return Err(io::Error::other("记录格式异常"));
    }
    // 旧文件仍用于原账号，归属只能在第一次迁移时确定。
    if file.file_stem().is_some_and(|name| name == "journal-owner")
        && (expected.is_some() || !record["uid"].as_str().is_some_and(valid_account))
    {
        return Err(io::Error::other("旧记录归属无效或已确定"));
    }
    let dir = file.parent().ok_or_else(|| io::Error::other("无效目录"))?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(data.as_bytes())?;
    tmp.as_file().sync_all()?;
    if expected.is_some() {
        tmp.persist(file).map_err(|e| e.error)?;
    } else {
        tmp.persist_noclobber(file).map_err(|e| e.error)?;
        // Keep a tombstone independent of WebView so losing the file cannot revive legacy data.
        let _ = mark(file);
    }
    Ok(())
}

fn record_path(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    path(&root, name)
}

#[tauri::command]
pub async fn read_record(app: AppHandle, name: String) -> Result<Option<String>, String> {
    read(&record_path(&app, &name)?).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn write_record(
    app: AppHandle,
    name: String,
    expected: Option<String>,
    data: String,
) -> Result<(), String> {
    write(&record_path(&app, &name)?, expected.as_deref(), &data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn legacy_owner_is_write_once_and_account_names_preserve_leading_zeroes() {
        let root = tempfile::tempdir().unwrap();
        let file = path(root.path(), "journal-owner").unwrap();
        let owner = r#"{"uid":"00123"}"#;
        assert!(write(&file, None, r#"{"uid":"../user"}"#).is_err());
        write(&file, None, owner).unwrap();
        assert!(write(&file, Some(owner), r#"{"uid":"123"}"#).is_err());
        assert_eq!(read(&file).unwrap().as_deref(), Some(owner));
        for name in [
            "journal-",
            "daily-../a",
            "journal-1.2",
            "reminder-1:2",
            "other-3",
            "daily-123456789012345678901",
            "journal-１２",
            "journal-1/2",
        ] {
            assert!(path(root.path(), name).is_err());
        }
        for name in ["journal", "daily", "reminder"] {
            let f = |id| path(root.path(), &format!("{name}-{id}")).unwrap();
            write(&f("00123"), None, "{}").unwrap();
            assert_eq!(read(&f("123")).unwrap(), None);
            assert_eq!(read(&path(root.path(), name).unwrap()).unwrap(), None);
        }
    }

    #[test]
    fn reject_hard_links_and_lost_primary() {
        let root = tempfile::tempdir().unwrap();
        let f = path(root.path(), "journal").unwrap();
        let original = root.path().join("original");
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&original, "{}").unwrap();
        fs::hard_link(&original, &f).unwrap();
        assert!(read(&f).is_err());
        assert!(write(&f, Some("{}"), "{}").is_err());
        fs::remove_file(&f).unwrap();
        write(&f, None, "{}").unwrap();
        fs::remove_file(&f).unwrap();
        assert!(read(&f).is_err());
        assert!(write(&f, None, "{}").is_err());
    }

    #[test]
    fn failed_atomic_replace_keeps_original() {
        let root = tempfile::tempdir().unwrap();
        let f = path(root.path(), "journal").unwrap();
        write(&f, None, "{}").unwrap();
        let _lock = leaf(&f, FILE_GENERIC_READ, false).unwrap();
        assert!(write(&f, Some("{}"), r#"{"new":1}"#).is_err());
        assert_eq!(read(&f).unwrap().as_deref(), Some("{}"));
    }

    #[test]
    fn records_are_isolated_and_reject_stale_writes() {
        let root = tempfile::tempdir().unwrap();
        assert!(path(root.path(), "../journal").is_err());
        for name in ["journal", "daily", "reminder"] {
            let f = path(root.path(), name).unwrap();
            assert_eq!(read(&f).unwrap(), None);
            let old = r#"{"text":"旧记录"}"#;
            let new = r#"{"text":"新记录"}"#;
            write(&f, None, old).unwrap();
            write(&f, Some(old), new).unwrap();
            assert!(write(&f, None, old).is_err());
            assert!(write(&f, Some(old), old).is_err());
            assert!(write(&f, Some(new), "null").is_err());
            assert_eq!(read(&f).unwrap().as_deref(), Some(new));
        }
    }

    #[test]
    fn unreadable_record_must_not_be_reinitialized() {
        let root = tempfile::tempdir().unwrap();
        let f = path(root.path(), "journal").unwrap();
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, [0xff]).unwrap();
        assert!(read(&f).is_err());
        assert!(write(&f, None, "{}").is_err());
        assert_eq!(fs::read(f).unwrap(), [0xff]);
    }
}
