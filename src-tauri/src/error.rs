//! 统一错误码。全部错误最终变成 {code, message} 原样抛给网页，和 SPEC.md §5 一一对应。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Protocol,
    Origin,
    ManifestFetch,
    ManifestJson,
    ManifestOrigin,
    ManifestSig,
    VersionLow,
    BadAction,
    BadParam,
    Session,
    PermUndeclared,
    PermDenied,
    DeviceNotFound,
    DeviceBusy,
    DeviceTimeout,
    BaudDenied,
    PathDenied,
    Handle,
    BillingTimeout,
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::Protocol => "E_PROTOCOL",
            ErrorCode::Origin => "E_ORIGIN",
            ErrorCode::ManifestFetch => "E_MANIFEST_FETCH",
            ErrorCode::ManifestJson => "E_MANIFEST_JSON",
            ErrorCode::ManifestOrigin => "E_MANIFEST_ORIGIN",
            ErrorCode::ManifestSig => "E_MANIFEST_SIG",
            ErrorCode::VersionLow => "E_VERSION_LOW",
            ErrorCode::BadAction => "E_BAD_ACTION",
            ErrorCode::BadParam => "E_BAD_PARAM",
            ErrorCode::Session => "E_SESSION",
            ErrorCode::PermUndeclared => "E_PERM_UNDECLARED",
            ErrorCode::PermDenied => "E_PERM_DENIED",
            ErrorCode::DeviceNotFound => "E_DEVICE_NOT_FOUND",
            ErrorCode::DeviceBusy => "E_DEVICE_BUSY",
            ErrorCode::DeviceTimeout => "E_DEVICE_TIMEOUT",
            ErrorCode::BaudDenied => "E_BAUD_DENIED",
            ErrorCode::PathDenied => "E_PATH_DENIED",
            ErrorCode::Handle => "E_HANDLE",
            ErrorCode::BillingTimeout => "E_BILLING_TIMEOUT",
            ErrorCode::Internal => "E_INTERNAL",
        }
    }
}

/// 能直接塞进 response 的错误体。
#[derive(Debug, Clone, Serialize)]
pub struct LrError {
    pub code: String,
    pub message: String,
}

impl LrError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        LrError { code: code.as_str().to_string(), message: message.into() }
    }
    /// 内部错误附上原始文字，排错时能看见原因。
    pub fn internal(detail: impl std::fmt::Display) -> Self {
        LrError::new(ErrorCode::Internal, detail.to_string())
    }
}

impl From<ErrorCode> for LrError {
    fn from(c: ErrorCode) -> Self {
        LrError::new(c, default_message(c))
    }
}

fn default_message(c: ErrorCode) -> &'static str {
    match c {
        ErrorCode::Protocol => "不是合法的 linkrun:// 链接",
        ErrorCode::Origin => "origin 不合法",
        ErrorCode::ManifestFetch => "清单拉取失败",
        ErrorCode::ManifestJson => "清单格式错误",
        ErrorCode::ManifestOrigin => "清单声明的 origin 与实际来源不一致",
        ErrorCode::ManifestSig => "清单签名校验失败",
        ErrorCode::VersionLow => "基座版本过低，请升级 LinkRun",
        ErrorCode::BadAction => "未知 action",
        ErrorCode::BadParam => "参数缺失或类型不对",
        ErrorCode::Session => "会话不存在",
        ErrorCode::PermUndeclared => "该权限未在 manifest 中声明",
        ErrorCode::PermDenied => "权限被拒绝",
        ErrorCode::DeviceNotFound => "设备不存在",
        ErrorCode::DeviceBusy => "设备被其他应用占用",
        ErrorCode::DeviceTimeout => "设备已超时回收，句柄失效",
        ErrorCode::BaudDenied => "波特率不在白名单内",
        ErrorCode::PathDenied => "设备名不在白名单内",
        ErrorCode::Handle => "句柄无效或不属于本会话",
        ErrorCode::BillingTimeout => "使用时长已耗尽",
        ErrorCode::Internal => "内部错误",
    }
}

/// 命令层统一返回：带具体文字的错误，排错时看得懂。
pub type LrResult<T> = Result<T, LrError>;

/// 把 Result 变成给网页的 response。
pub fn into_response(msg_id: &str, r: LrResult<serde_json::Value>) -> serde_json::Value {
    match r {
        Ok(data) => serde_json::json!({
            "type": "response", "msgId": msg_id, "ok": true, "data": data
        }),
        Err(e) => serde_json::json!({
            "type": "response", "msgId": msg_id, "ok": false,
            "error": { "code": e.code, "message": e.message }
        }),
    }
}
