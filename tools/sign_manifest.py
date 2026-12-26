#!/usr/bin/env python3
"""
LinkRun 开发者工具（Python 版）：生成密钥 + 签名 manifest。

用法：
  # 1) 生成一对密钥（私钥存本地，永远别投稿/上传）
  python3 tools/sign_manifest.py keygen --key tools/keys/dev.key

  # 2) 签名清单
  python3 tools/sign_manifest.py sign --key tools/keys/dev.key \
      --in demo/manifest.unsigned.json --out demo/manifest.json

  # 3) 只校验一份已签名清单（不联网）
  python3 tools/sign_manifest.py verify --in demo/manifest.json

签名规则必须与 SPEC.md §2.1 完全一致，否则基座验不过：
  去掉 signature → key 字典序 → 分隔符 (',', ':') → ensure_ascii=False → UTF-8
"""
import argparse
import base64
import json
import os
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.serialization import Encoding, PrivateFormat, PublicFormat, NoEncryption

REQUIRED = [
    "schema", "appId", "name", "version", "origin", "entry",
    "minimumLinkRunVersion", "publicKey", "signature", "permissions",
]


def canonical(obj: dict) -> bytes:
    o = dict(obj)
    o.pop("signature", None)
    return json.dumps(o, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def load_key(path: str) -> Ed25519PrivateKey:
    raw = open(path, "r", encoding="utf-8").read()
    for line in raw.splitlines():
        if line.startswith("private="):
            return Ed25519PrivateKey.from_private_bytes(base64.b64decode(line.split("=", 1)[1].strip()))
    raise SystemExit("私钥文件里找不到 private= 行")


def cmd_keygen(args):
    sk = Ed25519PrivateKey.generate()
    pk_raw = sk.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    priv_raw = sk.private_bytes(Encoding.Raw, PrivateFormat.Raw, NoEncryption())
    os.makedirs(os.path.dirname(os.path.abspath(args.key)), exist_ok=True)
    with open(args.key, "w", encoding="utf-8") as f:
        f.write("private=%s\npublic=%s\n" % (
            base64.b64encode(priv_raw).decode(),
            base64.b64encode(pk_raw).decode(),
        ))
    print("私钥已写入：", args.key)
    print("publicKey =", base64.b64encode(pk_raw).decode())
    print("注意：私钥不要提交到 Git，不要发给任何人。")


def cmd_sign(args):
    sk = load_key(args.key)
    obj = json.load(open(args.infile, "r", encoding="utf-8"))
    obj.pop("signature", None)
    obj["publicKey"] = base64.b64encode(
        sk.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    ).decode()
    msg = canonical(obj)
    sig = sk.sign(msg)
    obj["signature"] = base64.b64encode(sig).decode()
    out = args.out or args.infile
    with open(out, "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False, indent=2)
        f.write("\n")
    missing = [k for k in REQUIRED if k not in obj]
    if missing:
        print("⚠️ 缺必填字段：", missing, "（基座会报 E_MANIFEST_JSON）")
    print("已签名：", out)
    print("待签字节长度 =", len(msg))


def cmd_verify(args):
    obj = json.load(open(args.infile, "r", encoding="utf-8"))
    missing = [k for k in REQUIRED if k not in obj]
    if missing:
        print("缺必填字段：", missing)
        sys.exit(1)
    pk = Ed25519PublicKey.from_public_bytes(base64.b64decode(obj["publicKey"]))
    try:
        pk.verify(base64.b64decode(obj["signature"]), canonical(obj))
        print("✅ 签名有效，origin =", obj["origin"])
    except Exception:
        print("❌ 签名无效（字段被改过，或签名时用的不是这把私钥）")
        sys.exit(1)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)

    k = sub.add_parser("keygen")
    k.add_argument("--key", required=True)

    s = sub.add_parser("sign")
    s.add_argument("--key", required=True)
    s.add_argument("--in", dest="infile", required=True)
    s.add_argument("--out", default="")

    v = sub.add_parser("verify")
    v.add_argument("--in", dest="infile", required=True)

    args = ap.parse_args()
    {"keygen": cmd_keygen, "sign": cmd_sign, "verify": cmd_verify}[args.cmd](args)


if __name__ == "__main__":
    main()
