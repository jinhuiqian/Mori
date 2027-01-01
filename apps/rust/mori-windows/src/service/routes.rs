//! Native application queries and host-validated shelf commands. Commands
//! with UI consent, navigation or cross-device side effects keep their owner.
use super::{Event, Service, WriteRequest, MAX_COMMAND, PANEL_REPLY};
use crate::codec;
use serde_json::{json, Value};
use std::slice;

fn request(packet: &[u8], nonce: u32) -> Option<Vec<u8>> {
    if nonce == 0 || packet.len() > MAX_COMMAND {
        return None;
    }
    let mut envelope = codec::decode(packet)?;
    let method = envelope.get("method")?.as_str()?.to_owned();
    let mut args = envelope
        .get_mut("arguments")
        .map(Value::take)
        .unwrap_or_else(|| json!({}));
    if args.is_null() {
        args = json!({})
    }
    if !args.is_object() || (method != "launcher.workspace" && args.get("action").is_some()) {
        return None;
    }
    let mut context = None;
    match method.as_str() {
        "launcher.workspace"
            if args["action"] == "query"
                && matches!(args["scope"].as_str(), Some("clipboard" | "todo")) =>
        {
            let expected = &args["target"];
            let device = expected["deviceId"].as_str().filter(|v| !v.is_empty())?;
            let generation = expected["generation"].as_i64().filter(|v| *v > 0)?;
            context = Some(json!({"deviceId":device,"generation":generation}));
        }
        "launcher.snapshot"
        | "launcher.refresh"
        | "launcher.environmentList"
        | "fileSearch.open"
        | "fileSearch.status"
        | "fileSearch.query"
        | "fileSearch.close"
        | "favorites.quickList" => {}
        _ => return None,
    }
    let mut message =
        json!({"version":1,"id":format!("rust-panel-{nonce}"),"method":method,"arguments":args});
    if let Some(target) = context {
        message["context"] = target;
    }
    encode_request(&message)
}

// Called only by ShelfWindow after checking item IDs, drag ownership and
// the active file dialog. The method cannot be supplied in the payload.
fn shelf_request(packet: &[u8], nonce: u32) -> Option<Vec<u8>> {
    let args = codec::decode(packet)?;
    let tool = args.get("tool")?.as_str()?.trim();
    if tool.is_empty() || nonce == 0 {
        return None;
    }
    let prefix = if tool == "recentDrag" {
        "rust-drop-"
    } else {
        "rust-panel-"
    };
    encode_request(&json!({"version":1,"id":format!("{prefix}{nonce}"),
        "method":"launcher.shelfTool","arguments":args}))
}

fn encode_request(message: &Value) -> Option<Vec<u8>> {
    let data = serde_json::to_vec(message).ok()?;
    if data.len() > MAX_COMMAND
        || (data.len() > 65536 && std::str::from_utf8(&data).ok()?.encode_utf16().count() > 65536)
    {
        return None;
    }
    Some(data)
}

pub(super) fn decode(raw: &[u8]) -> Option<Event> {
    // System.Text.Json writes the top-level id before the payload. Skip
    // snapshots and all ordinary UI events without parsing their contents.
    let drag = raw.starts_with(br#"{"id":"rust-drop-"#);
    if !drag && !raw.starts_with(br#"{"id":"rust-panel-"#) {
        return None;
    }
    let mut reply: Value = serde_json::from_slice(raw).ok()?;
    let tag = reply
        .get("id")?
        .as_str()?
        .strip_prefix(if drag { "rust-drop-" } else { "rust-panel-" })?
        .parse::<u32>()
        .ok()?;
    if tag == 0 {
        return None;
    }
    let value = if reply.get("ok") == Some(&Value::Bool(true)) {
        let result = reply
            .get_mut("result")
            .filter(|v| v.is_object())
            .map(Value::take)
            .unwrap_or_else(|| json!({}));
        if drag {
            use base64::{engine::general_purpose::STANDARD, Engine};
            if let Some(encoded) = result.get("dataObject").and_then(Value::as_str) {
                if let Ok(data) = STANDARD.decode(encoded) {
                    if let Some(bytes) = codec::drop_reply(&result, &data) {
                        return Some(Event {
                            kind: PANEL_REPLY,
                            tag,
                            bytes,
                        });
                    }
                }
                // Keep the operation ID so the host can release a failed drag.
                let recovery = json!({"ok":true,"result":{"operation":result["operation"]}});
                return Some(Event {
                    kind: PANEL_REPLY,
                    tag,
                    bytes: codec::encode(&recovery),
                });
            }
        }
        let mut data = serde_json::Map::new();
        data.insert("ok".into(), true.into());
        data.insert("result".into(), result);
        Value::Object(data)
    } else {
        let why = reply
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("启动器操作未完成。");
        json!({"ok":false,"message":why})
    };
    Some(Event {
        kind: PANEL_REPLY,
        tag,
        bytes: codec::encode(&value),
    })
}

/// # Safety
/// The UI thread owns this service. The StandardMessageCodec request is lent
/// for this call only. A false return means nothing was enqueued.
#[no_mangle]
pub unsafe extern "C" fn mori_service_panel(
    service: &Service,
    data: *const u8,
    len: usize,
    nonce: u32,
) -> i32 {
    unsafe { route(service, data, len, nonce, request) }
}

#[no_mangle]
pub unsafe extern "C" fn mori_service_shelf(
    service: &Service,
    data: *const u8,
    len: usize,
    nonce: u32,
) -> i32 {
    unsafe { route(service, data, len, nonce, shelf_request) }
}

unsafe fn route(
    service: &Service,
    data: *const u8,
    len: usize,
    nonce: u32,
    prepare: fn(&[u8], u32) -> Option<Vec<u8>>,
) -> i32 {
    if data.is_null() || len == 0 || len > MAX_COMMAND {
        return 0;
    }
    let packet = unsafe { slice::from_raw_parts(data, len) };
    let Some(data) = prepare(packet, nonce) else {
        return 0;
    };
    let state = service.shared.lock();
    state
        .writer
        .as_ref()
        .is_some_and(|tx| tx.try_send(WriteRequest { data, ack: false }).is_ok()) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_search_keeps_device_scope_and_never_performs_an_action() {
        let mut value = json!({"method":"launcher.workspace","arguments":{"scope":"todo","action":"query",
            "target":{"deviceId":"test","generation":6,"name":"Phone"}}});
        let packet = request(&codec::encode(&value), 2).unwrap();
        let decoded: Value = serde_json::from_slice(&packet).unwrap();
        assert_eq!(
            decoded["context"],
            json!({"deviceId":"test","generation":6})
        );
        value["arguments"]["action"] = "copyTitle".into();
        assert!(request(&codec::encode(&value), 2).is_none());
    }

    #[test]
    fn drag_reply_preserves_binary_descriptor_and_operation() {
        let packet = codec::encode(&json!({"tool":"recentDrag","method":"launcher.launch"}));
        let value: Value = serde_json::from_slice(&shelf_request(&packet, 17).unwrap()).unwrap();
        assert_eq!(value["method"], "launcher.shelfTool");
        assert_eq!(value["id"], "rust-drop-17");
        let event = decode(
            br#"{"id":"rust-drop-17","ok":true,"result":{"operation":"xyz","dataObject":"AQID"}}"#,
        )
        .unwrap();
        assert!(event.bytes.windows(5).any(|w| w == [8, 3, 1, 2, 3]));
        assert!(event.bytes.windows(3).any(|w| w == b"xyz"));
        assert_eq!(event.tag, 17);
    }

    #[test]
    fn only_matching_read_requests_leave_the_main_route() {
        for method in [
            "launcher.launch",
            "launcher.environmentRun",
            "fileSearch.action",
            "launcher.workspace",
            "perform",
            "favorites.use",
            "files.sendPaths",
        ] {
            assert!(request(&codec::encode(&json!({"method":method})), 1).is_none());
        }
        let data = codec::encode(
            &json!({"method":"fileSearch.query","arguments":{"text":"合同📁","view":"v-7"}}),
        );
        let req: Value = serde_json::from_slice(&request(&data, 45).unwrap()).unwrap();
        assert_eq!(req["id"], "rust-panel-45");
        assert_eq!(req["arguments"]["view"], "v-7");
        assert_eq!(req["arguments"]["text"], "合同📁");
        assert!(decode(br#"{"type":"event","payload":{"id":"rust-panel-2"}}"#).is_none());
        let response = decode(br#"{"id":"rust-panel-45","ok":true,"result":{"rows":[]}}"#).unwrap();
        assert_eq!(response.tag, 45);
        assert_eq!(
            codec::decode(&response.bytes).unwrap(),
            json!({"ok":true,"result":{"rows":[]}})
        );
    }
}
