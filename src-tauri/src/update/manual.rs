//! Save a verified portable copy without handing it off to the installer.
use super::*;
use crate::diagnostics::storage::pin_directory;
use std::{io::ErrorKind, path::PathBuf};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

const CHANGED: &str = "所选下载节点或文件已变化，请重新检查更新";
const STORAGE: &str = "无法写入下载文件夹，请检查文件夹权限和磁盘空间";

fn destination() -> Result<PathBuf> {
    #[cfg(feature = "update-test")]
    let dir =
        std::env::var_os("PLANET_UPDATE_TEST_DIR").map(|p| PathBuf::from(p).join("downloads"));
    #[cfg(not(feature = "update-test"))]
    let dir = dirs::download_dir();
    dir.ok_or_else(|| STORAGE.into())
}

fn select(
    current: &Version,
    version: &str,
    id: &str,
    release: &Release,
    nodes: Vec<DownloadNode>,
) -> Result<(usize, DownloadNode)> {
    if release.version.cmp_precedence(current).is_lt() || release.version.to_string() != version {
        return Err("版本已变化或低于当前版本，请重新检查更新".into());
    }
    nodes
        .into_iter()
        .enumerate()
        .find(|(_, node)| node.id == id)
        .ok_or_else(|| CHANGED.into())
}

fn save(mut file: tempfile::NamedTempFile, dir: &Path, version: &Version) -> Result<String> {
    for i in 0..1000 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let name = format!("星笺工具箱-v{version}{suffix}.exe");
        match file.persist_noclobber(dir.join(&name)) {
            Ok(_) => return Ok(name),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => file = e.file,
            Err(_) => return Err(STORAGE.into()),
        }
    }
    Err("下载文件夹中同名文件过多，无法写入".into())
}

#[tauri::command]
pub async fn download_update(app: AppHandle, version: String, node: String) -> Result<String> {
    let log = Distribution::new("toolbox_download");
    let mut stage = "request";
    let result = async {
        let _transfer = TRANSFER.try_lock().map_err(|_| "正在下载或安装更新")?;
        if busy() {
            return Err("正在安装更新".into());
        }
        stage = "manifest";
        let (_, release, nodes) = manifest(log).await?;
        stage = "node";
        let (index, selected) = select(
            &app.package_info().version,
            &version,
            &node,
            &release,
            nodes,
        )?;
        log.log("selected", "node", "node_index", index as u64);
        stage = "destination";
        let dir = destination()?;
        let _pin =
            pin_directory(&dir, true, FILE_SHARE_READ | FILE_SHARE_WRITE).map_err(|_| STORAGE)?;
        stage = "executable";
        let file = download(selected.urls, log, &app, &release, &dir).await?;
        stage = "save";
        save(file, &dir, &release.version)
    }
    .await;
    log.finish(&result, stage);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_selection_allows_same_or_newer_only_and_never_accepts_urls() {
        let release = Release {
            version: Version::new(1, 2, 0),
            url: format!("{RELEASES}v1.2.0/toolbox.exe"),
            sha256: "a".repeat(64),
            size: 4,
            notes: String::new(),
        };
        let choose = |minor, version: &str, id: &str| {
            let node = |s: &str| DownloadNode {
                id: s.into(),
                github: false,
                urls: vec![format!("https://{s}.pid.im/asset")],
            };
            select(
                &Version::new(1, minor, 0),
                version,
                id,
                &release,
                vec![node("a"), node("b")],
            )
        };
        let (index, node) = choose(2, "1.2.0", "b").unwrap();
        assert_eq!(index, 1);
        assert_eq!(node.urls, ["https://b.pid.im/asset"]);
        assert!(choose(1, "1.2.0", "a").is_ok());
        assert!(choose(3, "1.2.0", "a").is_err());
        assert!(choose(1, "1.3.0", "a").is_err());
        for invalid in ["", "removed", "https://b.pid.im/asset", "../toolbox.exe"] {
            assert_eq!(choose(1, "1.2.0", invalid).err().as_deref(), Some(CHANGED));
        }
    }

    #[test]
    fn manual_copies_never_replace_files_or_leave_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let version = Version::new(1, 2, 0);
        let original = dir.path().join("星笺工具箱-v1.2.0.exe");
        fs::write(&original, b"existing").unwrap();
        for i in 1..=2 {
            let mut file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            file.write_all(b"verified").unwrap();
            let name = save(file, dir.path(), &version).unwrap();
            assert_eq!(name, format!("星笺工具箱-v1.2.0 ({i}).exe"));
            assert_eq!(fs::read(dir.path().join(name)).unwrap(), b"verified");
        }
        assert_eq!(fs::read(original).unwrap(), b"existing");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }
}
