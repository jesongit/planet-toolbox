//! A single independently signed local package may supply the window assets.
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use std::{
    fs,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const LIMIT: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 64;
const DOMAIN: &[u8] = b"planet-toolbox:local-panel:v1\0";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Package {
    id: String,
    api: u32,
    version: semver::Version,
    pub script: String,
    pub style: String,
}

fn verify(raw: &[u8], key: &VerifyingKey) -> Option<Package> {
    if raw.len() > LIMIT as usize {
        return None;
    }
    let envelope: Signed = serde_json::from_slice(raw).ok()?;
    let body = STANDARD.decode(envelope.payload).ok()?;
    let signature = Signature::from_slice(&STANDARD.decode(envelope.signature).ok()?).ok()?;
    key.verify_strict(&[DOMAIN, &body].concat(), &signature)
        .ok()?;
    let package: Package = serde_json::from_slice(&body).ok()?;
    (package.api == 1
        && package.version.major == 1
        && !package.script.trim().is_empty()
        && !package.style.trim().is_empty())
    .then_some(package)
}

pub(super) fn directory() -> Option<PathBuf> {
    let path = dirs::data_local_dir()?.join("im.pid.xbgd.toolbox.plugins");
    regular(&path, true).then_some(path)
}
fn regular(path: &Path, dir: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && if dir { m.is_dir() } else { m.is_file() }
    })
}
pub(super) fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    if !regular(path, false) {
        return None;
    }
    let file = fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.len() > limit
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn valid_id(id: &str) -> bool {
    // Restrict identifiers to a single portable file stem, excluding Windows devices.
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
        && !matches!(id, "con" | "prn" | "aux" | "nul")
        && !matches!(
            id.as_bytes(),
            [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
        )
}

fn discover(dir: &Path, key: &VerifyingKey) -> Option<Package> {
    // Never select a package by directory iteration order. Inspect only one level
    // and read at most one file, even if the folder contains unexpected entries.
    let mut candidate = None;
    for (index, entry) in fs::read_dir(dir).ok()?.enumerate() {
        if index >= MAX_ENTRIES {
            return None;
        }
        let path = entry.ok()?.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("plugin"))
        {
            if candidate.is_some() {
                return None;
            }
            candidate = Some(path);
        }
    }
    let path = candidate?;
    let id = path.file_name()?.to_str()?.strip_suffix(".plugin")?;
    if !valid_id(id) {
        return None;
    }
    let package = verify(&read(&path, LIMIT)?, key)?;
    (package.id == id).then_some(package)
}

pub(super) fn load() -> Option<Package> {
    let dir = directory()?;
    let key = STANDARD
        .decode(include_str!("../../panel.pub").trim())
        .ok()?;
    let key = VerifyingKey::from_bytes(&key.try_into().ok()?).ok()?;
    discover(&dir, &key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    fn signed(key: &SigningKey, id: &str, api: u32, version: &str, domain: &[u8]) -> Vec<u8> {
        let payload = serde_json::to_vec(
            &json!({"api":api,"id":id,"version":version,"style":"p{}","script":"test()"}),
        )
        .unwrap();
        let signature = key.sign(&[domain, &payload].concat());
        serde_json::to_vec(&json!({"payload":STANDARD.encode(payload),"signature":STANDARD.encode(signature.to_bytes())})).unwrap()
    }

    #[test]
    fn only_matching_signed_panel_is_accepted() {
        let key = SigningKey::from_bytes(&[13; 32]);
        let public = key.verifying_key();
        let mut ok = signed(&key, "example", 1, "1.0.0", DOMAIN);
        assert!(verify(&ok, &public).is_some());
        assert!(verify(&ok, &SigningKey::from_bytes(&[14; 32]).verifying_key()).is_none());
        for raw in [
            signed(&key, "example", 2, "1.0.0", DOMAIN),
            signed(&key, "example", 1, "2.0.0", DOMAIN),
            signed(&key, "example", 1, "1.0.0", b""),
            vec![0; LIMIT as usize + 1],
        ] {
            assert!(verify(&raw, &public).is_none());
        }
        ok[20] ^= 1;
        assert!(verify(&ok, &public).is_none());
    }

    #[test]
    fn discovery_requires_one_matching_package_in_the_top_level() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let key = SigningKey::from_bytes(&[13; 32]);
        let public = key.verifying_key();
        let data = signed(&key, "example-1", 1, "1.0.1", DOMAIN);
        fs::create_dir(path.join("nested")).unwrap();
        fs::write(path.join("nested/example-1.plugin"), &data).unwrap();
        fs::write(path.join("window.json"), "{}").unwrap();
        assert!(discover(path, &public).is_none());
        let file = path.join("example-1.plugin");
        fs::write(&file, signed(&key, "other", 1, "1.0.1", DOMAIN)).unwrap();
        assert!(discover(path, &public).is_none());
        fs::write(&file, &data).unwrap();
        assert_eq!(discover(path, &public).unwrap().id, "example-1");
        fs::write(
            path.join("other.plugin"),
            signed(&key, "other", 1, "1.0.0", DOMAIN),
        )
        .unwrap();
        assert!(discover(path, &public).is_none());
    }

    #[test]
    fn discovery_is_bounded_and_rejects_nonportable_ids() {
        for id in [
            "", "Foo", "../x", "app.v1", "a:b", "NUL", "nul", "lpt1", "com9", "_x", "测试",
        ] {
            assert!(!valid_id(id));
        }
        assert!(!valid_id(&"x".repeat(65)));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let key = SigningKey::from_bytes(&[13; 32]);
        let public = key.verifying_key();
        fs::write(
            path.join("example.plugin"),
            signed(&key, "example", 1, "1.0.0", DOMAIN),
        )
        .unwrap();
        for i in 1..MAX_ENTRIES {
            fs::write(path.join(i.to_string()), []).unwrap();
        }
        assert!(discover(path, &public).is_some());
        fs::write(path.join("extra"), []).unwrap();
        assert!(discover(path, &public).is_none());
    }

    #[test]
    #[ignore = "需本机安装受信任的插件，仅验证安装包，不执行脚本"]
    fn installed_package_verifies() {
        assert!(load().is_some());
    }
}
