//! Receipt-based cleanup and pre-receipt 1.0.0 cleanup have separate entry points.
//! A present receipt (even a damaged one) is never eligible for the legacy path.
#[cfg(windows)]
mod legacy;

#[cfg(windows)]
pub(super) fn prune_legacy(
    id: &str,
    base: &Path,
    target: &Path,
    current: &semver::Version,
) -> io::Result<()> {
    legacy::prune(id, base, target, current)
}

use super::{exclusive, invalid, valid_item, Snapshot};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

const RECEIPT: &str = "verified-v1.sha256";

fn regular(path: &Path) -> io::Result<fs::File> {
    if !valid_item(path)?.is_file() {
        return Err(invalid("备份文件类型异常"));
    }
    let file = exclusive(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file remains open, info points to a writable structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.nNumberOfLinks != 1 {
            return Err(invalid("备份含硬链接"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.nlink() != 1 {
            return Err(invalid("备份含硬链接"));
        }
    }
    Ok(file)
}

fn hash_tree(dir: &Path, hash: &mut Sha256, root: bool) -> io::Result<()> {
    if !valid_item(dir)?.is_dir() {
        return Err(invalid("无效备份目录"));
    }
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if root && name == RECEIPT {
            continue;
        }
        let directory = valid_item(&path)?.is_dir();
        if root
            && !(directory && (name == "local" || name == "roaming")
                || !directory && name == "previous.exe")
        {
            return Err(invalid("备份含额外内容"));
        }
        hash.update(if directory { b"d" } else { b"f" });
        hash.update((name.as_encoded_bytes().len() as u64).to_le_bytes());
        hash.update(name.as_encoded_bytes());
        if directory {
            hash_tree(&path, hash, false)?;
        } else {
            let mut file = regular(&path)?;
            let len = file.metadata()?.len();
            hash.update(len.to_le_bytes());
            if io::copy(&mut file, hash)? != len {
                return Err(invalid("备份文件大小改变"));
            }
        }
    }
    hash.update(b"e");
    Ok(())
}

fn name(root: &Path) -> io::Result<&str> {
    root.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| {
            s.strip_prefix("backup-")
                .is_some_and(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        })
        .ok_or_else(|| invalid("备份标识不匹配"))
}

pub(super) fn fingerprint(id: &str, root: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    hash_tree(root, &mut hash, true)?;
    if !valid_item(&root.join("previous.exe"))?.is_file() {
        return Err(invalid("缺少旧程序"));
    }
    Ok(format!(
        "planet-toolbox/1\n{id}\n{}\n{:x}\n",
        name(root)?,
        hash.finalize()
    ))
}

fn eligible(id: &str, root: &Path, target: &Path) -> io::Result<bool> {
    let folder = name(root)?;
    if !valid_item(root)?.is_dir() || target.starts_with(root.canonicalize()?) {
        return Ok(false);
    }
    let mut receipt = String::new();
    regular(&root.join(RECEIPT))?
        .take(512)
        .read_to_string(&mut receipt)?;
    Ok(
        receipt.starts_with(&format!("planet-toolbox/1\n{id}\n{folder}\n"))
            && receipt == fingerprint(id, root)?,
    )
}

impl Snapshot {
    // Publish a receipt only after the new frontend acknowledges data readback.
    pub(super) fn verified(&self, id: &str, expected: &str) -> io::Result<()> {
        let base = self.root.parent().ok_or_else(|| invalid("无效备份路径"))?;
        valid_item(base)?;
        if fingerprint(id, &self.root)? != expected {
            return Err(invalid("当前备份已变化"));
        }
        let mut receipt = fs::File::create_new(self.root.join(RECEIPT))?;
        receipt.write_all(expected.as_bytes())?;
        receipt.sync_all()
    }
}

// The new application needs previous.exe to authenticate the helper. Wait for
// the helper to exit and release its pinned handle before removing any snapshot.
pub(super) fn prune(id: &str, base: &Path, target: &Path) -> io::Result<()> {
    if !valid_item(base)?.is_dir() {
        return Err(invalid("无效备份路径"));
    }
    let target = target.canonicalize()?;
    let mut first_error = None;
    for entry in fs::read_dir(base)? {
        let path = entry?.path();
        if eligible(id, &path, &target).unwrap_or(false) {
            // Windows remove_dir_all does not follow directory links.
            if let Err(e) = fs::remove_dir_all(path) {
                first_error.get_or_insert(e);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}
