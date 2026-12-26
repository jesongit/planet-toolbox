//! Only original IDs registered from the signed snapshot can reach this WebView protocol.
mod cache;
mod prune;
#[cfg(test)]
mod tests;

use crate::{diagnostics::Distribution, planet_data};
use cache::{Cache, Image};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
    time::{Duration, Instant},
};
use tauri::{
    async_runtime::{spawn, spawn_blocking},
    http::{Method, Request, Response},
};
use tokio::sync::{Mutex, Semaphore};

static CURRENT: RwLock<Option<Arc<Snapshot>>> = RwLock::new(None);
static SINGLES: Semaphore = Semaphore::const_new(5);
static PACKS: Semaphore = Semaphore::const_new(2);
static READS: Semaphore = Semaphore::const_new(12);

#[derive(Deserialize)]
struct Pack {
    tag: String,
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Default)]
struct Group {
    images: Vec<Arc<Image>>,
    // Coalesce foreground fallback and background downloads, including when offline.
    last_attempt: Mutex<Option<Instant>>,
}

// 首次安装用整包避免数千个请求。已有多数图片时，优先按内容摘要补缺。
fn prefer_pack(missing: usize, total: usize) -> bool {
    missing > 8 && missing >= total.div_ceil(2)
}

struct Snapshot {
    sequence: u64,
    cache: Arc<Cache>,
    plan: planet_data::ImagePlan,
    mirror_failure: RwLock<Option<Instant>>,
    images: HashMap<String, Arc<Image>>,
    groups: HashMap<char, Group>,
    retrying: AtomicBool,
    filling: AtomicBool,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn hd_hash<'a>(id: &str, spec: &'a Value) -> Option<&'a str> {
    if !digest(id) {
        return None;
    }
    let group = id.chars().next()?;
    let path = spec.get("hd")?.as_str()?;
    let hash = path
        .strip_prefix(group)?
        .strip_prefix('/')?
        .strip_suffix(".webp")?;
    digest(hash).then_some(hash)
}

fn resolve(id: &str, index: &Value) -> Option<Image> {
    let hash = hd_hash(id, index.get("files")?.get(id)?)?;
    Some(Image::new(id.chars().next()?, hash))
}

impl Snapshot {
    fn load(sequence: u64, ids: Vec<String>) -> Result<Arc<Self>, String> {
        let index = planet_data::image_index(sequence)?;
        let mut images = HashMap::new();
        let mut groups = HashMap::<char, Group>::new();
        let mut unique = HashMap::new();
        for id in ids {
            let image = resolve(&id, &index).ok_or("未找到已验证的高清图片索引")?;
            let entry = unique.entry(image.hash.clone()).or_insert_with(|| {
                let image = Arc::new(image);
                groups
                    .entry(image.group)
                    .or_default()
                    .images
                    .push(image.clone());
                image
            });
            images.insert(id, entry.clone());
        }
        let cache = Arc::new(Cache::open(&planet_data::root()?).map_err(|_| "无法打开图片缓存")?);
        Ok(Arc::new(Self {
            sequence,
            cache,
            images,
            groups,
            plan: Default::default(),
            mirror_failure: RwLock::new(None),
            retrying: AtomicBool::new(false),
            filling: AtomicBool::new(false),
        }))
    }

    async fn cached(&self, image: &Arc<Image>) -> Option<Vec<u8>> {
        let _permit = READS.acquire().await.ok()?;
        let (cache, image) = (self.cache.clone(), image.clone());
        spawn_blocking(move || cache.read(&image))
            .await
            .ok()
            .flatten()
    }

    async fn single(&self, image: &Arc<Image>) -> Option<Vec<u8>> {
        let mut failed = image.failure.lock().await;
        let _permit = SINGLES.acquire().await.ok()?;
        if let Some(data) = self.cached(image).await {
            return Some(data);
        }
        if self
            .mirror_failure
            .read()
            .ok()?
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return None;
        }
        if failed.is_some_and(|t| t.elapsed() < Duration::from_secs(15)) {
            return None;
        }
        *failed = Some(Instant::now());
        let log = Distribution::new("image");
        let result = async {
            self.plan
                .get(self.sequence, log)
                .await?
                .image(&image.path(), &image.hash, cache::MAX as u64, log)
                .await
        }
        .await;
        log.finish(&result, "image_download");
        let data = match result {
            Ok(bytes) => bytes,
            Err(error) => {
                // 某张旧图不在最新清单，不应连带阻止其他可复用图片的请求。
                if matches!(
                    Distribution::reason(&error),
                    "network" | "timeout" | "rate_limit"
                ) {
                    *self.mirror_failure.write().ok()? = Some(Instant::now());
                }
                return None;
            }
        };
        if !image.valid(&data) {
            return None;
        }
        *failed = None;
        let (cache, image) = (self.cache.clone(), image.clone());
        spawn_blocking(move || {
            // A full disk need not prevent displaying the verified image.
            let _ = cache.store(&image, &data);
            data
        })
        .await
        .ok()
    }

    async fn pack(&self, key: char) -> Option<()> {
        let group = self.groups.get(&key)?;
        let mut last = group.last_attempt.lock().await;
        if group.images.iter().all(|image| image.ready()) {
            return Some(());
        }
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return None;
        }
        let _permit = PACKS.acquire().await.ok()?;
        *last = Some(Instant::now());
        let name = format!("images-hd-{key}.zip");
        let seq = self.sequence;
        let index = spawn_blocking(move || planet_data::packages(seq))
            .await
            .ok()?
            .ok()?;
        let pack: Pack = serde_json::from_value(index["files"][&name].clone()).ok()?;
        if pack.name != name {
            return None;
        }
        let log = Distribution::new("image_pack");
        let data = async {
            let plan = self.plan.get(seq, log).await?;
            planet_data::image_pack(&plan, &pack.tag, &name, pack.size, &pack.sha256, log).await
        }
        .await;
        log.finish(&data, "pack_download");
        *last = Some(Instant::now());
        let data = data.ok()?;
        let (cache, images) = (self.cache.clone(), group.images.clone());
        spawn_blocking(move || cache.unpack(data, &images))
            .await
            .ok()?
    }

    fn current(self: &Arc<Self>) -> bool {
        CURRENT
            .read()
            .is_ok_and(|s| s.as_ref().is_some_and(|v| Arc::ptr_eq(v, self)))
    }

    async fn fill_group(self: &Arc<Self>, key: char, group: &Group) -> bool {
        let missing = group.images.iter().filter(|i| !i.ready()).count();
        let pack_first = prefer_pack(missing, group.images.len());
        if missing == 0 || (pack_first && self.pack(key).await.is_some()) {
            return true;
        }
        for image in group.images.iter().filter(|i| !i.ready()) {
            if !self.current() {
                return false;
            }
            if self.single(image).await.is_none() {
                return !pack_first && self.pack(key).await.is_some();
            }
            if !image.ready() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        true
    }

    fn start(self: &Arc<Self>) {
        if self.filling.swap(true, Ordering::AcqRel) {
            return;
        }
        let snapshot = self.clone();
        spawn(async move {
            // Account for every reusable file before a slow network can delay progress.
            let scan = snapshot.clone();
            let _ = spawn_blocking(move || {
                for group in scan.groups.values() {
                    if !scan.current() {
                        return;
                    }
                    for image in &group.images {
                        let _ = scan.cache.read(image);
                    }
                }
            })
            .await;
            loop {
                snapshot.retrying.store(false, Ordering::Relaxed);
                for (&key, group) in &snapshot.groups {
                    if !snapshot.current() {
                        return;
                    }
                    if !snapshot.fill_group(key, group).await {
                        snapshot.retrying.store(true, Ordering::Relaxed);
                    }
                }
                if !snapshot.retrying.load(Ordering::Relaxed) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(120)).await;
            }
            snapshot.filling.store(false, Ordering::Release);
            prune::schedule(&snapshot).await;
        });
    }

    async fn serve(self: &Arc<Self>, id: &str) -> Option<Vec<u8>> {
        let image = self.images.get(id)?;
        if let Some(data) = self.cached(image).await {
            return Some(data);
        }
        if let Some(data) = self.single(image).await {
            return Some(data);
        }
        if !image.ready() {
            self.pack(image.group).await;
        }
        let result = self.cached(image).await;
        if result.is_none() {
            self.start();
        }
        result
    }
}

#[tauri::command]
pub async fn planet_images(sequence: u64, ids: Vec<String>) -> Result<(), String> {
    if CURRENT.read().is_ok_and(|s| {
        s.as_ref().is_some_and(|v| {
            v.sequence == sequence && ids.iter().all(|id| v.images.contains_key(id))
        })
    }) {
        return Ok(());
    }
    let snapshot = spawn_blocking(move || Snapshot::load(sequence, ids))
        .await
        .map_err(|_| "无法加载图片索引")??;
    *CURRENT.write().map_err(|_| "无法注册图片索引")? = Some(snapshot.clone());
    snapshot.start();
    Ok(())
}

#[derive(Default, serde::Serialize)]
pub struct ImageStatus {
    ready: usize,
    total: usize,
    retrying: bool,
}

#[tauri::command]
pub fn planet_image_status() -> ImageStatus {
    let Some(snapshot) = CURRENT.read().ok().and_then(|s| s.clone()) else {
        return ImageStatus::default();
    };
    let mut status = ImageStatus::default();
    for group in snapshot.groups.values() {
        status.total += group.images.len();
        status.ready += group.images.iter().filter(|i| i.ready()).count();
    }
    status.retrying = status.ready < status.total && snapshot.retrying.load(Ordering::Relaxed);
    status
}

fn request_id(request: &Request<Vec<u8>>) -> Option<&str> {
    let id = request.uri().path().strip_prefix('/')?;
    (request.method() == Method::GET && request.uri().query().is_none() && digest(id)).then_some(id)
}

pub fn register(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder.register_asynchronous_uri_scheme_protocol("planetimg", |_, request, responder| {
        let snapshot = CURRENT.read().ok().and_then(|s| s.clone());
        spawn(async move {
            let data = match (snapshot, request_id(&request)) {
                (Some(snapshot), Some(id)) => snapshot.serve(id).await,
                _ => None,
            };
            let response = Response::builder()
                .status(if data.is_some() { 200 } else { 404 })
                .header("Content-Type", "image/webp")
                .header("X-Content-Type-Options", "nosniff")
                .header("Cache-Control", "no-store")
                .body(data.unwrap_or_default())
                .expect("static image headers");
            responder.respond(response);
        });
    })
}
