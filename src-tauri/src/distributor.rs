//! Distributor 只负责定位和验证传输内容，不能替代程序和资料各自的签名。
mod catalog;
pub(crate) mod http;
mod snapshot;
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

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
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
fn hex_lower(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn valid_digest(value: &str) -> bool {
    value.len() == 64 && hex_lower(value)
}
impl Reference {
    fn valid(&self) -> bool {
        self.revision > 0
            && self.revision < (1 << 53)
            && !self.version.is_empty()
            && self.version.len() <= 256
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            && !self.version.starts_with('.')
            && valid_digest(&self.sha256)
            && valid_path(&self.path)
            && self.path == format!("projects/{}/releases/{}.json", self.project, self.revision)
    }
}

#[derive(Clone)]
struct File {
    group: &'static str,
    size: u64,
    sha256: String,
    sources: Vec<String>,
    archive: Option<Archive>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    member: String,
    size: u64,
    sha256: String,
}
impl File {
    fn check(&self, size: u64, digest: &str) -> Result<()> {
        if self.archive.is_some() || size != self.size || digest != self.sha256 {
            return Err("分发文件与项目签名摘要不匹配".into());
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Mirror {
    root: String,
    id: String,
    groups: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct DownloadNode {
    pub id: String,
    pub github: bool,
    #[serde(skip)]
    pub urls: Vec<String>,
}

pub(crate) const HISTORY_MISSING: &str =
    "data_schema_incompatible:没有兼容的资料版本，请更新工具箱";

pub(crate) struct Plan {
    target: Reference,
    roots: Vec<Mirror>,
    store: snapshot::Store,
    release: snapshot::Release,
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
        let catalog = catalog::refresh(dir, log).await?;
        let store = snapshot::Store {
            dir: dir.into(),
            roots: catalog.roots(),
        };
        let target = store.historical(&catalog, version, log).await?;
        Self::load(dir, &catalog, &target, log).await
    }

    async fn load(
        dir: &Path,
        catalog: &catalog::Catalog,
        target: &Reference,
        log: Distribution,
    ) -> Result<Arc<Self>> {
        let roots = catalog.ready(target, log).await;
        log.log("selected", "status", "ready_count", roots.len() as u64);
        let store = snapshot::Store {
            dir: dir.into(),
            roots: catalog.roots(),
        };
        let release = store.release(target, log).await?;
        // 固定少量启动文件，其余索引在首次取对应资源时加载。
        let required: &[(&str, &str)] = match target.project.as_str() {
            "toolbox" => &[("metadata", "update.json"), ("installer", "toolbox.exe")],
            "data" => &[
                ("metadata", "planet-data.json"),
                ("metadata", "index-packages.json"),
                ("metadata", "history.json"),
            ],
            _ => return Err("分发项目无效".into()),
        };
        let mut files = HashMap::new();
        for &(group, path) in required {
            let file = release.file(&store, group, path, log).await?;
            if file.archive.is_some() || file.size == 0 {
                return Err("原始附件来源或大小无效".into());
            }
            files.insert(path.to_owned(), file);
        }
        Ok(Arc::new(Self {
            target: target.clone(),
            roots,
            store,
            release,
            files,
        }))
    }

    pub(crate) fn matches_file(&self, name: &str, bytes: &[u8]) -> bool {
        self.files
            .get(name)
            .is_some_and(|f| f.check(bytes.len() as u64, &sha(bytes)).is_ok())
    }

    fn mirrors<'a>(&'a self, group: &'static str) -> impl Iterator<Item = &'a Mirror> {
        self.roots
            .iter()
            .filter(move |m| m.groups.iter().any(|g| g == group))
    }

    fn sources(&self, name: &str, file: &File, tag: &str) -> Result<Vec<String>> {
        let h = &file.sha256;
        let path = format!("v2/objects/{}/sha256/{}/{h}", self.target.project, &h[..2]);
        let mut sources = self
            .mirrors(file.group)
            .map(|mirror| url(&mirror.root, &path))
            .collect::<Result<Vec<_>>>()?;
        // 源附件地址必须同时匹配 v2 签名来源索引与应用固定仓库。
        if file.archive.is_none()
            && !name.contains('/')
            && valid_path(name)
            && !tag.starts_with('.')
            && !tag.is_empty()
            && tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        {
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

    fn checked_sources(&self, name: &str, tag: &str, size: u64, hash: &str) -> Result<Vec<String>> {
        let file = self.files.get(name).ok_or("分发清单缺少目标文件")?;
        file.check(size, hash)?;
        self.sources(name, file, tag)
    }

    async fn data_asset(&self, name: &str, log: Distribution) -> Result<File> {
        if self.target.project != "data" {
            return Err("资料项目无效".into());
        }
        if let Some(file) = self.files.get(name) {
            return Ok(file.clone());
        }
        if !valid_path(name) || name.contains('/') || !name.ends_with(".zip") {
            return Err("分发清单缺少目标文件".into());
        }
        self.release.file(&self.store, "offline", name, log).await
    }

    pub(crate) async fn verify_data_asset(
        &self,
        name: &str,
        size: u64,
        hash: &str,
        log: Distribution,
    ) -> Result<()> {
        self.data_asset(name, log).await?.check(size, hash)
    }

    pub(crate) async fn checked_sources_async(
        &self,
        name: &str,
        tag: &str,
        size: u64,
        hash: &str,
        log: Distribution,
    ) -> Result<Vec<String>> {
        let file = self.data_asset(name, log).await?;
        file.check(size, hash)?;
        self.sources(name, &file, tag)
    }

    #[cfg_attr(feature = "update-test", allow(dead_code))]
    pub(crate) fn checked_nodes(
        &self,
        name: &str,
        size: u64,
        hash: &str,
    ) -> Result<Vec<DownloadNode>> {
        let sources = self.checked_sources(name, self.version(), size, hash)?;
        let mut mirrors = self.mirrors(self.files[name].group);
        let mut nodes: Vec<DownloadNode> = Vec::new();
        for source in sources {
            let (key, github) = match mirrors.next() {
                Some(m) => (format!("mirror:{}", m.id), false),
                None => ("github".to_owned(), true),
            };
            // 选择绑定签名文件和节点身份，不信任 IPC 的地址或序号。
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
        if self.target.project != "data" || !valid_path(member) || !valid_digest(digest) {
            return Err("高清图片路径或摘要无效".into());
        }
        let name = format!("images-hd/{member}");
        let file = self
            .release
            .file(&self.store, "online-hd", &name, log)
            .await?;
        if file.size == 0 || file.size > limit || file.sha256 != digest {
            return Err("图片摘要与资料不符".into());
        }
        let pack = format!(
            "images-hd-{}.zip",
            member.split('/').next().unwrap_or_default()
        );
        let archive = file
            .archive
            .as_ref()
            .filter(|a| a.member == member)
            .ok_or("图片分片成员不匹配")?;
        let zip = self
            .release
            .file(&self.store, "offline", &pack, log)
            .await?;
        zip.check(archive.size, &archive.sha256)
            .map_err(|_| "图片分片摘要不匹配")?;
        let urls = self.sources(&name, &file, self.version())?;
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
