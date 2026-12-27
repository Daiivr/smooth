//! Logitech LIGHTSPEED batteries, as reported by the local G HUB agent.
//! Read a snapshot on a worker. A sleeping mouse or a closed agent has no reading.
use serde_json::{json, Value};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::{w, GUID};
use windows::Win32::Networking::WinHttp::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub name: String,
    pub percent: u8,
    pub charging: bool,
}

fn flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) if n.as_u64() == Some(1) => Some(true),
        Value::Number(n) if n.as_u64() == Some(0) => Some(false),
        Value::String(s) if s == "1" || s.eq_ignore_ascii_case("true") => Some(true),
        Value::String(s) if s == "0" || s.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

fn mouse(list: &Value) -> Option<(String, &str)> {
    list["deviceInfos"]
        .as_array()?
        .iter()
        .filter_map(|d| {
            if d["deviceType"] != "MOUSE" || d["state"] != "ACTIVE" || flag(&d["capabilities"]["hasBatteryStatus"]) != Some(true) {
                return None;
            }
            let id = match &d["id"] {
                Value::String(id) if !id.is_empty() && id.len() <= 128 && !id.contains(['/', '?', '#']) => id.clone(),
                Value::Number(n) => n.as_u64()?.to_string(),
                _ => return None,
            };
            let name = ["givenName", "extendedDisplayName", "displayName"].into_iter().filter_map(|k| d[k].as_str()).find(|s| !s.trim().is_empty()).unwrap_or("Logitech");
            Some((id, name))
        })
        .max_by_key(|(_, name)| name.to_ascii_uppercase().contains("PRO X SUPERLIGHT"))
}

fn battery(name: &str, state: &Value) -> Option<Battery> {
    let percent = match &state["percentage"] {
        Value::String(s) => s.parse::<u8>().ok()?,
        v => u8::try_from(v.as_u64()?).ok()?,
    };
    let charging = flag(&state["charging"])?;
    (percent <= 100).then(|| Battery { name: name.into(), percent, charging })
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// G HUB can send other events between a request and its reply. Bound both
/// the wait and the total number of bytes accepted, including those events.
fn get(socket: &Handle, path: &str, until: Instant) -> Option<Value> {
    let message = json!({"msgId": format!("{:?}", GUID::new().ok()?), "verb": "GET", "path": path}).to_string();
    if unsafe { WinHttpWebSocketSend(socket.0, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, Some(message.as_bytes())) } != 0 {
        return None;
    }
    let mut reply = Vec::new();
    let mut buf = [0u8; 8192];
    let mut left = 1usize << 20;
    while Instant::now() < until {
        let mut kind = WINHTTP_WEB_SOCKET_BUFFER_TYPE::default();
        let mut n = 0;
        let result = unsafe { WinHttpWebSocketReceive(socket.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, &mut kind) };
        if result != 0 || !matches!(kind, WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE | WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE) {
            return None;
        }
        left = left.checked_sub(n as usize)?;
        reply.extend_from_slice(&buf[..n as usize]);
        if kind == WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE {
            let mut msg: Value = serde_json::from_slice(&reply).ok()?;
            if msg["path"] == path {
                return Some(msg.get_mut("payload")?.take());
            }
            reply.clear();
        }
    }
    None
}

pub fn read() -> Option<Battery> {
    let until = Instant::now() + Duration::from_secs(4);
    // Keep the connection local even if another program is listening on this port.
    let disabled = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES;
    let headers: Vec<u16> = "Origin: file://\r\nSec-WebSocket-Protocol: json\r\n".encode_utf16().collect();
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Smooth"), WINHTTP_ACCESS_TYPE_NO_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 500, 500, 1000, 1500).ok()?;
        let host = Handle::new(WinHttpConnect(session.0, w!("127.0.0.1"), 9010, 0))?;
        let request = Handle::new(WinHttpOpenRequest(host.0, w!("GET"), w!("/"), None, None, std::ptr::null(), WINHTTP_OPEN_REQUEST_FLAGS(0)))?;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disabled.to_ne_bytes())).ok()?;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None).ok()?;
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let socket = Handle::new(WinHttpWebSocketCompleteUpgrade(request.0, None))?;
        drop(request);
        let list = get(&socket, "/devices/list", until)?;
        let (id, name) = mouse(&list)?;
        let state = get(&socket, &format!("/battery/{id}/state"), until)?;
        let _ = WinHttpWebSocketShutdown(socket.0, 1000, None, 0);
        battery(name, &state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_connected_mouse_with_a_battery() {
        let mut list = json!({"deviceInfos":[
            {"id":1, "deviceType":"KEYBOARD", "state":"ACTIVE", "capabilities":{"hasBatteryStatus":true}},
            {"id":"2", "deviceType":"MOUSE", "state":"ACTIVE", "capabilities":{"hasBatteryStatus":false}},
            {"id":"3", "deviceType":"MOUSE", "state":"INACTIVE", "displayName":"PRO X SUPERLIGHT", "capabilities":{"hasBatteryStatus":true}}
        ]});
        assert!(mouse(&list).is_none());
        list["deviceInfos"][1]["capabilities"]["hasBatteryStatus"] = json!("true");
        assert_eq!(mouse(&list), Some(("2".into(), "Logitech")));
        list["deviceInfos"][2]["state"] = json!("ACTIVE");
        assert_eq!(mouse(&list), Some(("3".into(), "PRO X SUPERLIGHT")));
    }

    #[test]
    fn battery_accepts_strings_and_rejects_invalid_readings() {
        assert_eq!(battery("Test", &json!({"percentage":0, "charging":false})), Some(Battery { name: "Test".into(), percent: 0, charging: false }));
        assert_eq!(battery("Test", &json!({"percentage":"100", "charging":"1"})), Some(Battery { name: "Test".into(), percent: 100, charging: true }));
        for v in [json!(-1), json!(101), json!("unknown"), Value::Null] {
            assert!(battery("Test", &json!({"percentage":v, "charging":true})).is_none());
        }
        assert!(battery("Test", &json!({"percentage":30})).is_none());
    }

    #[test]
    #[ignore = "requires Logitech G HUB and an awake wireless mouse"]
    fn live_mouse_battery() {
        let b = read().expect("No active mouse battery reported by G HUB");
        eprintln!("{b:?}");
        assert!(b.percent <= 100);
    }
}
