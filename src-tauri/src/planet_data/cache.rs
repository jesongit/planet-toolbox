use super::*;
use std::{
    fs,
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) fn pin_root(dir: &Path) -> Result<fs::File> {
    fs::create_dir_all(dir).map_err(|_| "无法创建游戏资料目录")?;
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .map_err(|_| "无法锁定资料目录")?;
    let meta = handle.metadata().map_err(|_| "无法检查资料目录")?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("资料目录无效或为重解析点".into());
    }
    Ok(handle)
}

pub(crate) fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| "资料缓存不可读")?;
    let meta = file.metadata().map_err(|_| "资料文件属性不可读")?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.len() > max
    {
        return Err("资料缓存文件无效".into());
    }
    let mut buf = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "无法读取资料缓存")?;
    if buf.len() as u64 > max {
        return Err("资料缓存过大".into());
    }
    Ok(buf)
}

pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("资料缓存路径无效")?)
        .map_err(|_| "无法创建资料暂存文件")?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "无法写入游戏资料，请检查磁盘空间")?;
    file.persist(path).map_err(|_| "无法切换资料文件")?;
    Ok(())
}

// 最高已接受版本与上版一起原子切换。离线降级读取不修改此记录。
#[derive(Default, Serialize, Deserialize)]
pub(super) struct State {
    current: Option<Stamp>,
    previous: Option<Stamp>,
}
impl State {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("active.json");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err("无法检查资料版本记录".into()),
            Ok(_) => (),
        }
        let state: Self =
            serde_json::from_slice(&read(&path, 4096)?).map_err(|_| "资料版本记录损坏")?;
        let current = state.current.as_ref().ok_or("资料版本记录不完整")?;
        if current.sequence == 0
            || !valid_digest(&current.digest)
            || state
                .previous
                .as_ref()
                .is_some_and(|p| p.sequence >= current.sequence || !valid_digest(&p.digest))
        {
            return Err("资料版本记录异常".into());
        }
        Ok(state)
    }
    pub(super) fn allow(&self, stamp: &Stamp) -> Result<()> {
        if let Some(active) = &self.current {
            if stamp.sequence < active.sequence {
                return Err("已拒绝旧版游戏资料".into());
            }
            if stamp.sequence == active.sequence && stamp.digest != active.digest {
                return Err("同版本资料签名内容不同".into());
            }
        }
        Ok(())
    }
}

impl Stamp {
    pub(super) fn path(&self, dir: &Path, suffix: &str) -> PathBuf {
        dir.join(format!("data-{}-{}.{suffix}", self.sequence, self.digest))
    }
    fn stored(&self, dir: &Path, key: &str) -> Result<(Release, Value, Vec<u8>)> {
        let (actual, release) = verify(&read(&self.path(dir, "json"), ENVELOPE_LIMIT)?, key)?;
        if &actual != self {
            return Err("本机资料签名与版本记录不匹配".into());
        }
        let (packages, asset) =
            data_asset(&release, &read(&self.path(dir, "index"), INDEX_LIMIT)?)?;
        let bytes = read(&self.path(dir, "zip"), asset.size)?;
        check(&bytes, asset.size, &asset.sha256)?;
        Ok((release, packages, bytes))
    }
    fn checked_images(&self, dir: &Path, key: &str) -> Option<Value> {
        let (release, _, bytes) = self.stored(dir, key).ok()?;
        archive::decode(&bytes, &release)
            .ok()?
            .files
            .remove("assets/images.json")
            .filter(|index| {
                index["files"]
                    .as_object()
                    .is_some_and(|files| !files.is_empty())
            })
    }
    async fn asset(
        &self,
        dir: &Path,
        state: &State,
        suffix: &str,
        asset: &Asset,
        report: Reporter<'_>,
        plan: Option<&Plan>,
        log: Distribution,
    ) -> Result<Vec<u8>> {
        let path = self.path(dir, suffix);
        // 发布序号与内容可以独立变化。按新签名摘要复用当前或上一版的完整附件，
        // 仍按候选版本单独原子落盘，避免激活失败或清理旧版本时损坏回滚副本。
        for stamp in std::iter::once(self).chain(
            state
                .current
                .iter()
                .chain(&state.previous)
                .filter(|s| *s != self),
        ) {
            let Ok(bytes) = read(&stamp.path(dir, suffix), asset.size) else {
                continue;
            };
            if check(&bytes, asset.size, &asset.sha256).is_err() {
                continue;
            }
            asset.check_distribution(plan, log).await?;
            if stamp != self {
                replace(&path, &bytes)?;
            }
            log.log("verified", "data_cache", "reused_bytes", asset.size);
            phase(report, "verifying", asset.size);
            return Ok(bytes);
        }
        let bytes = fetch_asset(plan.ok_or("缺少已验签的分发清单")?, asset, report, log).await?;
        replace(&path, &bytes)?;
        Ok(bytes)
    }
}

impl Session {
    pub(super) fn with_image_indexes(
        &self,
        dir: &Path,
        key: &str,
        sequence: u64,
        callback: impl FnOnce(&Value, &Value),
    ) {
        let Ok(_gate) = self.gate.try_lock() else {
            return;
        };
        let Ok(State {
            current: Some(current),
            previous: Some(previous),
        }) = State::load(dir)
        else {
            return;
        };
        if current.sequence != sequence {
            return;
        }
        {
            let Ok(offered) = self.offered.lock() else {
                return;
            };
            if !offered.get(&sequence).is_some_and(|s| s.stamp == current)
                || offered
                    .values()
                    .any(|s| s.stamp != current && s.stamp != previous)
            {
                return;
            }
        }
        let Some(current_images) = current.checked_images(dir, key) else {
            return;
        };
        let Some(previous_images) = previous.checked_images(dir, key) else {
            return;
        };
        callback(&current_images, &previous_images);
    }

    pub(super) fn offer(
        &self,
        stamp: Stamp,
        packages: Value,
        snapshot: Snapshot,
    ) -> Result<Snapshot> {
        let images = snapshot
            .files
            .get("assets/images.json")
            .filter(|index| index["files"].is_object())
            .ok_or("缺少图片索引")?
            .clone();
        let mut offered = self.offered.lock().map_err(|_| "无法保存已验证版本")?;
        if offered
            .get(&stamp.sequence)
            .is_some_and(|s| s.stamp != stamp)
        {
            return Err("候选资料版本冲突".into());
        }
        offered.insert(
            stamp.sequence,
            Offered {
                stamp,
                images,
                packages,
            },
        );
        Ok(snapshot)
    }
    pub(super) fn offline(&self, dir: &Path, key: &str) -> Result<Option<Snapshot>> {
        let state = State::load(dir)?;
        for stamp in [state.current, state.previous].into_iter().flatten() {
            let Ok((release, packages, bytes)) = stamp.stored(dir, key) else {
                continue;
            };
            let Ok(data) = archive::decode(&bytes, &release) else {
                continue;
            };
            return self.offer(stamp, packages, data).map(Some);
        }
        Ok(None)
    }
    pub(super) async fn plan(
        &self,
        dir: &Path,
        refresh: bool,
        log: Distribution,
    ) -> Result<Arc<Plan>> {
        let mut slot = self.distribution.lock().await;
        if let Some((at, result)) = &*slot {
            let ttl = if refresh {
                10
            } else if result.is_ok() {
                300
            } else {
                30
            };
            if (!refresh || result.is_ok()) && at.elapsed() < Duration::from_secs(ttl) {
                return result.clone();
            }
        }
        let result = Plan::latest(dir, "data", log).await;
        *slot = Some((Instant::now(), result.clone()));
        result
    }

    pub(super) async fn refresh(
        &self,
        dir: &Path,
        key: &str,
        report: Reporter<'_>,
        known_sequence: Option<u64>,
    ) -> Result<Snapshot> {
        let log = Distribution::new("data_refresh");
        let result = async {
            phase(report, "checking", 0);
            let state = State::load(dir)?;
            let plan = self.plan(dir, true, log).await?;
            let cached = state
                .current
                .as_ref()
                .filter(|s| Some(s.sequence) == tag_number(plan.version()))
                .and_then(|s| read(&s.path(dir, "json"), ENVELOPE_LIMIT).ok())
                .filter(|bytes| plan.matches_file("planet-data.json", bytes));
            let raw = if let Some(raw) = cached {
                log.log("verified", "data_header", "reused_bytes", raw.len() as u64);
                raw
            } else {
                plan.metadata("planet-data.json", ENVELOPE_LIMIT, log)
                    .await?
            };
            let header: Header =
                serde_json::from_slice(&authenticate(&raw, key)?).map_err(|_| "资料版本头无效")?;
            if tag_number(plan.version()) != Some(header.sequence) {
                return Err("资料版本与分发清单不匹配".into());
            }
            log.log("verified", "data_signature", "sequence", header.sequence);
            let (plan, raw) = if state.current.is_none() {
                initial_version(dir, plan, raw, header, key, log).await?
            } else {
                (plan, raw)
            };
            self.stage_from(dir, &raw, key, report, known_sequence, Some(&plan), log)
                .await
        }
        .await;
        log.finish(&result, "stage");
        result
    }

    #[cfg(test)]
    pub(super) async fn stage(
        &self,
        dir: &Path,
        raw: &[u8],
        key: &str,
        report: Reporter<'_>,
        known_sequence: Option<u64>,
    ) -> Result<Snapshot> {
        let slot = self.distribution.lock().await;
        let plan = slot
            .as_ref()
            .and_then(|(_, r)| r.as_ref().ok())
            .map(Arc::as_ref);
        self.stage_from(
            dir,
            raw,
            key,
            report,
            known_sequence,
            plan,
            Distribution::new("test"),
        )
        .await
    }
    async fn stage_from(
        &self,
        dir: &Path,
        raw: &[u8],
        key: &str,
        report: Reporter<'_>,
        known_sequence: Option<u64>,
        plan: Option<&Plan>,
        log: Distribution,
    ) -> Result<Snapshot> {
        let (stamp, release) = verify(raw, key)?;
        let state = State::load(dir)?;
        state.allow(&stamp)?;
        if plan.is_some_and(|p| tag_number(p.version()) != Some(stamp.sequence)) {
            return Err("资料版本与分发清单不匹配".into());
        }
        // 只省略前端明确已持有的完整快照，损坏或缺失的缓存仍走逐件修复。
        if known_sequence == Some(stamp.sequence)
            && state.current.as_ref() == Some(&stamp)
            && self
                .offered
                .lock()
                .map_err(|_| "无法读取已验证版本")?
                .get(&stamp.sequence)
                .is_some_and(|s| s.stamp == stamp)
        {
            if let Ok((_, packages, _)) = stamp.stored(dir, key) {
                release.packages.check_distribution(plan, log).await?;
                data_zip(&release, &packages)?
                    .check_distribution(plan, log)
                    .await?;
                return Ok(Snapshot {
                    sequence: stamp.sequence,
                    schema_version: release.schema_version,
                    files: BTreeMap::new(),
                });
            }
        }
        phase(report, "indexing", 0);
        let index = stamp
            .asset(dir, &state, "index", &release.packages, None, plan, log)
            .await?;
        let (packages, asset) = data_asset(&release, &index)?;
        log.log("verified", "data_index", "zip_bytes", asset.size);
        let bytes = stamp
            .asset(dir, &state, "zip", &asset, report, plan, log)
            .await?;
        let data = tauri::async_runtime::spawn_blocking(move || archive::decode(&bytes, &release))
            .await
            .map_err(|_| "无法解析资料压缩包")??;
        let path = stamp.path(dir, "json");
        if read(&path, ENVELOPE_LIMIT).as_deref() != Ok(raw) {
            replace(&path, raw)?;
        }
        self.offer(stamp, packages, data)
    }
    pub(super) fn accept(&self, dir: &Path, sequence: u64, key: &str) -> Result<()> {
        let stamp = self
            .offered
            .lock()
            .map_err(|_| "读取候选版本失败")?
            .get(&sequence)
            .ok_or("资料版本未经验证")?
            .stamp
            .clone();
        let mut state = State::load(dir)?;
        // 激活前重新检查磁盘内容，防止候选在前端转换过程中损坏。
        stamp.stored(dir, key)?;
        if state.current.as_ref() == Some(&stamp) {
            return Ok(());
        }
        if state.previous.as_ref() == Some(&stamp)
            && state
                .current
                .as_ref()
                .is_some_and(|s| s.stored(dir, key).is_err())
        {
            return Ok(());
        }
        state.allow(&stamp)?;
        let mut expired = None;
        if let Some(active) = state.current.replace(stamp) {
            if active.stored(dir, key).is_ok() {
                expired = state.previous.replace(active);
            } else {
                expired = Some(active);
            }
        }
        replace(
            &dir.join("active.json"),
            &serde_json::to_vec(&state).map_err(|_| "写入资料状态失败")?,
        )?;
        if let Some(old) = expired {
            for suffix in ["zip", "index", "json"] {
                let _ = fs::remove_file(old.path(dir, suffix));
            }
        }
        Ok(())
    }
}
