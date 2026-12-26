//! 开发者签名工具（Rust 版，可离线用）：
//!   cargo run --bin linkrun-sign -- --key keys/dev.key --manifest demo/manifest.unsigned.json --out demo/manifest.json
//! 若喜欢 Python，用 tools/sign_manifest.py，产出字节完全一致（见 SPEC.md §2.1）。

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ed25519_dalek::{Signer, SigningKey};
use rand_core::OsRng;
use serde_json::Value;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut key = String::new();
    let mut manifest = String::new();
    let mut out = String::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => { key = args[i + 1].clone(); i += 2; }
            "--manifest" => { manifest = args[i + 1].clone(); i += 2; }
            "--out" => { out = args[i + 1].clone(); i += 2; }
            "--newkey" => {
                let sk = SigningKey::generate(&mut OsRng);
                let path = args[i + 1].clone();
                let body = format!(
                    "private={}\npublic={}\n",
                    B64.encode(sk.to_bytes()),
                    B64.encode(sk.verifying_key().to_bytes())
                );
                if let Some(dir) = std::path::Path::new(&path).parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                std::fs::write(&path, body).expect("写私钥失败");
                println!("已生成私钥：{}（别提交到仓库，别发给别人）", path);
                return;
            }
            _ => { i += 1; }
        }
    }

    if key.is_empty() || manifest.is_empty() {
        eprintln!("用法：linkrun-sign --key <私钥文件> --manifest <未签名清单> [--out <输出>]");
        eprintln!("      linkrun-sign --newkey <私钥保存路径>");
        std::process::exit(1);
    }

    let key_text = std::fs::read_to_string(&key).expect("读私钥失败");
    let priv_b64 = key_text
        .lines()
        .find_map(|l| l.strip_prefix("private="))
        .expect("私钥文件缺少 private=")
        .trim();
    let raw = B64.decode(priv_b64).expect("私钥不是合法 base64");
    let arr: [u8; 32] = raw.as_slice().try_into().expect("私钥必须是 32 字节");
    let sk = SigningKey::from_bytes(&arr);

    let text = std::fs::read_to_string(&manifest).expect("读清单失败");
    let mut v: Value = serde_json::from_str(&text).expect("清单不是合法 JSON");
    if let Some(obj) = v.as_object_mut() {
        obj.remove("signature");
        // 公钥以私钥为准，避免手抄错
        obj.insert("publicKey".into(), Value::String(B64.encode(sk.verifying_key().to_bytes())));
    }
    let canon = serde_json::to_string(&v).expect("序列化失败");
    let sig = sk.sign(canon.as_bytes());

    if let Some(obj) = v.as_object_mut() {
        obj.insert("signature".into(), Value::String(B64.encode(sig.to_bytes())));
    }
    let pretty = serde_json::to_string_pretty(&v).expect("序列化失败");
    let out = if out.is_empty() { manifest.clone() } else { out };
    std::fs::write(&out, pretty).expect("写清单失败");
    println!("已签名：{}", out);
    println!("publicKey = {}", B64.encode(sk.verifying_key().to_bytes()));
}
