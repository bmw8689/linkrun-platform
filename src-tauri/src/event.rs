//! EventBus：主进程 → 网页 的单向推送。
//! 没有第二条通道，就是往对应窗口里 eval 一行 JS 调用 SDK 的 _emit。

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

pub const EV_DEVICE_CHANGE: &str = "device-change";
pub const EV_DEVICE_PREEMPT: &str = "device-preempt";
pub const EV_PERM_REVOKE: &str = "permission-revoke";
pub const EV_TIME_LEFT: &str = "time-left";
pub const EV_TIME_OUT: &str = "time-out";

#[derive(Clone)]
pub struct EventBus {
    app: AppHandle,
}

impl EventBus {
    pub fn new(app: AppHandle) -> Self {
        EventBus { app }
    }

    /// 只推给一个会话
    pub fn emit(&self, session_id: &str, event: &str, payload: Value) {
        if let Some(win) = self.app.get_webview_window(session_id) {
            // JSON 本身就是合法 JS 字面量，直接拼进去，不额外转义
            let js = format!(
                "window.__linkrun&&window.__linkrun._emit({},{})",
                json!(event),
                payload
            );
            let _ = win.eval(&js);
        }
    }

    /// 推给全部会话（设备表变化这种全局事件用）
    pub fn broadcast(&self, event: &str, payload: Value) {
        let sessions: Vec<String> = crate::state(&self.app)
            .map(|s| s.sessions.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default())
            .unwrap_or_default();
        for sid in sessions {
            self.emit(&sid, event, payload.clone());
        }
    }
}
