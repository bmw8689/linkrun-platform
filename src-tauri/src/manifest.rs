//! ManifestService：拉清单、验签、验版本、验白名单。
//! 这里的每一条校验都对应 SPEC.md §2.2，顺序不要改。

use crate::error::ErrorCode;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialRule {
    #[serde(default)]
    pub allow_paths: Vec<String>,
    #[serde(default)]
    pub allow_baud: Vec<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingRule {
    #[serde(default)]
    pub free_seconds: u64,
    #[serde(default)]
    pub price_cents_per_minute: u64,
    #[serde(default)]
    pub verify_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineRule {
    #[serde(default)]
    pub cache_list: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema: u32,
    pub app_id: String,
    pub name: String,
    pub version: String,
    pub origin: String,
    pub entry: String,
    pub minimum_link_run_version: String,
    pub public_key: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub serial: Option<SerialRule>,
    #[serde(default)]
    pub billing: Option<BillingRule>,
    #[serde(default)]
    pub offline: Option<OfflineRule>,
}

impl Manifest {
    pub fn has_permission(&self, perm: &str) -> bool {
        self.permissions.iter().any(|p| p == perm)
    }

    pub fn serial_rule(&self) -> SerialRule {
        self.serial.clone().unwrap_or(SerialRule { allow_paths: vec![], allow_baud: vec![] })
    }
}

/// 拉清单。返回 (解析后的结构, 原始文本)——原始文本要留着算规范化字节。
pub async fn fetch(origin: &str) -> Result<(Manifest, String), ErrorCode> {
    let url = format!("{}/manifest.json", origin);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|_| ErrorCode::ManifestFetch)?;
    let resp = client.get(&url).send().await.map_err(|_| ErrorCode::ManifestFetch)?;
    if !resp.status().is_success() {
        return Err(ErrorCode::ManifestFetch);
    }
    let text = resp.text().await.map_err(|_| ErrorCode::ManifestFetch)?;
    let m = serde_json::from_str::<Manifest>(&text).map_err(|_| ErrorCode::ManifestJson)?;
    Ok((m, text))
}

/// 待签名的规范化字节：删 signature → key 排序 → 紧凑无空格 → UTF-8。
/// serde_json 的 Map 默认就是 BTreeMap，所以 "排序" 是免费的。
pub fn canonical_bytes(raw: &str) -> Result<Vec<u8>, ErrorCode> {
    let mut v: Value = serde_json::from_str(raw).map_err(|_| ErrorCode::ManifestJson)?;
    if let Some(obj) = v.as_object_mut() {
        obj.remove("signature");
    }
    let s = serde_json::to_string(&v).map_err(|_| ErrorCode::ManifestJson)?;
    Ok(s.into_bytes())
}

/// 验签名 + 验 origin。raw 是原始清单文本（要它才能还原规范化字节）。
pub fn verify(manifest: &Manifest, raw: &str, actual_origin: &str) -> Result<(), ErrorCode> {
    if manifest.origin.trim_end_matches('/') != actual_origin.trim_end_matches('/') {
        return Err(ErrorCode::ManifestOrigin);
    }
    if manifest.public_key.is_empty() || manifest.signature.is_empty() {
        return Err(ErrorCode::ManifestSig);
    }

    let pk = B64.decode(manifest.public_key.trim()).map_err(|_| ErrorCode::ManifestSig)?;
    let sig = B64.decode(manifest.signature.trim()).map_err(|_| ErrorCode::ManifestSig)?;
    let pk_arr: [u8; 32] = pk.as_slice().try_into().map_err(|_| ErrorCode::ManifestSig)?;
    let sig_arr: [u8; 64] = sig.as_slice().try_into().map_err(|_| ErrorCode::ManifestSig)?;

    let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|_| ErrorCode::ManifestSig)?;
    let msg = canonical_bytes(raw)?;
    vk.verify_strict(&msg, &Signature::from_bytes(&sig_arr))
        .map_err(|_| ErrorCode::ManifestSig)
}

/// 按 主.次.修订 比大小。基座版本 >= 清单要求的最低版本才算通过。
pub fn check_version(manifest: &Manifest) -> Result<(), ErrorCode> {
    if cmp_version(crate::BASE_VERSION, &manifest.minimum_link_run_version) >= 0 {
        Ok(())
    } else {
        Err(ErrorCode::VersionLow)
    }
}

pub fn cmp_version(a: &str, b: &str) -> i32 {
    let pa = parse_ver(a);
    let pb = parse_ver(b);
    for i in 0..3 {
        if pa[i] != pb[i] {
            return if pa[i] > pb[i] { 1 } else { -1 };
        }
    }
    0
}

fn parse_ver(s: &str) -> [u64; 3] {
    let mut out = [0u64; 3];
    for (i, part) in s.trim().split('.').take(3).enumerate() {
        out[i] = part.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
    }
    out
}

/// 白名单通配：只支持 '*'，够用了（COM* / /dev/ttyUSB*）。
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if !pattern.contains('*') {
        return pattern.eq_ignore_ascii_case(text);
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = text;
    // 首段必须打头
    if !rest.to_ascii_lowercase().starts_with(&parts[0].to_ascii_lowercase()) {
        return false;
    }
    rest = &rest[parts[0].len()..];
    // 中间段依次找，最后一段必须收尾
    for (i, part) in parts.iter().enumerate().skip(1) {
        if part.is_empty() {
            continue;
        }
        let lower_rest = rest.to_ascii_lowercase();
        let lower_part = part.to_ascii_lowercase();
        match lower_rest.find(&lower_part) {
            Some(pos) => {
                rest = &rest[pos + part.len()..];
                if i == parts.len() - 1 && !rest.is_empty() {
                    return false;
                }
            }
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(cmp_version("0.2.0", "0.1.9"), 1);
        assert_eq!(cmp_version("0.1.0", "0.1.0"), 0);
        assert_eq!(cmp_version("0.1.0", "1.0"), -1);
    }

    #[test]
    fn canonical_rule_is_frozen() {
        // key 升序、删 signature、紧凑无空格、中文不转义 —— 这四条动一条就废掉所有已签清单
        let raw = r#"{"b":1,"signature":"xx","a":{"z":2,"y":"中"}}"#;
        let c = canonical_bytes(raw).unwrap();
        assert_eq!(String::from_utf8(c).unwrap(), r#"{"a":{"y":"中","z":2},"b":1}"#);
    }

    #[test]
    fn demo_manifest_signed_by_python_verifies() {
        // 跨语言一致性：demo 清单是 tools/sign_manifest.py 签的，Rust 这边必须验得过。
        // 这条挂了说明两边的规范化规则跑偏了。
        let raw = include_str!("../../demo/manifest.json");
        let m: Manifest = serde_json::from_str(raw).expect("清单解析失败");
        let r = verify(&m, raw, &m.origin);
        assert!(r.is_ok(), "demo 清单验签失败：{:?}", r);
    }

    #[test]
    fn tampered_manifest_is_rejected() {
        let raw = include_str!("../../demo/manifest.json");
        let bad = raw.replace("\"schema\": 1", "\"schema\": 2");
        let m: Manifest = serde_json::from_str(&bad).unwrap();
        assert_eq!(verify(&m, &bad, &m.origin).unwrap_err(), ErrorCode::ManifestSig);
    }

    #[test]
    fn origin_mismatch_is_rejected() {
        let raw = include_str!("../../demo/manifest.json");
        let m: Manifest = serde_json::from_str(raw).unwrap();
        assert_eq!(
            verify(&m, raw, "http://evil.example.com").unwrap_err(),
            ErrorCode::ManifestOrigin
        );
    }

    #[test]
    fn wildcard() {
        assert!(wildcard_match("COM*", "COM11"));
        assert!(wildcard_match("/dev/ttyUSB*", "/dev/ttyUSB0"));
        assert!(!wildcard_match("COM1", "COM11"));
        assert!(wildcard_match("*", "anything"));
    }
}
