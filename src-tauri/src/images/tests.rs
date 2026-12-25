use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
};

const SAMPLE: &[u8] = b"RIFF\x0c\0\0\0WEBPVP8L\0\0\0\0";

fn sample() -> Arc<Image> {
    Arc::new(Image::new('a', &format!("{:x}", Sha256::digest(SAMPLE))))
}

#[test]
fn only_registered_hd_webp_paths() {
    let id = "a".repeat(64);
    let hash = "e".repeat(64);
    let mut index = json!({"files": {&id: {"hd": format!("a/{hash}.webp")}}});
    assert_eq!(resolve(&id, &index).unwrap().hash, hash);
    assert!(resolve(&"b".repeat(64), &index).is_none());
    for path in [
        format!("a/../{hash}.webp"),
        format!("e/{hash}.webp"),
        format!("a/{hash}.png"),
        format!("a/{hash}.webp?bad"),
        format!("a/{}.webp", hash.to_uppercase()),
    ] {
        index["files"][&id]["hd"] = json!(path);
        assert!(resolve(&id, &index).is_none());
    }
}

#[test]
fn protocol_only_accepts_plain_get_ids() {
    let id = "a".repeat(64);
    let url = format!("http://planetimg.localhost/{id}");
    let get = Request::get(&url).body(Vec::new()).unwrap();
    assert_eq!(request_id(&get), Some(id.as_str()));
    assert!(request_id(&Request::post(&url).body(Vec::new()).unwrap()).is_none());
    for suffix in ["?bad", "/abc", ".webp", "%2f"] {
        let bad = Request::get(format!("{url}{suffix}"))
            .body(Vec::new())
            .unwrap();
        assert!(request_id(&bad).is_none());
    }
}

#[test]
fn cached_image_survives_restart_and_rejects_corruption() {
    let dir = tempfile::tempdir().unwrap();
    let image = sample();
    let cache = Cache::open(dir.path()).unwrap();
    assert!(!image.ready());
    cache.store(&image, SAMPLE).unwrap();
    assert!(image.ready());
    drop(cache);
    let cache = Cache::open(dir.path()).unwrap();
    assert_eq!(cache.read(&image).unwrap(), SAMPLE);
    let mut fake = SAMPLE.to_vec();
    fake[19] = 1;
    assert!(cache.store(&image, &fake).is_err());
    assert_eq!(cache.read(&image).unwrap(), SAMPLE);
    fs::write(
        dir.path()
            .join("images")
            .join(format!("{}.webp", image.hash)),
        fake,
    )
    .unwrap();
    assert!(cache.read(&image).is_none());
    assert!(!image.ready());
    cache.store(&image, SAMPLE).unwrap();
    assert_eq!(cache.read(&image).unwrap(), SAMPLE);
}

#[test]
fn shard_only_installs_requested_valid_members() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path()).unwrap();
    let image = sample();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for path in ["other.webp".to_string(), image.path()] {
        zip.start_file(
            path,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(SAMPLE).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let missing = Arc::new(Image::new('b', &image.hash));
    assert!(cache.unpack(bytes.clone(), &[missing]).is_none());
    cache.unpack(bytes, std::slice::from_ref(&image)).unwrap();
    assert_eq!(cache.read(&image).unwrap(), SAMPLE);
    assert_eq!(fs::read_dir(dir.path().join("images")).unwrap().count(), 1);
}

#[test]
fn simultaneous_read_and_write_only_see_verified_data() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path()).unwrap();
    let image = sample();
    cache.store(&image, SAMPLE).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..8 {
                cache.store(&image, SAMPLE).unwrap();
            }
        });
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..20 {
                    assert_eq!(cache.read(&image).unwrap(), SAMPLE);
                }
            });
        }
    });
    assert!(image.ready());
}

#[test]
#[ignore = "需要访问正式分发节点的高清分片"]
fn signed_release_hd_shard_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let bytes = tauri::async_runtime::block_on(async {
        let log = crate::diagnostics::Distribution::new("test");
        let plan = crate::distributor::Plan::latest(temp.path(), "data", log)
            .await
            .unwrap();
        let single = "5ef24de7c9e1643bfed8571a86b1abc84568826e8691c4f4f0e6ce3ec9787fcd";
        let data = plan
            .image(&format!("0/{single}.webp"), single, cache::MAX as u64, log)
            .await
            .unwrap();
        assert!(cache::valid_webp(single, &data));
        let name = "images-hd-0.zip";
        let hash = "81222eff0eaebe143d6f165c029f32e7e62642fd0e633c948029a498dcd388b3";
        let urls = plan
            .checked_sources(name, "data-5", 3_309_156, hash)
            .unwrap();
        crate::distributor::download(urls, 3_309_156, hash, log, || |_| {})
            .await
            .unwrap()
    });
    let image = Arc::new(Image::new(
        '0',
        "5ef24de7c9e1643bfed8571a86b1abc84568826e8691c4f4f0e6ce3ec9787fcd",
    ));
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path()).unwrap();
    cache.unpack(bytes, std::slice::from_ref(&image)).unwrap();
    assert_eq!(cache.read(&image).unwrap().len(), 4_508);
}
