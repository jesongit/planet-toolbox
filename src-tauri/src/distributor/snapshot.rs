//! v2 的目录锁定发布快照，快照再锁定文件索引与来源索引。
//! 资源名称按路径散列选分片，来源按内容散列选分片。
use super::*;
use std::{collections::HashSet, path::PathBuf};
use tokio::sync::OnceCell;

pub(super) struct Store {
    pub dir: PathBuf,
    pub roots: Vec<String>,
}

impl Store {
    async fn verified<T>(
        &self,
        key: &str,
        path: &str,
        limit: u64,
        log: Distribution,
        parse: impl Fn(&[u8]) -> Result<T>,
    ) -> Result<T> {
        let local = self.dir.join(format!("distribution-v2-{key}.json"));
        if let Ok(data) = cache::read(&local, limit) {
            if let Ok(result) = parse(&data) {
                log.log("verified", "manifest", "cache", data.len() as u64);
                return Ok(result);
            }
        }
        let mut last = "无可用分发清单".to_owned();
        for root in &self.roots {
            let address = url(root, &format!("api/v2/{path}"))?;
            match http::bytes(&address, limit, 12, |_| {}).await {
                Ok(bytes) => match parse(&bytes) {
                    Ok(result) => {
                        if cache::replace(&local, &bytes).is_err() {
                            log.log("skip", "manifest", "cache_write", 0);
                        }
                        log.log("verified", "manifest", "download", bytes.len() as u64);
                        return Ok(result);
                    }
                    Err(e) => last = e,
                },
                Err(e) => last = e,
            }
            log.log("retry", "manifest", Distribution::reason(&last), 0);
        }
        Err(last)
    }

    pub(super) async fn historical(
        &self,
        catalog: &catalog::Catalog,
        version: &str,
        log: Distribution,
    ) -> Result<Reference> {
        let latest = catalog.latest("data")?;
        if latest.version == version {
            return Ok(latest.clone());
        }
        let digest = catalog.history_hash("data")?;
        let history = self
            .verified(
                "data-history",
                "projects/data/history.json",
                MANIFEST_LIMIT,
                log,
                |raw| {
                    let h: History = signed(raw, digest)?;
                    h.validate(latest)?;
                    Ok(h)
                },
            )
            .await?;
        history
            .versions
            .into_iter()
            .rev()
            .find(|r| r.version == version)
            .ok_or_else(|| HISTORY_MISSING.into())
    }

    pub(super) async fn release(&self, target: &Reference, log: Distribution) -> Result<Release> {
        if !target.valid() {
            return Err("分发引用无效".into());
        }
        self.verified(
            &format!("{}-release", target.project),
            &target.path,
            MANIFEST_LIMIT,
            log,
            |raw| {
                let release: Release = signed(raw, &target.sha256)?;
                release.validate(target)?;
                Ok(release)
            },
        )
        .await
    }
}

fn signed<T: DeserializeOwned>(raw: &[u8], digest: &str) -> Result<T> {
    let envelope: Envelope = serde_json::from_slice(raw).map_err(|_| "分发信封无效")?;
    let (value, hash) = envelope.decode()?;
    if digest != hash {
        return Err("分发清单摘要与目录不匹配".into());
    }
    Ok(value)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    protocol: u64,
    kind: String,
    project: String,
    versions: Vec<Reference>,
}

impl History {
    fn validate(&self, latest: &Reference) -> Result<()> {
        if self.protocol != 2
            || self.kind != "history"
            || self.project != "data"
            || self.versions.last() != Some(latest)
            || self
                .versions
                .iter()
                .enumerate()
                .any(|(i, r)| r.revision != i as u64 + 1 || r.project != self.project || !r.valid())
        {
            return Err("历史资料清单与目录不匹配".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    protocol: u64,
    kind: String,
    project: String,
    version: String,
    revision: u64,
    groups: Vec<Group>,
    sources: Vec<Part<Source>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    id: String,
    indexes: Vec<Part<Entry>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = ""))]
struct Part<T> {
    prefix: String,
    sha256: String,
    size: u64,
    #[serde(skip)]
    loaded: OnceCell<Vec<T>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    sha256: String,
    sources: Vec<String>,
    archive: Option<Archive>,
}

trait Row {
    fn key(&self) -> &str;
    fn valid(&self, prefix: &str) -> bool;
}
impl Row for Entry {
    fn key(&self) -> &str {
        &self.path
    }
    fn valid(&self, prefix: &str) -> bool {
        valid_path(&self.path)
            && valid_digest(&self.sha256)
            && sha(self.path.as_bytes()).starts_with(prefix)
    }
}
impl Row for Source {
    fn key(&self) -> &str {
        &self.sha256
    }
    fn valid(&self, prefix: &str) -> bool {
        valid_digest(&self.sha256)
            && self.sha256.starts_with(prefix)
            && !self.sources.is_empty()
            && self
                .archive
                .as_ref()
                .is_none_or(|a| valid_path(&a.member) && valid_digest(&a.sha256) && a.size > 0)
    }
}

fn validate_parts<T>(parts: &[Part<T>], budget: &mut u64) -> Result<()> {
    let mut last: Option<&str> = None;
    if parts.is_empty() || parts.len() > 50_000 {
        return Err("分发索引数量无效".into());
    }
    for part in parts {
        let prefix = part.prefix.as_str();
        if part.size == 0
            || part.size > 512 * 1024
            || part.size > *budget
            || !valid_digest(&part.sha256)
            || prefix.len() > 64
            || !hex_lower(prefix)
            || last.is_some_and(|prev| prev >= prefix || prefix.starts_with(prev))
        {
            return Err("分发索引分片冲突或过大".into());
        }
        *budget -= part.size;
        last = Some(prefix);
    }
    Ok(())
}

impl<T: DeserializeOwned + Row> Part<T> {
    fn decode(&self, raw: &[u8]) -> Result<Vec<T>> {
        if self.size != raw.len() as u64 || sha(raw) != self.sha256 {
            return Err("分发索引大小或摘要错误".into());
        }
        let rows: Vec<T> = serde_json::from_slice(raw).map_err(|_| "分发索引格式无效")?;
        if rows.is_empty()
            || rows.len() > 1024
            || rows.iter().any(|row| !row.valid(&self.prefix))
            || rows.windows(2).any(|rows| rows[0].key() >= rows[1].key())
        {
            return Err("分发索引条目重复、越界或顺序无效".into());
        }
        Ok(rows)
    }

    async fn row(
        &self,
        store: &Store,
        project: &str,
        kind: &str,
        key: &str,
        log: Distribution,
    ) -> Result<&T> {
        // key 中的文件名不进入本地路径，缓存按固定项目、资源组和前缀复用。
        let rows = self
            .loaded
            .get_or_try_init(|| async {
                store
                    .verified(
                        &format!("{project}-{kind}-{}", self.prefix),
                        &format!("projects/{project}/index/{}.json", self.sha256),
                        self.size,
                        log,
                        |raw| self.decode(raw),
                    )
                    .await
            })
            .await?;
        rows.binary_search_by(|row| row.key().cmp(key))
            .map(|i| &rows[i])
            .map_err(|_| "分发索引缺少目标条目".into())
    }
}

impl Release {
    fn validate(&self, target: &Reference) -> Result<()> {
        if self.protocol != 2
            || self.kind != "release"
            || self.project != target.project
            || self.version != target.version
            || self.revision != target.revision
            || self.groups.is_empty()
            || self.groups.len() > 50_000
        {
            return Err("分发快照与目录不匹配".into());
        }
        let mut budget = MANIFEST_LIMIT;
        let mut ids = HashSet::new();
        for group in &self.groups {
            if group.id.is_empty() || group.id.len() > 256 || !ids.insert(&group.id) {
                return Err("分发资源组无效".into());
            }
            validate_parts(&group.indexes, &mut budget)?;
        }
        validate_parts(&self.sources, &mut budget)
    }

    pub(super) async fn file(
        &self,
        store: &Store,
        group: &'static str,
        path: &str,
        log: Distribution,
    ) -> Result<File> {
        let key = sha(path.as_bytes());
        let index = self
            .groups
            .iter()
            .find(|g| g.id == group)
            .and_then(|g| g.indexes.iter().find(|p| key.starts_with(&p.prefix)))
            .ok_or("分发快照缺少目标资源组或文件索引")?;
        let entry = index.row(store, &self.project, group, path, log).await?;
        let source = self
            .sources
            .iter()
            .find(|p| entry.sha256.starts_with(&p.prefix))
            .ok_or("分发快照缺少来源索引")?
            .row(store, &self.project, "sources", &entry.sha256, log)
            .await?;
        Ok(File {
            group,
            size: entry.size,
            sha256: entry.sha256.clone(),
            archive: source.archive.clone(),
            sources: source.sources.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn reference() -> Reference {
        Reference {
            project: "data".into(),
            version: "data-8".into(),
            revision: 1,
            path: "projects/data/releases/1.json".into(),
            sha256: sha(b"expected"),
        }
    }
    fn part(raw: &[u8], prefix: &str) -> Value {
        json!({"prefix":prefix,"sha256":sha(raw),"size":raw.len()})
    }

    #[test]
    fn signed_reference_pins_release_shape_and_index_boundaries() {
        let target = reference();
        let good = json!({
            "protocol":2,"kind":"release","project":"data","version":"data-8","revision":1,
            "groups":[{"id":"metadata","indexes":[part(b"x","")]}],"sources":[part(b"y","ab")]
        });
        let check = |v: Value| {
            serde_json::from_value::<Release>(v)
                .unwrap()
                .validate(&target)
        };
        check(good.clone()).unwrap();
        for (key, value) in [
            ("protocol", json!(1)),
            ("kind", json!("history")),
            ("project", json!("toolbox")),
            ("version", json!("data-9")),
            ("revision", json!(2)),
            ("groups", json!([])),
            ("sources", json!([part(b"x", "a"), part(b"y", "ab")])),
            ("sources", json!([part(b"x", "A")])),
            ("sources", json!([part(b"", "")])),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(check(bad).is_err());
        }
        let mut bad = good.clone();
        bad["groups"]
            .as_array_mut()
            .unwrap()
            .push(good["groups"][0].clone());
        assert!(check(bad).is_err());
        let fake = json!({"key_id":"fake","payload":STANDARD.encode(b"{}"),"signature":STANDARD.encode([0u8;64])});
        assert!(signed::<Release>(&serde_json::to_vec(&fake).unwrap(), &target.sha256).is_err());
    }

    #[test]
    fn index_checks_exact_bytes_prefix_paths_and_duplicates() {
        let row = json!({"path":"data.zip","size":4,"sha256":sha(b"data")});
        let raw = serde_json::to_vec(&json!([row])).unwrap();
        let key = sha(b"data.zip");
        let mut valid: Part<Entry> = serde_json::from_value(part(&raw, &key[..1])).unwrap();
        assert!(valid.decode(&raw).is_ok());
        let mut changed = raw.clone();
        changed[3] ^= 1;
        assert!(valid.decode(&changed).is_err());
        assert!(valid.decode(&raw[1..]).is_err());
        valid.prefix = if key.starts_with('0') { "1" } else { "0" }.to_string();
        assert!(valid.decode(&raw).is_err());
        for rows in [
            json!([row, row]),
            json!([{"path":"../data.zip","size":4,"sha256":sha(b"data")}]),
        ] {
            let raw = serde_json::to_vec(&rows).unwrap();
            let part: Part<Entry> = serde_json::from_value(part(&raw, "")).unwrap();
            assert!(part.decode(&raw).is_err());
        }
    }

    #[test]
    fn historical_release_requires_signed_latest_and_contiguous_revisions() {
        let latest = reference();
        let mut h = History {
            protocol: 2,
            kind: "history".into(),
            project: "data".into(),
            versions: vec![latest.clone()],
        };
        h.validate(&latest).unwrap();
        h.versions[0].sha256 = sha(b"conflict");
        assert!(h.validate(&latest).is_err());
        h.versions.push(latest.clone());
        assert!(h.validate(&latest).is_err());
    }
}
