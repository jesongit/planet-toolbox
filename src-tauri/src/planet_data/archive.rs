use super::*;
use std::io::{Cursor, Read};

fn valid_name(path: &str) -> bool {
    let Some(stem) = path.strip_suffix(".json") else {
        return false;
    };
    stem.len() <= 180
        && stem.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
}

pub(super) fn decode(bytes: &[u8], release: &Release) -> Result<Snapshot> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "资料压缩包无效")?;
    if !(2..=512).contains(&zip.len()) {
        return Err("资料文件数量异常".into());
    }
    let mut entries = BTreeMap::new();
    let mut remaining = 64u64 * 1024 * 1024;
    for n in 0..zip.len() {
        let entry = zip.by_index(n).map_err(|_| "无法读取资料文件")?;
        let name = std::str::from_utf8(entry.name_raw())
            .map_err(|_| "资料路径编码无效")?
            .to_owned();
        let size = entry.size();
        if !valid_name(&name)
            || !entry.is_file()
            || entry.is_symlink()
            || size > remaining.min(16 * 1024 * 1024)
            || entries.contains_key(&name)
        {
            return Err("资料文件类型、路径或大小异常".into());
        }
        remaining -= size;
        let mut raw = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut raw)
            .map_err(|_| "资料解压失败")?;
        if raw.len() as u64 != size {
            return Err("解压长度不符".into());
        }
        entries.insert(name, raw);
    }
    let manifest = entries.remove("manifest.json").ok_or("缺少资料目录")?;
    if release.branches["data"]["sha256"] != sha(&manifest) {
        return Err("资料目录摘要不匹配".into());
    }
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| "资料目录无效")?;
    let index = manifest["files"].as_object().ok_or("资料文件列表无效")?;
    if manifest["schemaVersion"] != release.schema_version.to_string()
        || entries.len() != index.len()
    {
        return Err("资料目录版本或数量不匹配".into());
    }
    let mut files = BTreeMap::new();
    for (name, raw) in entries {
        let desc = index.get(&name).ok_or("资料不在签名目录中")?;
        check(
            &raw,
            desc["size"].as_u64().ok_or("缺少资料大小")?,
            desc["sha256"].as_str().ok_or("缺少资料摘要")?,
        )?;
        files.insert(
            name,
            serde_json::from_slice(&raw).map_err(|_| "资料 JSON 无效")?,
        );
    }
    files.insert("manifest.json".into(), manifest);
    Ok(Snapshot {
        sequence: release.sequence,
        schema_version: release.schema_version.clone(),
        files,
    })
}
