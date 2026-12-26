#!/usr/bin/env python3
"""
CI 用：把已签名清单改一个字段，验签必须失败。
这是防篡改回归——如果哪天有人把签名规则改松了，这个脚本会先炸。
"""
import json
import subprocess
import sys

SRC = sys.argv[1] if len(sys.argv) > 1 else "/tmp/manifest.json"
OUT = "/tmp/tampered.json"

m = json.load(open(SRC, "r", encoding="utf-8"))
m["name"] = "被改过的名字"
json.dump(m, open(OUT, "w", encoding="utf-8"), ensure_ascii=False)

r = subprocess.run(
    [sys.executable, "tools/sign_manifest.py", "verify", "--in", OUT],
    capture_output=True,
    text=True,
)
print(r.stdout.strip())
if r.returncode == 0:
    raise SystemExit("❌ 篡改后仍然验签通过，签名逻辑有问题")
print("✅ 篡改被正确拒绝")
