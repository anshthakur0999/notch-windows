//! One blocking HTTPS request over WinHTTP (already part of Windows, so no TLS library is linked).
//! Only called from worker threads.

use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

pub struct Resp {
    pub status: u32,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// No route, no DNS, a timeout: the connection, not the server, is the problem.
    Offline,
    Other(String),
}

/// A WinHTTP handle that closes itself.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Splits `https://host/path?query` into the host and everything after it.
fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let at = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    (!host.is_empty() && !host.contains(['@', ':'])).then_some((host, if path.is_empty() { "/" } else { path }))
}

/// WinHTTP reports a failure as a Win32 code in the 12000s; these are the ones that mean "no network".
fn offline(code: u32) -> bool {
    matches!(code, ERROR_WINHTTP_TIMEOUT | ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR | 12163)
}

fn fail(e: windows::core::Error) -> Fail {
    let code = (e.code().0 as u32) & 0xFFFF;
    if offline(code) { Fail::Offline } else { Fail::Other(format!("network error {code}")) }
}

/// Sends `body` (may be empty) and reads the whole answer (at most 4 MB). `headers` are `(name, value)`.
pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Resp, Fail> {
    let (host, path) = split(url).ok_or_else(|| Fail::Other("not an https address".into()))?;
    unsafe {
        let session = Handle(WinHttpOpen(&HSTRING::from("Notch"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(Fail::Other("WinHTTP would not open".into()));
        }
        let _ = WinHttpSetTimeouts(session.0, 8000, 8000, 15000, 20000);
        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if conn.0.is_null() {
            return Err(Fail::Other("WinHTTP would not connect".into()));
        }
        let req = Handle(WinHttpOpenRequest(conn.0, &HSTRING::from(method), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() {
            return Err(Fail::Other("WinHTTP would not start the request".into()));
        }
        let head: Vec<u16> = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect::<String>().encode_utf16().collect();
        let data = (!body.is_empty()).then(|| body.as_ptr().cast::<c_void>());
        WinHttpSendRequest(req.0, (!head.is_empty()).then_some(&head[..]), data, body.len() as u32, body.len() as u32, 0).map_err(fail)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(fail)?;

        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&mut status as *mut u32).cast()), &mut len, std::ptr::null_mut())
            .map_err(fail)?;

        let mut out = Vec::new();
        loop {
            let mut n = 0u32;
            WinHttpQueryDataAvailable(req.0, &mut n).map_err(fail)?;
            if n == 0 || out.len() > 4 << 20 {
                break;
            }
            let at = out.len();
            out.resize(at + n as usize, 0);
            let mut got = 0u32;
            WinHttpReadData(req.0, out[at..].as_mut_ptr().cast(), n, &mut got).map_err(fail)?;
            out.truncate(at + got as usize);
        }
        Ok(Resp { status, body: out })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_split_into_host_and_path_and_only_https_is_taken() {
        assert_eq!(split("https://oauth2.googleapis.com/token"), Some(("oauth2.googleapis.com", "/token")));
        assert_eq!(split("https://www.googleapis.com/calendar/v3/x?a=1&b=2"), Some(("www.googleapis.com", "/calendar/v3/x?a=1&b=2")));
        assert_eq!(split("https://example.com"), Some(("example.com", "/")));
        assert_eq!(split("http://example.com/"), None);
        assert_eq!(split("https://user@example.com/"), None, "no credentials in the address");
        assert_eq!(split("https:///x"), None);
    }
}
