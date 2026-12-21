//! 游戏资料与程序更新使用不同的信任根。只接受已签名的 JSON 快照，绝不解压到文件系统。
mod archive;
mod cache;

use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

const KEY: &str = include_str!("../planet-data.pub");
const RELEASES: &str = "https://github.com/jesongit/planet-data/releases";
const ENVELOPE_LIMIT: u64 = 64 * 1024;
const INDEX_LIMIT: u64 = 512 * 1024;
const ZIP_LIMIT: u64 = 16 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;

fn incompatible(version: &Version) -> String {
    format!("data_schema_incompatible:{version}:资料结构 {version} 不兼容，请更新工具箱")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
struct Asset {
    tag: String,
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    sequence: u64,
    schema_version: Version,
    packages: Asset,
    branches: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    sequence: u64,
    digest: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    sequence: u64,
    schema_version: Version,
    files: BTreeMap<String, Value>,
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn check(bytes: &[u8], size: u64, digest: &str) -> Result<()> {
    if bytes.len() as u64 != size || sha(bytes) != digest {
        return Err("资料长度或摘要校验失败".into());
    }
    Ok(())
}

fn authenticate(bytes: &[u8], key: &str) -> Result<Vec<u8>> {
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| "资料签名清单格式无效")?;
    let payload = STANDARD
        .decode(envelope.payload)
        .map_err(|_| "资料清单编码无效")?;
    let signature = STANDARD
        .decode(envelope.signature)
        .ok()
        .and_then(|s| Signature::from_slice(&s).ok())
        .ok_or("资料签名格式无效")?;
    let public_key: [u8; 32] = STANDARD
        .decode(key.trim())
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or("资料公钥无效")?;
    VerifyingKey::from_bytes(&public_key)
        .and_then(|k| k.verify_strict(&payload, &signature))
        .map_err(|_| "资料签名验证失败")?;
    Ok(payload)
}

fn compatible(version: &Version) -> bool {
    version.major == 1 && version.minor >= 2 && version.pre.is_empty()
}

fn verify(bytes: &[u8], key: &str) -> Result<(Stamp, Release)> {
    let payload = authenticate(bytes, key)?;
    let release: Release = serde_json::from_slice(&payload).map_err(|_| "资料发布信息无效")?;
    let version = &release.schema_version;
    if !compatible(version) {
        return Err(incompatible(version));
    }
    let sequence = release.sequence;
    if !(1..=9_007_199_254_740_991).contains(&sequence)
        || release.branches["data"]["index"] != "manifest.json"
        || !release.branches["data"]["sha256"]
            .as_str()
            .is_some_and(valid_digest)
    {
        return Err("资料版本或目录摘要无效".into());
    }
    release
        .packages
        .validate(sequence, "index-packages.json", INDEX_LIMIT)?;
    Ok((
        Stamp {
            sequence,
            digest: sha(&payload),
        },
        release,
    ))
}

fn tag_number(tag: &str) -> Option<u64> {
    let n = tag.strip_prefix("data-")?.parse::<u64>().ok()?;
    (n > 0 && tag == format!("data-{n}")).then_some(n)
}
impl Asset {
    fn validate(&self, sequence: u64, name: &str, limit: u64) -> Result<()> {
        if self.name != name
            || !tag_number(&self.tag).is_some_and(|n| n <= sequence)
            || !(1..=limit).contains(&self.size)
            || !valid_digest(&self.sha256)
        {
            return Err("资料附件信息无效".into());
        }
        Ok(())
    }
}

fn data_asset(release: &Release, index: &[u8]) -> Result<(Value, Asset)> {
    check(index, release.packages.size, &release.packages.sha256)?;
    let packages: Value = serde_json::from_slice(index).map_err(|_| "资料附件索引格式无效")?;
    let asset: Asset = serde_json::from_value(packages["files"]["data.zip"].clone())
        .map_err(|_| "缺少资料压缩包")?;
    asset.validate(release.sequence, "data.zip", ZIP_LIMIT)?;
    Ok((packages, asset))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Progress {
    phase: &'static str,
    downloaded: u64,
    total: u64,
}

type Reporter<'a> = Option<&'a (dyn Fn(Progress) + Sync)>;

fn phase(report: Reporter<'_>, phase: &'static str, size: u64) {
    if let Some(send) = report {
        send(Progress {
            phase,
            downloaded: size,
            total: size,
        });
    }
}

// 每条下载线路独立计时，代理重试必须先把上次已收到的字节数归零。
struct Transfer<'a> {
    send: Reporter<'a>,
    total: u64,
    last: Option<(Instant, u64)>,
}

impl<'a> Transfer<'a> {
    fn start(send: Reporter<'a>, total: u64) -> Self {
        let mut transfer = Self {
            send,
            total,
            last: None,
        };
        transfer.received(0, Instant::now());
        transfer
    }

    fn received(&mut self, downloaded: u64, now: Instant) {
        let Some(send) = self.send else { return };
        if let Some((at, count)) = self.last {
            if downloaded <= count
                || (downloaded < self.total && now.duration_since(at) < Duration::from_millis(100))
            {
                return;
            }
        }
        self.last = Some((now, downloaded));
        send(Progress {
            phase: "downloading",
            downloaded,
            total: self.total,
        });
    }
}

// 同一进程的清单、附件索引、资料包和图片分片共用连接池。初始化失败不写入单元。
async fn client() -> Result<&'static reqwest::Client> {
    static CLIENT: tokio::sync::OnceCell<reqwest::Client> = tokio::sync::OnceCell::const_new();
    CLIENT
        .get_or_try_init(|| async { crate::update::client() })
        .await
}

enum Attempt {
    Received(Vec<u8>),
    TransportFailure,
    HeaderTimeout,
}

async fn via_data_sources<F: std::future::Future<Output = Result<Attempt>>>(
    url: &str,
    first_load: bool,
    mut attempt: impl FnMut(String, bool) -> F,
) -> Result<Vec<u8>> {
    let retry_direct = match attempt(url.to_owned(), first_load).await? {
        Attempt::Received(bytes) => return Ok(bytes),
        Attempt::TransportFailure => false,
        Attempt::HeaderTimeout => first_load,
    };
    if let Attempt::Received(bytes) = attempt(format!("https://gh.pid.im/{url}"), false).await? {
        return Ok(bytes);
    }
    // 只有首次直连被短超时取消、且代理也传输失败时才补一次正常时限的直连。
    if retry_direct {
        if let Attempt::Received(bytes) = attempt(url.to_owned(), false).await? {
            return Ok(bytes);
        }
    }
    Err("连接游戏资料仓库失败，请检查网络后重试".into())
}

async fn download(
    url: &str,
    limit: u64,
    report: Reporter<'_>,
    first_load: bool,
) -> Result<Vec<u8>> {
    let client = client().await?;
    via_data_sources(url, first_load, |url, short_headers| async move {
        let mut transfer = Transfer::start(report, limit);
        let timeout = if limit <= INDEX_LIMIT { 15 } else { 100 };
        let headers = client.get(url).timeout(Duration::from_secs(timeout)).send();
        // 仅限制获取响应头的等待，读取包体仍沿用原请求时限。
        let response = if short_headers {
            match tokio::time::timeout(Duration::from_secs(4), headers).await {
                Ok(response) => response,
                Err(_) => return Ok(Attempt::HeaderTimeout),
            }
        } else {
            headers.await
        };
        let Ok(mut res) = response else {
            return Ok(Attempt::TransportFailure);
        };
        if res.status() != reqwest::StatusCode::OK {
            return Ok(Attempt::TransportFailure);
        }
        let mut bytes = Vec::new();
        loop {
            match res.chunk().await {
                Ok(Some(chunk)) if (bytes.len() + chunk.len()) as u64 <= limit => {
                    bytes.extend_from_slice(&chunk);
                    transfer.received(bytes.len() as u64, Instant::now());
                }
                Ok(Some(_)) => return Err("资料下载超出大小限制".into()),
                Ok(None) => return Ok(Attempt::Received(bytes)),
                Err(_) => return Ok(Attempt::TransportFailure),
            }
        }
    })
    .await
}

pub(super) async fn fetch_asset(tag: &str, name: &str, size: u64, sha256: &str) -> Result<Vec<u8>> {
    fetch_with_progress(tag, name, size, sha256, None, false).await
}

async fn fetch_with_progress(
    tag: &str,
    name: &str,
    size: u64,
    sha256: &str,
    report: Reporter<'_>,
    first_load: bool,
) -> Result<Vec<u8>> {
    let limit = match name {
        "index-packages.json" | "history.json" => INDEX_LIMIT,
        "data.zip" => ZIP_LIMIT,
        _ => {
            let Some((tier, shard)) = name
                .strip_prefix("images-")
                .and_then(|s| s.strip_suffix(".zip"))
                .and_then(|s| s.split_once('-'))
            else {
                return Err("图片分片名无效".into());
            };
            if !matches!(tier, "thumb" | "standard" | "hd")
                || shard.len() != 1
                || !b"0123456789abcdef".contains(&shard.as_bytes()[0])
            {
                return Err("图片分片名无效".into());
            }
            32 * 1024 * 1024
        }
    };
    if tag_number(tag).is_none() || !(1..=limit).contains(&size) || !valid_digest(sha256) {
        return Err("资料下载参数无效".into());
    }
    let report = report.filter(|_| name == "data.zip");
    let bytes = download(
        &format!("{RELEASES}/download/{tag}/{name}"),
        size,
        report,
        first_load,
    )
    .await?;
    if bytes.len() as u64 == size {
        phase(report, "verifying", size);
    }
    check(&bytes, size, sha256)?;
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    sequence: u64,
    schema_version: Version,
    history: Asset,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Historical {
    sequence: u64,
    schema_version: Option<Version>,
    tag: String,
}

fn choose_history(latest: &Header, bytes: &[u8]) -> Result<Historical> {
    #[derive(Deserialize)]
    struct History {
        releases: Vec<Historical>,
    }
    check(bytes, latest.history.size, &latest.history.sha256)?;
    let history: History = serde_json::from_slice(bytes).map_err(|_| "历史资料索引无效")?;
    history
        .releases
        .into_iter()
        .filter(|r| {
            r.sequence < latest.sequence
                && tag_number(&r.tag) == Some(r.sequence)
                && r.schema_version.as_ref().is_some_and(compatible)
        })
        .max_by_key(|r| r.sequence)
        .ok_or_else(|| "data_schema_incompatible:没有兼容的资料版本，请更新工具箱".into())
}

// 仅全新安装可根据已签名历史索引选择旧结构，不能降低已有用户的版本记录。
async fn initial_version(raw: Vec<u8>, key: &str, first_load: bool) -> Result<Vec<u8>> {
    let latest: Header =
        serde_json::from_slice(&authenticate(&raw, key)?).map_err(|_| "资料版本头无效")?;
    if compatible(&latest.schema_version) {
        return Ok(raw);
    }
    let h = &latest.history;
    h.validate(latest.sequence, "history.json", INDEX_LIMIT)?;
    let history = fetch_with_progress(&h.tag, &h.name, h.size, &h.sha256, None, first_load).await?;
    let chosen = choose_history(&latest, &history)?;
    let raw = download(
        &format!("{RELEASES}/download/{}/planet-data.json", chosen.tag),
        ENVELOPE_LIMIT,
        None,
        first_load,
    )
    .await?;
    let (_, release) = verify(&raw, key)?;
    if release.sequence != chosen.sequence || Some(release.schema_version) != chosen.schema_version
    {
        return Err("历史版本与签名索引不匹配".into());
    }
    Ok(raw)
}

struct Offered {
    stamp: Stamp,
    images: Value,
    packages: Value,
}
#[derive(Default)]
struct Session {
    offered: Mutex<BTreeMap<u64, Offered>>,
    // 仅串行化候选发布与激活。图片下载不持有这把锁。
    gate: tokio::sync::Mutex<()>,
}
static SESSION: OnceLock<Session> = OnceLock::new();
static IDENTIFIER: OnceLock<String> = OnceLock::new();

pub(super) fn init(identifier: &str) {
    let _ = IDENTIFIER.set(identifier.to_owned());
}
fn session() -> &'static Session {
    SESSION.get_or_init(Session::default)
}

pub(super) fn root() -> Result<PathBuf> {
    // 句柄覆盖整个应用生命周期，防止检查后通过移动目录替换为联接点。打开失败时允许重试。
    static ROOT: OnceLock<(PathBuf, std::fs::File)> = OnceLock::new();
    if let Some((path, _)) = ROOT.get() {
        return Ok(path.clone());
    }
    let id = IDENTIFIER.get().ok_or("资料缓存未初始化")?;
    #[cfg(feature = "update-test")]
    if !id.starts_with("im.pid.xbgd.toolbox.test.") {
        return Err("演练版资料目录必须独立".into());
    }
    let dir = dirs::data_local_dir()
        .ok_or("找不到本机资料目录")?
        .join(format!("{id}.planet-data"));
    let handle = cache::pin_root(&dir)?;
    Ok(ROOT.get_or_init(|| (dir, handle)).0.clone())
}

pub(super) fn image_index(sequence: u64) -> Result<Value> {
    session()
        .offered
        .lock()
        .map_err(|_| "图片索引不可用")?
        .get(&sequence)
        .map(|s| s.images.clone())
        .ok_or_else(|| "资料尚未验证".into())
}

// 仅供后台清理，读取与清理期间不能接受或发布其他候选。任何不确定性都保留文件。
pub(super) fn with_image_indexes(sequence: u64, callback: impl FnOnce(&Value, &Value)) {
    if let Ok(dir) = root() {
        session().with_image_indexes(&dir, KEY, sequence, callback);
    }
}

pub(super) fn packages(sequence: u64) -> Result<Value> {
    session()
        .offered
        .lock()
        .map_err(|_| "分片索引不可用")?
        .get(&sequence)
        .map(|s| s.packages.clone())
        .ok_or_else(|| "资料尚未验证".into())
}

#[tauri::command]
pub(super) async fn planet_data(
    app: AppHandle,
    refresh: bool,
    known_sequence: Option<u64>,
) -> Result<Option<Snapshot>> {
    let _guard = session().gate.lock().await;
    let dir = root()?;
    if refresh {
        let report = |progress: Progress| {
            let _ = app.emit("planet-data-progress", progress);
        };
        session()
            .refresh(&dir, KEY, Some(&report), known_sequence)
            .await
            .map(Some)
    } else {
        tauri::async_runtime::spawn_blocking(move || session().offline(&dir, KEY))
            .await
            .map_err(|_| "读取本地资料失败")?
    }
}

#[tauri::command]
pub(super) async fn planet_accept(sequence: u64) -> Result<()> {
    let _guard = session().gate.lock().await;
    tauri::async_runtime::spawn_blocking(move || session().accept(&root()?, sequence, KEY))
        .await
        .map_err(|_| "启用资料失败")?
}

#[cfg(test)]
mod tests;
