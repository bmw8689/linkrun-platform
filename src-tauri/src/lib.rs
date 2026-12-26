//! LinkRun 基座主进程。
//! 特权进程，唯一持有系统权限；网页侧永远只是沙箱里的一个渲染进程。
//! 架构见 ../SPEC.md 与 architecture 文档，这里按模块一一对应。

mod billing;
mod device;
mod dialog;
mod error;
mod event;
mod ipc;
mod manifest;
mod permission;
mod protocol;
mod session;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_deep_link::DeepLinkExt;

use error::{ErrorCode, LrError};
use permission::GrantType;

/// 基座版本，和 Cargo.toml / tauri.conf.json 保持一致。
pub const BASE_VERSION: &str = "0.1.0";

static COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn next_counter() -> u64 {
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

pub fn now_sec() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 全局状态。全部字段可 Clone（内部都是 Arc），
/// 这样阻塞任务里也能拿到表，不用把锁的生命周期拖进 async。
#[derive(Clone)]
pub struct AppState {
    pub app: AppHandle,
    pub sessions: Arc<Mutex<HashMap<String, session::Session>>>,
    pub ports: Arc<Mutex<HashMap<String, device::PortEntry>>>,
    pub devices: Arc<Mutex<device::DeviceTable>>,
    pub perms: Arc<permission::PermissionService>,
    pub pending: Arc<Mutex<HashMap<String, dialog::PendingDialog>>>,
    pub events: event::EventBus,
    pub billing: Arc<billing::BillingService>,
}

impl AppState {
    pub fn new(app: AppHandle, data_dir: &Path) -> Result<Self, String> {
        let perms = permission::PermissionService::open(&data_dir.join("permissions.db"))
            .map_err(|e| format!("打开权限库失败：{}", e))?;
        Ok(AppState {
            events: event::EventBus::new(app.clone()),
            app,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            ports: Arc::new(Mutex::new(HashMap::new())),
            devices: Arc::new(Mutex::new(device::DeviceTable::default())),
            perms: Arc::new(perms),
            pending: Arc::new(Mutex::new(HashMap::new())),
            billing: Arc::new(billing::BillingService::new()),
        })
    }
}

/// 从任意地方拿状态（事件回调、后台线程都用它）。
pub fn state(app: &AppHandle) -> Option<AppState> {
    app.try_state::<AppState>().map(|s| s.inner().clone())
}

// ============================ 命令层 ============================

/// 网页唯一的 IPC 入口。身份只从窗口 label 取，绝不信 payload。
#[tauri::command]
async fn linkrun_ipc(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    msg: Value,
) -> Result<Value, String> {
    Ok(ipc::handle(state.inner(), window.label(), &msg).await)
}

/// 权限弹窗问：我要确认谁、哪些权限
#[tauri::command]
fn perm_pending(window: tauri::WebviewWindow, state: tauri::State<'_, AppState>) -> Value {
    let label = window.label().to_string();
    if let Ok(m) = state.pending.lock() {
        if let Some(p) = m.get(&label) {
            return json!({ "appId": p.app_id, "appName": p.app_name, "perms": p.perms });
        }
    }
    Value::Null
}

/// 权限弹窗答：deny / once / session / persistent
#[tauri::command]
fn perm_answer(window: tauri::WebviewWindow, state: tauri::State<'_, AppState>, choice: String) -> bool {
    let label = window.label().to_string();
    if let Ok(mut m) = state.pending.lock() {
        if let Some(p) = m.remove(&label) {
            let _ = p.tx.send(choice);
            return true;
        }
    }
    false
}

/// 主界面里手输 linkrun:// 链接（没配协议关联时的调试入口）
#[tauri::command]
async fn open_link(app: AppHandle, link: String) -> Value {
    match open_linkrun(app, link).await {
        Ok(sid) => json!({ "ok": true, "data": { "sessionId": sid } }),
        Err(e) => json!({ "ok": false, "error": { "code": e.code, "message": e.message } }),
    }
}

/// 打开独立权限面板窗口（架构文档 UiService 第 2 页）
#[tauri::command]
fn open_panel(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("panel") {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, "panel", WebviewUrl::App("panel.html".into()))
        .title("权限与设置")
        .inner_size(600.0, 640.0)
        .min_inner_size(460.0, 420.0)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 基座信息：版本、会话数、数据目录
#[tauri::command]
fn admin_info(state: tauri::State<'_, AppState>) -> Value {
    let sessions = state.sessions.lock().map(|m| m.len()).unwrap_or(0);
    let data_dir = state
        .app
        .path()
        .app_data_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    json!({
        "version": BASE_VERSION,
        "sessions": sessions,
        "dataDir": data_dir,
        "protocol": "linkrun://",
    })
}

/// 设备占用一览（谁占着哪个口、占了多久）
#[tauri::command]
fn admin_devices(state: tauri::State<'_, AppState>) -> Value {
    let now = now_ms();
    let held: Vec<Value> = state
        .devices
        .lock()
        .map(|d| d.snapshot())
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            json!({
                "deviceKey": r.device_key,
                "type": r.device_type,
                "appId": r.owner_app,
                "owner": r.owner_app_name,
                "heldMs": now.saturating_sub(r.acquired_ms),
                "timeoutMs": r.timeout_ms,
            })
        })
        .collect();
    let ports: Vec<Value> = device::list_ports()
        .into_iter()
        .map(|(name, kind)| json!({ "name": name, "kind": kind }))
        .collect();
    json!({ "devices": held, "ports": ports })
}

/// 权限面板：列出全部应用 + 授权
#[tauri::command]
fn admin_list_grants(state: tauri::State<'_, AppState>) -> Value {
    let all: Vec<Value> = state
        .perms
        .list_all()
        .into_iter()
        .map(|(app_id, grants)| json!({ "appId": app_id, "grants": grants }))
        .collect();
    json!(all)
}

/// 权限面板：撤销某应用全部权限
#[tauri::command]
fn admin_revoke(app_id: String, perm: Option<String>, state: tauri::State<'_, AppState>) -> Value {
    let _ = state.perms.revoke(&app_id, perm.as_deref());
    json!({ "ok": true })
}

// ============================ 应用启动总线 ============================

/// 架构文档 §一 的「运行流程总线」，一步不省：
/// 链接 → 拉清单 → 验签/验 origin/验版本 → 权限校验 → 建会话 → 开窗口
pub async fn open_linkrun(app: AppHandle, raw: String) -> Result<String, LrError> {
    let st = state(&app).ok_or_else(|| LrError::internal("状态未初始化"))?;

    // 1. 链接解析
    let link = protocol::parse(&raw)?;

    // 2. 清单 + 签名 + origin + 版本
    let (m, raw_text) = manifest::fetch(&link.origin).await?;
    manifest::verify(&m, &raw_text, &link.origin)?;
    manifest::check_version(&m)?;

    // 3. 权限校验弹窗（一次问全）
    let choice = dialog::ask_before_launch(&st, &m.app_id, &m.name, &m.permissions).await?;

    // 4. 建会话
    let page = link.page_url(&m.entry)?;
    let sid = session::new_session_id(&m.app_id);
    let mut sess = session::Session::new(sid.clone(), Arc::new(m.clone()), link.origin.clone());
    if matches!(choice, Some(GrantType::Session)) {
        for p in &m.permissions {
            sess.session_grants.insert(p.clone());
        }
    }
    st.sessions
        .lock()
        .map_err(|_| LrError::internal("会话表锁失效"))?
        .insert(sid.clone(), sess);

    // 5. 开独立的 Web 渲染会话（窗口 label = sessionId，身份来源）
    let title = m.name.clone();
    let app3 = app.clone();
    let sid2 = sid.clone();
    app.run_on_main_thread(move || {
        let built = WebviewWindowBuilder::new(&app3, &sid2, WebviewUrl::External(page))
            .title(title)
            .inner_size(1200.0, 800.0)
            .min_inner_size(480.0, 360.0)
            .build();
        if let Err(err) = built {
            eprintln!("[linkrun] 建窗口失败：{}", err);
        }
    })
    .map_err(|e| LrError::internal(format!("建窗口失败：{}", e)))?;

    Ok(sid)
}

/// 会话回收：窗口一关，权限、串口、设备占用全部释放。不做事的话就会漏资源。
pub fn cleanup_session(app: &AppHandle, session_id: &str) {
    let Some(st) = state(app) else { return };

    let removed = st.sessions.lock().ok().and_then(|mut m| m.remove(session_id));
    if removed.is_none() {
        return; // 不是应用会话（可能是内置界面窗口）
    }

    // 关掉它占的所有串口
    let mut freed_keys: Vec<String> = Vec::new();
    if let Ok(mut table) = st.ports.lock() {
        let handles: Vec<String> = table
            .iter()
            .filter(|(_, e)| e.session_id == session_id)
            .map(|(h, _)| h.clone())
            .collect();
        for h in handles {
            table.remove(&h);
        }
    }
    // 释放设备表里属于它的条目
    if let Ok(mut dev) = st.devices.lock() {
        for rec in dev.release_session(session_id) {
            freed_keys.push(rec.device_key);
        }
    }
    for key in freed_keys {
        st.events.broadcast(
            event::EV_DEVICE_CHANGE,
            json!({ "deviceKey": key, "status": "free", "reason": "session-closed" }),
        );
    }
}

/// 回收线程：每秒扫一次。
/// 干两件事：① 窗口没了的会话直接清理（不用依赖窗口事件回调）② 超时设备回收。
pub fn spawn_reaper(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let Some(st) = state(&app) else { continue };

        // ① 会话对应窗口已经关闭 → 回收权限/串口/设备
        let alive: Vec<String> = st
            .sessions
            .lock()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for sid in alive {
            // 刚建的会话给窗口 5 秒宽限，避免窗口还没建好就被回收
            let young = st
                .sessions
                .lock()
                .ok()
                .and_then(|m| m.get(&sid).map(|s| now_sec() - s.opened_at < 5))
                .unwrap_or(false);
            if young {
                continue;
            }
            if app.get_webview_window(&sid).is_none() {
                cleanup_session(&app, &sid);
            }
        }
        let expired = st
            .devices
            .lock()
            .map(|mut d| d.reap(now_ms()))
            .unwrap_or_default();
        for rec in expired {
            if let Ok(mut table) = st.ports.lock() {
                table.remove(&rec.handle);
            }
            st.events.emit(
                &rec.owner_session,
                event::EV_DEVICE_PREEMPT,
                json!({ "deviceKey": rec.device_key, "reason": "timeout" }),
            );
            st.events.broadcast(
                event::EV_DEVICE_CHANGE,
                json!({ "deviceKey": rec.device_key, "status": "free", "reason": "timeout" }),
            );
        }
    });
}

// ============================ 启动 ============================

/// 从命令行参数里挑出 linkrun:// 链接（Windows/Linux 的协议关联就是这么传进来的）
fn link_from_args(argv: &[String]) -> Option<String> {
    argv.iter()
        .skip(1)
        .find(|a| a.starts_with("linkrun://"))
        .cloned()
}

/// 打开一个链接（异步跑，不阻塞 UI 线程）
fn spawn_open(app: &AppHandle, raw: String) {
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        match open_linkrun(h, raw).await {
            Ok(sid) => println!("[linkrun] 已启动会话 {}", sid),
            Err(e) => eprintln!("[linkrun] 打开失败 {}: {}", e.code, e.message),
        }
    });
}

/// 把基座主窗口拉回前台（用户又点了一个链接时）
fn focus_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn run() {
    tauri::Builder::default()
        // 单实例必须最先注册：用户再点一个 linkrun:// 时系统会另起一个进程，
        // 这里拦下来，把链接转给已经在跑的基座，避免开出一堆基座窗口。
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            focus_main(app);
            if let Some(raw) = link_from_args(&argv) {
                spawn_open(app, raw);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .invoke_handler(tauri::generate_handler![
            linkrun_ipc,
            perm_pending,
            perm_answer,
            open_link,
            admin_list_grants,
            admin_revoke,
            admin_info,
            admin_devices,
            open_panel
        ])
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("拿不到数据目录：{}", e))?;
            let st = AppState::new(app.handle().clone(), &data_dir).map_err(|e| {
                Box::new(std::io::Error::other(e)) as Box<dyn std::error::Error>
            })?;
            app.manage(st);

            spawn_reaper(app.handle().clone());

            // ① 把 linkrun:// 注册进系统（macOS 走 Info.plist，不需要这步；打包安装后自动生效，
            //    开发态靠这里手动注册，不然点链接系统不认识）
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            {
                if let Err(e) = app.deep_link().register_all() {
                    eprintln!("[linkrun] 注册 linkrun:// 失败：{}", e);
                }
            }

            // ② 基座已在运行时的链接回调（Windows/macOS 走这里）
            let h = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                focus_main(&h);
                for url in event.urls() {
                    eprintln!("[linkrun] 收到系统链接 {}", url);
                    spawn_open(&h, url.to_string());
                }
            });

            // ③ 首次冷启动时链接是命令行参数
            let argv: Vec<String> = std::env::args().collect();
            if let Some(raw) = link_from_args(&argv) {
                spawn_open(app.handle(), raw);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("LinkRun 启动失败");
}

/// 让测试和外部模块能拿到错误码字符串
pub fn code_str(c: ErrorCode) -> &'static str {
    c.as_str()
}
