//! Distributor 只负责定位和验证传输内容，不能替代程序和资料各自的签名。
mod catalog;
pub(crate) mod http;
#[cfg(test)]
mod tests;

use crate::{diagnostics::Distribution, planet_data::cache};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, sync::Arc};

type Result<T> = std::result::Result<T, String>;
const KEY: &str = include_str!("../distributor.pub");
const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Deserialize, Serialize)]
struct Envelope {
    key_id: String,
    payload: String,
    signature: String,
}
impl Envelope {
    fn decode<T: DeserializeOwned>(&self) -> Result<(T, String)> {
        let key: [u8; 32] = STANDARD
            .decode(KEY.trim())
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or("分发签名公钥无效")?;
        self.verify(&key)
    }
    fn verify<T: DeserializeOwned>(&self, key: &[u8; 32]) -> Result<(T, String)> {
        if self.key_id != sha(key)[..16] {
            return Err("分发签名公钥不匹配".into());
        }
        let payload = STANDARD
            .decode(&self.payload)
            .map_err(|_| "分发清单编码无效")?;
        let signature = STANDARD
            .decode(&self.signature)
            .ok()
            .and_then(|s| Signature::from_slice(&s).ok())
            .ok_or("分发签名格式无效")?;
        VerifyingKey::from_bytes(key)
            .and_then(|k| k.verify_strict(&payload, &signature))
            .map_err(|_| "分发清单签名验证失败")?;
        let value = serde_json::from_slice(&payload).map_err(|_| "分发清单格式无效")?;
        Ok((value, sha(&payload)))
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Reference {
    project: String,
    version: String,
    revision: u64,
    sha256: String,
    path: String,
}

fn valid_path(path: &str) -> bool {
    !path.contains('\\')
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.chars().any(char::is_control))
}
fn url(root: &str, relative: &str) -> Result<String> {
    if !valid_path(relative) {
        return Err("分发文件路径无效".into());
    }
    let mut url = reqwest::Url::parse(root).map_err(|_| "分发入口无效")?;
    url.path_segments_mut()
        .map_err(|_| "分发地址无效")?
        .pop_if_empty()
        .extend(relative.split('/'));
    Ok(url.into())
}
impl Reference {
    fn valid(&self) -> bool {
        self.revision > 0
            && !self.version.is_empty()
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            && !self.version.starts_with('.')
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && valid_path(&self.path)
            && self
                .path
                .starts_with(&format!("projects/{}/", self.project))
            && self.path.ends_with(&format!("/r{}.json", self.revision))
            && self.path.split('/').count() == 4
    }
    fn dir(&self) -> &str {
        self.path.rsplit_once('/').unwrap().0
    }
}

#[derive(Deserialize)]
struct Manifest {
    schema_version: u64,
    project: String,
    version: String,
    revision: u64,
    files: Vec<File>,
}
#[derive(Deserialize)]
struct File {
    path: String,
    size: u64,
    sha256: String,
    #[serde(default)]
    sources: Vec<String>,
    archive: Option<Archive>,
}
#[derive(Deserialize)]
struct Archive {
    member: String,
    size: u64,
    sha256: String,
}

fn files(raw: &[u8], target: &Reference) -> Result<HashMap<String, File>> {
    let envelope: Envelope = serde_json::from_slice(raw).map_err(|_| "分发清单无效")?;
    let (manifest, digest) = envelope.decode::<Manifest>()?;
    validate_files(manifest, &digest, target)
}
fn validate_files(
    manifest: Manifest,
    digest: &str,
    target: &Reference,
) -> Result<HashMap<String, File>> {
    if digest != target.sha256
        || manifest.schema_version != 1
        || manifest.project != target.project
        || manifest.version != target.version
        || manifest.revision != target.revision
    {
        return Err("分发清单修订或摘要不匹配".into());
    }
    let mut files = HashMap::new();
    for mut f in manifest.files {
        if !valid_path(&f.path) {
            return Err("分发文件路径无效".into());
        }
        if f.path.contains('/') && !f.path.starts_with("images-hd/") {
            continue;
        }
        if files.insert(std::mem::take(&mut f.path), f).is_some() {
            return Err("分发文件重复".into());
        }
    }
    Ok(files)
}

#[derive(Clone)]
struct Mirror {
    root: String,
    id: String,
}

#[derive(Serialize)]
pub(crate) struct DownloadNode {
    pub id: String,
    pub github: bool,
    #[serde(skip)]
    pub urls: Vec<String>,
}

pub(crate) struct Plan {
    target: Reference,
    roots: Vec<Mirror>,
    github: bool,
    files: HashMap<String, File>,
}

impl Plan {
    pub(crate) fn version(&self) -> &str {
        &self.target.version
    }

    pub(crate) async fn latest(dir: &Path, id: &str, log: Distribution) -> Result<Arc<Self>> {
        let catalog = catalog::refresh(dir, log).await?;
        let target = catalog.latest(id)?;
        Self::load(dir, &catalog, target, log).await
    }

    // 用于首次下载选择兼容结构，或补齐当前仍在使用的旧版图片。
    pub(crate) async fn historical(
        dir: &Path,
        version: &str,
        log: Distribution,
    ) -> Result<Arc<Self>> {
        #[derive(Deserialize)]
        struct Versions {
            project: String,
            versions: Vec<Reference>,
        }
        let catalog = catalog::refresh(dir, log).await?;
        catalog.latest("data")?;
        for root in catalog.roots() {
            let Ok(raw) = http::bytes(
                &format!("{root}/api/v1/projects/data/versions.json"),
                1024 * 1024,
                6,
                |_| {},
            )
            .await
            else {
                continue;
            };
            let Ok(envelope) = serde_json::from_slice::<Envelope>(&raw) else {
                continue;
            };
            let Ok((index, _)) = envelope.decode::<Versions>() else {
                continue;
            };
            if index.project != "data" {
                continue;
            }
            if let Some(target) = index
                .versions
                .iter()
                .filter(|r| r.project == "data" && r.version == version && r.valid())
                .max_by_key(|r| r.revision)
            {
                return Self::load(dir, &catalog, target, log).await;
            }
        }
        Err("data_schema_incompatible:没有兼容的资料版本，请更新工具箱".into())
    }

    async fn load(
        dir: &Path,
        catalog: &catalog::Catalog,
        target: &Reference,
        log: Distribution,
    ) -> Result<Arc<Self>> {
        let roots = catalog.ready(target, log).await;
        log.log("selected", "status", "ready_count", roots.len() as u64);
        let github = catalog.github(&target.project);
        let make = |files| {
            Arc::new(Self {
                target: target.clone(),
                roots: roots.clone(),
                github,
                files,
            })
        };
        let path = dir.join(format!("distribution-{}.json", target.project));
        let cached = path.clone();
        let reference = target.clone();
        let cached = tokio::task::spawn_blocking(move || {
            files(&cache::read(&cached, MANIFEST_LIMIT)?, &reference)
        })
        .await;
        if let Ok(Ok(list)) = cached {
            log.log("verified", "manifest", "cache", target.revision);
            return Ok(make(list));
        }
        let mirrors = roots
            .iter()
            .map(|mirror| url(&mirror.root, &format!("{}/manifest.json", target.dir())));
        let centers = catalog
            .roots()
            .into_iter()
            .map(|root| url(&root, &format!("api/v1/{}", target.path)));
        let mut last = "无可用分发清单".to_owned();
        for source in mirrors.chain(centers) {
            let result = async {
                let raw = http::bytes(&source?, MANIFEST_LIMIT, 60, |_| {}).await?;
                let (path, reference) = (path.clone(), target.clone());
                tokio::task::spawn_blocking(move || {
                    let list = files(&raw, &reference)?;
                    // 大清单写入失败不影响本次已验证的内容。
                    if cache::replace(&path, &raw).is_err() {
                        log.log("skip", "manifest", "cache_write", 0);
                    }
                    Ok::<_, String>(list)
                })
                .await
                .map_err(|_| "分发清单读取中断")?
            }
            .await;
            match result {
                Ok(list) => {
                    log.log("verified", "manifest", "download", target.revision);
                    return Ok(make(list));
                }
                Err(e) => {
                    log.log("retry", "manifest", Distribution::reason(&e), 0);
                    last = e;
                }
            }
        }
        Err(last)
    }

    fn sources(&self, name: &str, file: &File, tag: &str) -> Result<Vec<String>> {
        let mut sources = self
            .roots
            .iter()
            .map(|mirror| url(&mirror.root, &format!("{}/{name}", self.target.dir())))
            .collect::<Result<Vec<_>>>()?;
        if self.github && file.archive.is_none() {
            let repo = match self.target.project.as_str() {
                "data" => "planet-data",
                "toolbox" => "planet-toolbox",
                _ => return Err("分发项目无效".into()),
            };
            let expected =
                format!("https://github.com/jesongit/{repo}/releases/download/{tag}/{name}");
            if file.sources.contains(&expected) {
                sources.push(expected);
            }
        }
        if sources.is_empty() {
            return Err("没有就绪的分发节点，请稍后重试".into());
        }
        Ok(sources)
    }

    pub(crate) fn checked_sources(
        &self,
        name: &str,
        tag: &str,
        size: u64,
        hash: &str,
    ) -> Result<Vec<String>> {
        let file = self.files.get(name).ok_or("分发清单缺少目标文件")?;
        if file.archive.is_some() || size != file.size || hash != file.sha256 {
            return Err("分发文件与项目签名摘要不匹配".into());
        }
        self.sources(name, file, tag)
    }

    // The checked list has one URL per ready endpoint, followed only by
    // the original asset if both the catalog and the manifest allow it.
    #[cfg_attr(feature = "update-test", allow(dead_code))] // Drill builds read a local executable.
    pub(crate) fn checked_nodes(
        &self,
        name: &str,
        size: u64,
        hash: &str,
    ) -> Result<Vec<DownloadNode>> {
        let sources = self.checked_sources(name, self.version(), size, hash)?;
        let mut nodes: Vec<DownloadNode> = Vec::new();
        for (i, source) in sources.into_iter().enumerate() {
            let (key, github) = match self.roots.get(i) {
                Some(m) => (format!("mirror:{}", m.id), false),
                None => ("github".to_owned(), true),
            };
            // A new check may reorder the nodes. Bind the choice to the
            // signed file and node identity, never to a position or IPC URL.
            let id = sha(format!("{hash}:{key}").as_bytes());
            if let Some(node) = nodes.iter_mut().find(|n| n.id == id) {
                node.urls.push(source);
            } else {
                nodes.push(DownloadNode {
                    id,
                    github,
                    urls: vec![source],
                });
            }
        }
        Ok(nodes)
    }

    pub(crate) async fn metadata(
        &self,
        name: &str,
        limit: u64,
        log: Distribution,
    ) -> Result<Vec<u8>> {
        let file = self.files.get(name).ok_or("分发清单缺少项目签名文件")?;
        if file.size == 0 || file.size > limit {
            return Err("分发文件大小无效".into());
        }
        let urls = self.checked_sources(name, self.version(), file.size, &file.sha256)?;
        download(urls, file.size, &file.sha256, log, || |_| {}).await
    }

    pub(crate) async fn image(
        &self,
        member: &str,
        digest: &str,
        limit: u64,
        log: Distribution,
    ) -> Result<Vec<u8>> {
        let name = format!("images-hd/{member}");
        let file = self.files.get(&name).ok_or("分发清单缺少高清图片")?;
        if file.size > limit || file.sha256 != digest {
            return Err("图片摘要与资料不符".into());
        }
        if let Some(a) = &file.archive {
            let pack = format!(
                "images-hd-{}.zip",
                member.split('/').next().unwrap_or_default()
            );
            if a.member != member
                || !self.files.get(&pack).is_some_and(|f| {
                    f.size == a.size && f.sha256 == a.sha256 && f.archive.is_none()
                })
            {
                return Err("图片分片摘要不匹配".into());
            }
        }
        let urls = self.sources(&name, file, self.version())?;
        download(urls, file.size, digest, log, || |_| {}).await
    }
}

pub(crate) async fn download<P: FnMut(u64)>(
    urls: Vec<String>,
    size: u64,
    hash: &str,
    log: Distribution,
    progress: impl Fn() -> P,
) -> Result<Vec<u8>> {
    let seconds = if size <= 512 * 1024 { 15 } else { 100 };
    download_with(urls, size, hash, log, |url| {
        let progress = progress();
        async move { http::bytes(&url, size, seconds, progress).await }
    })
    .await
}

async fn download_with<F: std::future::Future<Output = Result<Vec<u8>>>>(
    urls: Vec<String>,
    size: u64,
    hash: &str,
    log: Distribution,
    mut fetch: impl FnMut(String) -> F,
) -> Result<Vec<u8>> {
    let mut last = "无可用分发来源".to_owned();
    for (index, url) in urls.into_iter().enumerate() {
        match fetch(url.clone()).await {
            Ok(bytes) if bytes.len() as u64 == size && sha(&bytes) == hash => {
                log.log(
                    "verified",
                    "file",
                    if url.starts_with("https://github.com/") {
                        "github"
                    } else {
                        "mirror"
                    },
                    size,
                );
                return Ok(bytes);
            }
            Ok(_) => last = "分发文件大小或摘要校验失败".into(),
            Err(e) => last = e,
        }
        log.log("retry", "file", Distribution::reason(&last), index as u64);
    }
    Err(last)
}
