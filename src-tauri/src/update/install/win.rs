use super::{invalid, valid_item, RUNNER};
use std::{
    env,
    ffi::OsString,
    fs::File,
    io,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    process, ptr,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            CreateMutexW, GetCurrentProcess, GetExitCodeProcess, OpenProcess,
            QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        },
    },
};

pub(super) struct Lock {
    _handle: File,
}
impl Lock {
    pub(super) fn acquire(id: &str) -> io::Result<Self> {
        let name: Vec<u16> = format!("Local\\{id}.update-lock\0")
            .encode_utf16()
            .collect();
        // SAFETY: name is NUL terminated and the returned handle is owned by this guard.
        unsafe {
            let h = CreateMutexW(ptr::null(), 0, name.as_ptr());
            let code = GetLastError();
            if h.is_null() {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            let guard = Self {
                _handle: File::from_raw_handle(h),
            };
            if code == ERROR_ALREADY_EXISTS {
                return Err(invalid("已有更新进程"));
            }
            Ok(guard)
        }
    }
}

// GetModuleFileNameW (std::env::current_exe) can retain the launch name
// after a live rename. Both ends of handoff must use the same OS image query.
fn image_path(process: HANDLE) -> io::Result<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut n = path.len() as u32;
    // SAFETY: the caller keeps the process handle alive and n bounds the UTF-16 buffer.
    if unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(OsString::from_wide(&path[..n as usize]).into())
}

pub(super) fn current_image() -> io::Result<PathBuf> {
    // SAFETY: GetCurrentProcess returns the process pseudo-handle, never closed by the caller.
    image_path(unsafe { GetCurrentProcess() })
}

pub(super) struct Parent {
    pub(super) exe: PathBuf,
    process: File,
}
impl Parent {
    pub(super) fn open() -> io::Result<Self> {
        // SAFETY: handle lifetimes cover each query. Process identity is obtained from
        // the OS, not a caller-provided PID, and pinned until the wait completes.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let _snap = File::from_raw_handle(snap);
            let mut entry: PROCESSENTRY32W = zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snap, &mut entry);
            while more != 0 && entry.th32ProcessID != process::id() {
                more = Process32NextW(snap, &mut entry);
            }
            if more == 0 {
                return Err(invalid("找不到更新父进程"));
            }
            let h = OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                entry.th32ParentProcessID,
            );
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let process = File::from_raw_handle(h);
            Ok(Self {
                process,
                exe: image_path(h)?,
            })
        }
    }
    pub(super) fn wait(&self, ms: u32) -> io::Result<()> {
        // SAFETY: process is a live owned synchronizable process handle.
        if unsafe { WaitForSingleObject(self.process.as_raw_handle(), ms) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(invalid("父进程未退出，已取消替换"))
        }
    }
    pub(super) fn succeeded(&self) -> io::Result<bool> {
        let mut code = 0;
        // SAFETY: the original process handle remains pinned after wait().
        if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(code == 0)
    }
}

pub(super) fn stage(exe: &Path) -> io::Result<PathBuf> {
    let dir = exe.parent().ok_or_else(|| invalid("无效更新路径"))?;
    if exe.file_name() != Some(RUNNER.as_ref())
        || !dir
            .file_name()
            .is_some_and(|v| v.to_string_lossy().starts_with("planet-update-"))
        || !valid_item(dir)?.is_dir()
        || dir.parent().and_then(|p| p.canonicalize().ok()) != Some(env::temp_dir().canonicalize()?)
    {
        return Err(invalid("无效临时更新路径"));
    }
    Ok(dir.to_owned())
}
