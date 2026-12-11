//! 轻量 HTTP 客户端：直接使用 Windows 自带的 WinHTTP，避免引入额外的网络依赖。
//!
//! 只实现 AI 接口需要的 `POST + JSON 请求体 + 读取完整响应`，请求在后台线程里同步执行，
//! 由 `crate::ai` 负责协议拼装与解析。非 Windows 平台返回明确错误（本项目只支持 Windows）。

#![allow(dead_code)]

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// 把 URL 拆成 (是否 https, 主机, 端口, 路径+查询串)。
fn parse_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let url = url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("URL 缺少协议前缀：{url}"))?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        other => return Err(format!("不支持的协议：{other}")),
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let default_port = if https { 443 } else { 80 };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty() && port.chars().all(|character| character.is_ascii_digit()) =>
        {
            (host, port.parse::<u16>().unwrap_or(default_port))
        }
        _ => (authority, default_port),
    };
    if host.is_empty() {
        return Err(format!("URL 缺少主机名：{url}"));
    }
    Ok((https, host.to_string(), port, path.to_string()))
}

/// 发送一个 JSON POST 请求并读取完整响应。
pub fn post_json(
    url: &str,
    headers: &[(String, String)],
    body: &str,
) -> Result<HttpResponse, String> {
    let (https, host, port, path) = parse_url(url)?;
    imp::post_json(&https, &host, port, &path, headers, body)
}

#[cfg(windows)]
mod imp {
    use super::HttpResponse;
    use std::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTP_PORT, INTERNET_DEFAULT_HTTPS_PORT,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::PCWSTR;

    /// WinHTTP 句柄的 RAII 包装，保证任何错误路径都会释放。
    struct WinHttpHandle(*mut c_void);

    impl WinHttpHandle {
        fn new(handle: *mut c_void) -> Option<Self> {
            if handle.is_null() {
                None
            } else {
                Some(Self(handle))
            }
        }

        fn raw(&self) -> *mut c_void {
            self.0
        }
    }

    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }

    fn wide_terminated(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn post_json(
        https: &bool,
        host: &str,
        port: u16,
        path: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> Result<HttpResponse, String> {
        let agent = wide_terminated("HackStudio/0.3");
        let host_wide = wide_terminated(host);
        let path_wide = wide_terminated(path);
        let verb_wide = wide_terminated("POST");
        let mut header_text = String::new();
        for (name, value) in headers {
            header_text.push_str(name);
            header_text.push_str(": ");
            header_text.push_str(value);
            header_text.push_str("\r\n");
        }
        let header_wide = header_text.encode_utf16().collect::<Vec<u16>>();
        let payload = body.as_bytes();

        unsafe {
            let session = WinHttpHandle::new(WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))
            .ok_or_else(|| "无法创建 WinHTTP 会话".to_owned())?;
            WinHttpSetTimeouts(session.raw(), 15_000, 20_000, 60_000, 240_000)
                .map_err(|error| format!("设置网络超时失败：{error}"))?;
            let default_port = if *https {
                INTERNET_DEFAULT_HTTPS_PORT
            } else {
                INTERNET_DEFAULT_HTTP_PORT
            };
            let connect = WinHttpHandle::new(WinHttpConnect(
                session.raw(),
                PCWSTR(host_wide.as_ptr()),
                if port == 0 { default_port } else { port },
                0,
            ))
            .ok_or_else(|| format!("无法连接主机 {host}"))?;
            let flags = if *https {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            };
            let request = WinHttpHandle::new(WinHttpOpenRequest(
                connect.raw(),
                PCWSTR(verb_wide.as_ptr()),
                PCWSTR(path_wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ))
            .ok_or_else(|| "无法创建 WinHTTP 请求".to_owned())?;
            let header_slice: Option<&[u16]> = if header_wide.is_empty() {
                None
            } else {
                Some(header_wide.as_slice())
            };
            let optional: Option<*const c_void> = if payload.is_empty() {
                None
            } else {
                Some(payload.as_ptr() as *const c_void)
            };
            WinHttpSendRequest(
                request.raw(),
                header_slice,
                optional,
                payload.len() as u32,
                payload.len() as u32,
                0,
            )
            .map_err(|error| format!("发送请求失败：{error}"))?;
            WinHttpReceiveResponse(request.raw(), std::ptr::null_mut())
                .map_err(|error| format!("接收响应失败：{error}"))?;

            let mut status_code: u32 = 0;
            let mut status_size = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.raw(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_size,
                std::ptr::null_mut(),
            )
            .map_err(|error| format!("读取 HTTP 状态码失败：{error}"))?;

            let mut buffer = vec![0u8; 16 * 1024];
            let mut response_body = Vec::new();
            loop {
                let mut read: u32 = 0;
                WinHttpReadData(
                    request.raw(),
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    &mut read,
                )
                .map_err(|error| format!("读取响应数据失败：{error}"))?;
                if read == 0 {
                    break;
                }
                response_body.extend_from_slice(&buffer[..read as usize]);
                if response_body.len() > 8 * 1024 * 1024 {
                    return Err("响应内容超过 8MB，已中止".to_owned());
                }
            }

            Ok(HttpResponse {
                status: status_code as u16,
                body: String::from_utf8_lossy(&response_body).into_owned(),
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::HttpResponse;

    pub fn post_json(
        _https: &bool,
        _host: &str,
        _port: u16,
        _path: &str,
        _headers: &[(String, String)],
        _body: &str,
    ) -> Result<HttpResponse, String> {
        Err("当前平台不支持内置网络请求，请在 Windows 上运行".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_and_http_urls() {
        let (https, host, port, path) =
            parse_url("https://api.deepseek.com/v1/chat/completions").unwrap();
        assert!(https);
        assert_eq!(host, "api.deepseek.com");
        assert_eq!(port, 443);
        assert_eq!(path, "/v1/chat/completions");

        let (https, host, port, path) =
            parse_url("http://127.0.0.1:11434/v1/chat/completions").unwrap();
        assert!(!https);
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 11434);
        assert_eq!(path, "/v1/chat/completions");
    }

    #[test]
    fn rejects_relative_urls() {
        assert!(parse_url("api.deepseek.com/v1").is_err());
    }

    /// 手动运行的真实网络冒烟测试：`cargo test -- --ignored live_http_smoke`。
    /// 不发真实 Key，预期服务端返回 4xx（能证明 WinHTTP 握手、TLS 与读取响应正常）。
    #[test]
    #[ignore]
    fn live_http_smoke() {
        let response = post_json(
            "https://api.deepseek.com/v1/chat/completions",
            &[("Content-Type".to_owned(), "application/json".to_owned())],
            "{\"model\":\"deepseek-chat\",\"messages\":[{\"role\":\"user\",\"content\":\"ping\"}]}",
        )
        .expect("网络请求失败");
        assert!(
            (400..500).contains(&response.status),
            "预期 4xx，实际 {}：{}",
            response.status,
            response.body
        );
        println!("status={} body={}", response.status, response.body);
    }
}
