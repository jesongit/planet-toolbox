use super::*;
use reqwest::{Client, Response, Url};
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

pub(crate) async fn client() -> Result<&'static Client> {
    static CLIENT: tokio::sync::OnceCell<Client> = tokio::sync::OnceCell::const_new();
    CLIENT
        .get_or_try_init(|| async {
            Client::builder()
                .https_only(true)
                .connect_timeout(Duration::from_secs(5))
                .read_timeout(Duration::from_secs(15))
                .user_agent("planet-toolbox-updater")
                .referer(false)
                .redirect(reqwest::redirect::Policy::custom(|a| {
                    if a.previous().len() < 5
                        && a.previous().first().and_then(Url::host_str) == Some("github.com")
                        && a.url().scheme() == "https"
                        && a.url().port().is_none()
                        && a.url().username().is_empty()
                        && a.url().password().is_none()
                        && matches!(
                            a.url().host_str(),
                            Some(
                                "release-assets.githubusercontent.com"
                                    | "objects.githubusercontent.com"
                            )
                        )
                    {
                        a.follow()
                    } else {
                        a.stop()
                    }
                }))
                .build()
                .map_err(|_| "无法初始化更新连接".into())
        })
        .await
}

// 同一主机的其他请求也遵守退避期，期间可立即尝试其他节点。
fn delay(value: &str) -> Duration {
    if let Ok(seconds) = value.parse() {
        return Duration::from_secs(seconds);
    }
    httpdate::parse_http_date(value)
        .map(|at| at.duration_since(SystemTime::now()).unwrap_or_default())
        .unwrap_or(Duration::from_secs(60))
}

pub(crate) async fn response(url: &str, timeout: u64) -> Result<Response> {
    static BACKOFF: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let backoff = BACKOFF.get_or_init(Default::default);
    let url = Url::parse(url).map_err(|_| "无效的分发地址")?;
    let host = url.host_str().ok_or("无效的分发主机")?.to_owned();
    {
        let mut map = backoff.lock().unwrap();
        map.retain(|_, until| *until > Instant::now());
        if map.contains_key(&host) {
            return Err("分发节点限流".into());
        }
    }
    let res = client()
        .await?
        .get(url)
        .timeout(Duration::from_secs(timeout))
        .send()
        .await
        .map_err(network)?;
    match res.status().as_u16() {
        200 => Ok(res),
        429 => {
            let wait = delay(
                res.headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            );
            let until = Instant::now() + wait.min(Duration::from_secs(86400 * 365));
            backoff
                .lock()
                .unwrap()
                .entry(host)
                .and_modify(|t| *t = (*t).max(until))
                .or_insert(until);
            Err("分发节点限流".into())
        }
        404 => Err("分发节点文件不可用".into()),
        _ => Err("分发节点响应异常".into()),
    }
}

pub(crate) fn network(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "分发请求超时"
    } else {
        "分发连接失败"
    }
    .into()
}

pub(super) async fn bytes(
    url: &str,
    limit: u64,
    seconds: u64,
    mut progress: impl FnMut(u64),
) -> Result<Vec<u8>> {
    let mut res = response(url, seconds).await?;
    if res.content_length().is_some_and(|n| n > limit) {
        return Err("分发文件过大".into());
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(network)? {
        if (data.len() + chunk.len()) as u64 > limit {
            return Err("分发文件过大".into());
        }
        data.extend_from_slice(&chunk);
        progress(data.len() as u64);
    }
    Ok(data)
}

#[cfg(test)]
#[test]
fn retry_after_handles_seconds_dates_and_invalid_values() {
    assert_eq!(delay("30").as_secs(), 30);
    assert_eq!(delay("Sun, 06 Nov 1994 08:49:37 GMT"), Duration::ZERO);
    assert_eq!(delay("").as_secs(), 60);
}
