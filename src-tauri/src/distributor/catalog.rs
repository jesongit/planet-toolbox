use super::*;
use reqwest::Url;
use serde::Serialize;
use tokio::task::JoinSet;

const BOOTSTRAP: [&str; 3] = [
    "https://cdn.pid.im",
    "https://cdn.posase.net",
    "https://r2.pid.im",
];
const LIMIT: u64 = 512 * 1024;

#[derive(Deserialize, Serialize)]
struct Pair {
    projects: Envelope,
    nodes: Envelope,
}
#[derive(Deserialize)]
struct Projects {
    revision: u64,
    nodes_sha256: String,
    projects: Vec<Project>,
}
#[derive(Deserialize)]
struct Project {
    id: String,
    enabled: bool,
    latest: Option<Reference>,
}
#[derive(Deserialize)]
struct Nodes {
    revision: u64,
    family: String,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    enabled: bool,
    priority: u64,
    projects: Vec<String>,
    #[serde(rename = "type")]
    kind: String,
    endpoints: HashMap<String, Option<String>>,
}
#[derive(Deserialize)]
struct Status {
    id: String,
    projects: HashMap<String, Reference>,
}
pub(super) struct Catalog {
    pair: Pair,
    projects: Projects,
    digest: String,
    nodes: Vec<Node>,
}

impl Pair {
    fn verify(self) -> Result<Catalog> {
        let (projects, digest) = self.projects.decode::<Projects>()?;
        let (mut nodes, hash) = self.nodes.decode::<Nodes>()?;
        if projects.revision == 0
            || nodes.revision != projects.revision
            || nodes.family != "all"
            || projects.nodes_sha256 != hash
        {
            return Err("分发目录修订或摘要不一致".into());
        }
        nodes.nodes.retain(|n| n.enabled);
        nodes.nodes.sort_by_key(|n| n.priority);
        Ok(Catalog {
            pair: self,
            projects,
            digest,
            nodes: nodes.nodes,
        })
    }
}

fn allowed(root: &str, github: bool) -> bool {
    if github {
        return root == "https://raw.githubusercontent.com/jesongit/distributor/dist";
    }
    let Ok(u) = Url::parse(root) else {
        return false;
    };
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && u.host_str()
            .is_some_and(|h| h.ends_with(".pid.im") || h.ends_with(".posase.net"))
        && !root.contains(['\\', '%'])
        && !root.split('/').any(|p| matches!(p, "." | ".."))
}
impl Node {
    fn endpoints(&self) -> impl Iterator<Item = &str> {
        let github = self.kind == "github";
        let fields: &[&str] = match self.kind.as_str() {
            "github" => &["raw"],
            "agent" | "s3" => &["dual", "ipv4", "ipv6"],
            _ => &[],
        };
        fields
            .iter()
            .filter_map(|k| self.endpoints.get(*k)?.as_deref())
            .map(|s| s.trim_end_matches('/'))
            .filter(move |s| allowed(s, github))
    }
}

impl Catalog {
    pub(super) fn roots(&self) -> Vec<String> {
        let mut roots = BOOTSTRAP.map(str::to_owned).to_vec();
        for root in self.nodes.iter().flat_map(Node::endpoints) {
            if !roots.iter().any(|r| r == root) && roots.len() < 24 {
                roots.push(root.into());
            }
        }
        roots
    }
    pub(super) fn latest(&self, id: &str) -> Result<&Reference> {
        let mut projects = self.projects.projects.iter().filter(|p| p.id == id);
        let target = projects
            .next()
            .filter(|p| p.enabled)
            .and_then(|p| p.latest.as_ref())
            .ok_or("项目暂未提供可下载版本")?;
        if projects.next().is_some() || target.project != id || !target.valid() {
            return Err("项目版本引用无效".into());
        }
        Ok(target)
    }
    pub(super) fn github(&self, id: &str) -> bool {
        self.nodes
            .iter()
            .any(|n| n.kind == "github" && n.projects.iter().any(|p| p == id))
    }
    pub(super) async fn ready(&self, target: &Reference, log: Distribution) -> Vec<Mirror> {
        let mut jobs = JoinSet::new();
        let mut roots = Vec::new();
        for node in self
            .nodes
            .iter()
            .filter(|n| n.kind != "github" && n.projects.contains(&target.project))
        {
            for root in node.endpoints() {
                if roots.iter().any(|s: &Mirror| s.root == root) || roots.len() >= 24 {
                    continue;
                }
                let index = roots.len();
                roots.push(Mirror {
                    root: root.into(),
                    id: node.id.clone(),
                });
                let (root, id, target) = (root.to_owned(), node.id.clone(), target.clone());
                jobs.spawn(async move {
                    let status =
                        http::bytes(&format!("{root}/status.json"), LIMIT, 5, |_| {}).await;
                    let ready = match status {
                        Ok(bytes) if matches_status(&bytes, &id, &target) => true,
                        Ok(_) => {
                            log.log("skip", "status", "not_ready", index as u64);
                            false
                        }
                        Err(e) => {
                            log.log("skip", "status", Distribution::reason(&e), index as u64);
                            false
                        }
                    };
                    (index, ready)
                });
            }
        }
        let mut ready = vec![false; roots.len()];
        while let Some(r) = jobs.join_next().await {
            if let Ok((i, ok)) = r {
                ready[i] = ok;
            }
        }
        roots
            .into_iter()
            .zip(ready)
            .filter_map(|(root, ok)| ok.then_some(root))
            .collect()
    }
}
fn matches_status(bytes: &[u8], id: &str, target: &Reference) -> bool {
    serde_json::from_slice::<Status>(bytes)
        .is_ok_and(|s| s.id == id && s.projects.get(&target.project) == Some(target))
}

async fn fetch(root: &str) -> Result<Catalog> {
    let get = async |name: &str| {
        let bytes = http::bytes(&format!("{root}/api/v1/{name}.json"), LIMIT, 4, |_| {}).await?;
        serde_json::from_slice::<Envelope>(&bytes).map_err(|_| "分发目录格式无效".to_string())
    };
    for _ in 0..2 {
        let pair = Pair {
            projects: get("projects").await?,
            nodes: get("nodes").await?,
        };
        match pair.verify() {
            Err(e) if e == "分发目录修订或摘要不一致" => continue,
            result => return result,
        }
    }
    Err("分发目录修订或摘要不一致".into())
}

fn select(previous: Option<&Catalog>, mut fresh: Vec<Catalog>) -> Result<Catalog> {
    let mut seen = HashMap::new();
    for c in previous.into_iter().chain(&fresh) {
        if seen
            .insert(c.projects.revision, &c.digest)
            .is_some_and(|old| old != &c.digest)
        {
            return Err("同修订分发目录内容冲突".into());
        }
    }
    fresh.sort_by_key(|c| c.projects.revision);
    let best = fresh.pop().ok_or("无法连接分发目录，请检查网络后重试")?;
    if previous.is_some_and(|p| p.projects.revision > best.projects.revision) {
        return Err("拒绝回退分发目录修订".into());
    }
    Ok(best)
}

pub(super) async fn refresh(dir: &Path, log: Distribution) -> Result<Catalog> {
    static GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = GATE.lock().await;
    let path = dir.join("distribution.json");
    let previous = if path.try_exists().map_err(|_| "无法检查分发目录缓存")? {
        let pair: Pair = serde_json::from_slice(&cache::read(&path, 3 * LIMIT)?)
            .map_err(|_| "分发目录缓存损坏")?;
        Some(pair.verify()?)
    } else {
        None
    };
    let roots = previous
        .as_ref()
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
    let best = select(previous.as_ref(), fresh)?;
    if previous
        .as_ref()
        .is_none_or(|old| old.digest != best.digest)
    {
        cache::replace(
            &path,
            &serde_json::to_vec(&best.pair).map_err(|_| "无法保存分发目录")?,
        )?;
    }
    log.log("verified", "catalog", "revision", best.projects.revision);
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn catalog(revision: u64, digest: &str) -> Catalog {
        let e = || Envelope {
            key_id: String::new(),
            payload: String::new(),
            signature: String::new(),
        };
        Catalog {
            pair: Pair {
                projects: e(),
                nodes: e(),
            },
            projects: Projects {
                revision,
                nodes_sha256: String::new(),
                projects: vec![],
            },
            digest: digest.into(),
            nodes: vec![],
        }
    }
    #[test]
    fn highest_signed_pair_wins_and_cache_prevents_rollback_and_conflicts() {
        let old = catalog(7, "a");
        assert_eq!(
            select(
                Some(&old),
                vec![catalog(9, "c"), catalog(7, "a"), catalog(8, "b")]
            )
            .unwrap()
            .projects
            .revision,
            9
        );
        assert!(select(Some(&old), vec![catalog(6, "a")]).is_err());
        assert!(select(Some(&old), vec![catalog(7, "b")]).is_err());
        assert!(select(None, vec![catalog(9, "a"), catalog(9, "b")]).is_err());
        assert!(select(Some(&old), vec![]).is_err());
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
        ] {
            assert!(!allowed(bad, false));
        }
        assert!(allowed("https://cdn4.posase.net/prefix", false));
        assert!(!allowed(
            "https://raw.githubusercontent.com/another/repo",
            true
        ));
        let mut c = catalog(1, "x");
        c.nodes.push(serde_json::from_value(json!({"type":"agent","id":"other","enabled":true,"projects":["unrelated"],"priority":3,
            "endpoints":{"dual":"https://cdn4.posase.net/dir/","ipv4":"https://cdn4.posase.net/dir","ipv6":"http://cdn6.posase.net"}})).unwrap());
        let roots = c.roots();
        assert_eq!(roots.len(), BOOTSTRAP.len() + 1);
        assert_eq!(roots.last().unwrap(), "https://cdn4.posase.net/dir");
    }
    #[test]
    fn node_id_and_all_five_reference_fields_must_match() {
        let target = json!({"project":"data","version":"data-8","revision":2,"sha256":"a".repeat(64),"path":"projects/data/data-8/r2.json"});
        let reference = serde_json::from_value(target.clone()).unwrap();
        let mut status = json!({"id":"a","projects":{"data":target}});
        let matches = |s: &serde_json::Value| {
            matches_status(&serde_json::to_vec(s).unwrap(), "a", &reference)
        };
        assert!(matches(&status));
        for field in ["project", "version", "revision", "sha256", "path"] {
            let mut stale = status.clone();
            stale["projects"]["data"][field] = if field == "revision" {
                json!(1)
            } else {
                json!("stale")
            };
            assert!(!matches(&stale));
        }
        status["id"] = json!("b");
        assert!(!matches(&status));
    }
}
