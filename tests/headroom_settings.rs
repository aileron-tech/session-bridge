#[path = "lan/common.rs"]
mod common;

use common::{AdminPage, Node};
use serde_json::json;
use session_bridge::protocol::Request;

/* REQ-028: #54 saves threshold changes without replacing existing Run settings. */
#[tokio::test]
async fn threshold_save_preserves_other_run_settings_and_rejects_bad_limits() {
    let mut node = Node::new("headroom-settings", None);
    node.start().await;
    let page = AdminPage::open(&node).await;
    let before = page.ok(json!({"method": "spawn_settings"})).await;
    let saved = page
        .ok(json!({"method": "save_spawn_settings", "headroom": {
            "load_percent": 125, "cpu_percent": 80, "memory_available": 1234, "disk_free": 5678
        }}))
        .await;
    assert_eq!(saved["headroom"]["disk_free"], 5678);
    assert_eq!(saved["terminal"], before["terminal"]);
    assert_eq!(saved["claude"], before["claude"]);
    assert_eq!(saved["codex"], before["codex"]);
    let (_, rejected) = page
        .call(json!({"method": "save_spawn_settings", "headroom": {
            "load_percent": 0, "cpu_percent": 80, "memory_available": 1234, "disk_free": 5678
        }}))
        .await;
    assert_eq!(rejected["result"], "error");
    let after = page.ok(json!({"method": "spawn_settings"})).await;
    assert_eq!(after["headroom"], saved["headroom"]);
    let status = serde_json::to_value(node.rpc(Request::Status).await).unwrap();
    assert_eq!(status["headroom"]["thresholds"]["disk_free"], 5678);
    assert!(status["headroom"]["passes"].is_boolean(), "{status}");
}
