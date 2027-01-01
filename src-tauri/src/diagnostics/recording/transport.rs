use super::pace;
use reqwest::{header, redirect, retry, Client};
use std::time::SystemTime;

const URL: &str = "https://bot.posase.net/api/toolbox/diagnostics";
#[derive(Debug)]
pub(super) struct Failure {
    pub code: &'static str,
    pub message: &'static str,
    pub retry_after: Option<u64>,
}
impl Failure {
    pub fn local() -> Self {
        Self {
            code: "encode_failed",
            message: "生成诊断报告失败，请检查版本和时间",
            retry_after: None,
        }
    }
    fn unknown() -> Self {
        Self {
            code: "unconfirmed",
            message: "上传结果未确认，请核对后重试",
            retry_after: Some(0),
        }
    }
    fn network(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self {
                code: "response_timeout",
                message: "等待上传响应超时，结果未确认",
                retry_after: Some(0),
            }
        } else if e.is_connect() {
            Self {
                code: "connect_failed",
                message: "无法连接 ZBot，请检查网络",
                retry_after: Some(0),
            }
        } else {
            Self::unknown()
        }
    }
    fn status(status: u16, wait: Option<u64>) -> Self {
        let (code, message, retry_after) = match status {
            400 => (
                "invalid_request",
                "诊断数据未通过校验，请检查工具箱版本",
                None,
            ),
            403 => ("https_required", "服务拒绝请求，请检查 HTTPS 网关", None),
            405 | 415 => ("unsupported_request", "服务不支持此上传请求", None),
            408 => ("request_timeout", "服务接收报告超时", Some(0)),
            409 => ("request_id_conflict", "报告标识冲突，已停止上传", None),
            413 => ("payload_too_large", "报告超过服务接收上限", None),
            422 => ("unsupported_schema", "诊断协议不兼容，请检查更新", None),
            429 => ("rate_limited", "上传过于频繁，请稍后重试", Some(60)),
            503 => (
                "service_unavailable",
                "服务暂时无法接收，请稍后重试",
                Some(60),
            ),
            502 | 504 => ("gateway_error", "网关异常，上传结果未确认", Some(0)),
            300..=399 => ("redirect_refused", "已拒绝上传重定向，请检查网关", None),
            400..=499 => ("rejected", "服务拒绝报告，请检查网关及客户端版本", None),
            _ => ("unconfirmed", "上传结果未确认，请核对后重试", Some(0)),
        };
        Self {
            code,
            message,
            retry_after: retry_after.map(|v| v.max(wait.unwrap_or(0))),
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    success: bool,
    report_id: String,
    duplicate: bool,
}
fn receipt(bytes: &[u8]) -> Result<String, Failure> {
    let r: Receipt = serde_json::from_slice(bytes).map_err(|_| Failure::unknown())?;
    let _ = r.duplicate;
    if r.success
        && r.report_id.strip_prefix("XJ-").is_some_and(|s| {
            s.len() == 8
                && s.bytes()
                    .all(|b| b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(&b))
        })
    {
        Ok(r.report_id)
    } else {
        Err(Failure::unknown())
    }
}
fn delay(s: &str) -> Option<u64> {
    s.parse().ok().or_else(|| {
        httpdate::parse_http_date(s)
            .ok()?
            .duration_since(SystemTime::now())
            .ok()
            .map(|d| d.as_secs() + 1)
    })
}
fn request(body: Vec<u8>) -> Result<reqwest::RequestBuilder, Failure> {
    let client = Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .referer(false)
        .connect_timeout(pace::CONNECT)
        .timeout(pace::REQUEST)
        .build()
        .map_err(Failure::network)?;
    Ok(client
        .post(URL)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body))
}
pub(super) async fn send(body: &[u8]) -> Result<String, Failure> {
    let mut response = request(body.to_vec())?
        .send()
        .await
        .map_err(Failure::network)?;
    let status = response.status().as_u16();
    if status != 200 {
        let wait = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|h| delay(h.to_str().ok()?));
        return Err(Failure::status(status, wait));
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(Failure::network)? {
        if data.len() + chunk.len() > 4096 {
            return Err(Failure::unknown());
        }
        data.extend_from_slice(&chunk);
    }
    receipt(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anonymous_fixed_endpoint() {
        let r = request(vec![42]).unwrap().build().unwrap();
        assert_eq!(
            r.url().as_str(),
            "https://bot.posase.net/api/toolbox/diagnostics"
        );
        assert_eq!(r.method(), "POST");
        assert_eq!(r.headers().len(), 1);
        assert_eq!(r.headers()["content-type"], "application/json");
        assert_eq!(r.body().unwrap().as_bytes(), Some(&[42u8][..]));
    }
    #[test]
    fn require_committed_receipt() {
        for duplicate in [true, false] {
            let data =
                serde_json::json!({"success":true,"report_id":"XJ-8K3M7P2Q","duplicate":duplicate});
            assert_eq!(receipt(data.to_string().as_bytes()).unwrap(), "XJ-8K3M7P2Q");
        }
        for bad in [
            "<html>OK</html>",
            r#"{"success":true}"#,
            r#"{"success":false,"report_id":"XJ-8K3M7P2Q","duplicate":false}"#,
            r#"{"success":true,"report_id":"XJ-8K3M7P20","duplicate":false}"#,
        ] {
            assert!(receipt(bad.as_bytes()).is_err());
        }
        for status in [301, 400, 403, 405, 409, 413, 415, 422] {
            assert_eq!(Failure::status(status, Some(1)).retry_after, None);
        }
        assert_eq!(Failure::status(429, Some(120)).retry_after, Some(120));
        assert_eq!(Failure::status(503, None).retry_after, Some(60));
    }
}
