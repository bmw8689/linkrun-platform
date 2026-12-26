# 一起开发 LinkRun

这个项目想做成「一次安装的 Web 应用基座」：链接即入口，网页更新即应用更新，
原生能力（串口/蓝牙/GPIO/文件）全部由基座校验后代理执行。

现在是**最小验证版**，已经能跑通「点链接 → 验签 → 弹权限 → 开窗口 → 开串口收发字节」。
欢迎直接用、直接改、直接提 PR。

## 先看这三份

1. `README.md` —— 怎么跑起来、模块在哪
2. `SPEC.md` —— 清单格式、IPC 协议、错误码（改代码前必须看，尤其是签名规范化那一节）
3. `src-tauri/src/ipc.rs` —— 所有请求的唯一入口，安全边界都在这一层

## 提 PR 的硬规则

- **不要动签名规则**（`SPEC.md §2.1`）：删 `signature` → key 字典序 → 紧凑无空格 → UTF-8。改了别人签好的清单就全废。
- **不要绕过 IpcRouter**：任何新的原生能力都要走「manifest 声明 + 权限校验 + IPC 分发」三步，不许开直连后门。
- **不要相信前端传的身份**：appId / sessionId 一律从窗口 label 推，不许从 payload 里读。
- **私钥永远不进仓库**：`tools/keys/` 已经在 .gitignore 里，别手滑提交。
- 新增错误码要同步更新 `SPEC.md §5` 和 `src-tauri/src/error.rs`。
- 改了签名/清单/权限相关逻辑，补一条 `cargo test` 用例；CI 会替你编一遍。

## 想先做哪块（按难度排）

| 方向 | 起点 | 说明 |
|---|---|---|
| ~~协议关联 `linkrun://`~~ ✅ 已做 | `src-tauri/lib.rs` | deep-link + single-instance 已接；剩下的是各平台打包验证 |
| ~~权限管理独立窗口~~ ✅ 已做 | `ui/panel.html` + `open_panel` / `admin_devices` | 顺带加了串口占用一览 |
| 蓝牙 / GPIO | `device.rs` + `ipc.rs` | 照 serial 的写法复制一套：占用表 → 白名单 → 句柄 → 事件 |
| 离线缓存 | `manifest.offline.cacheList` | 按 appId 分目录，ETag 增量更新，断网兜底 |
| 计费 | `billing.rs` | 远端 `verifyUrl` 校验 + 本地计时 + 耗尽时推 `time-out` 并拦截硬件接口 |
| 跨应用消息 | `event.rs` | 只允许同 origin 或用户显式授权的应用互发 |
| Android 基座 | 新 crate | 用 Tauri 2 移动端，串口走 USB host |

## 提交信息

一句话说清改了什么、为什么。中文英文都行，能让人看懂就行。

## 问题与想法

直接开 Issue，说清：你用的平台（Windows/macOS/Linux）、复现步骤、报错文本（含错误码）。
