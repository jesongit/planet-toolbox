use super::*;
use std::sync::atomic::AtomicBool;

fn fixture(files: Package) -> Panel {
    Panel {
        id: 7,
        start: Instant::now(),
        label: "local-panel-7".into(),
        session: 0,
        files,
        catalog: json!([{"name":"示例","id":1,"cat":"昆虫","icon":"","qualityRank":1}]),
        ready: false,
        sent_catalog: false,
        pinned: true,
        opacity: 88,
        expanded_height: None,
        layout: None,
        sequence: 0,
        world: 0,
        code: None,
        last: waiting(),
    }
}

#[test]
fn check_display_fields_and_roles() {
    assert!(valid_uid("001234567"));
    assert!(!valid_uid("000000000"));
    assert!(!valid_uid("00123456x"));
    assert!(valid_code("TEST0001"));
    assert!(!valid_code("TEST0001 "));
    assert!(!valid_catalog(
        &json!([{"name":"名称","id":123,"icon":"https://invalid.test/"}])
    ));
    assert!(valid_catalog(&json!([{"name":"名称","id":123,"icon":""}])));
}

fn test_panel() -> Panel {
    fixture(
        serde_json::from_value(json!({
            "id":"example","api":1,"version":"1.0.0","script":"","style":""
        }))
        .unwrap(),
    )
}

#[test]
fn creature_copy_resolves_only_the_current_instance_and_catalog_name() {
    let mut panel = test_panel();
    panel.catalog = json!([{"id":1,"name":"三色锦鲤"},{"id":2,"name":"白金鱼"}]);
    panel.last = json!({"entities":[
        {"id":1,"key":"second","star":2},
        {"id":1,"key":"first","name":"ignored"}
    ]});
    let mut selection = json!({"field":"creature","world":0,"id":1,"key":"first","name":"ignored"});
    assert_eq!(panel.copy_text(&selection).unwrap(), "三色锦鲤");
    selection["id"] = json!(2);
    assert!(panel.copy_text(&selection).is_err());
    selection["id"] = json!(1);
    panel.last["entities"][1]["key"] = json!("gone");
    assert!(panel.copy_text(&selection).is_err());
    panel.last["entities"][0]["key"] = json!("first");
    panel.last["entities"][1]["key"] = json!("first");
    assert!(panel.copy_text(&selection).is_err());
    panel.last["entities"][0]["key"] = json!("another");
    let current = panel.last.clone();
    panel.reset();
    assert!(panel.copy_text(&selection).is_err());
    panel.last = current;
    assert!(panel.copy_text(&selection).is_err());
    selection["world"] = json!(panel.world);
    assert_eq!(panel.copy_text(&selection).unwrap(), "三色锦鲤");
    panel.catalog[1]["id"] = json!(1);
    assert!(panel.copy_text(&selection).is_err());
    panel.catalog = json!([{"id":1,"name":"换\n行"}]);
    assert!(panel.copy_text(&selection).is_err());
    panel.catalog = json!([]);
    assert!(panel.copy_text(&selection).is_err());
}

#[cfg(local_module)]
#[test]
fn discard_previous_world_and_session_data() {
    let mut panel = test_panel();
    let first = json!({"host":{"uid":"001234567","nick":"甲"},"entities":[]});
    let (old, uid) = panel.accept(&first).unwrap();
    let selection = json!({"world":old,"field":"uid"});
    assert_eq!(panel.copy_text(&selection).unwrap(), "001234567");
    assert!(panel
        .copy_text(&json!({"world":old,"field":"starCode"}))
        .is_err());
    assert!(panel
        .copy_text(&json!({"world":old,"field":"other"}))
        .is_err());
    assert!(panel.accept(&first).is_none());
    panel.reset();
    assert!(!panel.resolve(old, &uid, Some("TEST0001".into())));
    let (new, _) = panel.accept(&first).unwrap();
    assert!(panel.resolve(new, &uid, Some("TEST0002".into())));
    assert!(panel.accept(&first).is_none());
    assert_eq!(panel.last["host"]["starCode"], "TEST0002");
    panel.accept(&json!({"host":{"uid":"001234568","starCode":"TEST0003"}}));
    assert!(panel.copy_text(&selection).is_err());
    assert!(panel
        .copy_text(&json!({"field":"uid","world":new}))
        .is_err());
    assert_eq!(
        panel
            .copy_text(&json!({"world":panel.world,"field":"starCode"}))
            .unwrap(),
        "TEST0003"
    );
    assert!(!panel.resolve(new, &uid, Some("TEST0004".into())));
    assert_eq!(panel.last["host"]["starCode"], "TEST0003");
    assert!(panel.update().is_none());
    panel.ready = true;
    assert!(panel.update().unwrap().contains("catalog"));
    assert!(!panel.update().unwrap().contains("catalog"));
    panel.reset();
    assert!(!panel.update().unwrap().contains("TEST0003"));
}

// The smoke test exercises the host bridge with its own page and isolated profile.
const TEST_VIEW: &str = r#"
    window.toolbox.subscribe(async frame => {
        let blocked = false;
        try { await window.__TAURI_INTERNALS__.invoke("local_panel_available") }
        catch { blocked = true }
        await window.toolbox.action("copy", frame.entities[0])
        const ready = blocked && frame.type === "frame" && frame.catalog[0].name === "示例"
            && frame.host.uid === "001234567" && document.documentElement.style.opacity === "0.88"
        await window.toolbox.action("probe", ready)
    })
"#;

static VERIFIED: AtomicBool = AtomicBool::new(false);
#[tauri::command]
async fn local_panel_action(window: WebviewWindow, action: String, value: Value) -> Result {
    if action == "ready" {
        let script = with_panel(|p| {
            p.last = json!({"type":"frame","host":{"uid":"001234567"},"entities":[
                {"id":1,"key":"1/2/3"}
            ]});
            p.ready = true;
            Ok(p.update().unwrap())
        })?;
        window.eval(&script).map_err(|_| "window")?;
    } else if action == "copy" {
        // Exercise real IPC and native lookup without touching the user's clipboard.
        let text = with_panel(|p| p.copy_text(&value))?;
        if value["field"] != "creature" || text != "示例" {
            return Err("invalid");
        }
    } else if action == "probe" {
        VERIFIED.store(value == true, Ordering::Release);
        window.app_handle().exit(0);
    }
    Ok(())
}
#[test]
#[ignore = "单独运行隔离 WebView2 验证"]
fn isolated_webview() {
    let mut panel = test_panel();
    panel.files.script = TEST_VIEW.into();
    panel.files.style = "body { margin: 0 }".into();
    let label = panel.label.clone();
    *PANEL.lock().unwrap() = Some(panel);
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "im.pid.xbgd.toolbox.test.panel".into();
    let app = register(tauri::Builder::default().any_thread())
        .invoke_handler(restrict(tauri::generate_handler![
            local_panel_action,
            super::local_panel_available
        ]))
        .setup(move |app| {
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let main = WebviewWindowBuilder::new(
                    &handle,
                    "main",
                    WebviewUrl::External("about:blank".parse().unwrap()),
                )
                .additional_browser_args(browser_args(&handle))
                .data_directory(std::env::temp_dir().join("panel-test-webview"))
                .visible(false)
                .focused(false)
                .build();
                if let Err(e) = main {
                    eprintln!("main window creation failed: {e}");
                    handle.exit(2);
                    return;
                }
                if let Err(e) = build(&handle, &label, true, None) {
                    eprintln!("window creation failed: {e}");
                    handle.exit(3);
                }
                std::thread::sleep(Duration::from_secs(12));
                if !VERIFIED.load(Ordering::Acquire) {
                    handle.exit(4);
                }
            });
            Ok(())
        })
        .build(context)
        .unwrap();
    let exit = app.run_return(|_, _| {});
    assert_eq!(exit, 0);
    assert!(VERIFIED.load(Ordering::Acquire));
}
