# LinkRun Platform 最小验证版

[![CI](https://github.com/bmw8689/linkrun-platform/actions/workflows/ci.yml/badge.svg)](https://github.com/bmw8689/linkrun-platform/actions/workflows/ci.yml)

设计者：陈伟华（Norma） · 仓库：https://github.com/bmw8689/linkrun-platform · 开放共建，见 `CONTRIBUTING.md`

一次安装的基座：`linkrun://` 链接就是应用入口，网页更新就是应用更新，
网页能碰到的硬件和系统能力全部由基座校验后代理执行。

这份代码只做架构文档 §六 的「最小验证版」，目标是把**舵机调试工具**这条链路跑通：
点链接 → 验签 → 弹权限 → 开独立渲染窗口 → 网页通过 SDK 开串口收发字节。

---

## 1. 目录 = 模块对照表

| 架构文档里的模块 | 代码位置 |
|---|---|
| ProtocolService 协议解析 | `src-tauri/src/protocol.rs` |
| ManifestService 清单&签名 | `src-tauri/src/manifest.rs` |
| PermissionService 权限 | `src-tauri/src/permission.rs` |
| DeviceManager（仅 serial） | `src-tauri/src/device.rs` |
| BillingService（骨架） | `src-tauri/src/billing.rs` |
| EventBus 事件总线 | `src-tauri/src/event.rs` |
| IpcRouter 消息路由 | `src-tauri/src/ipc.rs` |
| AppSessionManager 会话 | `src-tauri/src/session.rs` |
| UiService 内置界面 | `ui/`（主页 `index.html`、权限弹窗 `permission.html`、权限与设备面板 `panel.html`） |
| Web 侧 SDK | `sdk/linkrun-sdk.js` |
| 统一错误码 | `src-tauri/src/error.rs` |
| 主进程装配 + 启动总线 | `src-tauri/src/lib.rs` |
| 协议规范（清单/IPC/错误码） | `SPEC.md` |

`CacheService / 跨应用消息 / 蓝牙 / GPIO` 按文档要求**没有实现**，只在 SPEC 里留了字段和错误码占位。

---

## 2. 跑起来（三步）

**前置**：Rust 1.77+、Node 18+（只用 tauri CLI）、Python 3.9+（签名工具）；
Linux 还要 `libwebkit2gtk-4.1-dev build-essential` 这些 Tauri 2 系统依赖。

```bash
cd linkrun-platform

# ① 装 Tauri CLI
cargo install tauri-cli --version "^2"

# ② 起 demo 应用（本地 18765 端口，自带 SDK 挂载）
python3 demo/serve.py

# ③ 起基座
cd src-tauri && cargo tauri dev
```

基座窗口里粘贴这一行，点「打开」：

```
linkrun://127.0.0.1:18765/index.html
```

第一次会弹权限窗（申请 `serial`），选「始终允许」后，舵机调试台就起来了：
选串口 → 选波特率 → 打开 → 输入十六进制帧 → 发送，右侧日志里 RX/TX 都有。

> 端口换成了 18765，是因为 8080 太容易被别的服务占。要改就同时改
> `demo/serve.py` 的 `PORT`、`demo/manifest.unsigned.json` 的 `origin`，然后重新签名。

---

## 3. 自己签一份清单（必须，否则基座拒载）

```bash
# 生成密钥对（私钥留在本地，别提交、别外发）
python3 tools/sign_manifest.py keygen --key tools/keys/dev.key

# 签名：会自动把 publicKey 覆盖成这把私钥对应的公钥
python3 tools/sign_manifest.py sign --key tools/keys/dev.key \
    --in demo/manifest.unsigned.json --out demo/manifest.json

# 单独验一下（不联网）
python3 tools/sign_manifest.py verify --in demo/manifest.json
```

Rust 版等价命令（不想装 Python 时）：

```bash
cd src-tauri
cargo run --bin linkrun-sign -- --newkey ../tools/keys/dev.key
cargo run --bin linkrun-sign -- --key ../tools/keys/dev.key \
    --manifest ../demo/manifest.unsigned.json --out ../demo/manifest.json
```

**签名规则只有一条铁律**：删掉 `signature` 后按 key 字典序、紧凑无空格、UTF-8 序列化，
数字必须是整数（所以价格用 `priceCentsPerMinute`）。见 `SPEC.md §2.1`。
改了清单任何一个字段都必须重签，否则 `E_MANIFEST_SIG`。

---

## 4. 协议关联：点链接就直接开应用

基座已经接了 `tauri-plugin-deep-link` + `tauri-plugin-single-instance`，行为是这样：

| 场景 | 结果 |
|---|---|
| 基座没开，点 `linkrun://...` | 系统拉起基座，链接从命令行参数进来，直接开应用窗口 |
| 基座开着，再点另一个链接 | 不会开第二个基座；旧基座被叫到前台，新链接在里面开新会话 |
| 同一个应用开两次 | 两个独立会话，各占各的串口（第二个会被 `E_DEVICE_BUSY` 挡住） |

开发态注册（打包安装后系统会自动注册，不用这一步）：

```bash
# 基座跑起来时会自动 register_all()；也可以手动把链接丢给它
gio open "linkrun://127.0.0.1:18765/index.html"     # Linux
open   "linkrun://127.0.0.1:18765/index.html"       # macOS
start  ""  "linkrun://127.0.0.1:18765/index.html"   # Windows
```

Linux 上如果系统不认这个协议，看 `~/.local/share/applications/` 下有没有生成 `.desktop`
（里面要有 `MimeType=x-scheme-handler/linkrun;`），没有就重跑一次基座让它注册。

## 5. 安全边界（读代码时盯这四处）

1. `ipc.rs::handle` 第一行：身份只从窗口 label 取，`payload` 里的 appId/sessionId 完全不看。
2. `ipc.rs::ensure_perm`：每次硬件调用前都查「manifest 声明过」+「已授权」，两个都过才放行。
3. `manifest.rs::verify`：`origin` 必须等于真实来源，堵住清单跨域劫持；签名用 `verify_strict`。
4. `device.rs::acquire`：串口独占，占用方名字会写进错误消息，抢占靠 `device-preempt` 事件通知。

另外两处容易漏的：`cleanup_session`（窗口关就回收串口和设备，不回收就是资源泄漏）、
`reaper`（每秒扫一次，收拾卡死应用留下的占用，以及已经关掉的会话）。

---

## 6. 已知限制 / 下一步

- **协议关联已做，但只验证到代码层**：`linkrun://` 的注册与转发逻辑写完了，真正的系统级点击
  要在你本机跑一次才算数（我这边没有桌面环境）。
- **远程页面 IPC 依赖 capabilities**：`capabilities/default.json` 里给了 `http://*`、`https://*`。
  上线要收紧成你自己的域名白名单，否则等于把 IPC 开放给任意网站。
- **计费是骨架**：`billing.rs` 只做本地免费时长递减，远端 `verifyUrl` 逻辑留空（空=不限时）。
- **离线缓存没做**：`manifest.offline.cacheList` 只是字段占位。
- **串口路径白名单**：Windows 用 `COM*`，Linux/macOS 用 `/dev/ttyUSB*`、`/dev/ttyACM*`，
  按你自己的机器改。

## 7. 本机验证情况（说实话）

我本地这台机器缺 `webkit2gtk-4.1` 系统库编不了 Tauri，所以**编译验证放在 CI**
（`.github/workflows/ci.yml`）。当前 main 分支的 CI 是绿的：

| 检查 | 结果 |
|---|---|
| `cargo check --all-targets`（Linux + Tauri 2 依赖） | ✅ 通过 |
| `cargo test --lib` | ✅ 12 个用例全过 |
| 清单签名自检 + 篡改必须失败 | ✅ 通过 |

其中 `demo_manifest_signed_by_python_verifies` 这条最关键：demo 清单是 Python 工具签的，
Rust 侧验签必须过——跨语言的签名规范化如果跑偏了，这条会立刻红。

已经在本机实测通过的部分：

- 清单签名 + 验签：`tools/sign_manifest.py` 生成 → 签名 → 校验，全部通过；
- demo 站点三件套可达：`index.html` / `manifest.json` / `linkrun-sdk.js` 均 200；
- SDK：用 Node 模拟基座桥，请求/响应/错误码/事件/hex 转换全部按 SPEC 走通；
- 篡改检测：改一个字段后验签必须失败，本地和 CI 都实测拒绝。

Tauri 那边报错的路子一般是这三类，按顺序看：
`capabilities` 里 remote 域名没匹配 → 网页报 `E_NO_BRIDGE`；
`WebviewUrl::External` 需要 `tauri::Url`（这个版本已给）；`serialport` 在 Linux 要 `libudev-dev`。
