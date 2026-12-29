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
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};

mod recovery;
mod retention;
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

// Neither the shell handshake nor the worker exiting alone authorizes deletion.
// A restored launch never publishes WORKER_DONE, even if the UI loads correctly.
const WORKER_DONE: u8 = 1;
const FRONTEND_DONE: u8 = 2;
static CLEANUP: AtomicU8 = AtomicU8::new(0);
static CONFIRMED_VERSION: std::sync::OnceLock<semver::Version> = std::sync::OnceLock::new();

fn second_confirmation(state: &AtomicU8, event: u8) -> bool {
    let previous = state.fetch_or(event, Ordering::AcqRel);
    previous & event == 0 && (previous | event) == (WORKER_DONE | FRONTEND_DONE)
}

fn confirm_cleanup(id: &str, event: u8) {
    #[cfg(windows)]
    if second_confirmation(&CLEANUP, event) {
        let id = id.to_owned();
        let _ = thread::Builder::new()
            .name("update-cleanup".into())
            .spawn(move || {
                if let Some(current) = CONFIRMED_VERSION.get() {
                    prune_verified(&id, current);
                }
            });
    }
}

pub(super) fn frontend_confirmed(id: &str, current: &semver::Version) {
    let _ = CONFIRMED_VERSION.set(current.clone());
    confirm_cleanup(id, FRONTEND_DONE);
}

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
    present: [bool; 2],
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
        let mut present = [false; 2];
        for (i, (src, name)) in data.iter().zip(["local", "roaming"]).enumerate() {
            if recovery::exists(src)? {
                present[i] = true;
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
            present,
        })
    }
}

// Same-volume temporary file + atomic rename. The signed digest is checked on
// the final staged bytes, so changing download.bin cannot change what we run.
fn replace(
    source: &Path,
    target: &Path,
    release: Option<&Release>,
    expected_target: &str,
) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut temp = NamedTempFile::new_in(target.parent().ok_or_else(|| invalid("无效路径"))?)?;
    let count = io::copy(&mut exclusive(source)?, &mut temp)?;
    temp.as_file_mut().sync_all()?;
    if let Some(r) = release {
        temp.seek(SeekFrom::Start(0))?;
        check_hash(r, count, digest(temp.as_file_mut())?).map_err(invalid)?;
    }
    // A user can move the program again after its process exits. Do not
    // overwrite an unrelated file that has since taken the same name.
    if !valid_item(target)?.is_file()
        || format!("{:x}", digest(&mut exclusive(target)?)?.finalize()) != expected_target
    {
        return Err(invalid("程序文件已改变，已停止替换"));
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

pub fn ready(app: &tauri::AppHandle, failed: bool) -> (bool, Option<String>) {
    if !WAITING.swap(false, Ordering::AcqRel) {
        return (!failed, None);
    }
    let restored = ROLLED_BACK.swap(false, Ordering::AcqRel);
    #[cfg(feature = "update-test")]
    let failed = failed || (!restored && env::var("PLANET_UPDATE_TEST_FAIL").as_deref() == Ok("1"));
    if failed {
        if !restored {
            app.exit(42);
        }
        return (
            false,
            Some("已恢复原版本，但无法确认手账，请保留备份并检查数据。".into()),
        );
    }
    if let Err(e) = signal(&app.package_info().version.to_string()) {
        return (false, Some(format!("无法确认更新结果，请保留备份。{e}")));
    }
    (
        true,
        restored.then(|| "更新未完成，已恢复原版本和用户数据。".into()),
    )
}

#[cfg(windows)]
pub(crate) fn running_image() -> io::Result<File> {
    let path = os::current_image()?;
    if !valid_item(&path)?.is_file()
        || path
            .extension()
            .is_none_or(|x| !x.eq_ignore_ascii_case("exe"))
    {
        return Err(invalid("当前程序不是有效的 EXE 文件"));
    }
    // Pin against writes and further renames until the worker verifies its parent.
    // Never fall back to the launch path, which may now hold an unrelated file.
    let image = exclusive(&path)?;
    if os::current_image()? != path {
        return Err(invalid("程序路径在准备更新时发生变化"));
    }
    Ok(image)
}

#[cfg(windows)]
pub fn handoff(stage: TempDir) -> super::Result<()> {
    let mut image = running_image().map_err(|e| {
        format!("无法读取正在运行的程序。请从托盘退出工具箱，从当前文件位置重新打开后再更新。{e}")
    })?;
    let run = || -> io::Result<()> {
        let runner = stage.path().join(RUNNER);
        let mut file = File::create_new(&runner)?;
        io::copy(&mut image, &mut file)?;
        file.sync_all()?;
        drop(file);
        // Reopen and verify the staged bytes under a read-only share before
        // CreateProcess. Keep both files pinned through the worker handshake.
        if !valid_item(&runner)?.is_file() {
            return Err(invalid("更新助手路径异常"));
        }
        let mut staged = exclusive(&runner)?;
        std::io::Seek::rewind(&mut image)?;
        if digest(&mut staged)?.finalize() != digest(&mut image)?.finalize() {
            return Err(invalid("更新助手副本校验失败"));
        }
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
    let this = os::current_image()?;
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
    recovery::check_pending(id)?;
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
            let restart = || -> io::Result<()> {
                let mut original = exclusive(target)?;
                if digest(&mut original)?.finalize() != digest(&mut exclusive(&this)?)?.finalize() {
                    return Err(invalid("回滚程序校验失败，已停止重启"));
                }
                let mut restored = Command::new(target)
                    .arg(REVERT)
                    .stdout(Stdio::piped())
                    .spawn()?;
                wait_line(&mut restored, format!("{OK}{current}"), 60)
            };
            if let Err(e) = restart() {
                recovery::report(&format!(
                    "更新失败 {error}\n原版本重启未确认 {e}\n请检查 {} 和手账备份。",
                    target.display()
                ));
            }
        } else {
            recovery::report(&format!("更新失败，已停止自动重启。\n{error}"));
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
    let old_hash = digest(&mut pinned)?.finalize();
    if old_hash != digest(&mut running_image()?)?.finalize() {
        return Err(invalid("旧版本备份校验失败"));
    }
    let old_hash = format!("{old_hash:x}");
    let expected = retention::fingerprint(id, &backup.root)?;
    let note = backup.begin(target)?;
    *safe_to_restart = false;
    let blocked = |e: io::Error| {
        invalid(format!(
            "{e}\n请按恢复说明操作 {}\n完整备份 {}",
            note.display(),
            backup.root.display()
        ))
    };
    if let Err(e) = retry(|| replace(source, target, Some(r), &old_hash)) {
        fs::remove_file(&note).map_err(blocked)?;
        *safe_to_restart = true;
        return Err(e);
    }
    #[cfg(feature = "update-test")]
    let fault = env::var("PLANET_UPDATE_TEST_FAIL").unwrap_or_default();
    let launch = || -> io::Result<Child> {
        if !valid_item(target)?.is_file() {
            return Err(invalid("更新程序路径异常"));
        }
        let mut candidate = exclusive(target)?;
        check_hash(r, candidate.metadata()?.len(), digest(&mut candidate)?).map_err(invalid)?;
        #[cfg(feature = "update-test")]
        if matches!(fault.as_str(), "journal" | "roaming") {
            fs::write(backup.data[0].join("offline-check.bin"), b"changed")?;
            fs::write(backup.data[1].join("records/journal.json"), b"{broken")?;
        }
        Command::new(target)
            .arg(BOOT)
            .arg(
                backup
                    .root
                    .file_name()
                    .ok_or_else(|| invalid("备份路径无效"))?,
            )
            .stdout(Stdio::piped())
            .spawn()
    };
    let result = match launch() {
        Ok(mut child) => {
            let check = wait_line(&mut child, format!("{OK}{}", r.version), 60);
            // Never change either profile while the candidate might still own it.
            if check.is_err() && child.try_wait().map_err(blocked)?.is_none() {
                child.kill().map_err(blocked)?;
                child.wait().map_err(blocked)?;
            }
            check
        }
        Err(e) => Err(e),
    };
    if let Err(error) = result {
        let restore = || -> io::Result<()> {
            if retention::fingerprint(id, &backup.root)? != expected {
                return Err(invalid("备份校验失败，禁止覆盖数据"));
            }
            backup.restore(
                |_dst| {
                    #[cfg(feature = "update-test")]
                    if fault == "roaming" && _dst == backup.data[1] {
                        return Err(invalid("模拟 Roaming 提交失败"));
                    }
                    Ok(())
                },
                || retry(|| replace(&previous, target, None, &r.sha256)),
            )
        };
        restore().map_err(|e| blocked(invalid(format!("{error}\n回滚未完成 {e}"))))?;
        fs::remove_file(&note).map_err(blocked)?;
        *safe_to_restart = true;
        return Err(error);
    }
    fs::remove_file(&note).map_err(blocked)?;
    if let Err(e) = backup.verified(id, &expected) {
        eprintln!("更新已完成，备份校验回执写入失败 {e}");
    }
    Ok(())
}

#[cfg(windows)]
fn prune_verified(id: &str, current: &semver::Version) {
    let Ok(_maintenance) = super::MAINTENANCE.try_lock() else {
        return;
    };
    if super::busy() {
        return;
    }
    let Some(local) = dirs::data_local_dir() else {
        return;
    };
    let base = local.join(format!("{id}.updates"));
    if !base.is_dir() {
        return;
    }
    let Ok(_lock) = os::Lock::acquire(id) else {
        return;
    };
    if recovery::check_pending(id).is_err() {
        return;
    }
    let Ok(target) = os::current_image() else {
        return;
    };
    if let Err(e) = retention::prune(id, &base, &target) {
        eprintln!("更新备份清理未完成 {e}");
        return;
    }
    if !super::busy() && recovery::check_pending(id).is_ok() {
        if let Err(e) = retention::prune_legacy(id, &base, &target, current) {
            eprintln!("历史更新备份清理未完成 {e}");
        }
    }
}

// Never accept a deletion path from IPC or the command line. Verify the real OS
// parent inside the fixed temp root and match its bytes to the pre-update image.
#[cfg(windows)]
fn clean_worker(parent: os::Parent, id: &str, restored: bool) -> io::Result<()> {
    let reference = if restored {
        os::current_image()?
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
        if !restored && parent.succeeded()? {
            confirm_cleanup(id, WORKER_DONE);
        }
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
        let Ok(_lock) = os::Lock::acquire(id) else {
            process::exit(0);
        };
        if let Err(e) = recovery::check_pending(id) {
            recovery::report(&format!("无法确认更新恢复状态。{e}"));
            process::exit(1);
        }
        // Normal launch: no worker exists. Still wait for the full application.
        confirm_cleanup(id, WORKER_DONE);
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

    #[test]
    fn cleanup_requires_both_confirmations_in_either_order_exactly_once() {
        for (first, last) in [(FRONTEND_DONE, WORKER_DONE), (WORKER_DONE, FRONTEND_DONE)] {
            let state = AtomicU8::new(0);
            assert!(!second_confirmation(&state, first));
            assert!(!second_confirmation(&state, first));
            assert!(second_confirmation(&state, last));
            assert!(!second_confirmation(&state, last));
            assert!(!second_confirmation(&state, first));
        }
    }

    #[test]
    fn concurrent_confirmations_start_only_one_cleanup() {
        let state = AtomicU8::new(0);
        thread::scope(|scope| {
            let worker = scope.spawn(|| second_confirmation(&state, WORKER_DONE));
            let ui = scope.spawn(|| second_confirmation(&state, FRONTEND_DONE));
            assert_ne!(worker.join().unwrap(), ui.join().unwrap());
        });
    }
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
            assert!(!parent.succeeded().unwrap());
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

    #[cfg(windows)]
    #[test]
    fn worker_source_tracks_live_rename_and_ignores_reused_launch_name() {
        const TEST_CHILD: &str = "PLANET_TEST_RENAME_CHILD";
        if env::var_os(TEST_CHILD).is_some() {
            writeln!(io::stdout()).unwrap();
            signal("loaded").unwrap();
            {
                io::stdin().read_exact(&mut [0; 2]).unwrap();
                let current = os::current_image().unwrap();
                assert!(current.ends_with("运行中改名.exe"));
                let mut pinned = running_image().unwrap();
                // The worker must be able to validate the same image concurrently.
                let mut worker = exclusive(&current).unwrap();
                assert_eq!(
                    digest(&mut pinned).unwrap().finalize(),
                    digest(&mut worker).unwrap().finalize()
                );
            }
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("toolbox.exe");
        let renamed = temp.path().join("运行中改名.exe");
        fs::copy(env::current_exe().unwrap(), &original).unwrap();
        let mut child = Command::new(&original)
            .args(["--exact", "update::install::tests::worker_source_tracks_live_rename_and_ignores_reused_launch_name", "--nocapture"])
            .env(TEST_CHILD, "1")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        wait_line(&mut child, format!("{OK}loaded"), 10).unwrap();
        // A transient Windows reader can still hold the newly launched test
        // image without FILE_SHARE_DELETE. Retry only the fixture rename.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match fs::rename(&original, &renamed) {
                Ok(()) => break,
                Err(e) if e.raw_os_error() == Some(32) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(e) => panic!("failed to rename live test image: {e}"),
            }
        }
        File::create_new(&original)
            .unwrap()
            .write_all(b"unrelated")
            .unwrap();
        child.stdin.take().unwrap().write_all(b"go").unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(fs::read(original).unwrap(), b"unrelated");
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
        replace(
            &snapshot.root.join("previous.exe"),
            &target,
            None,
            &format!("{:x}", Sha256::digest(b"new")),
        )
        .unwrap();
        snapshot.restore(|_| Ok(()), || Ok(())).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"binary");
        assert_eq!(fs::read(database.join("0001.ldb")).unwrap(), b"journal");
        assert!(local.join("empty").is_dir());
        assert!(!local.join("added").exists());
        assert!(!roaming.exists());
    }
    fn fixture(root: &Path) -> Snapshot {
        let data = [root.join("local"), root.join("roaming")];
        for dir in &data {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("state"), b"before").unwrap();
        }
        let target = root.join("original.exe");
        fs::write(&target, b"original").unwrap();
        Snapshot::backup(data, &root.join("backups"), &target).unwrap()
    }

    fn staging_dirs(root: &Path) -> Vec<PathBuf> {
        fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".planet-restore-")
            })
            .map(|entry| entry.path())
            .collect()
    }

    #[test]
    fn failed_second_swap_or_exe_rewinds_both_profiles_and_keeps_instructions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let backup = fixture(root);
        let target = root.join("original.exe");
        let note = backup.begin(&target).unwrap();
        assert!(backup.begin(&target).is_err());
        for dir in &backup.data {
            fs::write(dir.join("state"), b"candidate").unwrap();
        }
        for step in ["local", "roaming", "exe"] {
            let err = backup
                .restore(
                    |path| {
                        if path.ends_with(step) {
                            Err(invalid(step))
                        } else {
                            Ok(())
                        }
                    },
                    || Err(invalid("exe")),
                )
                .unwrap_err();
            assert!(err.to_string().contains(step));
            assert!(staging_dirs(root).is_empty());
            for dir in &backup.data {
                assert_eq!(fs::read(dir.join("state")).unwrap(), b"candidate");
            }
        }
        let text = fs::read_to_string(note).unwrap();
        for path in [&backup.root, &target, &backup.data[0], &backup.data[1]] {
            assert!(text.contains(&path.display().to_string()));
        }
        backup.restore(|_| Ok(()), || Ok(())).unwrap();
        assert!(staging_dirs(root).is_empty());
        for dir in &backup.data {
            assert_eq!(fs::read(dir.join("state")).unwrap(), b"before");
        }
    }

    #[test]
    fn failed_compensation_keeps_the_displaced_profile_and_reports_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let backup = fixture(root);
        let err = backup
            .restore(
                |path| {
                    if path.ends_with("roaming") {
                        fs::write(path, b"occupied")?;
                        return Err(invalid("simulated failure"));
                    }
                    Ok(())
                },
                || unreachable!(),
            )
            .unwrap_err()
            .to_string();
        let remaining = staging_dirs(root);
        assert_eq!(fs::read(&backup.data[1]).unwrap(), b"occupied");
        assert_eq!(remaining.len(), 1, "{err}");
        let failed = remaining[0].join("failed");
        assert!(err.contains(&failed.display().to_string()));
        assert_eq!(fs::read(failed.join("state")).unwrap(), b"before");
    }

    #[test]
    fn missing_originals_report_both_and_never_touch_live_data() {
        let temp = tempfile::tempdir().unwrap();
        let backup = fixture(temp.path());
        for name in ["local", "roaming"] {
            fs::rename(
                backup.root.join(name),
                backup.root.join(format!("missing-{name}")),
            )
            .unwrap();
        }
        let err = backup
            .restore(|_| unreachable!(), || unreachable!())
            .unwrap_err()
            .to_string();
        assert!(err.contains("local") && err.contains("roaming"));
        assert!(staging_dirs(temp.path()).is_empty());
    }

    #[test]
    fn prunes_only_unchanged_successful_snapshots_for_this_app() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = root.join("original.exe");
        let success = |id: &str| {
            let backup = fixture(root);
            let fingerprint = retention::fingerprint(id, &backup.root).unwrap();
            backup.verified(id, &fingerprint).unwrap();
            backup.root
        };
        let unrelated = success("other");
        let failed = fixture(root).root;
        let changed = success("app");
        fs::write(changed.join("local/state"), b"custom").unwrap();
        let linked = success("app");
        let outside = root.join("keep");
        fs::hard_link(linked.join("local/state"), &outside).unwrap();
        let old = success("app");
        let current = success("app");
        let inside = success("app");
        let base = root.join("backups");
        retention::prune("app", &base, &inside.join("previous.exe")).unwrap();
        assert!(!old.exists() && !current.exists());
        assert!(inside.join("previous.exe").is_file());
        retention::prune("app", &base, &target).unwrap();
        assert!(!inside.exists());
        for dir in [unrelated, failed, changed, linked] {
            assert!(dir.join("previous.exe").is_file());
        }
        assert_eq!(fs::read(outside).unwrap(), b"before");
    }

    #[cfg(windows)]
    #[test]
    fn reparse_point_in_verified_tree_is_never_followed_or_pruned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = root.join("original.exe");
        let old = fixture(root);
        let receipt = retention::fingerprint("app", &old.root).unwrap();
        old.verified("app", &receipt).unwrap();
        // A junction needs no symlink privilege. Its content exactly matches the
        // displaced snapshot, so digest comparison alone cannot protect it.
        fs::rename(old.root.join("local"), root.join("outside")).unwrap();
        assert!(Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J", "local", "..\\..\\outside"])
            .current_dir(&old.root)
            .status()
            .unwrap()
            .success());
        assert!(retention::fingerprint("app", &old.root).is_err());
        let current = fixture(root);
        let receipt = retention::fingerprint("app", &current.root).unwrap();
        current.verified("app", &receipt).unwrap();
        retention::prune("app", &root.join("backups"), &target).unwrap();
        assert!(!current.root.exists());
        assert!(old.root.join("previous.exe").exists());
        assert_eq!(fs::read(root.join("outside/state")).unwrap(), b"before");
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
        let old_hash = format!("{:x}", Sha256::digest(b"old"));
        assert!(replace(&source, &target, Some(&release), &old_hash).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        fs::write(&source, b"new").unwrap();
        fs::write(&target, b"unrelated").unwrap();
        assert!(replace(&source, &target, Some(&release), &old_hash).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"unrelated");
        fs::write(&target, b"old").unwrap();
        replace(&source, &target, Some(&release), &old_hash).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
    }
}
