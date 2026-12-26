//! BillingService —— 最小验证版只留骨架。
//! 架构文档里写的是「暂不实现完整计费」，所以这里保持：
//!   - 免费时长从 manifest.billing.freeSeconds 读
//!   - 本地按秒计时，免费额度先消耗
//!   - 远端 verifyUrl 留空就按「无限时长」处理（自己用的调试阶段）
//! 真接支付时，把 verify_remote 补上、consume 到 0 时推 time-out 并拦截硬件接口即可。

use crate::manifest::Manifest;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

pub struct BillingService {
    /// appId -> 剩余秒数（u64::MAX 表示无限）
    remain: Mutex<HashMap<String, u64>>,
}

impl BillingService {
    pub fn new() -> Self {
        BillingService { remain: Mutex::new(HashMap::new()) }
    }

    /// 应用启动时问一次时长。免费额度优先。
    pub fn verify(&self, m: &Manifest) -> Value {
        let free = m.billing.as_ref().map(|b| b.free_seconds).unwrap_or(0);
        let remote = m.billing.as_ref().map(|b| !b.verify_url.is_empty()).unwrap_or(false);
        let unlimited = !remote && free == 0;

        let mut map = self.remain.lock().unwrap();
        let left = *map.entry(m.app_id.clone())
            .or_insert(if unlimited { u64::MAX } else { free });

        json!({
            "remainSeconds": if left == u64::MAX { Value::Null } else { json!(left) },
            "freeSeconds": free,
            "unlimited": unlimited,
            "remoteVerified": remote
        })
    }

    /// 扣时间。返回扣完之后的剩余秒数；已耗尽返回 0。
    pub fn consume(&self, app_id: &str, sec: u64) -> u64 {
        let mut map = self.remain.lock().unwrap();
        let left = map.entry(app_id.to_string()).or_insert(u64::MAX);
        if *left == u64::MAX {
            return u64::MAX;
        }
        *left = left.saturating_sub(sec);
        *left
    }
}
