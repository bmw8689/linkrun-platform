//! AppSessionManager：一个应用窗口 = 一个会话。会话是隔离边界：
//! 权限、串口句柄、临时资源全都挂在会话上，窗口一关全部回收。

use crate::manifest::Manifest;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone)]
pub struct Session {
    pub session_id: String,
    pub app_id: String,
    pub app_name: String,
    pub manifest: Arc<Manifest>,
    pub page_origin: String,
    /// session 档授权（进程内，窗口关就没了）
    pub session_grants: HashSet<String>,
    pub opened_at: i64,
}

impl Session {
    pub fn new(session_id: String, manifest: Arc<Manifest>, page_origin: String) -> Self {
        Session {
            session_id,
            app_id: manifest.app_id.clone(),
            app_name: manifest.name.clone(),
            manifest,
            page_origin,
            session_grants: HashSet::new(),
            opened_at: crate::now_sec(),
        }
    }
}

/// 生成会话 id，同时直接当窗口 label 用（label 就是身份来源，网页伪造不了）。
pub fn new_session_id(app_id: &str) -> String {
    let n = crate::next_counter();
    let short: String = app_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
    format!("app-{}-{}-{}", short, n, crate::now_ms() % 100000)
}
