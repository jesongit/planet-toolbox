//! Read-only accounting. Only WebView2 may remove its own HTTP cache.
#[cfg(test)]
mod tests;
use serde::Serialize;
use std::{
    fs, io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};
use tauri::{AppHandle, Manager, WebviewWindow};
use webview2_com::{
    ClearBrowsingDataCompletedHandler, CoTaskMemPWSTR,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Profile2, ICoreWebView2_13, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
    },
};
use windows_core::Interface;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const PROFILE: &str = "EBWebView/Default";
const CACHE: &str = "EBWebView/Default/Cache";
const UNSAFE_PATH: &str = "无法确认缓存目录安全，已跳过清理";

#[derive(Default, Serialize)]
pub struct Usage {
    cache: u64,
    records: u64,
    logs: u64,
    other: u64,
    backups: u64,
    screenshots: u64,
    partial: bool,
}

// Pin each directory while enumerating its children. Reject junctions, symlinks
// and other reparse points even when they replace a checked entry before open.
fn pin(path: &Path) -> io::Result<fs::File> {
    let handle = fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = handle.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(handle)
}

fn pin_chain(path: &Path) -> io::Result<Vec<fs::File>> {
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    path.ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(pin)
        .collect()
}

fn visit(dir: &Path, depth: usize, count: &mut impl FnMut(&Path, u64)) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut complete = true;
    for entry in entries {
        let Ok(entry) = entry else {
            complete = false;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            complete = false;
            continue;
        };
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            complete = false;
        } else if meta.is_file() {
            count(&entry.path(), meta.len());
        } else if depth < 48 {
            let Ok(_guard) = pin(&entry.path()) else {
                complete = false;
                continue;
            };
            complete &= visit(&entry.path(), depth + 1, count);
        } else {
            complete = false;
        }
    }
    complete
}

fn scan(root: &Path, mut count: impl FnMut(&Path, u64)) -> bool {
    match pin_chain(root) {
        Ok(_guards) => visit(root, 0, &mut |path, bytes| {
            if let Ok(relative) = path.strip_prefix(root) {
                count(relative, bytes)
            }
        }),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

fn measure(local: &Path, roaming: &Path, updates: &Path, pictures: Option<&Path>) -> Usage {
    let mut usage = Usage::default();
    usage.partial = !scan(local, |path, size| {
        if path.starts_with(CACHE) {
            usage.cache += size;
        } else if path.starts_with("logs") {
            usage.logs += size;
        } else {
            usage.other += size;
        }
    });
    usage.partial |= !scan(roaming, |path, size| {
        if path.starts_with("records") {
            usage.records += size
        } else {
            usage.other += size
        }
    });
    usage.partial |= !scan(updates, |path, size| {
        if path.components().count() > 1 && path.to_string_lossy().starts_with("backup-") {
            usage.backups += size;
        }
    });
    usage.partial |= !pictures.is_some_and(|root| {
        scan(root, |path, size| {
            if path.components().count() == 1
                && path.to_string_lossy().starts_with("星布谷地-")
                && path.extension().is_some_and(|ext| ext == "png")
            {
                usage.screenshots += size;
            }
        })
    });
    usage
}

#[tauri::command]
pub async fn storage_usage(app: AppHandle) -> Result<Usage, &'static str> {
    tauri::async_runtime::spawn_blocking(move || {
        let local = app
            .path()
            .app_local_data_dir()
            .map_err(|_| "无法定位本机数据")?;
        let roaming = app.path().app_data_dir().map_err(|_| "无法定位手账")?;
        let updates = local.with_file_name(format!("{}.updates", app.config().identifier));
        // Drill builds must never inspect the user's real screenshots.
        let pictures = if cfg!(feature = "update-test") {
            None
        } else {
            dirs::picture_dir().map(|dir| dir.join(crate::screenshot::FOLDER))
        };
        Ok(measure(&local, &roaming, &updates, pictures.as_deref()))
    })
    .await
    .map_err(|_| "统计失败")?
}

#[tauri::command]
pub async fn clear_disk_cache(window: WebviewWindow) -> Result<(), &'static str> {
    tauri::async_runtime::spawn_blocking(move || {
        let local = window
            .path()
            .app_local_data_dir()
            .map_err(|_| UNSAFE_PATH)?;
        let expected = local.join(PROFILE);
        let _guards = pin_chain(&expected).map_err(|_| UNSAFE_PATH)?;
        if !scan(&local.join(CACHE), |_, _| {}) || crate::update::busy() {
            return Err(UNSAFE_PATH);
        }
        let (tx, rx) = mpsc::channel();
        window
            .with_webview(move |webview| {
                // COM calls stay on the WebView thread. Only the blocking worker waits.
                let start = || -> windows_core::Result<()> {
                    unsafe {
                        let core: ICoreWebView2_13 = webview.controller().CoreWebView2()?.cast()?;
                        let profile = core.Profile()?;
                        let mut raw = windows_core::PWSTR::null();
                        profile.ProfilePath(&mut raw)?;
                        if PathBuf::from(CoTaskMemPWSTR::from(raw).to_string()) != expected {
                            let _ = tx.send(Err(UNSAFE_PATH));
                            return Ok(());
                        }
                        let done = tx.clone();
                        let callback =
                            ClearBrowsingDataCompletedHandler::create(Box::new(move |status| {
                                let _ = done.send(status.map_err(|_| "WebView2 清理缓存失败"));
                                Ok(())
                            }));
                        profile.cast::<ICoreWebView2Profile2>()?.ClearBrowsingData(
                            COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
                            &callback,
                        )
                    }
                };
                if start().is_err() {
                    let _ = tx.send(Err("无法启动清理，请检查 WebView2 版本"));
                }
            })
            .map_err(|_| "无法连接 WebView2")?;
        rx.recv_timeout(Duration::from_secs(20))
            .map_err(|_| "未收到清理结果，请稍后刷新统计")?
    })
    .await
    .map_err(|_| "清理失败")?
}
