//! Only the authenticated child of the running application may replace it. Neither
//! the command line nor files in the staging area can choose the destination.
use super::{check_hash, newer, verify, Release, KEY, MANIFEST_LIMIT};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    process::{self, Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as os;

const HELPER: &str = "--planet-update-worker";
const BOOT: &str = "--planet-update-start";
const REVERT: &str = "--planet-update-restored";
const RUNNER: &str = "planet-update-worker.exe";
const OK: &str = "planet-ready:";
static WAITING: AtomicBool = AtomicBool::new(false);
static ROLLED_BACK: AtomicBool = AtomicBool::new(false);

fn invalid(message: impl ToString) -> io::Error {
    io::Error::other(message.to_string())
}
fn exclusive(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Windows rejects open writers, including an active WebView2 database.
        opts.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    opts.open(path)
}

fn digest(file: &mut File) -> io::Result<Sha256> {
    let mut hash = Sha256::new();
    io::copy(file, &mut hash)?;
    Ok(hash)
}

fn valid_item(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(invalid("备份路径包含重解析点"));
        }
    }
    if !meta.is_file() && !meta.is_dir() {
        return Err(invalid("数据路径包含链接或特殊文件"));
    }
    Ok(meta)
}

fn retry<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match f() {
            Err(e)
                if matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && start.elapsed() < Duration::from_secs(15) =>
            {
                thread::sleep(Duration::from_millis(200))
            }
            other => return other,
        }
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if valid_item(from)?.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        let mut input = retry(|| exclusive(from))?;
        let mut output = File::create_new(to)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
    }
    Ok(())
}

struct Snapshot {
    root: PathBuf,
    data: [PathBuf; 2],
}
impl Snapshot {
    fn create(id: &str, target: &Path) -> io::Result<Self> {
        let local = dirs::data_local_dir().ok_or_else(|| invalid("无法定位本地数据"))?;
        let roaming = dirs::data_dir().ok_or_else(|| invalid("无法定位漫游数据"))?;
        Self::backup(
            [local.join(id), roaming.join(id)],
            &local.join(format!("{id}.updates")),
            target,
        )
    }
    fn backup(data: [PathBuf; 2], base: &Path, target: &Path) -> io::Result<Self> {
        if !base.try_exists()? {
            fs::create_dir(base)?;
        }
        valid_item(base)?;
        let backup = tempfile::Builder::new()
            .prefix("backup-")
            .tempdir_in(base)?;
        let root = backup.path();
        copy_tree(target, &root.join("previous.exe"))?;
        for (src, name) in data.iter().zip(["local", "roaming"]) {
            if src.try_exists()? {
                if !valid_item(src)?.is_dir()
                    || target.canonicalize()?.starts_with(src.canonicalize()?)
                {
                    return Err(invalid("更新程序与数据路径冲突"));
                }
                copy_tree(src, &root.join(name))?;
            }
        }
        Ok(Self {
            root: backup.keep(),
            data,
        })
    }
    fn restore_data(&self) -> io::Result<()> {
        for (dst, name) in self.data.iter().zip(["local", "roaming"]) {
            let parent = dst.parent().ok_or_else(|| invalid("无效数据路径"))?;
            let recovery = tempfile::Builder::new()
                .prefix(".planet-restore-")
                .tempdir_in(parent)?;
            let original = self.root.join(name);
            let prepared = recovery.path().join("restore");
            if original.try_exists()? {
                copy_tree(&original, &prepared)?;
            }
            let restore = prepared.try_exists()?;
            let failed = recovery.path().join("failed");
            if dst.try_exists()? {
                valid_item(dst)?;
                // From here on, no error path may recursively delete the failed profile.
                let _ = recovery.keep();
                retry(|| fs::rename(dst, &failed))?;
            }
            if restore {
                if let Err(err) = retry(|| fs::rename(&prepared, dst)) {
                    if failed.exists() {
                        let _ = fs::rename(&failed, dst);
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}

// Same-volume temporary file + atomic rename. The signed digest is checked on
// the final staged bytes, so changing download.bin cannot change what we run.
fn replace(source: &Path, target: &Path, release: Option<&Release>) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut temp = NamedTempFile::new_in(target.parent().ok_or_else(|| invalid("无效路径"))?)?;
    let count = io::copy(&mut exclusive(source)?, &mut temp)?;
    temp.as_file_mut().sync_all()?;
    if let Some(r) = release {
        temp.seek(SeekFrom::Start(0))?;
        check_hash(r, count, digest(temp.as_file_mut())?).map_err(invalid)?;
    }
    temp.persist(target).map_err(|e| e.error)?;
    Ok(())
}

fn wait_line(child: &mut Child, expected: String, timeout: u64) -> io::Result<()> {
    let stdout = child.stdout.take().ok_or_else(|| invalid("缺少更新管道"))?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in io::BufReader::new(stdout)
            .take(16384)
            .lines()
            .map_while(Result::ok)
        {
            if line == expected {
                let _ = tx.send(());
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    while Instant::now() < deadline && child.try_wait()?.is_none() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(()) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => (),
        }
    }
    Err(invalid("更新进程未通过启动验证"))
}

fn signal(value: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{OK}{value}")?;
    out.flush()
}

pub fn ready(app: &tauri::AppHandle) -> Option<String> {
    if WAITING.swap(false, Ordering::AcqRel) {
        #[cfg(feature = "update-test")]
        if !ROLLED_BACK.load(Ordering::Acquire)
            && env::var_os("PLANET_UPDATE_TEST_FAIL").as_deref() == Some(std::ffi::OsStr::new("1"))
        {
            app.exit(42);
            return None;
        }
        let _ = signal(&app.package_info().version.to_string());
    }
    ROLLED_BACK
        .swap(false, Ordering::AcqRel)
        .then(|| "更新未完成，已恢复原版本和用户数据。".into())
}

#[cfg(windows)]
pub fn handoff(stage: TempDir) -> super::Result<()> {
    let run = || -> io::Result<()> {
        let runner = stage.path().join(RUNNER);
        let mut file = File::create_new(&runner)?;
        io::copy(&mut File::open(env::current_exe()?)?, &mut file)?;
        file.sync_all()?;
        drop(file);
        let mut child = Command::new(&runner)
            .arg(HELPER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        // An anonymous pipe is intentionally used instead of an argument, env path or plan file.
        child
            .stdin
            .take()
            .ok_or_else(|| invalid("缺少更新管道"))?
            .write_all(b"planet-handoff")?;
        wait_line(&mut child, format!("{OK}worker"), 45)?;
        let _ = stage.keep();
        Ok(())
    };
    run().map_err(|e| format!("无法启动安全更新助手，请确认程序目录可写并关闭占用文件的进程。{e}"))
}

#[cfg(windows)]
fn worker(id: &str, current: &str) -> io::Result<()> {
    let this = env::current_exe()?;
    let stage = os::stage(&this)?;
    let parent = os::Parent::open()?;
    let target = &parent.exe;
    if target == &this
        || target
            .extension()
            .is_none_or(|x| !x.eq_ignore_ascii_case("exe"))
        || !valid_item(target)?.is_file()
        || digest(&mut exclusive(target)?)?.finalize() != digest(&mut exclusive(&this)?)?.finalize()
    {
        return Err(invalid("非法更新父进程"));
    }
    let mut input = [0; 14];
    io::stdin().read_exact(&mut input)?;
    if &input != b"planet-handoff" {
        return Err(invalid("无效更新请求"));
    }
    let _lock = os::Lock::acquire(id)?;
    let mut raw = Vec::new();
    exclusive(&stage.join("update.json"))?
        .take((MANIFEST_LIMIT + 1) as u64)
        .read_to_end(&mut raw)?;
    let r = verify(&raw, KEY).map_err(invalid)?;
    if !newer(&r.version, current).map_err(invalid)? {
        return Err(invalid("拒绝降级"));
    }
    let source = stage.join("download.bin");
    let mut package = exclusive(&source)?;
    check_hash(&r, package.metadata()?.len(), digest(&mut package)?).map_err(invalid)?;
    let _probe = NamedTempFile::new_in(target.parent().ok_or_else(|| invalid("无效程序目录"))?)?;
    signal("worker")?;
    parent.wait(60_000)?;
    let mut safe_to_restart = true;
    let result = run_transaction(id, target, &source, &r, &mut safe_to_restart);
    drop(package);
    // Only the worker with a verified parent may clean up its own fixed staging files.
    // The restarted app can remove the still-running worker only after verifying it.
    for name in ["download.bin", "update.json"] {
        let _ = fs::remove_file(stage.join(name));
    }
    if let Err(error) = &result {
        eprintln!("更新失败 {error}");
        #[cfg(feature = "update-test")]
        if let Some(path) = env::var_os("PLANET_UPDATE_TEST_DIR") {
            let _ = fs::write(
                PathBuf::from(path).join("failure.log"),
                format!("{error:?}"),
            );
        }
        if safe_to_restart {
            let mut original = exclusive(target)?;
            if digest(&mut original)?.finalize() != digest(&mut exclusive(&this)?)?.finalize() {
                return Err(invalid("回滚程序校验失败，已停止重启"));
            }
            let mut restored = Command::new(target)
                .arg(REVERT)
                .stdout(Stdio::piped())
                .spawn()?;
            wait_line(&mut restored, format!("{OK}{current}"), 60)?;
        }
    }
    result
}

#[cfg(windows)]
fn run_transaction(
    id: &str,
    target: &Path,
    source: &Path,
    r: &Release,
    safe_to_restart: &mut bool,
) -> io::Result<()> {
    // WebView2 may finish closing databases after the parent exits. If a transient
    // cache entry disappears mid-copy, restart the snapshot before touching the exe.
    // The WebView2 browser can outlive the host process and rotate its cache on exit.
    thread::sleep(Duration::from_millis(850));
    let mut attempts = 0;
    let backup = loop {
        match Snapshot::create(id, target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && attempts < 2 => {
                attempts += 1;
                thread::sleep(Duration::from_millis(500));
            }
            other => break other?,
        }
    };
    let previous = backup.root.join("previous.exe");
    let mut pinned = exclusive(&previous)?;
    if digest(&mut pinned)?.finalize() != digest(&mut exclusive(&env::current_exe()?)?)?.finalize()
    {
        return Err(invalid("旧版本备份校验失败"));
    }
    retry(|| replace(source, target, Some(r)))?;
    *safe_to_restart = false;
    let result = Command::new(target)
        .arg(BOOT)
        .arg(
            backup
                .root
                .file_name()
                .ok_or_else(|| invalid("备份路径无效"))?,
        )
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            let check = wait_line(&mut child, format!("{OK}{}", r.version), 60);
            if check.is_err() && child.try_wait()?.is_none() {
                child.kill()?;
                child.wait()?;
            }
            check
        });
    if let Err(error) = result {
        retry(|| replace(&backup.root.join("previous.exe"), target, None))?;
        backup.restore_data()?;
        *safe_to_restart = true;
        return Err(error);
    }
    Ok(())
}

// Never accept a deletion path from IPC or the command line. Verify the real OS
// parent inside the fixed temp root and match its bytes to the pre-update image.
#[cfg(windows)]
fn clean_worker(parent: os::Parent, id: &str, restored: bool) -> io::Result<()> {
    let reference = if restored {
        env::current_exe()?
    } else {
        let name = env::args_os()
            .nth(2)
            .and_then(|v| v.into_string().ok())
            .ok_or_else(|| invalid("缺少备份标识"))?;
        if !name.starts_with("backup-")
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(invalid("无效备份标识"));
        }
        let base = dirs::data_local_dir()
            .ok_or_else(|| invalid("找不到备份"))?
            .join(format!("{id}.updates"));
        valid_item(&base)?;
        let dir = base.join(name);
        valid_item(&dir)?;
        dir.join("previous.exe")
    };
    valid_item(&reference)?;
    let hash = digest(&mut exclusive(&reference)?)?.finalize();
    parent.wait(120_000)?;
    let stage = os::stage(&parent.exe)?;
    valid_item(&parent.exe)?;
    if digest(&mut exclusive(&parent.exe)?)?.finalize() == hash {
        retry(|| fs::remove_file(&parent.exe))?;
        fs::remove_dir(stage)?;
    }
    Ok(())
}

#[cfg(windows)]
pub fn startup(id: &str, current: &str) -> bool {
    let arg = env::args_os().nth(1).unwrap_or_default();
    if arg == HELPER {
        #[cfg(feature = "update-test")]
        if !id.starts_with("im.pid.xbgd.toolbox.test.") {
            process::exit(1);
        }
        if env::args_os().count() != 2 {
            process::exit(1);
        }
        process::exit(match worker(id, current) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("{err}");
                1
            }
        });
    }
    if arg == BOOT || arg == REVERT {
        let Ok(parent) = os::Parent::open() else {
            process::exit(1)
        };
        if os::stage(&parent.exe).is_err() {
            process::exit(1)
        }
        let id = id.to_owned();
        let restored = arg == REVERT;
        thread::spawn(move || {
            let _ = clean_worker(parent, &id, restored);
        });
        WAITING.store(true, Ordering::Release);
        ROLLED_BACK.store(arg == REVERT, Ordering::Release);
        true
    } else {
        if os::Lock::acquire(id).is_err() {
            process::exit(0);
        }
        false
    }
}

#[cfg(not(windows))]
pub fn startup(_: &str, _: &str) -> bool {
    false
}
#[cfg(not(windows))]
pub fn handoff(_: TempDir) -> super::Result<()> {
    Err("仅支持 Windows 更新".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn worker_pipe_is_bound_to_its_parent() {
        const TEST_CHILD: &str = "PLANET_TEST_CHILD_PID";
        if let Ok(pid) = env::var(TEST_CHILD) {
            let parent = os::Parent::open().unwrap();
            assert_eq!(
                parent.exe.canonicalize().unwrap(),
                env::current_exe().unwrap().canonicalize().unwrap()
            );
            assert!(parent.wait(0).is_err());
            assert!(os::stage(&parent.exe).is_err());
            assert!(os::Lock::acquire(&format!("test-{pid}")).is_err());
            let mut handoff = [0; 14];
            io::stdin().read_exact(&mut handoff).unwrap();
            assert_eq!(&handoff, b"planet-handoff");
            writeln!(io::stdout()).unwrap();
            signal("verified").unwrap();
            return;
        }
        let _lock = os::Lock::acquire(&format!("test-{}", process::id())).unwrap();
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "update::install::tests::worker_pipe_is_bound_to_its_parent",
                "--nocapture",
            ])
            .env(TEST_CHILD, process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"planet-handoff")
            .unwrap();
        wait_line(&mut child, format!("{OK}verified"), 10).unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn restores_exe_empty_dirs_nested_webview_and_missing_roaming() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = root.join("original.exe");
        let local = root.join("local");
        let roaming = root.join("roaming");
        let database = local.join("EBWebView/Default/Local Storage/leveldb");
        fs::create_dir_all(&database).unwrap();
        fs::create_dir(local.join("empty")).unwrap();
        fs::write(database.join("0001.ldb"), b"journal").unwrap();
        fs::write(&target, b"binary").unwrap();
        let snapshot = Snapshot::backup(
            [local.clone(), roaming.clone()],
            &root.join("backups"),
            &target,
        )
        .unwrap();
        fs::write(database.join("0001.ldb"), b"damaged").unwrap();
        fs::write(local.join("added"), b"new").unwrap();
        fs::create_dir(&roaming).unwrap();
        fs::write(&target, b"new").unwrap();
        replace(&snapshot.root.join("previous.exe"), &target, None).unwrap();
        snapshot.restore_data().unwrap();
        assert_eq!(fs::read(target).unwrap(), b"binary");
        assert_eq!(fs::read(database.join("0001.ldb")).unwrap(), b"journal");
        assert!(local.join("empty").is_dir());
        assert!(!local.join("added").exists());
        assert!(!roaming.exists());
    }
    #[test]
    fn staged_bytes_are_checked_before_atomic_replace() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("original.exe");
        let source = temp.path().join("download.bin");
        fs::write(&target, b"old").unwrap();
        fs::write(&source, b"bad").unwrap();
        let release = Release {
            sha256: format!("{:x}", Sha256::digest(b"new")),
            size: 3,
            version: semver::Version::new(1, 0, 0),
            url: String::new(),
            notes: String::new(),
        };
        assert!(replace(&source, &target, Some(&release)).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        fs::write(&source, b"new").unwrap();
        replace(&source, &target, Some(&release)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
    }
}
