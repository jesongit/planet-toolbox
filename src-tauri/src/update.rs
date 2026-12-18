//! Release metadata and executable verification. No path or URL comes from IPC.
mod install;
pub use install::startup;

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
#[cfg(any(test, not(feature = "update-test")))]
const LATEST: &str =
    "https://github.com/jesongit/planet-toolbox/releases/latest/download/update.json";
const RELEASES: &str = "https://github.com/jesongit/planet-toolbox/releases/download/";
const MANIFEST_LIMIT: usize = 64 * 1024;
const ASSET_LIMIT: u64 = 256 * 1024 * 1024;
#[cfg(feature = "update-test")]
const KEY: &str = include_str!("../tests/update.pub");
#[cfg(not(feature = "update-test"))]
const KEY: &str = include_str!("../update.pub");
static INSTALLING: AtomicBool = AtomicBool::new(false);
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

pub(super) fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .user_agent("planet-toolbox-updater")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let host = attempt.url().host_str().unwrap_or_default();
            if attempt.previous().len() < 5
                && attempt.url().scheme() == "https"
                && (host == "github.com" || host.ends_with(".githubusercontent.com"))
            {
                attempt.follow()
            } else {
                attempt.error("无效的更新重定向")
            }
        }))
        .build()
        .map_err(|_| "无法初始化更新连接".into())
}

#[cfg(feature = "update-test")]
fn fixture(name: &str) -> Result<File> {
    let base = std::env::var_os("PLANET_UPDATE_TEST_DIR").ok_or("未配置测试清单目录")?;
    File::open(Path::new(&base).join(name)).map_err(|e| format!("测试文件读取失败 {e}"))
}

// 仅传输失败时换线路。校验、文件写入等错误直接返回，不因重试而跳过。
pub(super) async fn via_sources<T, F: std::future::Future<Output = Result<Option<T>>>>(
    url: &str,
    mut attempt: impl FnMut(String) -> F,
) -> Result<T> {
    if let Some(value) = attempt(url.to_owned()).await? {
        return Ok(value);
    }
    attempt(format!("https://gh.pid.im/{url}"))
        .await?
        .ok_or_else(|| "更新连接失败".into())
}

#[cfg(not(feature = "update-test"))]
async fn response(client: &reqwest::Client, url: &str, timeout: u64) -> Option<reqwest::Response> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(timeout))
        .send()
        .await
        .ok()?;
    (response.status() == reqwest::StatusCode::OK).then_some(response)
}

async fn manifest(_client: &reqwest::Client) -> Result<(Vec<u8>, Release)> {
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
    let raw = via_sources(LATEST, |url| async move {
        let Some(mut response) = response(_client, &url, 10).await else {
            return Ok(None);
        };
        let mut raw = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if raw.len() + chunk.len() <= MANIFEST_LIMIT => {
                    raw.extend_from_slice(&chunk)
                }
                Ok(Some(_)) => return Err("更新清单过大".into()),
                Ok(None) => return Ok(Some(raw)),
                Err(_) => return Ok(None),
            }
        }
    })
    .await?;
    let release = verify(&raw, KEY)?;
    Ok((raw, release))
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
    _client: &reqwest::Client,
    app: &AppHandle,
    release: &Release,
    to: &Path,
) -> Result<()> {
    #[cfg(feature = "update-test")]
    let file = download_once(_client, app, release, &release.url, to)
        .await?
        .ok_or("测试更新读取失败")?;
    #[cfg(not(feature = "update-test"))]
    let file = via_sources(&release.url, |url| async move {
        download_once(_client, app, release, &url, to).await
    })
    .await?;
    file.as_file()
        .sync_all()
        .map_err(|e| format!("更新文件写入失败 {e}"))?;
    file.persist_noclobber(to)
        .map_err(|e| format!("无法保存更新文件 {e}"))?;
    Ok(())
}

async fn download_once(
    _client: &reqwest::Client,
    app: &AppHandle,
    release: &Release,
    _url: &str,
    to: &Path,
) -> Result<Option<tempfile::NamedTempFile>> {
    // 每个线路独立写入，失败时丢弃残缺文件，仅提交完整且校验成功的内容。
    let mut file = tempfile::NamedTempFile::new_in(to.parent().ok_or("无效的下载目录")?)
        .map_err(|e| format!("无法创建临时文件 {e}"))?;
    let mut count = 0u64;
    let mut hash = Sha256::new();
    let mut last = Instant::now();
    let total = release.size;
    progress(app, "downloading", 0, total);
    let mut consume = |bytes: &[u8]| -> Result<()> {
        count += bytes.len() as u64;
        if count > total {
            return Err("下载文件超过签名清单标注的大小".into());
        }
        file.write_all(bytes)
            .map_err(|e| format!("更新写入失败 {e}"))?;
        hash.update(bytes);
        if last.elapsed() >= Duration::from_millis(120) || count == total {
            progress(app, "downloading", count, total);
            last = Instant::now();
        }
        Ok(())
    };
    #[cfg(feature = "update-test")]
    {
        let mut source = fixture(release.url.rsplit('/').next().unwrap_or_default())?;
        let mut buf = vec![0; 65536];
        loop {
            let n = source.read(&mut buf).map_err(|_| "无法读取测试更新")?;
            if n == 0 {
                break;
            }
            consume(&buf[..n])?;
        }
    }
    #[cfg(not(feature = "update-test"))]
    {
        let Some(mut response) = response(_client, _url, 300).await else {
            return Ok(None);
        };
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => consume(&chunk)?,
                Ok(None) => break,
                Err(_) => return Ok(None),
            }
        }
    }
    progress(app, "verifying", count, total);
    check_hash(release, count, hash)?;
    Ok(Some(file))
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
    let (_, r) = manifest(&client()?).await?;
    let current = app.package_info().version.to_string();
    Ok(Status {
        available: newer(&r.version, &current)?,
        current,
        version: r.version.to_string(),
        notes: r.notes,
        size: r.size,
    })
}

async fn prepare(app: &AppHandle, requested: &str) -> Result<()> {
    let client = client()?;
    let (raw, r) = manifest(&client).await?;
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
    download(&client, app, &r, &stage.path().join("download.bin")).await?;
    progress(app, "preparing", r.size, r.size);
    tauri::async_runtime::spawn_blocking(move || install::handoff(stage))
        .await
        .map_err(|e| e.to_string())??;
    progress(app, "restarting", r.size, r.size);
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<()> {
    if INSTALLING.swap(true, Ordering::AcqRel) {
        return Err("正在安装更新".into());
    }
    let _maintenance = MAINTENANCE.lock().await;
    let result = prepare(&app, &version).await;
    if result.is_err() {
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
