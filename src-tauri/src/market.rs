use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};

const MAX_BYTES: usize = 8 * 1024 * 1024;
static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();

// The webview selects a public board, never a URL, header or query string.
#[tauri::command]
pub async fn read_market(section: String, fresh: bool) -> Result<Value, &'static str> {
    let url = match section.as_str() {
        "crops" if fresh => "https://xbgd.pid.im/api/market/crops?fresh=1",
        "crops" => "https://xbgd.pid.im/api/market/crops",
        "consignments" => "https://xbgd.pid.im/api/market/consignments",
        "shop" => "https://xbgd.pid.im/api/market/shop",
        _ => return Err("未知市场分类"),
    };
    let client = CLIENT
        .get_or_init(|| {
            Client::builder()
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化市场请求")?;
    let mut response = client.get(url).send().await.map_err(|_| "市场请求失败")?;
    if !response.status().is_success() {
        return Err("市场服务暂不可用");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "读取市场数据失败")? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err("市场数据过大");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "市场数据格式异常")
}
