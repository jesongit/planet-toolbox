use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};

const MAX_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MARKET_AGENT: &str = concat!("planet-toolbox/", env!("CARGO_PKG_VERSION"));
static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();

// 只标记传输故障，重试和换期由各频道统一调度。不要将请求地址或响应体传给前端。
fn transient_failure() -> Value {
    serde_json::json!({"retryable": true})
}

fn transport_error(error: reqwest::Error) -> Value {
    if error.is_timeout() || error.is_connect() {
        return transient_failure();
    }
    "市场请求失败".into()
}

// The webview selects a public board, never a URL, header or query string.
#[tauri::command]
pub async fn read_market(section: String, fresh: bool) -> Result<Value, Value> {
    let url = match section.as_str() {
        "crops" if fresh => "https://xbgd.pid.im/api/market/crops?fresh=1",
        "crops" => "https://xbgd.pid.im/api/market/crops",
        "consignments" => "https://xbgd.pid.im/api/market/consignments",
        "shop" => "https://xbgd.pid.im/api/market/shop",
        _ => return Err("未知市场分类".into()),
    };
    let client = CLIENT
        .get_or_init(|| {
            Client::builder()
                .user_agent(MARKET_AGENT)
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化市场请求")?;
    let response = client.get(url).send().await.map_err(transport_error)?;
    read_response(response).await
}

async fn read_response(mut response: reqwest::Response) -> Result<Value, Value> {
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok());
        return Err(serde_json::json!({"status": 429, "retryAfter": retry}));
    }
    if !response.status().is_success() {
        return Err("市场服务暂不可用".into());
    }
    let mut bytes = Vec::new();
    // reqwest 的 chunk() 将断流包装为 Decode，此处只读取原始字节，JSON 校验失败不重试。
    while let Some(chunk) = response.chunk().await.map_err(|_| transient_failure())? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err("市场数据过大".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "市场数据格式异常".into())
}

#[cfg(test)]
mod tests;
