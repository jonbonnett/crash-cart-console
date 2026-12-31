//! Opt-in update checker against GitHub Releases (`jonbonnett/crash-cart-console`).
//! Runs only when the user clicks "Check for Updates…" and uses built-in OS HTTPS
//! (`winhttp.dll` on Windows, `curl` on macOS/Linux) with zero extra crates.

use std::sync::mpsc::{self, Receiver};
use std::thread;

pub const RELEASES_URL: &str = "https://github.com/jonbonnett/crash-cart-console/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateResult {
    UpToDate(String),
    Available { latest: String, url: String },
    Error(String),
}

/// Starts a background check against GitHub Releases and returns a one-shot receiver.
pub fn check_async(wake: impl Fn() + Send + 'static) -> Receiver<UpdateResult> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = check_now(env!("CARGO_PKG_VERSION"));
        let _ = tx.send(res);
        wake();
    });
    rx
}

fn check_now(current: &str) -> UpdateResult {
    let body = match fetch_latest_json() {
        Ok(b) => b,
        Err(e) => return UpdateResult::Error(e),
    };
    let Some(tag) = json_string(&body, "tag_name") else {
        return UpdateResult::Error("Couldn't read the latest release version from GitHub.".into());
    };
    let url = json_string(&body, "html_url").unwrap_or_else(|| RELEASES_URL.to_string());
    if is_newer(&tag, current) {
        UpdateResult::Available { latest: tag, url }
    } else {
        UpdateResult::UpToDate(current.to_string())
    }
}

/// Parses a semver tuple `(major, minor, patch)` from strings like `"v2.2.0"` or `"2.1.2"`.
pub(crate) fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let core = s.trim().trim_start_matches(['v', 'V']).split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub(crate) fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Extracts a top-level JSON string value for `"key": "value"`.
pub(crate) fn json_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = json.find(&needle)?;
    let rest = &json[pos + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                if let Some(esc) = chars.next() {
                    out.push(esc);
                }
            }
            _ => out.push(c),
        }
    }
    None
}

#[cfg(windows)]
fn fetch_latest_json() -> Result<String, String> {
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    };
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    unsafe {
        let agent = w("CrashCartConsole");
        let h_session = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0);
        if h_session.is_null() {
            return Err("Couldn't initialize Windows HTTP client.".into());
        }
        let host = w("api.github.com");
        let h_conn = WinHttpConnect(h_session, host.as_ptr(), 443, 0);
        if h_conn.is_null() {
            WinHttpCloseHandle(h_session);
            return Err("Couldn't connect to api.github.com.".into());
        }
        let verb = w("GET");
        let path = w("/repos/jonbonnett/crash-cart-console/releases/latest");
        let h_req = WinHttpOpenRequest(h_conn, verb.as_ptr(), path.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
        if h_req.is_null() {
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_session);
            return Err("Couldn't open update request.".into());
        }
        let hdrs = w("Accept: application/vnd.github+json\r\n");
        let sent = WinHttpSendRequest(h_req, hdrs.as_ptr(), hdrs.len() as u32 - 1, std::ptr::null(), 0, 0, 0);
        let ok = sent != 0 && WinHttpReceiveResponse(h_req, std::ptr::null_mut()) != 0;
        let mut body = Vec::new();
        if ok {
            let mut buf = [0u8; 4096];
            loop {
                let mut read = 0u32;
                if WinHttpReadData(h_req, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0 || read == 0 {
                    break;
                }
                body.extend_from_slice(&buf[..read as usize]);
                if body.len() > 256 * 1024 {
                    break;
                }
            }
        }
        WinHttpCloseHandle(h_req);
        WinHttpCloseHandle(h_conn);
        WinHttpCloseHandle(h_session);
        if !ok || body.is_empty() {
            return Err("Couldn't reach GitHub Releases (check your internet connection).".into());
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }
}

#[cfg(not(windows))]
fn fetch_latest_json() -> Result<String, String> {
    let out = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "8",
            "-H",
            "User-Agent: CrashCartConsole",
            "-H",
            "Accept: application/vnd.github+json",
            "https://api.github.com/repos/jonbonnett/crash-cart-console/releases/latest",
        ])
        .output()
        .map_err(|e| format!("Couldn't run curl ({e})."))?;
    if !out.status.success() {
        return Err("Couldn't reach GitHub Releases (check your internet connection).".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_semver_and_github_release_json() {
        assert!(is_newer("v2.2.0", "2.1.2"));
        assert!(is_newer("2.1.3", "2.1.2"));
        assert!(!is_newer("v2.1.2", "2.1.2"));
        assert!(!is_newer("v2.1.1", "2.1.2"));
        let sample = r#"{"tag_name": "v2.3.0", "html_url": "https://github.com/jonbonnett/crash-cart-console/releases/tag/v2.3.0"}"#;
        assert_eq!(json_string(sample, "tag_name").as_deref(), Some("v2.3.0"));
        assert_eq!(
            json_string(sample, "html_url").as_deref(),
            Some("https://github.com/jonbonnett/crash-cart-console/releases/tag/v2.3.0")
        );
    }
}
