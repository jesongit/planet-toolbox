use reqwest::{header, redirect, Client, RequestBuilder};
use std::time::Duration;

const ENDPOINT: &str = "https://xbgd.pid.im/api/journal-share";
// Keep in sync with MAX_TOKEN_LENGTH in src/lib/journal-backup.ts.
const MAX_TOKEN: usize = ((16 * 1024 * 1024 + 128 * 1024) * 4 + 2) / 3 + 1;
const INVALID: &str = "分享码服务返回的数据无效，请稍后重试";

fn valid_code(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(url_char)
}

fn url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn valid_token(s: &str) -> bool {
    (2..=MAX_TOKEN).contains(&s.len()) && s.starts_with('z') && s.bytes().all(url_char)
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
        "分享码请求超时，请稍后重试"
    } else {
        "无法连接分享码服务，请检查网络后重试"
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
        400 => return Err("分享码或手账数据无效"),
        404 => return Err("未找到备份，请核对分享码或稍后重试"),
        429 => return Err("请求过于频繁，请稍后重试"),
        _ => return Err("分享码服务暂不可用，请稍后重试"),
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
pub async fn create_share_code(token: String) -> Result<String, &'static str> {
    if !valid_token(&token) {
        return Err("压缩备份无效或过大");
    }
    let post = client()?
        .post(ENDPOINT)
        .header(header::ORIGIN, "https://xbgd.pid.im")
        .header(header::CONTENT_TYPE, "text/plain;charset=UTF-8")
        .body(token);
    let code = request(post, "code", 1024).await?;
    valid_code(&code).then_some(code).ok_or(INVALID)
}

#[tauri::command]
pub async fn read_share_code(value: String) -> Result<String, &'static str> {
    let key = if valid_code(&value) {
        "code"
    } else if valid_ref(&value) {
        "ref"
    } else {
        return Err("分享码或备份引用格式有误");
    };
    let get = client()?.get(ENDPOINT).query(&[(key, value)]);
    let token = request(get, "token", MAX_TOKEN + 1024).await?;
    (valid_token(&token) || (key == "code" && valid_ref(&token)))
        .then_some(token)
        .ok_or(INVALID)
}
