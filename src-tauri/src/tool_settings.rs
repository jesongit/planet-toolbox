//! Durable tool preferences only. Never serialize active jobs, counters or input state.
use crate::diagnostics::storage::{leaf, optional, pin_directory};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const VERSION: u8 = 1;
pub(crate) const MAX_ROUNDS: u16 = 999;
const LIMIT: u64 = 64 * 1024;
const FILE: &str = "tools.json";
static ACCESS: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Experience {
    pub(crate) reel: bool,
    pub(crate) catching: bool,
    pub(crate) shell: bool,
    pub(crate) vault: bool,
    pub(crate) feeding: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) feed_interval_ms: Option<u64>,
    pub(crate) unlock: bool,
    pub(crate) dialogue: bool,
    pub(crate) skip: bool,
    #[serde(default)]
    pub(crate) gather: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Cooking {
    pub(crate) rounds: u16,
    pub(crate) confirm_quality: bool,
    pub(crate) continue_on_ingredient_change: bool,
}

impl Default for Cooking {
    fn default() -> Self {
        Self {
            rounds: 1,
            confirm_quality: false,
            continue_on_ingredient_change: false,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GatherWhitelist {
    pub(crate) enabled: bool,
    pub(crate) names: Vec<String>,
}

impl GatherWhitelist {
    pub(crate) fn valid(&self) -> bool {
        let mut seen = std::collections::HashSet::new();
        self.names.len() <= 256
            && self.names.iter().all(|name| {
                (1..=24).contains(&name.chars().count())
                    && !name.chars().any(|c| c.is_whitespace() || c.is_control())
                    && seen.insert(name)
            })
    }
}

#[cfg(test)]
impl std::fmt::Debug for GatherWhitelist {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatherWhitelist")
            .field("enabled", &self.enabled)
            .field("count", &self.names.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub(crate) struct Settings {
    pub(crate) experience: Experience,
    pub(crate) cooking: Cooking,
    pub(crate) whitelist: GatherWhitelist,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            experience: Experience {
                reel: true,
                feeding: true,
                dialogue: true,
                skip: true,
                unlock: true,
                ..Experience::default()
            },
            cooking: Cooking::default(),
            whitelist: GatherWhitelist::default(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    experience: Experience,
    cooking: Cooking,
    #[serde(default)]
    whitelist: GatherWhitelist,
}

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|_| "无法定位工具设置目录")?;
    let id = &app.config().identifier;
    let valid = if cfg!(feature = "update-test") {
        id.starts_with("im.pid.xbgd.toolbox.test.")
    } else {
        id == "im.pid.xbgd.toolbox"
    };
    if !valid || path.file_name() != Some(id.as_ref()) {
        return Err("工具设置目录与应用标识不一致".into());
    }
    Ok(path)
}

fn pin(root: &Path, create: bool) -> io::Result<(File, File)> {
    // Deny delete sharing on both directories. Windows rename needs write sharing on the parent.
    Ok((
        pin_directory(root, create, FILE_SHARE_READ)?,
        pin_directory(
            &root.join("settings"),
            create,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
        )?,
    ))
}

fn read_pinned(file: &Path) -> io::Result<Option<Settings>> {
    let Some(input) = optional(leaf(file, FILE_GENERIC_READ, false))? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    // Serde structs also accept positional arrays. Only named switches are valid here.
    if bytes.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let shape: serde_json::Value = serde_json::from_slice(&bytes)?;
    if !shape["experience"].is_object()
        || !shape["cooking"].is_object()
        || shape.get("whitelist").is_some_and(|v| !v.is_object())
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let doc: Document = serde_json::from_slice(&bytes)?;
    if doc.version != VERSION || doc.cooking.rounds > MAX_ROUNDS || !doc.whitelist.valid() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(Settings {
        experience: doc.experience,
        cooking: doc.cooking,
        whitelist: doc.whitelist,
    }))
}

fn read(root: &Path) -> io::Result<Option<Settings>> {
    let _lock = ACCESS
        .lock()
        .map_err(|_| io::Error::other("设置读取已暂停"))?;
    let Some(_dirs) = optional(pin(root, false))? else {
        return Ok(None);
    };
    read_pinned(&root.join("settings").join(FILE))
}

fn update(root: &Path, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
    // Read and merge under the same lock so concurrent commands preserve the other group.
    let _lock = ACCESS
        .lock()
        .map_err(|_| io::Error::other("设置保存已暂停"))?;
    let _dirs = pin(root, true)?;
    let dir = root.join("settings");
    let path = dir.join(FILE);
    let previous = read_pinned(&path)?;
    let exists = previous.is_some();
    let mut next = previous.unwrap_or_default();
    change(&mut next);
    if next.cooking.rounds > MAX_ROUNDS || !next.whitelist.valid() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut tmp = NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(
        &mut tmp,
        &Document {
            version: VERSION,
            experience: next.experience,
            cooking: next.cooking,
            whitelist: next.whitelist,
        },
    )?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    if exists {
        tmp.persist(&path).map_err(|e| e.error)?;
    } else {
        tmp.persist_noclobber(&path).map_err(|e| e.error)?;
    }
    Ok(())
}

pub(crate) fn load(app: &AppHandle) -> Result<Option<Settings>, String> {
    read(&root(app)?).map_err(|_| "工具设置读取失败，已保留原文件".into())
}

pub(crate) fn save_experience(app: &AppHandle, value: Experience) -> Result<(), String> {
    update(&root(app)?, |settings| settings.experience = value)
        .map_err(|_| "体验优化设置保存失败，请检查设置文件、权限和磁盘空间".into())
}

pub(crate) fn save_whitelist(app: &AppHandle, value: GatherWhitelist) -> Result<(), String> {
    update(&root(app)?, |settings| settings.whitelist = value)
        .map_err(|_| "采集白名单保存失败，原设置未变".into())
}

pub(crate) fn save_cooking(app: &AppHandle, value: Cooking) -> Result<(), String> {
    update(&root(app)?, |settings| settings.cooking = value)
        .map_err(|_| "烹饪设置保存失败，请检查设置文件、权限和磁盘空间".into())
}

#[cfg(test)]
mod tests;
