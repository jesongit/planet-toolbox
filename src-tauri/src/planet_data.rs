//! 游戏资料与程序更新使用不同的信任根。只接受已签名的 JSON 快照，绝不解压到文件系统。
mod archive;
pub(crate) mod cache;

use crate::{
    diagnostics::Distribution,
    distributor::{self, Plan},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

const KEY: &str = include_str!("../planet-data.pub");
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

    async fn check_distribution(&self, plan: Option<&Plan>, log: Distribution) -> Result<()> {
        if let Some(plan) = plan {
            plan.verify_data_asset(&self.name, self.size, &self.sha256, log)
                .await?;
        }
        Ok(())
    }
}

fn data_asset(release: &Release, index: &[u8]) -> Result<(Value, Asset)> {
    check(index, release.packages.size, &release.packages.sha256)?;
    let packages: Value = serde_json::from_slice(index).map_err(|_| "资料附件索引格式无效")?;
    let asset = data_zip(release, &packages)?;
    Ok((packages, asset))
}

fn data_zip(release: &Release, packages: &Value) -> Result<Asset> {
    let asset: Asset = serde_json::from_value(packages["files"]["data.zip"].clone())
        .map_err(|_| "缺少资料压缩包")?;
    asset.validate(release.sequence, "data.zip", ZIP_LIMIT)?;
    Ok(asset)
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

// 每条下载线路独立计时，换节点时必须先把上次已收到的字节数归零。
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

async fn fetch_asset(
    plan: &Plan,
    asset: &Asset,
    report: Reporter<'_>,
    log: Distribution,
) -> Result<Vec<u8>> {
    let sources = plan
        .checked_sources_async(&asset.name, &asset.tag, asset.size, &asset.sha256, log)
        .await?;
    let bytes = distributor::download(sources, asset.size, &asset.sha256, log, || {
        let mut transfer = Transfer::start(report, asset.size);
        move |n| transfer.received(n, Instant::now())
    })
    .await?;
    phase(report, "verifying", asset.size);
    Ok(bytes)
}

// 旧版用户可能持有早于 v2 首发的资料。只有签名历史中确实没有这个版本，
// 才允许用新版对象库补齐原图片。仍由旧索引逐项指定路径和内容摘要。
fn allow_image_reuse(sequence: u64, latest: &str, error: &str) -> bool {
    error == distributor::HISTORY_MISSING && tag_number(latest).is_some_and(|n| n > sequence)
}

// 每个生效中的图片索引独立固定业务版本。节点就绪晚于发版，缺件重试时要能刷新路由。
#[derive(Default)]
pub(super) struct ImagePlan(tokio::sync::Mutex<Option<(Instant, Arc<Plan>)>>);
impl ImagePlan {
    pub(super) async fn get(&self, sequence: u64, log: Distribution) -> Result<Arc<Plan>> {
        let mut slot = self.0.lock().await;
        if let Some((at, plan)) = &*slot {
            if at.elapsed() < Duration::from_secs(300) {
                return Ok(plan.clone());
            }
        }
        let dir = root()?;
        let plan = session().plan(&dir, false, log).await?;
        let plan = if tag_number(plan.version()) == Some(sequence) {
            plan
        } else {
            match Plan::historical(&dir, &format!("data-{sequence}"), log).await {
                Ok(history) => history,
                Err(e) if allow_image_reuse(sequence, plan.version(), &e) => {
                    log.log("selected", "image_plan", "matching_objects_only", sequence);
                    plan
                }
                Err(e) => return Err(e),
            }
        };
        *slot = Some((Instant::now(), plan.clone()));
        Ok(plan)
    }
}

pub(super) async fn image_pack(
    plan: &Plan,
    tag: &str,
    name: &str,
    size: u64,
    sha256: &str,
    log: Distribution,
) -> Result<Vec<u8>> {
    let asset = Asset {
        tag: tag.into(),
        name: name.into(),
        size,
        sha256: sha256.into(),
    };
    asset.validate(
        tag_number(plan.version()).ok_or("分片版本无效")?,
        name,
        32 * 1024 * 1024,
    )?;
    fetch_asset(plan, &asset, None, log).await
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
async fn initial_version(
    dir: &std::path::Path,
    plan: Arc<Plan>,
    raw: Vec<u8>,
    latest: Header,
    key: &str,
    log: Distribution,
) -> Result<(Arc<Plan>, Vec<u8>)> {
    if compatible(&latest.schema_version) {
        return Ok((plan, raw));
    }
    let h = &latest.history;
    h.validate(latest.sequence, "history.json", INDEX_LIMIT)?;
    let history = fetch_asset(&plan, h, None, log).await?;
    let chosen = choose_history(&latest, &history)?;
    let plan = Plan::historical(dir, &chosen.tag, log).await?;
    let raw = plan
        .metadata("planet-data.json", ENVELOPE_LIMIT, log)
        .await?;
    let (_, release) = verify(&raw, key)?;
    if release.sequence != chosen.sequence || Some(release.schema_version) != chosen.schema_version
    {
        return Err("历史版本与签名索引不匹配".into());
    }
    Ok((plan, raw))
}

struct Offered {
    stamp: Stamp,
    images: Value,
    packages: Value,
}
#[derive(Default)]
struct Session {
    offered: Mutex<BTreeMap<u64, Offered>>,
    // 首屏图片和后台检查可能同时启动。合并目录请求，断网时也避免逐图重试。
    distribution: tokio::sync::Mutex<Option<(Instant, Result<Arc<Plan>>)>>,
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
    let log = Distribution::new("data_accept");
    let _guard = session().gate.lock().await;
    let result =
        tauri::async_runtime::spawn_blocking(move || session().accept(&root()?, sequence, KEY))
            .await
            .unwrap_or_else(|_| Err("启用资料失败".into()));
    log.finish(&result, "accept");
    result
}

#[cfg(test)]
pub(super) mod tests;
