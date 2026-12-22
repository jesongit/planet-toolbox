use crate::codex::CaptureState;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{Manager, WebviewWindow};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    nick: String,
    star_code: String,
    uid: String,
}

fn payload(profile: Profile, ids: &[u32]) -> Result<Value, &'static str> {
    if profile.nick.chars().count() > 16
        || profile.nick.chars().any(char::is_control)
        || profile.uid.len() > 20
        || !profile.uid.bytes().all(|b| b.is_ascii_digit())
        || profile.star_code.len() > 32
        || !profile
            .star_code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || profile.nick.trim().is_empty()
        || profile.star_code.is_empty()
        || profile.uid.is_empty()
    {
        return Err("请核对设置页个人信息");
    }
    if !(1..=30).contains(&ids.len())
        || ids
            .iter()
            .enumerate()
            .any(|(i, id)| *id == 0 || ids[..i].contains(id))
    {
        return Err("商品编号异常");
    }
    let items: Vec<_> = ids
        .iter()
        .map(|id| json!({"itemId": id, "inside": true}))
        .collect();
    Ok(json!({"profile": profile, "items": items}))
}

const UNKNOWN: &str = "请在市场核对是否已上架";
fn verify(bytes: &[u8], ids: &[u32]) -> Result<(), &'static str> {
    let result: Value = serde_json::from_slice(bytes).map_err(|_| UNKNOWN)?;
    let items = result["post"]["items"].as_array().ok_or(UNKNOWN)?;
    if ids
        .iter()
        .all(|id| items.iter().any(|item| item["itemId"] == *id))
    {
        Ok(())
    } else {
        Err(UNKNOWN)
    }
}

#[tauri::command]
pub async fn publish_shop(
    window: WebviewWindow,
    token: u32,
    profile: Profile,
    ids: Vec<u32>,
    names: String,
) -> Result<(), &'static str> {
    let expired = "请重新按 Alt+W 识别";
    if window.label() != "main" || names.trim().is_empty() || names.chars().count() > 1024 {
        return Err(expired);
    }
    let body = payload(profile, &ids)?;
    // 胶囊状态属于主线程。先核销本次截图授权并刷新商品名，再开始联网。
    let app = window.app_handle().clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let claimed = app.state::<CaptureState>().claim_publish(token, &names);
            let _ = tx.send(claimed);
        })
        .map_err(|_| expired)?;
    if !rx.await.unwrap_or(false) {
        return Err(expired);
    }
    let mut response = crate::market::market_client()?
        .post("https://xbgd.pid.im/api/market/shop")
        .timeout(Duration::from_secs(10))
        .header("Origin", "https://xbgd.pid.im")
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|_| UNKNOWN)?;
    match response.status() {
        StatusCode::CREATED => (),
        StatusCode::TOO_MANY_REQUESTS => return Err("发布过于频繁，请稍后再试"),
        StatusCode::BAD_REQUEST => return Err("请核对发布资料和商品目录"),
        _ => return Err(UNKNOWN),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNKNOWN)? {
        if bytes.len() + chunk.len() > 128 * 1024 {
            return Err(UNKNOWN);
        }
        bytes.extend_from_slice(&chunk);
    }
    verify(&bytes, &ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> Profile {
        Profile {
            nick: "测试".into(),
            star_code: "AB-2".into(),
            uid: "123456789".into(),
        }
    }
    #[test]
    fn only_submit_unique_indoor_items_with_identity() {
        let body = payload(profile(), &[8]).unwrap();
        assert_eq!(
            body,
            json!({"profile":{"nick":"测试","starCode":"AB-2","uid":"123456789"},"items":[{"itemId":8,"inside":true}]})
        );
        assert!(payload(profile(), &[8, 8]).is_err());
        assert!(payload(
            Profile {
                star_code: String::new(),
                ..profile()
            },
            &[8]
        )
        .is_err());
    }
    #[test]
    fn merged_post_must_contain_all_submitted_items() {
        let response = br#"{"post":{"items":[{"itemId":1},{"itemId":8}]}}"#;
        assert!(verify(response, &[8]).is_ok());
        assert!(verify(response, &[8, 3]).is_err());
        assert!(verify(b"{}", &[8]).is_err());
    }
}
