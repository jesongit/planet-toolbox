use super::*;
use reqwest::Url;
use semver::Version;
use std::collections::HashSet;
use tokio::task::JoinSet;

const BOOTSTRAP: [&str; 3] = [
    "https://cdn.pid.im",
    "https://cdn.posase.net",
    "https://r2.pid.im",
];
const LIMIT: u64 = 512 * 1024;
const CACHE: &str = "distribution-v2.json";
const PROJECTS: [&str; 2] = ["data", "toolbox"];
const MAX_REVISION: u64 = (1 << 53) - 1;

#[derive(Deserialize)]
struct Document {
    protocol: u8,
    kind: String,
    revision: u64,
    projects: Vec<Project>,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Project {
    id: String,
    enabled: bool,
    latest: Reference,
    history_sha256: String,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    enabled: bool,
    priority: u64,
    projects: Vec<String>,
    #[serde(rename = "type")]
    kind: String,
    endpoints: HashMap<String, String>,
    #[serde(default)]
    v2_groups: HashMap<String, Vec<String>>,
}
#[derive(Deserialize)]
struct Ready {
    protocol: u8,
    node: String,
    #[serde(flatten)]
    target: Reference,
    groups: Vec<String>,
}
pub(super) struct Catalog {
    envelope: Envelope,
    doc: Document,
    digest: String,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 48
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn sequence(tag: &str) -> Option<u64> {
    let n = tag.strip_prefix("data-")?;
    let value = n.parse::<u64>().ok()?;
    (value > 0 && value.to_string() == n).then_some(value)
}

fn app_version(tag: &str) -> Option<Version> {
    let v = Version::parse(tag.strip_prefix('v')?).ok()?;
    v.build.is_empty().then_some(v)
}

impl Document {
    fn validate(&self) -> Result<()> {
        if self.protocol != 2
            || self.kind != "catalog"
            || !(1..=MAX_REVISION).contains(&self.revision)
        {
            return Err("分发目录协议或修订无效".into());
        }
        let mut projects = HashSet::new();
        for p in &self.projects {
            let r = &p.latest;
            if !p.enabled
                || !valid_id(&p.id)
                || !projects.insert(&p.id)
                || r.project != p.id
                || !r.valid()
                || !valid_digest(&p.history_sha256)
                || (p.id == "data" && sequence(&r.version).is_none())
                || (p.id == "toolbox" && app_version(&r.version).is_none())
            {
                return Err("分发项目引用无效".into());
            }
        }
        let mut nodes = HashSet::new();
        for n in &self.nodes {
            if !n.enabled
                || !valid_id(&n.id)
                || !nodes.insert(&n.id)
                || n.projects.iter().any(|id| !projects.contains(id))
            {
                return Err("分发节点绑定无效".into());
            }
        }
        Ok(())
    }
}

fn allowed(root: &str) -> bool {
    let Ok(u) = Url::parse(root) else {
        return false;
    };
    u.scheme() == "https"
        && root.starts_with("https://")
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && u.host_str()
            .is_some_and(|h| h.ends_with(".pid.im") || h.ends_with(".posase.net"))
        && !root.contains(['\\', '%', '@'])
        && !root.chars().any(|c| c.is_control() || c.is_whitespace())
        && !root.split('/').any(|p| matches!(p, "." | ".."))
}

impl Node {
    fn endpoints(&self) -> impl Iterator<Item = &str> {
        let fields: &[&str] = match self.kind.as_str() {
            "agent" | "s3" => &["dual", "ipv4", "ipv6"],
            _ => &[],
        };
        fields
            .iter()
            .copied()
            .filter_map(|k| self.endpoints.get(k))
            .map(|s| s.trim_end_matches('/'))
            .filter(|s| allowed(s))
    }
}

impl Catalog {
    fn verify(envelope: Envelope) -> Result<Self> {
        let (mut doc, digest) = envelope.decode::<Document>()?;
        doc.validate()?;
        doc.nodes.sort_by_key(|n| n.priority);
        Ok(Self {
            envelope,
            doc,
            digest,
        })
    }

    pub(super) fn roots(&self) -> Vec<String> {
        let mut roots = BOOTSTRAP.map(str::to_owned).to_vec();
        for root in self.doc.nodes.iter().flat_map(Node::endpoints) {
            if !roots.iter().any(|r| r == root) && roots.len() < 24 {
                roots.push(root.into());
            }
        }
        roots
    }
    fn project(&self, id: &str) -> Option<&Project> {
        self.doc.projects.iter().find(|p| p.id == id)
    }
    pub(super) fn latest(&self, id: &str) -> Result<&Reference> {
        self.project(id)
            .map(|p| &p.latest)
            .ok_or_else(|| "项目暂未提供可下载版本".into())
    }
    pub(super) fn history_hash(&self, id: &str) -> Result<&str> {
        self.project(id)
            .map(|p| p.history_sha256.as_str())
            .ok_or_else(|| "项目暂未提供历史目录".into())
    }

    pub(super) async fn ready(&self, target: &Reference, log: Distribution) -> Vec<Mirror> {
        // 历史快照复用同一项目的内容对象。节点只宣告当前版本就绪，
        // 历史对象仍须按已签名历史清单逐项核对长度和摘要。
        let Ok(latest) = self.latest(&target.project) else {
            return Vec::new();
        };
        if target.revision > latest.revision
            || (target.revision == latest.revision && target != latest)
        {
            return Vec::new();
        }
        let mut jobs = JoinSet::new();
        let mut roots = Vec::new();
        for node in self
            .doc
            .nodes
            .iter()
            .filter(|n| n.projects.contains(&target.project))
        {
            for root in node.endpoints() {
                if roots.iter().any(|s: &Mirror| s.root == root) || roots.len() >= 24 {
                    continue;
                }
                let index = roots.len();
                roots.push(Mirror {
                    root: root.into(),
                    id: node.id.clone(),
                    groups: vec![],
                });
                let path = format!("{root}/v2/ready/{}.json", target.project);
                let id = node.id.clone();
                let latest = latest.clone();
                let allowed = node.v2_groups.get(&target.project).cloned();
                jobs.spawn(async move {
                    let groups = match http::bytes(&path, LIMIT, 5, |_| {}).await {
                        Ok(bytes) => {
                            let groups = ready_groups(&bytes, &id, &latest, allowed.as_deref());
                            if groups.is_none() {
                                log.log("skip", "status", "not_ready", index as u64);
                            }
                            groups
                        }
                        Err(e) => {
                            log.log("skip", "status", Distribution::reason(&e), index as u64);
                            None
                        }
                    };
                    (index, groups)
                });
            }
        }
        while let Some(r) = jobs.join_next().await {
            if let Ok((i, Some(groups))) = r {
                roots[i].groups = groups;
            }
        }
        roots.retain(|s| !s.groups.is_empty());
        roots
    }
}

fn ready_groups(
    bytes: &[u8],
    id: &str,
    target: &Reference,
    allowed: Option<&[String]>,
) -> Option<Vec<String>> {
    let status: Ready = serde_json::from_slice(bytes).ok()?;
    if status.protocol != 2
        || status.node != id
        || status.target != *target
        || status.groups.is_empty()
    {
        return None;
    }
    let mut seen = HashSet::new();
    if status.groups.iter().any(|g| {
        g.is_empty()
            || g.chars().count() > 256
            || !seen.insert(g)
            || allowed.is_some_and(|list| !list.contains(g))
    }) {
        return None;
    }
    Some(status.groups)
}

async fn fetch(root: &str) -> Result<Catalog> {
    let bytes = http::bytes(&format!("{root}/api/v2/catalog.json"), LIMIT, 4, |_| {}).await?;
    Catalog::verify(serde_json::from_slice(&bytes).map_err(|_| "分发目录格式无效")?)
}

// 最新目录始终排在最后。停用项目不会以旧版本重新出现，但仍需保留
// 最近一次列出它的签名目录，防止恢复登记时绕过项目修订与业务版本下限。
fn select(mut previous: Vec<Catalog>, mut fresh: Vec<Catalog>) -> Result<Vec<Catalog>> {
    let revision = fresh
        .iter()
        .map(|c| c.doc.revision)
        .max()
        .ok_or("无法连接分发目录，请检查网络后重试")?;
    if previous.iter().any(|c| c.doc.revision > revision) {
        return Err("拒绝回退分发目录修订".into());
    }
    previous.append(&mut fresh);
    previous.sort_by_key(|c| c.doc.revision);
    for w in previous.windows(2) {
        if w[0].doc.revision == w[1].doc.revision && w[0].digest != w[1].digest {
            return Err("同修订分发目录内容冲突".into());
        }
    }

    let mut keep = HashSet::from([previous.len() - 1]);
    for id in PROJECTS {
        let mut last: Option<&Project> = None;
        let mut anchor = None;
        for (index, c) in previous.iter().enumerate() {
            let Some(p) = c.project(id) else { continue };
            if let Some(old) = last {
                let (a, b) = (&old.latest, &p.latest);
                if b.revision < a.revision
                    || (id == "data" && sequence(&b.version) < sequence(&a.version))
                    || (id == "toolbox" && app_version(&b.version) < app_version(&a.version))
                {
                    return Err("拒绝回退分发项目修订或版本".into());
                }
                if a.revision == b.revision && (a != b || old.history_sha256 != p.history_sha256) {
                    return Err("同修订分发项目内容冲突".into());
                }
            }
            last = Some(p);
            anchor = Some(index);
        }
        keep.extend(anchor);
    }
    Ok(previous
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| keep.contains(&i).then_some(c))
        .collect())
}

fn cached(path: &Path) -> Result<Vec<Catalog>> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("无法检查分发目录缓存".into()),
        Ok(_) => {}
    }
    let bytes = cache::read(path, 4 * LIMIT)?;
    let envelopes: Vec<Envelope> =
        serde_json::from_slice(&bytes).map_err(|_| "分发目录缓存损坏")?;
    if envelopes.is_empty() || envelopes.len() > PROJECTS.len() + 1 {
        return Err("分发目录缓存损坏".into());
    }
    envelopes.into_iter().map(Catalog::verify).collect()
}

pub(super) async fn refresh(dir: &Path, log: Distribution) -> Result<Catalog> {
    static GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = GATE.lock().await;
    // v1 与 v2 的目录和项目修订分别计数，不从旧缓存导入修订下限。
    let path = dir.join(CACHE);
    let previous = cached(&path)?;
    let roots = previous
        .last()
        .map(Catalog::roots)
        .unwrap_or_else(|| BOOTSTRAP.map(str::to_owned).to_vec());
    let mut jobs = JoinSet::new();
    for root in roots {
        jobs.spawn(async move { fetch(&root).await });
    }
    let mut fresh = Vec::new();
    while let Some(result) = jobs.join_next().await {
        match result {
            Ok(Ok(c)) => fresh.push(c),
            Ok(Err(e)) => log.log("skip", "catalog", Distribution::reason(&e), 0),
            Err(_) => log.log("skip", "catalog", "interrupted", 0),
        }
    }
    let saved: Vec<_> = previous.iter().map(|c| c.digest.clone()).collect();
    let mut chosen = select(previous, fresh)?;
    if !chosen.iter().map(|c| &c.digest).eq(&saved) {
        let signed: Vec<_> = chosen.iter().map(|c| &c.envelope).collect();
        cache::replace(
            &path,
            &serde_json::to_vec(&signed).map_err(|_| "无法保存分发目录")?,
        )?;
    }
    let best = chosen.pop().ok_or("分发目录不含签名快照")?;
    log.log("verified", "catalog", "revision", best.doc.revision);
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn payload(revision: u64) -> Value {
        json!({
            "protocol":2,"kind":"catalog","revision":revision,
            "projects":[
                {"id":"data","enabled":true,"history_sha256":"a".repeat(64),"latest":{
                    "project":"data","version":"data-11","revision":2,
                    "sha256":"b".repeat(64),"path":"projects/data/releases/2.json"}},
                {"id":"toolbox","enabled":true,"history_sha256":"c".repeat(64),"latest":{
                    "project":"toolbox","version":"v1.1.10","revision":1,
                    "sha256":"d".repeat(64),"path":"projects/toolbox/releases/1.json"}}
            ],
            "nodes":[{"id":"main-server","type":"agent","enabled":true,"priority":3,
                "projects":["data","toolbox"],"endpoints":{
                "dual":"https://cdn4.posase.net/dir/","ipv4":"https://cdn4.posase.net/dir","ipv6":"http://cdn6.posase.net"}}]
        })
    }

    fn catalog(payload: Value) -> Catalog {
        let digest = sha(&serde_json::to_vec(&payload).unwrap());
        let doc: Document = serde_json::from_value(payload).unwrap();
        doc.validate().unwrap();
        Catalog {
            doc,
            digest,
            envelope: Envelope {
                key_id: String::new(),
                payload: String::new(),
                signature: String::new(),
            },
        }
    }

    #[test]
    fn catalog_binds_protocol_projects_and_nodes() {
        let valid = payload(2);
        let c = catalog(valid.clone());
        assert_eq!(c.latest("toolbox").unwrap().version, "v1.1.10");
        assert_eq!(c.history_hash("data").unwrap(), "a".repeat(64));
        assert!(c.latest("other").is_err());
        for (pointer, value) in [
            ("/protocol", json!(1)),
            ("/kind", json!("history")),
            ("/revision", json!(0)),
            (
                "/projects/0/latest/path",
                json!("projects/data/data-11/r2.json"),
            ),
            ("/projects/0/latest/project", json!("toolbox")),
            ("/projects/0/history_sha256", json!("abc")),
            ("/projects/1", valid["projects"][0].clone()),
            ("/nodes/0/projects/0", json!("missing")),
            ("/nodes/0/enabled", json!(false)),
        ] {
            let mut bad = valid.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(
                serde_json::from_value::<Document>(bad)
                    .unwrap()
                    .validate()
                    .is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn highest_catalog_wins_but_cannot_downgrade_a_project() {
        let result = select(
            vec![catalog(payload(7))],
            vec![
                catalog(payload(9)),
                catalog(payload(7)),
                catalog(payload(8)),
            ],
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].doc.revision, 9);
        assert!(select(result, vec![catalog(payload(8))]).is_err());
        assert!(select(vec![catalog(payload(7))], vec![]).is_err());
        let mut conflict = payload(7);
        conflict["nodes"][0]["priority"] = json!(2);
        assert!(select(vec![], vec![catalog(payload(7)), catalog(conflict)]).is_err());
        for (index, revision, tag) in [(0, 1, "data-11"), (0, 3, "data-9"), (1, 2, "v1.1.9")] {
            let mut fresh = payload(8);
            let r = &mut fresh["projects"][index]["latest"];
            r["version"] = json!(tag);
            r["revision"] = json!(revision);
            r["path"] = json!(format!(
                "projects/{}/releases/{revision}.json",
                r["project"].as_str().unwrap()
            ));
            assert!(select(vec![catalog(payload(7))], vec![catalog(fresh)]).is_err());
        }
        for pointer in ["/projects/0/history_sha256", "/projects/1/latest/sha256"] {
            let mut changed = payload(8);
            *changed.pointer_mut(pointer).unwrap() = json!("5".repeat(64));
            assert!(select(vec![catalog(payload(7))], vec![catalog(changed)]).is_err());
        }
    }

    #[test]
    fn disabled_project_keeps_rollback_floor_but_is_not_available() {
        let mut disabled = payload(8);
        disabled["projects"].as_array_mut().unwrap().pop();
        disabled["nodes"][0]["projects"] = json!(["data"]);
        let history = select(vec![catalog(payload(7))], vec![catalog(disabled)]).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history.last().unwrap().latest("toolbox").is_err());
        let mut restore = payload(9);
        restore["projects"][1]["latest"]["version"] = json!("v1.0.0");
        assert!(select(history, vec![catalog(restore)]).is_err());
    }

    #[test]
    fn legacy_cache_is_untouched_and_invalid_v2_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("distribution.json");
        let path = dir.path().join(CACHE);
        std::fs::write(&legacy, b"old cache").unwrap();
        assert!(cached(&path).unwrap().is_empty());
        for bad in [
            "[]",
            "broken",
            r#"[{"key_id":"","payload":"","signature":""}]"#,
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(cached(&path).is_err());
        }
        assert_eq!(std::fs::read(&legacy).unwrap(), b"old cache");
    }

    #[test]
    fn endpoints_reject_unapproved_hosts_and_keep_prefixes() {
        for bad in [
            "http://r2.pid.im",
            "https://r2.pid.im.evil.invalid",
            "https://user@r2.pid.im",
            "https://r2.pid.im:444",
            "https://r2.pid.im/../x",
            "https://r2.pid.im/?x",
            "https://127.0.0.1",
            "https://r2.pid.im/%2E%2E",
        ] {
            assert!(!allowed(bad));
        }
        assert!(allowed("https://cdn4.posase.net/prefix"));
        let roots = catalog(payload(1)).roots();
        assert_eq!(roots.len(), BOOTSTRAP.len() + 1);
        assert_eq!(roots.last().unwrap(), "https://cdn4.posase.net/dir");
    }

    #[test]
    fn readiness_binds_protocol_node_reference_and_groups() {
        let mut ready = payload(1)["projects"][0]["latest"].clone();
        let reference = serde_json::from_value(ready.clone()).unwrap();
        ready["node"] = json!("main-server");
        ready["protocol"] = json!(2);
        ready["groups"] = json!(["online-hd"]);
        ready["added_objects"] = json!(18220);
        let groups = |v: &Value| {
            ready_groups(
                &serde_json::to_vec(v).unwrap(),
                "main-server",
                &reference,
                Some(&["online-hd".into()]),
            )
        };
        assert_eq!(groups(&ready).unwrap(), ["online-hd"]);
        for (field, value) in [
            ("protocol", json!(1)),
            ("node", json!("r2")),
            ("project", json!("other")),
            ("version", json!("data-9")),
            ("revision", json!(1)),
            ("sha256", json!("x".repeat(64))),
            ("path", json!("projects/data/releases/1.json")),
            ("groups", json!([])),
            ("groups", json!(["online-thumb"])),
            ("groups", json!(["online-hd", "online-hd"])),
        ] {
            let mut stale = ready.clone();
            stale[field] = value;
            assert!(groups(&stale).is_none(), "{field}");
        }
    }
}
