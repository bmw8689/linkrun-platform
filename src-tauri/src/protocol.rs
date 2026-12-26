//! ProtocolService：只干一件事——把 linkrun:// 字符串拆成 origin + path。

use crate::error::ErrorCode;
use url::Url;

#[derive(Debug, Clone)]
pub struct LinkRunUrl {
    /// scheme://host[:port]，不带路径
    pub origin: String,
    /// 应用内路径，可能为空字符串
    pub path: String,
    /// 原始 query（不含 ?）
    pub query: Option<String>,
}

impl LinkRunUrl {
    /// 拼出真正要加载的页面地址
    pub fn page_url(&self, entry: &str) -> Result<Url, ErrorCode> {
        let p = if self.path.is_empty() || self.path == "/" { entry } else { &self.path };
        let mut s = format!("{}{}", self.origin, if p.starts_with('/') { p.to_string() } else { format!("/{}", p) });
        if let Some(q) = &self.query {
            s.push('?');
            s.push_str(q);
        }
        Url::parse(&s).map_err(|_| ErrorCode::Origin)
    }
}

/// SPEC.md §1 的解析规则，逐条照着写。
pub fn parse(raw: &str) -> Result<LinkRunUrl, ErrorCode> {
    let rest = raw.trim().strip_prefix("linkrun://").ok_or(ErrorCode::Protocol)?;
    if rest.is_empty() {
        return Err(ErrorCode::Protocol);
    }
    // 显式写了 http(s):// 就整段当 URL，否则默认 http（只给本机调试用）
    let full = if rest.starts_with("http://") || rest.starts_with("https://") {
        rest.to_string()
    } else {
        format!("http://{}", rest)
    };

    let url = Url::parse(&full).map_err(|_| ErrorCode::Protocol)?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(ErrorCode::Origin);
    }
    if url.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err(ErrorCode::Origin);
    }

    Ok(LinkRunUrl {
        origin: url.origin().ascii_serialization(),
        path: url.path().to_string(),
        query: url.query().map(|s| s.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_ip_port() {
        let u = parse("linkrun://127.0.0.1:8080/index.html").unwrap();
        assert_eq!(u.origin, "http://127.0.0.1:8080");
        assert_eq!(u.path, "/index.html");
    }

    #[test]
    fn explicit_https() {
        let u = parse("linkrun://https://a.example.com/app/x.html?y=1").unwrap();
        assert_eq!(u.origin, "https://a.example.com");
        assert_eq!(u.query.as_deref(), Some("y=1"));
    }

    #[test]
    fn bad() {
        assert_eq!(parse("http://x").unwrap_err(), ErrorCode::Protocol);
        assert_eq!(parse("linkrun://").unwrap_err(), ErrorCode::Protocol);
    }
}
