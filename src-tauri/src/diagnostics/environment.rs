//! Background checks only. Missing information stays unknown.
use std::{
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, Prefix},
    ptr::null_mut,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        Storage::FileSystem::{
            GetDriveTypeW, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_VER_GET_NEUTRAL, VS_FFI_SIGNATURE, VS_FIXEDFILEINFO,
        },
        System::{
            SystemInformation::OSVERSIONINFOW,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

pub(super) fn windows_version() -> Option<[u32; 3]> {
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    (unsafe { RtlGetVersion(&mut info) } == 0).then_some([
        info.dwMajorVersion,
        info.dwMinorVersion,
        info.dwBuildNumber,
    ])
}

pub(super) fn elevated() -> Option<bool> {
    let mut token = null_mut();
    let mut elevation = TOKEN_ELEVATION::default();
    let size = size_of::<TOKEN_ELEVATION>() as u32;
    let mut used = 0;
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size,
            &mut used,
        );
        CloseHandle(token);
        (ok != 0 && used == size).then_some(elevation.TokenIsElevated != 0)
    }
}

fn disk_path(path: &Path) -> Option<(u8, Vec<u16>)> {
    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else {
        return None;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return None;
    };
    if parts.next()? != Component::RootDir || path.file_name().is_none() {
        return None;
    }
    let mut wide: Vec<_> = path.as_os_str().encode_wide().take(32767).collect();
    if wide.len() == 32767 || wide.contains(&0) {
        return None;
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        let name = name.to_str()?;
        let base = name
            .split('.')
            .next()?
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if name.contains(':')
            || name.ends_with(['.', ' '])
            || matches!(
                base.as_str(),
                "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
            )
            || base
                .strip_prefix("COM")
                .or_else(|| base.strip_prefix("LPT"))
                .is_some_and(|n| {
                    matches!(n, "¹" | "²" | "³")
                        || (n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
                })
        {
            return None;
        }
    }
    wide.push(0);
    Some((drive, wide))
}

pub(super) fn file_version(path: &Path) -> Option<[u16; 4]> {
    let (drive, wide) = disk_path(path)?;
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_CDROM and DRIVE_RAMDISK. Exclude mapped drives.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
        return None;
    }
    // Check from the root down so a junction cannot redirect this read to a network share.
    let ancestors: Vec<_> = path.ancestors().collect();
    for part in ancestors.into_iter().rev() {
        let meta = part.symlink_metadata().ok()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (part == path && !meta.is_file())
        {
            return None;
        }
    }
    // Read only the neutral fixed version resource, without loading the EXE as code.
    unsafe {
        let len = GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, wide.as_ptr(), null_mut());
        if !(size_of::<VS_FIXEDFILEINFO>() as u32..=256 * 1024).contains(&len) {
            return None;
        }
        let mut data = vec![0u32; (len as usize).div_ceil(4)];
        let block = data.as_mut_ptr().cast();
        if GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL, wide.as_ptr(), 0, len, block) == 0 {
            return None;
        }
        let mut fixed = null_mut();
        let mut bytes = 0;
        if VerQueryValueW(block, w!("\\"), &mut fixed, &mut bytes) == 0
            || (bytes as usize) < size_of::<VS_FIXEDFILEINFO>()
            || (fixed as usize).wrapping_sub(block as usize)
                > len as usize - size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = fixed.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (hi, lo) = (info.dwFileVersionMS, info.dwFileVersionLS);
        (info.dwSignature == VS_FFI_SIGNATURE as u32).then_some([
            (hi >> 16) as u16,
            hi as u16,
            (lo >> 16) as u16,
            lo as u16,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    #[test]
    fn reads_windows_and_current_token_without_assuming_admin_rights() {
        let [major, _, build] = windows_version().unwrap();
        assert!(major > 0 && build > 0);
        assert!(elevated().is_some());
    }

    #[test]
    fn reads_system_exe_and_leaves_missing_file_unknown() {
        let mut buf = [0; 512];
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        assert!(n > 0 && n < buf.len());
        let system = PathBuf::from(OsString::from_wide(&buf[..n]));
        let [major, _, build, _] = file_version(&system.join("cmd.exe")).unwrap();
        assert!(major > 0 && build > 0);
        assert_eq!(
            file_version(&system.join("planet-toolbox-absent-test.exe")),
            None
        );
    }

    #[test]
    fn rejects_nonlocal_or_ambiguous_paths_before_io() {
        for path in [
            "cmd.exe",
            r"C:cmd.exe",
            r"\cmd.exe",
            r"\\host\share\cmd.exe",
            r"\\?\C:\cmd.exe",
            r"\\.\C:\cmd.exe",
            r"C:\NUL.exe",
            r"C:\lpt1",
            r"C:\folder\..\cmd.exe",
            r"C:\cmd.exe:stream",
            "C:\\cmd.exe\0other",
        ] {
            assert!(disk_path(Path::new(path)).is_none());
        }
    }
}
