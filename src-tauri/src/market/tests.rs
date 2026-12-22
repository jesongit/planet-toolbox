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
fn only_fixed_public_urls_allow_manual_refresh() {
    for (section, suffix) in [
        ("crops", "crops"),
        ("consignments", "consignments?view=all"),
        ("shop", "shop"),
    ] {
        let url = format!("https://xbgd.pid.im/api/market/{suffix}");
        let separator = if suffix.contains('?') { '&' } else { '?' };
        assert_eq!(market_url(section, false).unwrap(), url);
        assert_eq!(
            market_url(section, true).unwrap(),
            format!("{url}{separator}fresh=1")
        );
    }
    assert!(market_url("consignments?view=recent", false).is_err());
}

#[test]
fn only_explicit_unsupported_view_identifies_an_old_site() {
    tauri::async_runtime::block_on(async {
        let old = r#"{"error":{"code":"INVALID_FIELD","field":"view","message":"private"}}"#;
        let error = read_response("consignments", response(400, old))
            .await
            .unwrap_err();
        assert_eq!(error, json!({"status":400,"unsupportedView":true}));
        for (section, status, body) in [
            ("shop", 400, old),
            ("consignments", 403, old),
            ("consignments", 400, "bad json"),
            (
                "consignments",
                400,
                r#"{"error":{"code":"INVALID_FIELD","field":"fresh"}}"#,
            ),
            (
                "consignments",
                400,
                r#"{"error":{"code":"INVALID_REQUEST","field":"view"}}"#,
            ),
        ] {
            assert_eq!(
                read_response(section, response(status, body)).await,
                Err(json!("市场服务暂不可用"))
            );
        }
    });
}

#[test]
fn only_full_consignments_can_exceed_eight_mib() {
    tauri::async_runtime::block_on(async {
        let mut full = br#"{"listings":[]}"#.to_vec();
        full.resize(MAX_BYTES + 1, b' ');
        assert_eq!(
            read_response("consignments", response(200, full)).await,
            Ok(json!({"listings":[]}))
        );
        let large = response(200, vec![0u8; MAX_CONSIGNMENT_BYTES + 1]);
        assert_eq!(
            read_response("consignments", large).await,
            Err(json!("市场数据过大"))
        );
    });
}

#[test]
fn only_transport_failures_hint_an_early_retry() {
    tauri::async_runtime::block_on(async {
        assert_eq!(transient_failure(), json!({"retryable":true}));
        let limited = read_response("consignments", response(429, ""))
            .await
            .unwrap_err();
        assert_eq!(limited, json!({"status":429,"retryAfter":"90"}));
        for invalid in [
            response(403, ""),
            response(503, ""),
            response(200, "bad json"),
            response(200, vec![0u8; MAX_BYTES + 1]),
        ] {
            assert!(read_response("shop", invalid)
                .await
                .unwrap_err()
                .is_string());
        }
        let valid = read_response("consignments", response(200, r#"{"listings":[]}"#))
            .await
            .unwrap();
        assert_eq!(valid, json!({"listings":[]}));
    });
}

#[test]
fn market_reads_and_consecutive_posts_reuse_one_connection() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    // 只接受一个本机连接，不发送任何真实商品或个人资料。
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        for method in ["GET", "POST", "POST"] {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(method));
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .unwrap();
        }
    });
    tauri::async_runtime::block_on(async {
        for method in [
            reqwest::Method::GET,
            reqwest::Method::POST,
            reqwest::Method::POST,
        ] {
            let response = market_client()
                .unwrap()
                .request(method, &url)
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .unwrap();
            assert_eq!(response.text().await.unwrap(), "{}");
        }
    });
    server.join().unwrap();
}
