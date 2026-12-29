//! Keep incident samples independently of the high-volume performance log.
//! Retain the surrounding steps and blocked counts for the affected feature only.
use serde_json::Value;

pub(super) fn retain_incidents(sample: &mut Value) -> bool {
    let Some(actions) = sample["actions"].as_object_mut() else {
        return false;
    };
    actions.retain(|name, action| {
        let failed = action["events"].as_array().is_some_and(|events| {
            events.iter().any(|e| {
                let reason = e["reason"].as_str().unwrap_or_default();
                match e["event"].as_str() {
                    Some("timeout" | "stalled") if name == "capture_flow" => true,
                    Some("rejected" | "input_failed" | "failed" | "error") => true,
                    Some("stop") => !matches!(
                        reason,
                        "manual_stop"
                            | "cancelled"
                            | "enhanced_qq_cancelled"
                            | "enhanced_qq_disabled"
                            | "complete"
                            | "completed"
                            | "visible_rows_complete"
                            | "disabled"
                    ),
                    Some("end") => !matches!(
                        reason,
                        "rod"
                            | "idle"
                            | "caught"
                            | "manual"
                            | "manual_input"
                            | "left_down"
                            | "left_up"
                            | "left_held"
                    ),
                    Some("start" | "change") if name == "feed" => {
                        matches!(reason, "digit_rejected" | "no_food" | "conflict")
                    }
                    Some("result" | "skip") => {
                        reason.ends_with("_failed")
                            || reason.ends_with("_timeout")
                            || reason.ends_with("_uncertain")
                    }
                    _ => false,
                }
            })
        });
        failed
            || (!matches!(name.as_str(), "capture" | "experience")
                && action["blocked"].as_object().is_some_and(|reasons| {
                    reasons.keys().any(|k| {
                        matches!(
                            k.as_str(),
                            "failed"
                                | "partial"
                                | "timeout"
                                | "click_failed"
                                | "capture_failed"
                                | "ingredients_changed"
                                | "reward_missing"
                        )
                    })
                }))
    });
    !actions.is_empty()
}

#[test]
fn only_impacted_features_and_their_context_are_retained() {
    use serde_json::json;
    let mut sample = json!({"actions":{
        "shop_buy":{"events":[{"event":"plan"},{"event":"stop","reason":"quantity_timeout"}]},
        "backpack":{"events":[{"event":"stop","reason":"detail_timeout"}]},
        "visit":{"events":[{"event":"stop","reason":"manual_stop"}]},
        "feed":{"events":[{"event":"stop","reason":"fresh_frame_timeout"}]},
        "reel":{"events":[{"event":"end","reason":"frame_timeout"}]},
        "alt_f":{"events":[{"event":"rejected","reason":"busy"}]},
        "dialogue":{"blocked":{"click_failed":1}},
        "capture":{"blocked":{"failed":1}},
        "experience":{"blocked":{"focus":17}},
        "gather":{"events":[{"event":"complete"}]}
    }});
    assert!(retain_incidents(&mut sample));
    let actions = &sample["actions"];
    assert_eq!(actions.as_object().unwrap().len(), 6);
    assert_eq!(actions["shop_buy"]["events"][0]["event"], "plan");
    assert!(actions["capture"].is_null() && actions["visit"].is_null());
    let mut normal = json!({"actions":{
        "backpack":{"events":[{"event":"stop","reason":"visible_rows_complete"}]},
        "reel":{"events":[{"event":"end","reason":"rod"}]},
        "feed":{"events":[{"event":"stop","reason":"disabled"}]}
    }});
    assert!(!retain_incidents(&mut normal));
}
