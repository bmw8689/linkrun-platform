//! IpcRouter：所有网页请求的唯一入口。
//! 职责：分辨消息类型 → 查会话 → 查权限 → 分发 → 统一包装错误。
//! 这里 **绝不** 相信 payload 里的 appId / sessionId，身份只从窗口 label 取。

use crate::device;
use crate::error::{into_response, ErrorCode, LrError, LrResult};
use crate::manifest;
use crate::session::Session;
use crate::AppState;
use serde_json::{json, Value};
use std::sync::Arc;

/// 对外唯一入口：收一条消息，回一条 response。
pub async fn handle(state: &AppState, session_id: &str, msg: &Value) -> Value {
    let msg_id = msg.get("msgId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let kind = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");

    if kind != "request" {
        return into_response(&msg_id, Err(LrError::new(ErrorCode::BadParam, "只接受 type=request 的消息")));
    }
    let action = msg.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let payload = msg.get("payload").cloned().unwrap_or(json!({}));

    let r = dispatch(state, session_id, action, &payload).await;
    into_response(&msg_id, r)
}

async fn dispatch(state: &AppState, session_id: &str, action: &str, p: &Value) -> LrResult<Value> {
    let session = get_session(state, session_id)?;

    match action {
        "app.info" => Ok(json!({
            "appId": session.app_id,
            "name": session.app_name,
            "sessionId": session.session_id,
            "version": session.manifest.version,
            "origin": session.page_origin,
        })),

        // ---------- 权限 ----------
        "perm.request" => {
            let name = str_field(p, "name")?;
            crate::dialog::request(state, &session, &name).await
        }
        "perm.list" => Ok(json!({ "grants": state.perms.list(&session.app_id) })),
        "perm.revoke" => {
            let name = str_field(p, "name")?;
            let _ = state.perms.revoke(&session.app_id, Some(&name));
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(s) = sessions.get_mut(session_id) {
                    s.session_grants.remove(&name);
                }
            }
            state.events.emit(session_id, crate::event::EV_PERM_REVOKE, json!({ "name": name }));
            Ok(json!({}))
        }

        // ---------- 串口 ----------
        "serial.list" => {
            ensure_perm(state, &session, "serial")?;
            let ports: Vec<Value> = device::list_ports()
                .into_iter()
                .map(|(name, kind)| {
                    let owner = state.devices.lock().ok().and_then(|d| d.owner_of(&name));
                    json!({ "name": name, "kind": kind, "owner": owner })
                })
                .collect();
            Ok(json!({ "ports": ports }))
        }

        "serial.open" => {
            ensure_perm(state, &session, "serial")?;
            let path = str_field(p, "path")?;
            let baud = p.get("baud").and_then(|v| v.as_u64()).unwrap_or(115200) as u32;

            let rule = session.manifest.serial_rule();
            if !rule.allow_paths.iter().any(|pat| manifest::wildcard_match(pat, &path)) {
                return Err(LrError::new(ErrorCode::PathDenied, format!("manifest 未允许打开 {}", path)));
            }
            if !rule.allow_baud.is_empty() && !rule.allow_baud.contains(&baud) {
                return Err(LrError::new(ErrorCode::BaudDenied, format!("manifest 未允许波特率 {}", baud)));
            }

            // 先在表里占位，占不到直接回 E_DEVICE_BUSY（带占用方名字）
            let handle = format!("h{}", crate::next_counter());
            {
                let mut dev = state.devices.lock().map_err(|_| LrError::internal("设备表锁失效"))?;
                dev.acquire(
                    &path,
                    "serial",
                    &session.app_id,
                    &session.app_name,
                    session_id,
                    &handle,
                    device::DEFAULT_TIMEOUT_MS,
                )?;
            }

            let open_path = path.clone();
            let opened = tauri::async_runtime::spawn_blocking(move || device::open_port(&open_path, baud))
                .await
                .map_err(|_| LrError::internal("打开串口任务失败"))?;

            let port = match opened {
                Ok(port) => port,
                Err(e) => {
                    // 打开失败要把占位退掉，否则这个口永远显示被占
                    if let Ok(mut dev) = state.devices.lock() {
                        dev.release(&path);
                    }
                    return Err(e);
                }
            };

            state.ports.lock().map_err(|_| LrError::internal("端口表锁失效"))?.insert(
                handle.clone(),
                device::PortEntry {
                    session_id: session_id.to_string(),
                    app_id: session.app_id.clone(),
                    device_key: path.clone(),
                    port: Arc::new(std::sync::Mutex::new(port)),
                },
            );

            state.events.broadcast(
                crate::event::EV_DEVICE_CHANGE,
                json!({ "deviceKey": path, "status": "occupied", "owner": session.app_name }),
            );
            Ok(json!({ "handle": handle }))
        }

        "serial.send" => {
            ensure_perm(state, &session, "serial")?;
            let handle = str_field(p, "handle")?;
            let bytes = bytes_field(p)?;
            let arc = {
                let table = state.ports.lock().map_err(|_| LrError::internal("端口表锁失效"))?;
                let entry = table.get(&handle).ok_or_else(|| LrError::new(ErrorCode::Handle, "句柄不存在"))?;
                if entry.session_id != session_id {
                    return Err(LrError::new(ErrorCode::Handle, "句柄不属于本会话"));
                }
                entry.port.clone()
            };
            let n = tauri::async_runtime::spawn_blocking(move || {
                let mut port = arc.lock().map_err(|_| "端口锁失效".to_string())?;
                use std::io::Write;
                port.write_all(&bytes).map_err(|e| e.to_string())?;
                port.flush().map_err(|e| e.to_string())?;
                Ok::<usize, String>(bytes.len())
            })
            .await
            .map_err(|_| LrError::internal("写串口任务失败"))?
            .map_err(|e| LrError::new(ErrorCode::Internal, format!("写串口失败：{}", e)))?;

            touch_device(state, &session_id);
            Ok(json!({ "written": n }))
        }

        "serial.read" => {
            ensure_perm(state, &session, "serial")?;
            let handle = str_field(p, "handle")?;
            let timeout_ms = p.get("timeoutMs").and_then(|v| v.as_u64()).unwrap_or(200).min(5_000);
            let arc = {
                let table = state.ports.lock().map_err(|_| LrError::internal("端口表锁失效"))?;
                let entry = table.get(&handle).ok_or_else(|| LrError::new(ErrorCode::Handle, "句柄不存在"))?;
                if entry.session_id != session_id {
                    return Err(LrError::new(ErrorCode::Handle, "句柄不属于本会话"));
                }
                entry.port.clone()
            };
            let data = tauri::async_runtime::spawn_blocking(move || {
                let mut port = arc.lock().map_err(|_| LrError::internal("端口锁失效"))?;
                device::read_until(&mut **port, timeout_ms)
            })
            .await
            .map_err(|_| LrError::internal("读串口任务失败"))??;

            touch_device(state, &session_id);
            Ok(json!({ "data": data }))
        }

        "serial.close" => {
            let handle = str_field(p, "handle")?;
            let removed = {
                let mut table = state.ports.lock().map_err(|_| LrError::internal("端口表锁失效"))?;
                match table.get(&handle) {
                    Some(e) if e.session_id == session_id => table.remove(&handle),
                    Some(_) => return Err(LrError::new(ErrorCode::Handle, "句柄不属于本会话")),
                    None => None,
                }
            };
            if let Some(entry) = removed {
                if let Ok(mut dev) = state.devices.lock() {
                    dev.release(&entry.device_key);
                }
                state.events.broadcast(
                    crate::event::EV_DEVICE_CHANGE,
                    json!({ "deviceKey": entry.device_key, "status": "free" }),
                );
            }
            Ok(json!({}))
        }

        // ---------- 计费 ----------
        "billing.quota" => Ok(state.billing.verify(&session.manifest)),

        // ---------- 设备抢占（主动让出口子） ----------
        "device.preempt" => {
            let key = str_field(p, "deviceKey")?;
            let rec = state.devices.lock().ok().and_then(|d| d.get(&key).cloned());
            if let Some(rec) = rec {
                if rec.owner_session != session_id {
                    return Err(LrError::new(ErrorCode::DeviceBusy, "该设备不是本会话占用的"));
                }
                if let Some(entry) = state.ports.lock().ok().and_then(|mut t| t.remove(&rec.handle)) {
                    let _ = entry;
                }
                if let Ok(mut dev) = state.devices.lock() {
                    dev.release(&key);
                }
                state.events.broadcast(
                    crate::event::EV_DEVICE_CHANGE,
                    json!({ "deviceKey": key, "status": "free" }),
                );
            }
            Ok(json!({}))
        }

        _ => Err(LrError::new(ErrorCode::BadAction, format!("未知 action: {}", action))),
    }
}

/// 每次硬件调用刷新一次占用时间戳，等于「心跳」，让超时回收只收拾真卡死的。
fn touch_device(state: &AppState, session_id: &str) {
    if let Ok(mut dev) = state.devices.lock() {
        // 这里用会话维度刷新：同一会话占用多个口时一起续期
        let keys: Vec<String> = dev
            .snapshot()
            .into_iter()
            .filter(|r| r.owner_session == session_id)
            .map(|r| r.device_key)
            .collect();
        for k in keys {
            dev.touch(&k);
        }
    }
}

pub fn get_session(state: &AppState, session_id: &str) -> LrResult<Session> {
    state
        .sessions
        .lock()
        .map_err(|_| LrError::internal("会话表锁失效"))?
        .get(session_id)
        .cloned()
        .ok_or_else(|| LrError::new(ErrorCode::Session, "会话不存在，窗口可能已关闭"))
}

/// 二次权限校验：声明过 + 已授权，两个条件都要满足。
pub fn ensure_perm(state: &AppState, session: &Session, perm: &str) -> LrResult<()> {
    if !session.manifest.has_permission(perm) {
        return Err(LrError::new(
            ErrorCode::PermUndeclared,
            format!("manifest.permissions 里没有 \"{}\"", perm),
        ));
    }
    if state.perms.get(&session.app_id, perm).is_some() {
        return Ok(());
    }
    if session.session_grants.contains(perm) {
        return Ok(());
    }
    Err(LrError::new(ErrorCode::PermDenied, format!("尚未获得 {} 权限，请先调用 perm.request", perm)))
}

fn str_field(p: &Value, key: &str) -> LrResult<String> {
    p.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| LrError::new(ErrorCode::BadParam, format!("缺少字符串字段 {}", key)))
}

fn bytes_field(p: &Value) -> LrResult<Vec<u8>> {
    if let Some(arr) = p.get("data").and_then(|v| v.as_array()) {
        return Ok(arr.iter().filter_map(|x| x.as_u64().map(|n| n as u8)).collect());
    }
    if let Some(b64) = p.get("dataBase64").and_then(|v| v.as_str()) {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        return STANDARD.decode(b64).map_err(|_| LrError::new(ErrorCode::BadParam, "dataBase64 解析失败"));
    }
    Err(LrError::new(ErrorCode::BadParam, "需要 data 数组或 dataBase64"))
}
