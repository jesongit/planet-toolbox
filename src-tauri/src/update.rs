//! Release metadata and executable verification. No path or URL comes from IPC.
mod install;
pub mod manual;
use crate::diagnostics::Distribution;
use crate::distributor::DownloadNode;
#[cfg(not(feature = "update-test"))]
use crate::distributor::{http, Plan};
pub use install::startup;
#[cfg(windows)]
pub(crate) use install::running_image;

use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

#[cfg(feature = "update-test")]
use std::{fs::File, io::Read};
const RELEASES: &str = "https://github.com/jesongit/planet-toolbox/releases/download/";
const MANIFEST_LIMIT: usize = 64 * 1024;
const ASSET_LIMIT: u64 = 256 * 1024 * 1024;
#[cfg(feature = "update-test")]
const KEY: &str = include_str!("../tests/update.pub");
#[cfg(not(feature = "update-test"))]
const KEY: &str = include_str!("../update.pub");
static INSTALLING: AtomicBool = AtomicBool::new(false);
static TRANSFER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
// A background prune must never hold the OS update lock during worker handoff.
static MAINTENANCE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn busy() -> bool {
    INSTALLING.load(Ordering::Acquire)
}

type Result<T> = std::result::Result<T, String>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Release {
    version: Version,
    url: String,
    sha256: String,
    size: u64,
    #[serde(default)]
    notes: String,
}

#[derive(Serialize)]
pub struct Status {
    current: String,
    version: String,
    available: bool,
    notes: String,
    size: u64,
    nodes: Vec<DownloadNode>,
}
#[derive(Serialize, Clone)]
struct Progress {
    phase: &'static str,
    downloaded: u64,
    total: u64,
}

fn verify(raw: &[u8], key: &str) -> Result<Release> {
    if raw.len() > MANIFEST_LIMIT {
        return Err("更新清单过大".into());
    }
    let envelope: Envelope = serde_json::from_slice(raw).map_err(|_| "更新清单格式无效")?;
    let payload = STANDARD
        .decode(envelope.payload)
        .map_err(|_| "更新清单编码无效")?;
    let bytes: [u8; 32] = STANDARD
        .decode(key.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or("更新公钥格式无效")?;
    let signature = STANDARD
        .decode(envelope.signature)
        .ok()
        .and_then(|b| Signature::from_slice(&b).ok())
        .ok_or("更新签名格式无效")?;
    VerifyingKey::from_bytes(&bytes)
        .and_then(|k| k.verify_strict(&payload, &signature))
        .map_err(|_| "更新清单签名验证失败")?;
    let release: Release = serde_json::from_slice(&payload).map_err(|_| "更新清单内容无效")?;
    let prefix = format!("{RELEASES}v{}/", release.version);
    let name = release
        .url
        .strip_prefix(&prefix)
        .ok_or("更新地址或版本无效")?;
    if !release.version.build.is_empty()
        || name.len() > 180
        || !name.ends_with(".exe")
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        || !(1..=ASSET_LIMIT).contains(&release.size)
        || release.sha256.len() != 64
        || !release
            .sha256
            .bytes()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
    {
        return Err("更新版本、文件名、大小或摘要无效".into());
    }
    Ok(release)
}

fn newer(version: &Version, current: &str) -> Result<bool> {
    let old = Version::parse(current).map_err(|_| "本地版本无效")?;
    Ok(version.cmp_precedence(&old).is_gt())
}

#[cfg(feature = "update-test")]
fn fixture(name: &str) -> Result<File> {
    let base = std::env::var_os("PLANET_UPDATE_TEST_DIR").ok_or("未配置测试清单目录")?;
    File::open(Path::new(&base).join(name)).map_err(|e| format!("测试文件读取失败 {e}"))
}

async fn manifest(log: Distribution) -> Result<(Vec<u8>, Release, Vec<DownloadNode>)> {
    #[cfg(feature = "update-test")]
    let raw = {
        let mut raw = Vec::new();
        fixture("update.json")?
            .take((MANIFEST_LIMIT + 1) as u64)
            .read_to_end(&mut raw)
            .map_err(|_| "测试清单读取失败")?;
        raw
    };
    #[cfg(not(feature = "update-test"))]
    let plan = Plan::latest(&crate::planet_data::root()?, "toolbox", log).await?;
    #[cfg(not(feature = "update-test"))]
    let raw = plan
        .metadata("update.json", MANIFEST_LIMIT as u64, log)
        .await?;
    let release = verify(&raw, KEY)?;
    log.log(
        "verified",
        "update_signature",
        "executable_bytes",
        release.size,
    );
    #[cfg(not(feature = "update-test"))]
    let sources = executable_sources(&plan, &release)?;
    #[cfg(feature = "update-test")]
    let sources = vec![DownloadNode {
        id: "fixture".into(),
        github: false,
        urls: vec![release.url.clone()],
    }];
    Ok((raw, release, sources))
}

#[cfg(not(feature = "update-test"))]
fn executable_sources(plan: &Plan, release: &Release) -> Result<Vec<DownloadNode>> {
    if plan.version() != format!("v{}", release.version)
        || release.url != format!("{RELEASES}{}/toolbox.exe", plan.version())
    {
        return Err("程序版本与分发清单不匹配".into());
    }
    plan.checked_nodes("toolbox.exe", release.size, &release.sha256)
}

fn progress(app: &AppHandle, phase: &'static str, downloaded: u64, total: u64) {
    let _ = app.emit(
        "update-progress",
        Progress {
            phase,
            downloaded,
            total,
        },
    );
}

async fn download(
    urls: Vec<String>,
    log: Distribution,
    app: &AppHandle,
    release: &Release,
    dir: &Path,
) -> Result<tempfile::NamedTempFile> {
    let mut last = "无可用更新来源".to_owned();
    for (index, url) in urls.into_iter().enumerate() {
        match download_once(app, release, &url, dir).await {
            Ok(file) => {
                file.as_file()
                    .sync_all()
                    .map_err(|e| format!("更新文件写入失败 {e}"))?;
                log.log("verified", "executable", "sha256", release.size);
                return Ok(file);
            }
            Err(DownloadError::Local(e)) => return Err(e),
            Err(DownloadError::Source(e)) => {
                log.log(
                    "retry",
                    "executable",
                    Distribution::reason(&e),
                    index as u64,
                );
                last = e;
            }
        }
    }
    Err(last)
}

enum DownloadError {
    Local(String),
    Source(String),
}

async fn download_once(
    app: &AppHandle,
    release: &Release,
    _url: &str,
    dir: &Path,
) -> std::result::Result<tempfile::NamedTempFile, DownloadError> {
    use DownloadError::{Local, Source};
    // 每个线路独立写入，失败时丢弃残缺文件，仅提交完整且校验成功的内容。
    let mut file =
        tempfile::NamedTempFile::new_in(dir).map_err(|e| Local(format!("无法创建临时文件 {e}")))?;
    let mut count = 0u64;
    let mut hash = Sha256::new();
    let mut last = Instant::now();
    let total = release.size;
    progress(app, "downloading", 0, total);
    let mut consume = |bytes: &[u8]| -> std::result::Result<(), DownloadError> {
        count += bytes.len() as u64;
        if count > total {
            return Err(Source("下载文件超过签名清单标注的大小".into()));
        }
        file.write_all(bytes)
            .map_err(|e| Local(format!("更新写入失败 {e}")))?;
        hash.update(bytes);
        if last.elapsed() >= Duration::from_millis(120) || count == total {
            progress(app, "downloading", count, total);
            last = Instant::now();
        }
        Ok(())
    };
    #[cfg(feature = "update-test")]
    {
        let mut source =
            fixture(release.url.rsplit('/').next().unwrap_or_default()).map_err(Local)?;
        let mut buf = vec![0; 65536];
        loop {
            let n = source
                .read(&mut buf)
                .map_err(|_| Local("无法读取测试更新".into()))?;
            if n == 0 {
                break;
            }
            consume(&buf[..n])?;
        }
    }
    #[cfg(not(feature = "update-test"))]
    {
        let mut response = http::response(_url, 300).await.map_err(Source)?;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(http::network)
            .map_err(Source)?
        {
            consume(&chunk)?;
        }
    }
    progress(app, "verifying", count, total);
    check_hash(release, count, hash).map_err(Source)?;
    Ok(file)
}

fn check_hash(release: &Release, size: u64, hash: Sha256) -> Result<()> {
    if size != release.size || format!("{:x}", hash.finalize()) != release.sha256 {
        Err("更新文件大小或 SHA-256 校验失败".into())
    } else {
        Ok(())
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Status> {
    let log = Distribution::new("toolbox_check");
    let result = manifest(log).await;
    log.finish(&result, "check");
    let (_, r, nodes) = result?;
    let current = app.package_info().version.to_string();
    let available = newer(&r.version, &current)?;
    let downloadable = available
        || r.version
            .cmp_precedence(&app.package_info().version)
            .is_eq();
    Ok(Status {
        available,
        current,
        version: r.version.to_string(),
        notes: r.notes,
        size: r.size,
        nodes: if downloadable { nodes } else { vec![] },
    })
}

async fn prepare(app: &AppHandle, requested: &str, log: Distribution) -> Result<()> {
    let (raw, r, sources) = manifest(log).await?;
    if !newer(&r.version, &app.package_info().version.to_string())?
        || r.version.to_string() != requested
    {
        return Err("版本已变化或不高于当前版本，请重新检查".into());
    }
    let stage = tempfile::Builder::new()
        .prefix("planet-update-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    fs::write(stage.path().join("update.json"), raw).map_err(|e| e.to_string())?;
    let urls = sources.into_iter().flat_map(|node| node.urls).collect();
    download(urls, log, app, &r, stage.path())
        .await?
        .persist_noclobber(stage.path().join("download.bin"))
        .map_err(|e| format!("无法保存更新文件 {e}"))?;
    progress(app, "preparing", r.size, r.size);
    tauri::async_runtime::spawn_blocking(move || install::handoff(stage))
        .await
        .map_err(|e| e.to_string())??;
    progress(app, "restarting", r.size, r.size);
    log.log("complete", "handoff", "worker_started", r.size);
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<()> {
    let log = Distribution::new("toolbox_install");
    let Ok(_transfer) = TRANSFER.try_lock() else {
        log.log("stop", "install", "busy", 0);
        return Err("正在下载或安装更新".into());
    };
    if INSTALLING.swap(true, Ordering::AcqRel) {
        log.log("stop", "install", "busy", 0);
        return Err("正在安装更新".into());
    }
    let _maintenance = MAINTENANCE.lock().await;
    let result = prepare(&app, &version, log).await;
    if result.is_err() {
        log.finish(&result, "install");
        INSTALLING.store(false, Ordering::Release);
    }
    result
}

// 资料首次下载可能耗时较长。外壳可先确认升级，但在手账和监听器就绪前不能恢复工具。
static TOOLS_PENDING: AtomicBool = AtomicBool::new(false);

fn cleanup_allowed(ready: bool, settings_ok: bool, allow_cleanup: Option<bool>) -> bool {
    ready && settings_ok && allow_cleanup == Some(true)
}

fn finish_startup(app: &AppHandle, ready: bool, allow_cleanup: Option<bool>) {
    let settings_ok = crate::tool_startup::initialize(app, ready);
    if cleanup_allowed(ready, settings_ok, allow_cleanup) {
        install::frontend_confirmed(&app.config().identifier, &app.package_info().version);
    }
}

#[tauri::command]
pub fn planet_tools_ready(app: AppHandle, allow_cleanup: Option<bool>) {
    if TOOLS_PENDING.swap(false, Ordering::AcqRel) {
        finish_startup(&app, true, allow_cleanup);
    }
}

#[tauri::command]
pub fn update_ready(
    app: AppHandle,
    failed: Option<bool>,
    defer_tools: Option<bool>,
    allow_cleanup: Option<bool>,
) -> Option<String> {
    static STARTUP: std::sync::Once = std::sync::Once::new();
    let mut recovery = None;
    STARTUP.call_once(|| {
        let (ready, message) = install::ready(&app, failed.unwrap_or(false));
        recovery = message;
        if ready && defer_tools.unwrap_or(false) {
            TOOLS_PENDING.store(true, Ordering::Release);
        } else {
            finish_startup(&app, ready, allow_cleanup);
        }
    });
    recovery
}

#[cfg(test)]
mod tests;
