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
    time::Duration,
};

const KEY: &str = include_str!("../planet-data.pub");
const RELEASES: &str = "https://github.com/jesongit/planet-data/releases";
const ENVELOPE_LIMIT: u64 = 64 * 1024;
const INDEX_LIMIT: u64 = 512 * 1024;
const ZIP_LIMIT: u64 = 16 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;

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
        return Err(format!("资料结构 {version} 不兼容，请检查工具箱更新"));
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

async fn download(url: &str, limit: u64) -> Result<Vec<u8>> {
    let client = crate::update::client()?;
    crate::update::via_sources(url, |url| {
        let client = &client;
        async move {
            let timeout = if limit <= INDEX_LIMIT { 15 } else { 100 };
            let Ok(mut res) = client
                .get(url)
                .timeout(Duration::from_secs(timeout))
                .send()
                .await
            else {
                return Ok(None);
            };
            if res.status() != reqwest::StatusCode::OK {
                return Ok(None);
            }
            let mut bytes = Vec::new();
            loop {
                match res.chunk().await {
                    Ok(Some(chunk)) if (bytes.len() + chunk.len()) as u64 <= limit => {
                        bytes.extend_from_slice(&chunk)
                    }
                    Ok(Some(_)) => return Err("资料下载超出大小限制".into()),
                    Ok(None) => return Ok(Some(bytes)),
                    Err(_) => return Ok(None),
                }
            }
        }
    })
    .await
    .map_err(|e| {
        if e == "更新连接失败" {
            "连接游戏资料仓库失败，请检查网络后重试".into()
        } else {
            e
        }
    })
}

pub(super) async fn fetch_asset(tag: &str, name: &str, size: u64, sha256: &str) -> Result<Vec<u8>> {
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
    let bytes = download(&format!("{RELEASES}/download/{tag}/{name}"), size).await?;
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
        .ok_or_else(|| "没有兼容的资料版本，请更新工具箱".into())
}

// 仅全新安装可根据已签名历史索引选择旧结构，不能降低已有用户的版本记录。
async fn initial_version(raw: Vec<u8>, key: &str) -> Result<Vec<u8>> {
    let latest: Header =
        serde_json::from_slice(&authenticate(&raw, key)?).map_err(|_| "资料版本头无效")?;
    if compatible(&latest.schema_version) {
        return Ok(raw);
    }
    let h = &latest.history;
    h.validate(latest.sequence, "history.json", INDEX_LIMIT)?;
    let history = fetch_asset(&h.tag, &h.name, h.size, &h.sha256).await?;
    let chosen = choose_history(&latest, &history)?;
    let raw = download(
        &format!("{RELEASES}/download/{}/planet-data.json", chosen.tag),
        ENVELOPE_LIMIT,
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
pub(super) async fn planet_data(refresh: bool) -> Result<Option<Snapshot>> {
    let _guard = session().gate.lock().await;
    let dir = root()?;
    if refresh {
        session().refresh(&dir, KEY).await.map(Some)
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
