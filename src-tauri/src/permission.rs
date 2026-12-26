//! PermissionService：授权的落库与查询。
//! 三档授权里，只有 persistent 进 SQLite；session 存在内存会话里；once 用完就扔。

use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GrantType {
    Once,
    Session,
    Persistent,
}

impl GrantType {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantType::Once => "once",
            GrantType::Session => "session",
            GrantType::Persistent => "persistent",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "once" => Some(GrantType::Once),
            "session" => Some(GrantType::Session),
            "persistent" | "always" => Some(GrantType::Persistent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub name: String,
    pub grant_type: GrantType,
    pub created_at: i64,
}

pub struct PermissionService {
    conn: Mutex<Connection>,
}

impl PermissionService {
    /// 建库建表。放在应用数据目录下，一个基座一份。
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS grants (
                 app_id     TEXT NOT NULL,
                 perm_name  TEXT NOT NULL,
                 grant_type TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 PRIMARY KEY (app_id, perm_name)
             );",
        )?;
        Ok(PermissionService { conn: Mutex::new(conn) })
    }

    pub fn get(&self, app_id: &str, perm: &str) -> Option<GrantType> {
        let conn = self.conn.lock().ok()?;
        let r = conn
            .query_row(
                "SELECT grant_type FROM grants WHERE app_id=?1 AND perm_name=?2",
                params![app_id, perm],
                |row| row.get::<_, String>(0),
            )
            .ok()?;
        GrantType::parse(&r)
    }

    pub fn save(&self, app_id: &str, perm: &str, gt: GrantType) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("perm db poisoned");
        conn.execute(
            "INSERT INTO grants(app_id,perm_name,grant_type,created_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(app_id,perm_name) DO UPDATE SET grant_type=?3, created_at=?4",
            params![app_id, perm, gt.as_str(), crate::now_sec()],
        )?;
        Ok(())
    }

    pub fn revoke(&self, app_id: &str, perm: Option<&str>) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().expect("perm db poisoned");
        match perm {
            Some(p) => conn.execute("DELETE FROM grants WHERE app_id=?1 AND perm_name=?2", params![app_id, p])?,
            None => conn.execute("DELETE FROM grants WHERE app_id=?1", params![app_id])?,
        };
        Ok(())
    }

    pub fn list(&self, app_id: &str) -> Vec<Grant> {
        let conn = match self.conn.lock() {
            Ok(c) => c,
            Err(_) => return vec![],
        };
        let mut stmt = match conn.prepare(
            "SELECT perm_name,grant_type,created_at FROM grants WHERE app_id=?1 ORDER BY perm_name",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        let rows = stmt.query_map(params![app_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        });
        let mut out = Vec::new();
        if let Ok(iter) = rows {
            for r in iter.flatten() {
                if let Some(gt) = GrantType::parse(&r.1) {
                    out.push(Grant { name: r.0, grant_type: gt, created_at: r.2 });
                }
            }
        }
        out
    }

    /// 权限面板用：所有应用 + 各自权限
    pub fn list_all(&self) -> Vec<(String, Vec<Grant>)> {
        let apps: Vec<String> = {
            let conn = match self.conn.lock() {
                Ok(c) => c,
                Err(_) => return vec![],
            };
            let mut stmt = match conn.prepare("SELECT DISTINCT app_id FROM grants ORDER BY app_id") {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            let rows = stmt.query_map([], |row| row.get::<_, String>(0));
            match rows {
                Ok(iter) => iter.flatten().collect(),
                Err(_) => vec![],
            }
        };
        apps.into_iter().map(|a| {
            let g = self.list(&a);
            (a, g)
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc() -> PermissionService {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("linkrun-test-{}-{}", crate::next_counter(), nanos));
        PermissionService::open(&dir.join("perm.db")).expect("建库失败")
    }

    #[test]
    fn grant_save_get_revoke() {
        let s = svc();
        assert!(s.get("com.a", "serial").is_none());

        s.save("com.a", "serial", GrantType::Persistent).unwrap();
        assert_eq!(s.get("com.a", "serial"), Some(GrantType::Persistent));

        // 重复保存是覆盖，不该报错也不该出现两条
        s.save("com.a", "serial", GrantType::Session).unwrap();
        assert_eq!(s.get("com.a", "serial"), Some(GrantType::Session));
        assert_eq!(s.list("com.a").len(), 1);

        s.revoke("com.a", Some("serial")).unwrap();
        assert!(s.get("com.a", "serial").is_none());
        assert!(s.list("com.a").is_empty());
    }

    #[test]
    fn apps_are_isolated() {
        let s = svc();
        s.save("com.a", "serial", GrantType::Persistent).unwrap();
        s.save("com.b", "serial", GrantType::Persistent).unwrap();
        assert_eq!(s.list_all().len(), 2);

        s.revoke("com.a", None).unwrap();
        assert!(s.list("com.a").is_empty());
        assert_eq!(s.get("com.b", "serial"), Some(GrantType::Persistent));
    }

    #[test]
    fn grant_type_str_roundtrip() {
        for g in [GrantType::Once, GrantType::Session, GrantType::Persistent] {
            assert_eq!(GrantType::parse(g.as_str()), Some(g));
        }
        assert_eq!(GrantType::parse("always"), Some(GrantType::Persistent));
        assert_eq!(GrantType::parse("whatever"), None);
    }
}
