use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};

const MAX_BYTES: usize = 8 * 1024 * 1024;
// 全量寄售约两万条时可能超过 8 MiB，其他频道仍使用原限制。
const MAX_CONSIGNMENT_BYTES: usize = 16 * 1024 * 1024;
const MARKET_AGENT: &str = concat!("planet-toolbox/", env!("CARGO_PKG_VERSION"));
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
fn market_url(section: &str, fresh: bool) -> Result<&'static str, Value> {
    Ok(match section {
        "crops" if fresh => "https://xbgd.pid.im/api/market/crops?fresh=1",
        "crops" => "https://xbgd.pid.im/api/market/crops",
        "consignments" if fresh => "https://xbgd.pid.im/api/market/consignments?view=all&fresh=1",
        "consignments" => "https://xbgd.pid.im/api/market/consignments?view=all",
        "shop" if fresh => "https://xbgd.pid.im/api/market/shop?fresh=1",
        "shop" => "https://xbgd.pid.im/api/market/shop",
        _ => return Err("未知市场分类".into()),
    })
}

// 同一市场的查询和上架共用连接池，请求头和超时由各自的请求设置。
pub(crate) fn market_client() -> Result<&'static Client, &'static str> {
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .user_agent(MARKET_AGENT)
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化市场请求")
}

#[tauri::command]
pub async fn read_market(section: String, fresh: bool) -> Result<Value, Value> {
    let url = market_url(&section, fresh)?;
    let response = market_client()?
        .get(url)
        .send()
        .await
        .map_err(transport_error)?;
    read_response(&section, response).await
}

async fn read_response(section: &str, response: reqwest::Response) -> Result<Value, Value> {
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok());
        return Err(serde_json::json!({"status": 429, "retryAfter": retry}));
    }
    if section == "consignments" && response.status() == reqwest::StatusCode::BAD_REQUEST {
        // 旧站不支持 view=all；禁止回退到只含最近 200 条的列表。
        if let Ok(body) = read_json(response, 4096).await {
            let error = &body["error"];
            if error["code"] == "INVALID_FIELD" && error["field"] == "view" {
                return Err(serde_json::json!({"status": 400, "unsupportedView": true}));
            }
        }
        return Err("市场服务暂不可用".into());
    }
    if !response.status().is_success() {
        return Err("市场服务暂不可用".into());
    }
    let limit = if section == "consignments" {
        MAX_CONSIGNMENT_BYTES
    } else {
        MAX_BYTES
    };
    read_json(response, limit).await
}

async fn read_json(mut response: reqwest::Response, limit: usize) -> Result<Value, Value> {
    let mut bytes = Vec::new();
    // reqwest 的 chunk() 将断流包装为 Decode，此处只读取原始字节，JSON 校验失败不重试。
    while let Some(chunk) = response.chunk().await.map_err(|_| transient_failure())? {
        if chunk.len() > limit - bytes.len() {
            return Err("市场数据过大".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "市场数据格式异常".into())
}

#[cfg(test)]
mod tests;
