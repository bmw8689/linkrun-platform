//! UiService（内置界面）：权限确认弹窗。
//! 弹窗是一个独立的本地窗口（permission.html），它只干两件事：
//!   1. 问基座「我这次要确认什么」→ perm_pending
//!   2. 把用户选择交回           → perm_answer
//! 基座这边用 oneshot 等它的答案，拿不到（用户直接关窗/超时）就按拒绝处理。

use crate::error::{ErrorCode, LrError, LrResult};
use crate::permission::GrantType;
use crate::AppState;
use serde_json::{json, Value};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

pub struct PendingDialog {
    pub app_id: String,
    pub app_name: String,
    pub perms: Vec<String>,
    pub tx: tokio::sync::oneshot::Sender<String>,
}

/// 弹一次窗，返回用户的原始选择：deny / once / session / persistent
pub async fn ask(state: &AppState, app_id: &str, app_name: &str, perms: Vec<String>) -> LrResult<String> {
    let label = format!("perm-{}", crate::next_counter());
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();

    state
        .pending
        .lock()
        .map_err(|_| LrError::internal("弹窗表锁失效"))?
        .insert(
            label.clone(),
            PendingDialog {
                app_id: app_id.to_string(),
                app_name: app_name.to_string(),
                perms,
                tx,
            },
        );

    // 建窗口必须在主线程
    let app = state.app.clone();
    let app2 = app.clone();
    let l2 = label.clone();
    let title = format!("{} 申请权限", app_name);
    app.run_on_main_thread(move || {
        let _ = WebviewWindowBuilder::new(&app2, &l2, WebviewUrl::App("permission.html".into()))
            .title(title)
            .inner_size(460.0, 420.0)
            .resizable(false)
            .center()
            .always_on_top(true)
            .build();
    })
    .map_err(|e| LrError::internal(format!("无法打开权限弹窗：{}", e)))?;

    let choice = match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
        Ok(Ok(c)) => c,
        _ => "deny".to_string(),
    };

    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.close();
    }
    state.pending.lock().ok().map(|mut m| m.remove(&label));

    if grant_of(&choice).is_none() && choice != "deny" {
        return Err(LrError::new(ErrorCode::PermDenied, "用户选择不合法"));
    }
    Ok(choice)
}

pub fn grant_of(choice: &str) -> Option<GrantType> {
    match choice {
        "once" => Some(GrantType::Once),
        "session" => Some(GrantType::Session),
        "persistent" => Some(GrantType::Persistent),
        _ => None,
    }
}

/// SDK 的 perm.request 落到这里。
pub async fn request(state: &AppState, session: &crate::session::Session, perm: &str) -> LrResult<Value> {
    if !session.manifest.has_permission(perm) {
        return Err(LrError::new(
            ErrorCode::PermUndeclared,
            format!("manifest.permissions 里没有 \"{}\"", perm),
        ));
    }

    // 已有授权：直接回，不弹窗
    if let Some(gt) = state.perms.get(&session.app_id, perm) {
        return Ok(json!({ "name": perm, "grantType": gt }));
    }
    if session.session_grants.contains(perm) {
        return Ok(json!({ "name": perm, "grantType": "session" }));
    }

    let choice = ask(state, &session.app_id, &session.app_name, vec![perm.to_string()]).await?;
    match grant_of(&choice) {
        Some(GrantType::Persistent) => {
            let _ = state.perms.save(&session.app_id, perm, GrantType::Persistent);
            Ok(json!({ "name": perm, "grantType": "persistent" }))
        }
        Some(GrantType::Session) => {
            if let Ok(mut m) = state.sessions.lock() {
                if let Some(s) = m.get_mut(&session.session_id) {
                    s.session_grants.insert(perm.to_string());
                }
            }
            Ok(json!({ "name": perm, "grantType": "session" }))
        }
        Some(GrantType::Once) => Ok(json!({ "name": perm, "grantType": "once" })),
        None => Err(LrError::new(ErrorCode::PermDenied, format!("用户拒绝了 {} 权限", perm))),
    }
}

/// 应用启动前的整包授权：一次弹窗把 manifest 声明的权限全确认掉。
/// 返回值：Some(档位) 表示用户这次选的档位（session 档要由调用方播种到新会话里）；
/// None 表示本来就有持久授权、无需再问。
pub async fn ask_before_launch(
    state: &AppState,
    app_id: &str,
    app_name: &str,
    perms: &[String],
) -> LrResult<Option<GrantType>> {
    if perms.is_empty() {
        return Ok(None);
    }
    if perms.iter().all(|p| state.perms.get(app_id, p).is_some()) {
        return Ok(None);
    }

    let choice = ask(state, app_id, app_name, perms.to_vec()).await?;
    match grant_of(&choice) {
        Some(GrantType::Persistent) => {
            for p in perms {
                let _ = state.perms.save(app_id, p, GrantType::Persistent);
            }
            Ok(Some(GrantType::Persistent))
        }
        Some(GrantType::Session) => Ok(Some(GrantType::Session)),
        Some(GrantType::Once) => Ok(Some(GrantType::Once)),
        None => Err(LrError::new(ErrorCode::PermDenied, "用户拒绝了权限申请，应用未启动")),
    }
}
