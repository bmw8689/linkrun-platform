# LinkRun SPEC v1（清单 / IPC / 错误码）

设计者：陈伟华（Norma）
本文件是架构文档里反复引用的「SPEC.md」。架构文档说「和 SPEC.md 定义一致」的地方，全部以本文件为准。

---

## 0. 三个不变量

1. **签名是唯一信任根**：页面内容可以随便改，但 `manifest.json` 必须能用它自己声明的公钥验签通过，且 `origin` 必须和实际来源一致。
2. **权限必须提前声明**：网页运行时申请 manifest 里没写的能力，一律拒绝（`E_PERM_UNDECLARED`）。
3. **前端传什么都不信**：`appId`、`sessionId`、权限标记，主进程一律自己重新算，前端传的值只当提示。

---

## 1. 链接格式 linkrun://

```
linkrun://<origin>/<path>?<query>
```

两种写法都允许：

- 省略协议头（默认 http）：`linkrun://127.0.0.1:8080/index.html`
- 显式写全：`linkrun://https://example.com/app/index.html`

解析规则（基座 ProtocolService 实现）：

1. 必须以 `linkrun://` 开头，否则 `E_PROTOCOL`。
2. 剥掉 `linkrun://` 后，若剩余部分以 `http://` 或 `https://` 开头，就整段当 URL；否则在前面补 `http://`。
3. 解析出的 scheme 只能是 http / https，否则 `E_ORIGIN`。
4. `origin = scheme://host[:port]`，不带路径、不带结尾斜杠。
5. 路径为空时用 manifest 的 `entry`。

> 正式上线一律用 https。http 只给本机调试（127.0.0.1）用。

---

## 2. manifest.json

放在 `{origin}/manifest.json`，必须能被 `{origin}/manifest.json` 直接 GET 到，不允许 302 到别的域（校验 origin 就是防这个）。

```json
{
  "schema": 1,
  "appId": "com.norma.servo",
  "name": "舵机调试台",
  "version": "0.1.0",
  "origin": "http://127.0.0.1:8080",
  "entry": "/index.html",
  "minimumLinkRunVersion": "0.1.0",
  "publicKey": "base64(32 字节 ed25519 公钥)",
  "signature": "base64(64 字节 ed25519 签名)",
  "permissions": ["serial"],
  "serial": {
    "allowPaths": ["COM*", "/dev/ttyUSB*", "/dev/ttyACM*"],
    "allowBaud": [9600, 19200, 115200, 1000000]
  },
  "billing": {
    "freeSeconds": 600,
    "priceCentsPerMinute": 10,
    "verifyUrl": ""
  },
  "offline": {
    "cacheList": ["/index.html"]
  }
}
```

字段说明（必填的标 *）：

| 字段 | 说明 |
|---|---|
| `schema` * | 固定 1，将来结构不兼容时加 1 |
| `appId` * | 反向域名，全局唯一；权限、缓存、会话都按它隔离 |
| `name` * | 弹窗和窗口标题显示的名字 |
| `version` * | 应用版本，仅展示和排错用 |
| `origin` * | 必须和真实来源完全一致，用来防清单跨域劫持 |
| `entry` * | 默认入口路径，以 `/` 开头 |
| `minimumLinkRunVersion` * | 基座版本低于它直接拒绝加载 |
| `publicKey` * | 开发者公钥（base64，32 字节） |
| `signature` * | 对「去掉 signature 后的规范化 JSON」的签名（base64，64 字节） |
| `permissions` * | 声明数组，取值见 §3 |
| `serial.allowPaths` | 串口名白名单，支持 `*` 通配，如 `COM*` |
| `serial.allowBaud` | 允许的波特率白名单 |
| `billing` | 计费参数；最小验证版只读不用 |
| `offline.cacheList` | 离线缓存资源清单；最小验证版不实现 |

### 2.1 签名规范化（关键，签错就永远验不过）

待签名内容 = 整个 manifest 的 JSON 对象**删掉 `signature` 字段**后，按下面规则序列化成 UTF-8 字节：

1. 对象的 key 按字典序升序排列，递归到每一层。
2. 分隔符只用 `,` 和 `:`，**任何地方不加空格和换行**。
3. 中文不转义（`ensure_ascii = false`），直接输出 UTF-8。
4. **所有数字必须是整数**（版本号写成字符串 `"0.1.0"`，价格写成 `priceCentsPerMinute`）。原因：浮点数在 Rust 和 Python 里序列化文本可能不一致，会出现「本地签得过、基座验不过」。这条是踩坑预防，别破坏它。

对应实现：

- Python：`json.dumps(obj, sort_keys=True, separators=(',', ':'), ensure_ascii=False).encode('utf-8')`
- Rust：`serde_json::Value` 默认 Map 就是 BTreeMap（key 有序），`serde_json::to_string(&v)` 就是紧凑无空格，所以删掉 `signature` 后直接 `to_string` 即可。

### 2.2 校验顺序（ManifestService）

1. HTTP 拉取，失败 → `E_MANIFEST_FETCH`
2. JSON 解析，失败 → `E_MANIFEST_JSON`
3. 必填字段检查，缺 → `E_MANIFEST_JSON`
4. `manifest.origin == 实际 origin`，不等 → `E_MANIFEST_ORIGIN`
5. ed25519 验签，失败 → `E_MANIFEST_SIG`
6. `minimumLinkRunVersion <= 基座版本`，否则 → `E_VERSION_LOW`

---

## 3. 权限名

| 权限 | 含义 | 最小验证版 |
|---|---|---|
| `serial` | 打开 / 读写串口 | 已实现 |
| `file` | 本地文件读写 | 预留 |
| `bluetooth` | 蓝牙 | 预留 |
| `gpio` | GPIO | 预留 |
| `crossApp` | 跨应用消息 | 预留 |

授权三档：`once`（本次调用）、`session`（本次会话）、`persistent`（永久，落库）。

---

## 4. IPC 消息格式

主进程和网页之间只走这一条通道（Tauri command `linkrun_ipc`）。三种消息：

### 4.1 request（网页 → 基座）

```json
{
  "type": "request",
  "msgId": "r-1a2b3c-17",
  "action": "serial.open",
  "payload": { "path": "COM11", "baud": 1000000 }
}
```

- `msgId` 由 SDK 生成，全局唯一，用于把 response 对回去。
- **不带 appId / sessionId**：主进程从「哪个窗口发来的」自己推。这样网页伪造不了身份。

### 4.2 response（基座 → 网页）

成功：
```json
{ "type": "response", "msgId": "r-1a2b3c-17", "ok": true, "data": { "handle": "h1" } }
```
失败：
```json
{ "type": "response", "msgId": "r-1a2b3c-17", "ok": false,
  "error": { "code": "E_DEVICE_BUSY", "message": "COM11 被「舵机调试台」占用" } }
```

### 4.3 event（基座 → 网页，单向推送）

```json
{ "type": "event", "event": "time-left", "payload": { "seconds": 120 }, "ts": 1766700000 }
```

内置事件：`device-change`、`device-preempt`、`permission-revoke`、`time-left`、`time-out`。

### 4.4 action 清单（最小验证版）

| action | payload | 返回 data |
|---|---|---|
| `app.info` | `{}` | `{appId, name, sessionId, version}` |
| `perm.request` | `{name}` | `{name, grantType}` |
| `perm.list` | `{}` | `{grants: [{name, grantType, createdAt}]}` |
| `perm.revoke` | `{name}` | `{}` |
| `serial.list` | `{}` | `{ports: [{name, kind}]}` |
| `serial.open` | `{path, baud}` | `{handle}` |
| `serial.send` | `{handle, data:[u8...]}` | `{written}` |
| `serial.read` | `{handle, timeoutMs}` | `{data:[u8...]}` |
| `serial.close` | `{handle}` | `{}` |
| `billing.quota` | `{}` | `{remainSeconds, freeSeconds, unlimited}` |
| `device.preempt` | `{deviceKey}` | `{}` |

`data` 用字节数组（不是 base64），SDK 内部可以帮你转字符串或 hex。

---

## 5. 错误码

全部由主进程返回，SDK 原样抛出 `LinkRunError{code, message}`。

| 码 | 含义 |
|---|---|
| `E_PROTOCOL` | 不是合法 linkrun:// 链接 |
| `E_ORIGIN` | origin 不合法（非 http/https / 空 host） |
| `E_MANIFEST_FETCH` | 清单拉不到（网络、404） |
| `E_MANIFEST_JSON` | 清单不是合法 JSON 或缺必填字段 |
| `E_MANIFEST_ORIGIN` | 清单声明的 origin 和实际来源不一致 |
| `E_MANIFEST_SIG` | 签名校验失败 |
| `E_VERSION_LOW` | 基座版本太低，请升级 LinkRun |
| `E_BAD_ACTION` | 未知 action |
| `E_BAD_PARAM` | 参数缺失或类型不对 |
| `E_SESSION` | 会话不存在（窗口已关） |
| `E_PERM_UNDECLARED` | 该权限没在 manifest 里声明 |
| `E_PERM_DENIED` | 用户拒绝 / 已撤销 |
| `E_DEVICE_NOT_FOUND` | 串口不存在 |
| `E_DEVICE_BUSY` | 串口被别的应用占用 |
| `E_DEVICE_TIMEOUT` | 设备超时被回收，句柄失效 |
| `E_BAUD_DENIED` | 波特率不在 allowBaud 里 |
| `E_PATH_DENIED` | 串口名不在 allowPaths 里 |
| `E_HANDLE` | 句柄不存在或不属于本会话 |
| `E_BILLING_TIMEOUT` | 时长耗尽 |
| `E_INTERNAL` | 其它内部错误 |

---

## 6. SDK 表面（linkrun-sdk.js）

```js
LinkRun.ready                       // Promise，桥接就绪
LinkRun.info()                      // -> {appId, name, sessionId}
LinkRun.permission.request(name)    // -> grantType
LinkRun.permission.list()
LinkRun.permission.revoke(name)
LinkRun.serial.list()
LinkRun.serial.open(path, baud)     // -> handle
LinkRun.serial.send(handle, bytes)  // bytes: Uint8Array | number[]
LinkRun.serial.read(handle, timeoutMs) // -> Uint8Array
LinkRun.serial.close(handle)
LinkRun.billing.quota()
LinkRun.on(name, cb) / off(name, cb)
```

---

## 7. 基座版本

基座版本号写在 `src-tauri/Cargo.toml` 和 `tauri.conf.json`，与 manifest 的 `minimumLinkRunVersion` 比较，按 `主.次.修订` 三段数字逐段比大小。
