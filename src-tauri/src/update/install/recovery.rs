use super::{copy_tree, invalid, retry, valid_item, Snapshot};
#[cfg(any(not(windows), feature = "update-test"))]
use std::fs;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(super) const PENDING: &str = "recovery-required.txt";

// A broken link must never be treated as an absent profile.
pub(super) fn exists(path: &Path) -> io::Result<bool> {
    match valid_item(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// Windows std::fs::rename enables MOVEFILE_REPLACE_EXISTING. A directory
// can then silently overwrite a file created by another process during rollback.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<u16>>()
        };
        let src = wide(from);
        let dst = wide(to);
        retry(|| {
            // SAFETY: both buffers are NUL-terminated, flags prohibit overwrite and cross-volume copies.
            if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), 0) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        })
    }
    #[cfg(not(windows))]
    {
        if exists(to)? {
            return Err(invalid("恢复目标已被占用"));
        }
        fs::rename(from, to)
    }
}

struct Swap<'a> {
    dst: &'a Path,
    staging: Option<TempDir>,
    prepared: PathBuf,
    failed: PathBuf,
    restore: bool,
    moved: bool,
    installed: bool,
}

impl<'a> Swap<'a> {
    fn prepare(snapshot: &'a Snapshot, index: usize, name: &str) -> io::Result<Self> {
        let dst = &snapshot.data[index];
        let parent = dst.parent().ok_or_else(|| invalid("无效数据路径"))?;
        let staging = tempfile::Builder::new()
            .prefix(".planet-restore-")
            .tempdir_in(parent)?;
        let prepared = staging.path().join("restore");
        let failed = staging.path().join("failed");
        let original = snapshot.root.join(name);
        let restore = snapshot.present[index];
        if restore {
            if !valid_item(&original)?.is_dir() {
                return Err(invalid("备份不是目录"));
            }
            copy_tree(&original, &prepared)?;
        } else if exists(&original)? {
            return Err(invalid("备份目录状态异常"));
        }
        Ok(Self {
            dst,
            staging: Some(staging),
            prepared,
            failed,
            restore,
            moved: false,
            installed: false,
        })
    }

    fn commit(
        &mut self,
        before_install: &mut impl FnMut(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        if exists(self.dst)? {
            move_new(self.dst, &self.failed)?;
            self.moved = true;
        }
        before_install(self.dst)?;
        if self.restore {
            move_new(&self.prepared, self.dst)?;
            self.installed = true;
        }
        Ok(())
    }

    fn undo(&self) -> io::Result<()> {
        if self.installed {
            move_new(self.dst, &self.prepared)?;
        }
        if self.moved {
            move_new(&self.failed, self.dst)?;
        }
        Ok(())
    }
}

impl Snapshot {
    // Commit the executable last. Failure at any stage unwinds both profiles in reverse order.
    pub(super) fn restore(
        &self,
        mut before_install: impl FnMut(&Path) -> io::Result<()>,
        restore_exe: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut swaps = Vec::new();
        let mut errors = Vec::new();
        for (i, name) in ["local", "roaming"].iter().enumerate() {
            match Swap::prepare(self, i, name) {
                Ok(swap) => swaps.push(swap),
                Err(e) => errors.push(format!("准备 {name} 恢复失败 {e}")),
            }
        }
        if !errors.is_empty() {
            return Err(invalid(errors.join("\n")));
        }
        let result = swaps
            .iter_mut()
            .try_for_each(|swap| {
                swap.commit(&mut before_install)
                    .map_err(|e| invalid(format!("恢复 {} 失败 {e}", swap.dst.display())))
            })
            .and_then(|_| restore_exe().map_err(|e| invalid(format!("恢复旧程序失败 {e}"))));
        if let Err(e) = result {
            errors.push(e.to_string());
            for swap in swaps.iter_mut().rev() {
                if let Err(e) = swap.undo() {
                    if let Some(dir) = swap.staging.take() {
                        let _ = dir.keep();
                    }
                    errors.push(format!(
                        "撤回 {} 失败 {e}，保留目录 {}",
                        swap.dst.display(),
                        swap.failed.display()
                    ));
                }
            }
            return Err(invalid(errors.join("\n")));
        }
        Ok(())
    }

    // Publish instructions before the first destructive operation. A crash at any
    // later point leaves an actionable barrier before WebView or storage opens.
    pub(super) fn begin(&self, target: &Path) -> io::Result<PathBuf> {
        let base = self.root.parent().ok_or_else(|| invalid("无效备份目录"))?;
        let mut note = tempfile::NamedTempFile::new_in(base)?;
        writeln!(note,"星笺工具箱更新尚未确认完成。请先退出所有工具箱进程，保留备份和当前数据。\n备份位置 {}\n请用 previous.exe 的副本替换 {}",self.root.display(),target.display())?;
        for (i, name) in ["local", "roaming"].iter().enumerate() {
            writeln!(
                note,
                "先移走现有目录 {}，{}",
                self.data[i].display(),
                if self.present[i] {
                    format!("再将备份中的 {name} 完整复制到该位置。")
                } else {
                    "原目录不存在，请保持该位置为空。".into()
                }
            )?;
        }
        writeln!(
            note,
            "确认程序和两个数据目录均已恢复后，将本说明文件移出此目录，再启动工具箱。"
        )?;
        note.as_file().sync_all()?;
        let path = base.join(PENDING);
        note.persist_noclobber(&path).map_err(|e| e.error)?;
        Ok(path)
    }
}

#[cfg(windows)]
pub(super) fn report(message: &str) {
    #[cfg(feature = "update-test")]
    if let Some(path) = std::env::var_os("PLANET_UPDATE_TEST_DIR") {
        let _ = fs::write(PathBuf::from(path).join("recovery.log"), message);
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "星笺工具箱更新".encode_utf16().chain([0]).collect();
    // SAFETY: both UTF-16 strings are NUL-terminated for this synchronous call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
pub(super) fn check_pending(id: &str) -> io::Result<()> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| invalid("无法定位本地数据"))?
        .join(format!("{id}.updates"));
    let note = base.join(PENDING);
    if exists(&base)? && exists(&note)? {
        return Err(invalid(format!("上次更新未确认完成，已暂停启动以保护手账。请按以下文件中的说明恢复程序及两个数据目录。\n{}",note.display())));
    }
    Ok(())
}
