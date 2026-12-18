//! 仅处理还没有成功回执机制的 1.0.0。更新失败也可能没有回执，不能扩展到后续发行。
use super::super::recovery;
use super::{invalid, name, valid_item, RECEIPT};
use crate::diagnostics::storage::pin_directory;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::*;

#[cfg(not(feature = "update-test"))]
const APP: &str = "im.pid.xbgd.toolbox";
// https://github.com/jesongit/planet-toolbox/releases/tag/v1.0.0 的 Windows 便携版附件。
#[cfg(not(feature = "update-test"))]
const OFFICIAL: &str = "bcb072aeffbcc84e3d4dc8e1506582a897d3a4b0a31348a86bc903c6f7ea5b3a";

#[cfg(not(feature = "update-test"))]
fn trusted(id: &str, current: &Version) -> Option<String> {
    (id == APP && current.cmp_precedence(&Version::new(1, 0, 0)).is_gt())
        .then(|| OFFICIAL.to_owned())
}

#[cfg(feature = "update-test")]
fn trusted(id: &str, current: &Version) -> Option<String> {
    let test_id = id.strip_prefix("im.pid.xbgd.toolbox.test.")?;
    let version = Version::parse(&std::env::var("PLANET_UPDATE_TEST_LEGACY_VERSION").ok()?).ok()?;
    let digest = std::env::var("PLANET_UPDATE_TEST_LEGACY_SHA256").ok()?;
    (!test_id.is_empty()
        && test_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        && version.cmp_precedence(current).is_lt()
        && digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(digest)
}

fn reject() -> io::Error {
    invalid("历史备份来源无法确认")
}

// copy_tree 逐项创建新文件，不保留来源文件时间、链接或特殊属性。
fn timestamp(meta: &fs::Metadata, start: SystemTime) -> io::Result<()> {
    for when in [meta.created()?, meta.modified()?] {
        if when.duration_since(start).map_err(|_| reject())? > Duration::from_secs(2)
            || when > SystemTime::now()
        {
            return Err(reject());
        }
    }
    Ok(())
}

fn pin(path: &Path, directory: bool, delete_access: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if delete_access { DELETE } else { 0 })
        .share_mode(if directory {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: 文件保持打开，输出结构大小与 API 匹配。
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let attr = if directory {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_ARCHIVE
    };
    if info.dwFileAttributes != attr || (!directory && info.nNumberOfLinks != 1) {
        return Err(reject());
    }
    Ok(file)
}

fn json_object(file: &File) -> io::Result<()> {
    if file.metadata()?.len() > 2 * 1024 * 1024 {
        return Err(reject());
    }
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    if !value.as_object().is_some_and(|m| !m.is_empty()) {
        return Err(reject());
    }
    Ok(())
}

fn browser_component(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    match parts.as_slice() {
        ["Default", "Preferences.bak" | "Secure Preferences.bak"] => true,
        ["Subresource Filter", "Unindexed Rules", version, "adblock_snippet.js"]
        | ["Speech Recognition", version, "Microsoft.CognitiveServices.Speech.core.dll"] => version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        _ => false,
    }
}

// 根目录与工具箱文件严格枚举。浏览器内部键和文件名随 WebView2 变化，校验必要结构与整个树的来源特征。
fn layout(relative: &Path, directory: bool, file: &File) -> io::Result<()> {
    let path = relative.to_str().ok_or_else(reject)?.replace('\\', "/");
    match (path.as_str(), directory) {
        ("local" | "local/logs" | "local/EBWebView" | "local/EBWebView/Default", true) => Ok(()),
        ("local/toolbox-debug.enabled", false) => {
            let mut bytes = Vec::new();
            file.take(18).read_to_end(&mut bytes)?;
            if bytes != b"toolbox.debug.v1\n" {
                return Err(reject());
            }
            Ok(())
        }
        (
            "local/logs/toolbox-0.jsonl"
            | "local/logs/toolbox-1.jsonl"
            | "local/logs/toolbox-2.jsonl",
            false,
        ) if file.metadata()?.len() <= 2 * 1024 * 1024 => Ok(()),
        ("local/EBWebView/Local State" | "local/EBWebView/Default/Preferences", false) => {
            json_object(file)
        }
        _ if path.starts_with("local/EBWebView/") => {
            // 不把用户文档或可执行文件当成浏览器缓存。目录和每个子项仍须通过句柄和时间核验。
            if path.ends_with(' ') || path.ends_with('.') || path.contains(':') {
                return Err(reject());
            }
            if !directory {
                let extension = relative
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !matches!(
                    extension.as_str(),
                    "" | "hyb"
                        | "old"
                        | "json"
                        | "log"
                        | "pb"
                        | "dat"
                        | "db"
                        | "ldb"
                        | "db-journal"
                        | "db-wal"
                        | "baj"
                        | "baf"
                ) && !browser_component(&path["local/EBWebView/".len()..])
                {
                    return Err(reject());
                }
            }
            Ok(())
        }
        _ => Err(reject()),
    }
}

struct Checked {
    tree: Vec<File>,
    executable: File,
    local_state: bool,
    preferences: bool,
}

fn collect(
    root: &Path,
    dir: &Path,
    start: SystemTime,
    delete_access: bool,
    checked: &mut Checked,
) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        let relative = path.strip_prefix(root).map_err(invalid)?;
        if relative == Path::new("previous.exe") {
            continue;
        }
        if checked.tree.len() >= 4096 || relative.components().count() > 24 {
            return Err(reject());
        }
        let directory = valid_item(&path)?.is_dir();
        let file = pin(&path, directory, delete_access)?;
        timestamp(&file.metadata()?, start)?;
        layout(relative, directory, &file)?;
        if !directory {
            checked.local_state |= relative == Path::new("local/EBWebView/Local State");
            checked.preferences |= relative == Path::new("local/EBWebView/Default/Preferences");
        }
        checked.tree.push(file);
        if directory {
            collect(root, &path, start, delete_access, checked)?;
        }
    }
    Ok(())
}

fn inspect(root: &Path, target: &Path, digest: &str, delete_access: bool) -> io::Result<Checked> {
    name(root)?;
    let folder = pin(root, true, delete_access)?;
    let start = folder.metadata()?.created()?;
    timestamp(&folder.metadata()?, start)?;
    if target.starts_with(root.canonicalize()?) || recovery::exists(&root.join(RECEIPT))? {
        return Err(reject());
    }
    let mut executable = pin(&root.join("previous.exe"), false, delete_access)?;
    timestamp(&executable.metadata()?, start)?;
    let mut hash = Sha256::new();
    io::copy(&mut executable, &mut hash)?;
    if format!("{:x}", hash.finalize()) != digest {
        return Err(reject());
    }
    let mut checked = Checked {
        tree: vec![folder],
        executable,
        local_state: false,
        preferences: false,
    };
    collect(root, root, start, delete_access, &mut checked)?;
    if !checked.local_state || !checked.preferences {
        return Err(reject());
    }
    for handle in &checked.tree {
        timestamp(&handle.metadata()?, start)?;
    }
    Ok(checked)
}

// 只删除本次完整核验并锁住的对象，不递归删除目录名。若有其他正在使用的进程，先在旧 EXE 处停止。
fn remove(file: File) -> io::Result<()> {
    let flag = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: file 持有打开句柄，flag 在同步调用结束前有效。
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&flag as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn clear(base: &Path, target: &Path, digest: &str) -> io::Result<()> {
    let _base = pin_directory(base, false, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let target = target.canonicalize()?;
    let pending = base.join(recovery::PENDING);
    if recovery::exists(&pending)? {
        return Ok(());
    }
    for item in fs::read_dir(base)? {
        let path = item?.path();
        let Ok(checked) = inspect(&path, &target, digest, true) else {
            continue;
        };
        if recovery::exists(&pending)? || recovery::exists(&path.join(RECEIPT))? {
            continue;
        }
        remove(checked.executable)?;
        for entry in checked.tree.into_iter().rev() {
            remove(entry)?;
        }
    }
    Ok(())
}

pub(super) fn prune(id: &str, base: &Path, target: &Path, current: &Version) -> io::Result<()> {
    let Some(digest) = trusted(id, current) else {
        return Ok(());
    };
    let expected = dirs::data_local_dir()
        .ok_or_else(reject)?
        .join(format!("{id}.updates"));
    if base != expected {
        return Err(reject());
    }
    clear(base, target, &digest)
}

#[cfg(test)]
mod tests;
