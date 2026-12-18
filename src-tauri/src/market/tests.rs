use super::*;
use serde_json::json;

// 仅合成 HTTP 响应，不联网、不触发市场写入。
fn response(status: u16, bytes: impl Into<reqwest::Body>) -> reqwest::Response {
    let body: reqwest::Body = bytes.into();
    tauri::http::Response::builder()
        .status(status)
        .header("Retry-After", "90")
        .body(body)
        .unwrap()
        .into()
}

#[test]
fn only_transport_failures_hint_an_early_retry() {
    tauri::async_runtime::block_on(async {
        assert_eq!(transient_failure(), json!({"retryable":true}));
        let limited = read_response(response(429, "")).await.unwrap_err();
        assert_eq!(limited, json!({"status":429,"retryAfter":"90"}));
        for invalid in [
            response(403, ""),
            response(503, ""),
            response(200, "bad json"),
            response(200, vec![0u8; MAX_BYTES + 1]),
        ] {
            assert!(read_response(invalid).await.unwrap_err().is_string());
        }
        let valid = read_response(response(200, r#"{"listings":[]}"#))
            .await
            .unwrap();
        assert_eq!(valid, json!({"listings":[]}));
    });
}
