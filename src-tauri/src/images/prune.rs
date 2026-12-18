//! Best-effort garbage collection. Only a complete, activated pair of signed
//! snapshots can authorize removal. No orphan is removed by path after validation.
use super::{cache::valid_webp, digest, hd_hash, planet_data, spawn_blocking, Snapshot, CURRENT};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Read,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    sync::{atomic::Ordering, Arc},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
};

const GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub(super) async fn schedule(snapshot: &Arc<Snapshot>) {
    tokio::time::sleep(Duration::from_secs(45)).await;
    let snapshot = snapshot.clone();
    let _ = spawn_blocking(move || {
        if !snapshot.current() || crate::update::busy() {
            return;
        }
        // The data service holds the activation/update gate for this callback.
        planet_data::with_image_indexes(snapshot.sequence, |current, previous| {
            let Some(keep) = retained(current, previous) else {
                return;
            };
            let Ok(registered) = CURRENT.try_read() else {
                return;
            };
            if !registered
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &snapshot))
                || snapshot.filling.load(Ordering::Acquire)
                || snapshot.images.is_empty()
                || !snapshot.images.iter().all(|(id, image)| {
                    image.ready() && hd_hash(id, &current["files"][id]) == Some(image.hash.as_str())
                })
            {
                return;
            }
            sweep(&snapshot.cache.dir, &keep, SystemTime::now(), || {
                !crate::update::busy() && !snapshot.filling.load(Ordering::Acquire)
            });
        });
    })
    .await;
}

fn retained<'a>(current: &'a Value, previous: &'a Value) -> Option<HashSet<&'a str>> {
    let mut keep = HashSet::new();
    for index in [current, previous] {
        let files = index.get("files")?.as_object()?;
        if files.is_empty() {
            return None;
        }
        for (id, spec) in files {
            keep.insert(hd_hash(id, spec)?);
        }
    }
    Some(keep)
}

fn old_regular(meta: &fs::Metadata, now: SystemTime) -> bool {
    meta.is_file()
        && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        && !meta.permissions().readonly()
        && (20..=super::cache::MAX as u64).contains(&meta.len())
        && [meta.modified(), meta.created()].into_iter().all(|stamp| {
            stamp
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age >= GRACE)
        })
}

fn sweep(dir: &Path, keep: &HashSet<&str>, now: SystemTime, idle: impl Fn() -> bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut budget = 32 * 1024 * 1024;
    for entry in entries {
        if !idle() {
            break;
        }
        let Ok(entry) = entry else {
            break;
        };
        let name = entry.file_name();
        let Some(hash) = name.to_str().and_then(|s| s.strip_suffix(".webp")) else {
            continue;
        };
        if !digest(hash) || keep.contains(hash) {
            continue;
        }
        if !entry.metadata().is_ok_and(|m| old_regular(&m, now)) {
            continue;
        }
        let Ok(mut file) = OpenOptions::new()
            .access_mode(FILE_GENERIC_READ | DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(0)
            .open(entry.path())
        else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if !old_regular(&meta, now) {
            continue;
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            continue;
        }
        if budget < meta.len() {
            break;
        }
        budget -= meta.len();
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        if (&mut file)
            .take(meta.len() + 1)
            .read_to_end(&mut bytes)
            .ok()
            != Some(meta.len() as usize)
            || !valid_webp(hash, &bytes)
            || !idle()
        {
            continue;
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // Same exclusive, non-reparse handle used to check metadata, links and content.
        unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                (&disposition as *const FILE_DISPOSITION_INFO).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    const WEBP: &[u8] = b"RIFF \x00\x00\x00WEBPVP8L\x14\x00\x00\x00/\x00\x00\x00\x00\x07P\x81T\x08 \x00\n\x9a\xfe\xc7\x88\x88\xfe\x07";

    fn index(hash: &str) -> Value {
        json!({"files": {("a".repeat(64)): {"hd": format!("a/{hash}.webp")}}})
    }

    #[test]
    fn both_full_indexes_are_required() {
        let a = index(&"a".repeat(64));
        let b = index(&"b".repeat(64));
        let keep = retained(&a, &b).unwrap();
        assert_eq!(keep.len(), 2);
        let mut partial = a.clone();
        partial["files"]["c".repeat(64)] = json!({"hd":"../bad.webp"});
        for invalid in [Value::Null, json!({"files":{}}), partial] {
            assert!(retained(&invalid, &b).is_none());
            assert!(retained(&a, &invalid).is_none());
        }
    }

    #[test]
    fn removes_only_expired_unreferenced_exclusive_verified_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let hash = format!("{:x}", Sha256::digest(WEBP));
        let path = dir.join(format!("{hash}.webp"));
        fs::write(&path, WEBP).unwrap();
        let later = SystemTime::now() + GRACE + Duration::from_secs(60);
        let a = index(&"a".repeat(64));
        let b = index(&"b".repeat(64));
        let used = index(&hash);
        let unused = retained(&a, &b).unwrap();
        sweep(dir, &retained(&a, &used).unwrap(), later, || true);
        sweep(dir, &retained(&used, &b).unwrap(), later, || true);
        sweep(dir, &unused, SystemTime::now(), || true);
        sweep(dir, &unused, later, || false);
        let opened = fs::File::open(&path).unwrap();
        sweep(dir, &unused, later, || true);
        drop(opened);
        assert!(path.exists());
        sweep(dir, &unused, later, || true);
        assert!(!path.exists());
    }

    #[test]
    fn skips_unknown_corrupt_linked_and_nested_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let hash = format!("{:x}", Sha256::digest(WEBP));
        let name = format!("{hash}.webp");
        let path = dir.join(&name);
        fs::write(&path, WEBP).unwrap();
        fs::hard_link(&path, dir.join("other")).unwrap();
        fs::create_dir(dir.join("nested")).unwrap();
        fs::write(dir.join("nested").join(&name), WEBP).unwrap();
        fs::write(dir.join("photo.webp"), WEBP).unwrap();
        fs::write(dir.join(format!("{}.webp", "d".repeat(64))), WEBP).unwrap();
        let later = SystemTime::now() + GRACE + Duration::from_secs(60);
        let a = index(&"a".repeat(64));
        let b = index(&"b".repeat(64));
        sweep(dir, &retained(&a, &b).unwrap(), later, || true);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 5);
        assert!(dir.join("nested").join(name).is_file());
    }
}
