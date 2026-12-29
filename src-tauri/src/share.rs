use reqwest::{header, redirect, Client, RequestBuilder};
use std::time::Duration;

const ENDPOINT: &str = "https://xbgd.pid.im/api/journal-backup";
// Keep in sync with MAX_TOKEN_LENGTH in offline/lib/journal-backup.ts.
const MAX_TOKEN: usize = ((16 * 1024 * 1024 + 128 * 1024) * 4 + 2) / 3 + 1;
const INVALID: &str = "手账备份服务返回的数据无效，请稍后重试";

fn valid_uid(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn valid_token(s: &str) -> bool {
    (2..=MAX_TOKEN).contains(&s.len()) && s.starts_with('z') && s.bytes().all(url_char)
}

// 只允许将压缩手账作为星笺首页的片段交给默认浏览器。不接受网页传来的域名或命令行。
fn launch_import(token: &str, launch: impl FnOnce(&str) -> isize) -> Result<(), &'static str> {
    if !valid_token(token) || token.len() > 30_000 {
        return Err("invalid");
    }
    let url = format!("https://xbgd.pid.im/?import=z#{}", &token[1..]);
    (launch(&url) > 32).then_some(()).ok_or("browser")
}

#[tauri::command]
pub fn open_journal_import(window: tauri::WebviewWindow, token: String) -> Result<(), &'static str> {
    if window.label() != "main" {
        return Err("invalid");
    }
    launch_import(&token, crate::launch_browser)
}

fn valid_ref(s: &str) -> bool {
    s.len() == 33
        && s.starts_with('@')
        && s.bytes()
            .skip(1)
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn network_error(error: reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "手账备份请求超时，请稍后重试"
    } else {
        "无法连接手账备份服务，请检查网络后重试"
    }
}

fn client() -> Result<Client, &'static str> {
    Client::builder()
        .redirect(redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(network_error)
}

async fn request(
    builder: RequestBuilder,
    field: &str,
    limit: usize,
) -> Result<String, &'static str> {
    let mut response = builder.send().await.map_err(network_error)?;
    match response.status().as_u16() {
        200 => (),
        400 => return Err("UID 或手账数据无效"),
        409 => return Err("云端备份发生冲突，请核对 UID 并重新同步"),
        413 => return Err("超过云端备份容量，原备份未被替换"),
        404 => return Err("未找到备份，请核对 UID 或稍后重试"),
        429 => return Err("请求过于频繁，请稍后重试"),
        _ => return Err("手账备份服务暂不可用，请稍后重试"),
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if body.len() + chunk.len() > limit {
            return Err(INVALID);
        }
        body.extend_from_slice(&chunk);
    }
    let mut data: serde_json::Value = serde_json::from_slice(&body).map_err(|_| INVALID)?;
    match data.get_mut(field).ok_or(INVALID)?.take() {
        serde_json::Value::String(value) => Ok(value),
        _ => Err(INVALID),
    }
}

#[tauri::command]
pub async fn upload_journal_backup(token: String) -> Result<String, &'static str> {
    if !valid_token(&token) {
        return Err("压缩备份无效或过大");
    }
    let post = client()?
        .post(ENDPOINT)
        .header(header::ORIGIN, "https://xbgd.pid.im")
        .header(header::CONTENT_TYPE, "text/plain;charset=UTF-8")
        .body(token);
    let uid = request(post, "code", 1024).await?;
    valid_uid(&uid).then_some(uid).ok_or(INVALID)
}

fn lookup_key(value: &str) -> Result<&'static str, &'static str> {
    if valid_uid(value) {
        Ok("uid")
    } else if valid_ref(value) {
        Ok("ref")
    } else {
        Err("UID 或备份引用格式有误")
    }
}

#[tauri::command]
pub async fn fetch_journal_backup(value: String) -> Result<String, &'static str> {
    let key = lookup_key(&value)?;
    let get = client()?.get(ENDPOINT).query(&[(key, value)]);
    let token = request(get, "token", MAX_TOKEN + 1024).await?;
    (valid_token(&token) || (key == "uid" && valid_ref(&token)))
        .then_some(token)
        .ok_or(INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn website_import_uses_the_fixed_origin_and_only_a_fragment() {
        for value in ["", "z", "z?x", "z/#", "z&x", "z\0x", "z%20", "c:\\", "https://example.org"] {
            assert_eq!(launch_import(value, |_| panic!()), Err("invalid"));
        }
        assert_eq!(launch_import(&"z".repeat(30_001), |_| panic!()), Err("invalid"));
        for result in [0, 32, 33] {
            let launched = launch_import("z0_Z-a", |url| {
                assert_eq!(url, "https://xbgd.pid.im/?import=z#0_Z-a");
                result
            });
            assert_eq!(launched.is_ok(), result > 32);
        }
    }

    #[test]
    fn accepts_only_numeric_uids() {
        assert!(valid_uid("0"));
        assert!(valid_uid("00012345678901234567"));
        for invalid in ["", "aB9-_x", "１２３", "123456789012345678901", "12&ref=3"] {
            assert!(!valid_uid(invalid));
        }
    }

    #[test]
    fn numeric_lookups_use_uid_even_when_they_resemble_old_codes() {
        assert_eq!(lookup_key("001234"), Ok("uid"));
        assert_eq!(lookup_key("@0123456789abcdef0123456789abcdef"), Ok("ref"));
        for invalid in ["abc123", "@123", "123&code=0", " 123"] {
            assert!(lookup_key(invalid).is_err());
        }
    }
}
