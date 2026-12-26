/*!
 * linkrun-sdk.js —— Web 应用侧唯一入口，纯前端，不含任何原生代码。
 * 放你自己服务器上 <script src="/linkrun-sdk.js"></script> 即可用。
 * 所有原生能力都从这条通道走：LinkRun → 基座 IpcRouter → 校验 → 执行。
 *
 * 约定（详见 SPEC.md §4）：
 *   request  → {type,msgId,action,payload}
 *   response ← {type,msgId,ok,data|error}
 *   event    ← {type,event,payload,ts}
 */
(function (global) {
  'use strict';

  var pending = new Map();
  var seq = 0;
  var listeners = new Map();
  var readyResolve, readyReject;
  var ready = new Promise(function (res, rej) { readyResolve = res; readyReject = rej; });

  function nextId() {
    seq += 1;
    return 'r-' + Date.now().toString(36) + '-' + seq;
  }

  function LinkRunError(code, message) {
    var e = new Error(message || code);
    e.name = 'LinkRunError';
    e.code = code;
    return e;
  }

  function bridge() {
    // Tauri v2 往页面里注入的桥，远程页面也有（权限由基座 capabilities 决定）
    var t = global.__TAURI_INTERNALS__;
    return t && typeof t.invoke === 'function' ? t : null;
  }

  /** 调一个 action，返回 data；失败抛 LinkRunError */
  function call(action, payload) {
    return ready.then(function () {
      var b = bridge();
      if (!b) throw LinkRunError('E_NO_BRIDGE', '当前页面不在 LinkRun 基座里打开，拿不到原生能力');
      var msg = { type: 'request', msgId: nextId(), action: action, payload: payload || {} };
      return b.invoke('linkrun_ipc', { msg: msg }).then(function (res) {
        if (!res || res.type !== 'response') throw LinkRunError('E_INTERNAL', '基座返回格式异常');
        if (res.ok) return res.data;
        throw LinkRunError(res.error.code, res.error.message);
      });
    });
  }

  // ---- 事件：基座用 eval 调 window.__linkrun._emit(name, payload) ----
  function emit(name, payload) {
    var arr = listeners.get(name);
    if (!arr) return;
    arr.slice().forEach(function (cb) {
      try { cb(payload); } catch (e) { console.error('[LinkRun] 事件回调出错', name, e); }
    });
  }

  // ---- 工具 ----
  function toBytes(x) {
    if (x instanceof Uint8Array) return Array.prototype.slice.call(x);
    if (Array.isArray(x)) return x;
    if (typeof x === 'string') return Array.prototype.slice.call(new TextEncoder().encode(x));
    return [];
  }
  function toHex(bytes) {
    return Array.prototype.map.call(bytes, function (b) {
      return ('0' + (b & 255).toString(16)).slice(-2);
    }).join(' ').toUpperCase();
  }
  function fromHex(s) {
    var clean = String(s).replace(/[^0-9a-fA-F]/g, '');
    var out = new Uint8Array(clean.length >> 1);
    for (var i = 0; i < out.length; i++) out[i] = parseInt(clean.substr(i * 2, 2), 16);
    return out;
  }

  var LinkRun = {
    version: '1.0.0',
    ready: ready,
    error: LinkRunError,

    info: function () { return call('app.info'); },

    permission: {
      request: function (name) { return call('perm.request', { name: name }); },
      list: function () { return call('perm.list'); },
      revoke: function (name) { return call('perm.revoke', { name: name }); }
    },

    serial: {
      list: function () { return call('serial.list'); },
      open: function (path, baud) { return call('serial.open', { path: path, baud: baud }); },
      send: function (handle, bytes) { return call('serial.send', { handle: handle, data: toBytes(bytes) }); },
      read: function (handle, timeoutMs) {
        return call('serial.read', { handle: handle, timeoutMs: timeoutMs || 200 })
          .then(function (d) { return new Uint8Array(d.data); });
      },
      close: function (handle) { return call('serial.close', { handle: handle }); }
    },

    billing: {
      quota: function () { return call('billing.quota'); }
    },

    device: {
      preempt: function (deviceKey) { return call('device.preempt', { deviceKey: deviceKey }); }
    },

    on: function (name, cb) {
      if (!listeners.has(name)) listeners.set(name, []);
      listeners.get(name).push(cb);
      return function () { LinkRun.off(name, cb); };
    },
    off: function (name, cb) {
      var arr = listeners.get(name);
      if (!arr) return;
      var i = arr.indexOf(cb);
      if (i >= 0) arr.splice(i, 1);
    },

    // 给基座 eval 用的内部入口，应用不要直接调
    _emit: emit,
    _toBytes: toBytes,

    hex: toHex,
    fromHex: fromHex
  };

  global.LinkRun = LinkRun;

  // 等桥注入，最多 3 秒；超时给出明确提示，不静默失败
  var waited = 0;
  (function waitBridge() {
    if (bridge()) { readyResolve(true); return; }
    if (waited >= 3000) {
      readyReject(LinkRunError('E_NO_BRIDGE', '页面不在 LinkRun 基座内（或基座未授权该域名），原生能力不可用'));
      return;
    }
    waited += 100;
    setTimeout(waitBridge, 100);
  })();
})(typeof window !== 'undefined' ? window : globalThis);
