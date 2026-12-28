//! Elevated process writing to user storage. Pin both directory handles, never
//! traverse reparse points, and verify the open file before modifying it.
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};
use windows_sys::Win32::{
    Storage::FileSystem::*, System::SystemInformation::GetSystemWindowsDirectoryW,
};
const FLAG: &str = "toolbox-debug.enabled";
const MAGIC: &[u8] = b"toolbox.debug.v1\n";
const LIMIT: u64 = 2 * 1024 * 1024;
const SLOTS: [&str; 3] = ["toolbox-0.jsonl", "toolbox-1.jsonl", "toolbox-2.jsonl"];
const INCIDENTS: [&str; 2] = ["incidents-0.jsonl", "incidents-1.jsonl"];
fn refuse() -> io::Error {
    ErrorKind::PermissionDenied.into()
}
fn verify(f: &File, dir: bool) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let attr = info.dwFileAttributes;
    if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (attr & FILE_ATTRIBUTE_DIRECTORY != 0) != dir
        || (!dir && info.nNumberOfLinks != 1)
    {
        return Err(refuse());
    }
    Ok(())
}
fn directory(path: &Path, create: bool) -> io::Result<File> {
    pin_directory(path, create, FILE_SHARE_READ)
}

pub(crate) fn pin_directory(path: &Path, create: bool, sharing: u32) -> io::Result<File> {
    if create {
        match fs::create_dir(path) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
            _ => (),
        }
    }
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(sharing)
        .open(path)?;
    verify(&f, true)?;
    Ok(f)
}
pub(crate) fn leaf(path: &Path, access: u32, new: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(access | FILE_READ_ATTRIBUTES)
        .write(new)
        .create_new(new)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    verify(&file, false)?;
    Ok(file)
}
pub(crate) fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(super) fn marked(root: &Path) -> io::Result<bool> {
    let Some(_guard) = optional(directory(root, false))? else {
        return Ok(false);
    };
    let Some(mut flag) = optional(leaf(&root.join(FLAG), FILE_GENERIC_READ, false))? else {
        return Ok(false);
    };
    let mut content = [0u8; MAGIC.len()];
    if flag.metadata()?.len() != MAGIC.len() as u64 {
        return Err(ErrorKind::InvalidData.into());
    }
    flag.read_exact(&mut content)?;
    if content != MAGIC {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(true)
}
pub(super) fn mark(root: &Path, on: bool) -> io::Result<()> {
    let _guard = directory(root, true)?;
    let path = root.join(FLAG);
    if on {
        match marked(root) {
            Ok(true) => return Ok(()),
            Ok(false) => (),
            // Repair an interrupted marker only on explicit opt-in.
            Err(e) if e.kind() == ErrorKind::InvalidData => delete(&leaf(&path, DELETE, false)?)?,
            Err(e) => return Err(e),
        }
        let mut flag = leaf(&path, FILE_GENERIC_WRITE | DELETE, true)?;
        if let Err(e) = flag.write_all(MAGIC).and_then(|_| flag.sync_all()) {
            let _ = delete(&flag);
            return Err(e);
        }
    } else if let Some(flag) = optional(leaf(&path, DELETE, false))? {
        delete(&flag)?;
    }
    Ok(())
}
fn delete(flag: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            flag.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
struct Directory {
    _app: File,
    _logs: File,
    path: PathBuf,
}
impl Directory {
    fn new(root: &Path) -> io::Result<Self> {
        let app = directory(root, true)?;
        let path = root.join("logs");
        let logs = directory(&path, true)?;
        Ok(Self {
            _app: app,
            _logs: logs,
            path,
        })
    }
}
pub(super) fn open(root: &Path) -> io::Result<()> {
    let dir = Directory::new(root)?;
    let mut buf = [0; 512];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(refuse());
    }
    let explorer = PathBuf::from(OsString::from_wide(&buf[..n])).join("explorer.exe");
    Command::new(explorer).arg(&dir.path).spawn()?;
    Ok(())
}
#[test]
fn rotation_is_bounded_and_recovers_incomplete_line() {
    let t = tempfile::tempdir().unwrap();
    let mut logs = Logs::new(t.path()).unwrap();
    let path = &t.path().join("logs");
    let other = path.join("other.jsonl");
    fs::write(&other, b"keep").unwrap();
    fs::write(path.join(SLOTS[0]), b"{}\ncut").unwrap();
    logs.write(b"{}\n", false).unwrap();
    assert_eq!(fs::read(path.join(SLOTS[0])).unwrap(), b"{}\n{}\n");
    logs.limit = 10;
    for i in 0..20 {
        logs.write(format!("{{\"x\":{i}}}\n").as_bytes(), true)
            .unwrap();
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 4);
    assert_eq!(fs::read(&other).unwrap(), b"keep");
    let mut values = SLOTS.map(|name| {
        let data = fs::read(path.join(name)).unwrap();
        assert!(data.len() <= 10);
        serde_json::from_slice::<serde_json::Value>(&data).unwrap()["x"]
            .as_u64()
            .unwrap()
    });
    values.sort();
    assert_eq!(values, [17, 18, 19]);
}
// Circular slots: no rename, glob cleanup or truncation by pathname.
pub(super) struct Logs {
    dir: Directory,
    index: usize,
    incident: usize,
    limit: u64,
}
impl Logs {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        let dir = Directory::new(root)?;
        Ok(Self {
            index: Self::latest(&dir, &SLOTS)?,
            incident: Self::latest(&dir, &INCIDENTS)?,
            dir,
            limit: LIMIT,
        })
    }
    fn latest(dir: &Directory, names: &[&str]) -> io::Result<usize> {
        let mut latest = None::<(SystemTime, usize)>;
        for (idx, name) in names.iter().enumerate() {
            if let Some(file) = optional(leaf(&dir.path.join(name), FILE_GENERIC_READ, false))? {
                let modified = file.metadata()?.modified()?;
                latest = latest.max(Some((modified, idx)));
            }
        }
        Ok(latest.map_or(0, |(_, idx)| idx))
    }
    fn slot(dir: &Directory, name: &str) -> io::Result<File> {
        let path = dir.path.join(name);
        let access = FILE_GENERIC_READ | FILE_GENERIC_WRITE;
        match optional(leaf(&path, access, false))? {
            Some(f) => Ok(f),
            None => leaf(&path, access, true),
        }
    }
    pub(super) fn write(&mut self, line: &[u8], sync: bool) -> io::Result<()> {
        Self::append(&self.dir, &SLOTS, &mut self.index, self.limit, line, sync)
    }
    pub(super) fn write_incident(&mut self, line: &[u8], sync: bool) -> io::Result<()> {
        Self::append(
            &self.dir,
            &INCIDENTS,
            &mut self.incident,
            self.limit,
            line,
            sync,
        )
    }
    fn append(
        dir: &Directory,
        names: &[&str],
        index: &mut usize,
        limit: u64,
        line: &[u8],
        sync: bool,
    ) -> io::Result<()> {
        if line.len() as u64 > limit {
            return Err(refuse());
        }
        let mut file = Self::slot(dir, names[*index])?;
        let length = file.seek(SeekFrom::End(0))?;
        if length > limit - line.len() as u64 {
            *index = (*index + 1) % names.len();
            file = Self::slot(dir, names[*index])?;
            file.set_len(0)?;
        } else if length > 0 {
            // Recover the current slot if the previous process died mid-write.
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            if last != [b'\n'] {
                file.rewind()?;
                let mut old = Vec::new();
                file.read_to_end(&mut old)?;
                let end = old.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1) as u64;
                file.set_len(end)?;
                file.seek(SeekFrom::Start(end))?;
            }
        }
        file.write_all(line)?;
        if sync {
            file.sync_data()?;
        }
        Ok(())
    }
}

#[test]
fn incident_slots_rotate_independently_and_reject_links() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("logs");
    let mut logs = Logs::new(temp.path()).unwrap();
    logs.limit = 12;
    logs.write(b"{}\n", false).unwrap();
    for i in 0..40 {
        logs.write_incident(format!("{{\"n\":{i}}}\n").as_bytes(), true)
            .unwrap();
    }
    let mut numbers = INCIDENTS.map(|name| {
        let bytes = fs::read(path.join(name)).unwrap();
        assert!(bytes.len() <= 12);
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["n"]
            .as_u64()
            .unwrap()
    });
    numbers.sort();
    assert_eq!(numbers, [38, 39]);
    assert_eq!(fs::read(path.join(SLOTS[0])).unwrap(), b"{}\n");
    assert!(logs.write_incident(&[0; 13], true).is_err());
    drop(logs);
    let victim = temp.path().join("keep");
    fs::write(&victim, b"keep").unwrap();
    fs::remove_file(path.join(INCIDENTS[0])).unwrap();
    fs::hard_link(&victim, path.join(INCIDENTS[0])).unwrap();
    assert!(Logs::new(temp.path()).is_err());
    assert_eq!(fs::read(victim).unwrap(), b"keep");
}
