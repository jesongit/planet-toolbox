//! Only a confirmed startup may restore tools. A WebView reload must not replay it.
use crate::{cooking, experience, tool_settings};
use std::sync::Arc;
use tauri::{AppHandle, Manager};

#[derive(Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Persistence {
    pub(crate) settings_ready: bool,
    restored: bool,
    persistence_error: Option<String>,
}

impl Persistence {
    pub(crate) fn saved(&mut self, result: Result<(), String>) {
        self.restored = false;
        self.persistence_error = result
            .err()
            .map(|error| format!("{error}。更改仅本次生效，重启可能恢复旧设置，请核对。"));
    }
}

fn preferences(
    ready: bool,
    load: impl FnOnce() -> Result<Option<tool_settings::Settings>, String>,
) -> (Persistence, Option<tool_settings::Settings>) {
    let mut status = Persistence {
        settings_ready: ready,
        ..Default::default()
    };
    let settings = if ready {
        match load() {
            Ok(saved) => {
                status.restored = saved.is_some();
                Some(saved.unwrap_or_default())
            }
            Err(error) => {
                status.persistence_error = Some(format!("{error}，未恢复工具设置。"));
                None
            }
        }
    } else {
        status.persistence_error = Some("启动验证未通过，工具设置未启用，请重启工具箱。".into());
        None
    };
    (status, settings)
}

// A missing settings file is a valid first launch, a failed read must retain backups.
pub(crate) fn initialize(app: &AppHandle, ready: bool) -> bool {
    let (status, settings) = preferences(ready, || tool_settings::load(app));
    app.state::<cooking::Control>()
        .restore(status.clone(), settings.as_ref().map(|s| s.cooking));
    app.state::<Arc<experience::Control>>().restore(
        status,
        settings
            .as_ref()
            .map(|s| (s.experience, s.whitelist.clone())),
    );
    settings.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_distinguishes_failure_absence_and_restoration() {
        let (blocked, saved) = preferences(false, || panic!("failed startup must not load"));
        assert!(!blocked.settings_ready && !blocked.restored && saved.is_none());
        assert!(blocked.persistence_error.is_some());
        let (new, saved) = preferences(true, || Ok(None));
        assert!(new.settings_ready && !new.restored);
        let defaults = saved.unwrap();
        let e = defaults.experience;
        assert!(e.feeding && e.reel && e.dialogue && e.skip && e.unlock);
        assert!(!e.catching && !e.shell && !e.vault);
        let mut previous = defaults.clone();
        previous.experience.feeding = false;
        previous.experience.vault = true;
        let (existing, saved) = preferences(true, || Ok(Some(previous.clone())));
        assert!(existing.restored);
        assert_eq!(saved, Some(previous));
        assert_eq!(defaults.cooking, tool_settings::Cooking::default());
        let off = tool_settings::Settings {
            experience: tool_settings::Experience::default(),
            ..defaults
        };
        let (existing, saved) = preferences(true, || Ok(Some(off.clone())));
        assert!(existing.restored);
        assert_eq!(saved, Some(off));
        assert!(new.persistence_error.is_none());
        let (corrupt, saved) = preferences(true, || Err("读取失败".into()));
        assert!(corrupt.settings_ready && !corrupt.restored && saved.is_none());
        assert!(corrupt.persistence_error.unwrap().contains("未恢复"));
        let (mut loaded, saved) = preferences(true, || Ok(Some(Default::default())));
        assert!(loaded.settings_ready && loaded.restored && saved.is_some());
        loaded.saved(Err("只读".into()));
        assert!(
            !loaded.restored
                && loaded
                    .persistence_error
                    .as_ref()
                    .unwrap()
                    .contains("旧设置")
        );
        loaded.saved(Ok(()));
        assert!(loaded.persistence_error.is_none());
    }
}
