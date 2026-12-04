//! Browser → app handoff for DynIs Downloads.
//!
//! The browser starts `DynIs.exe` as its native messaging host (see
//! `crate::native_host`), a separate process from the running app. When the
//! extension wants DynIs to take a download over, the host drops the request
//! into `<data dir>/dl-inbox/<id>.json`. The app's engine picks it up (it
//! checks every 300 ms), queues the download and writes `<id>.ack`. The host
//! waits for that answer before telling the extension, and the extension
//! cancels the browser's own download only on a yes. If the app isn't
//! running (no fresh heartbeat in `dl-engine.json`) the answer is no at once
//! and the browser keeps the download.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// What the extension sends (`{"type":"takeover",…}`) and the host hands on.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub req_id: String,
    pub url: String,
    #[serde(default)]
    pub final_url: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    /// "Download with DynIs" from the menu: taken even with takeover off.
    #[serde(default)]
    pub force: bool,
    /// A .torrent file opened with DynIs (absolute path).
    #[serde(default)]
    pub torrent_file: Option<String>,
    /// "video": the extension's "Download video" (`url` is the page,
    /// `filename` its title): opens the island's quality sheet.
    #[serde(default)]
    pub kind: Option<String>,
    /// Media files and streams the browser saw on that page.
    #[serde(default)]
    pub streams: Vec<super::video::Stream>,
}

/// The app's answer.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Ack {
    pub ok: bool,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Heartbeat {
    pub pid: u32,
    pub updated: i64,
}

fn clip(s: Option<String>, max: usize) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| {
        !v.is_empty() && v.len() <= max && !v.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
    })
}

/// Bounds what a web page (through the extension) can hand the app: http(s)
/// URLs only, short single-line header values, a safe request id.
pub fn sanitize(r: Request) -> Option<Request> {
    let id_ok = !r.req_id.is_empty()
        && r.req_id.len() <= 64
        && r.req_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let file_ok = r.torrent_file.as_deref().is_some_and(|f| {
        f.len() < 2048 && f.to_lowercase().ends_with(".torrent") && std::path::Path::new(f).is_absolute()
    });
    let url_ok = super::names::is_http_url(&r.url) || super::torrent::is_magnet(&r.url);
    if !id_ok || r.url.len() > 8192 || !(url_ok || file_ok) {
        return None;
    }
    Some(Request {
        final_url: r
            .final_url
            .filter(|u| u.len() <= 8192 && super::names::is_http_url(u)),
        filename: clip(r.filename, 1024),
        mime: clip(r.mime, 200),
        referrer: r
            .referrer
            .filter(|u| u.len() <= 8192 && super::names::is_http_url(u)),
        cookies: clip(r.cookies, 16 * 1024),
        user_agent: clip(r.user_agent, 512),
        kind: r.kind.filter(|k| k == "video"),
        streams: r
            .streams
            .into_iter()
            .filter(|s| s.url.len() <= 4096 && super::names::is_http_url(&s.url) && matches!(s.kind.as_str(), "file" | "hls" | "dash"))
            .take(10)
            .map(|s| super::video::Stream { mime: clip(s.mime, 100), ..s })
            .collect(),
        ..r
    })
}

pub fn inbox_dir() -> Option<PathBuf> {
    Some(crate::native_host::data_dir()?.join("dl-inbox"))
}

pub fn heartbeat_path() -> Option<PathBuf> {
    Some(crate::native_host::data_dir()?.join("dl-engine.json"))
}

/// The engine wrote its heartbeat in the last 8 s.
pub fn engine_alive(now: i64) -> bool {
    heartbeat_path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Heartbeat>(&b).ok())
        .is_some_and(|h| (now - h.updated).abs() <= 8_000)
}

pub fn write_heartbeat(now: i64) {
    if let Some(p) = heartbeat_path() {
        crate::native_host::write_json_atomic(
            &p,
            &Heartbeat {
                pid: std::process::id(),
                updated: now,
            },
        );
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Host side: hands the request to the app and waits for its answer.
/// Drops a request in the inbox without waiting for an answer (files and
/// links opened with DynIs).
pub fn submit(req: &Request) -> bool {
    let Some(dir) = inbox_dir() else { return false };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("{}.json", req.req_id));
    let tmp = dir.join(format!("{}.tmp", req.req_id));
    let Ok(json) = serde_json::to_vec(req) else { return false };
    std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, &file).is_ok()
}

pub fn hand_off(req: &Request) -> Ack {
    let no = |e: &str| Ack {
        ok: false,
        id: None,
        error: Some(e.into()),
    };
    if !engine_alive(now_ms()) {
        return no("DynIs isn't running");
    }
    let Some(dir) = inbox_dir() else {
        return no("no data folder");
    };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("{}.json", req.req_id));
    let ack = dir.join(format!("{}.ack", req.req_id));
    let tmp = dir.join(format!("{}.tmp", req.req_id));
    let Ok(json) = serde_json::to_vec(req) else {
        return no("bad request");
    };
    if std::fs::write(&tmp, json).is_err() || std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return no("couldn't write the request");
    }
    let read_ack = || -> Option<Ack> {
        let a: Ack = serde_json::from_slice(&std::fs::read(&ack).ok()?).ok()?;
        let _ = std::fs::remove_file(&ack);
        Some(a)
    };
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(a) = read_ack() {
            return a;
        }
    }
    // No answer in 5 s. Take the request back if the app never picked it up:
    // the browser then keeps its download.
    if std::fs::remove_file(&file).is_ok() {
        return no("DynIs didn't answer");
    }
    // The app took it and is still answering: wait a little more. It has the
    // download either way, so the browser's copy would be a duplicate.
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(a) = read_ack() {
            return a;
        }
    }
    Ack {
        ok: true,
        id: None,
        error: None,
    }
}

/// App side: the requests waiting in the inbox (each is removed as read).
pub fn take_requests() -> Vec<Request> {
    let Some(dir) = inbox_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let now = std::time::SystemTime::now();
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > Duration::from_secs(60));
        match ext {
            "json" => {
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                // Removing it is how the host knows the app has it.
                if std::fs::remove_file(&path).is_err() {
                    continue;
                }
                if let Some(r) = serde_json::from_slice::<Request>(&bytes)
                    .ok()
                    .and_then(sanitize)
                {
                    out.push(r);
                }
            }
            // Answers nobody collected, and half-written requests.
            "ack" | "tmp" if old => {
                let _ = std::fs::remove_file(&path);
            }
            _ => {}
        }
    }
    out
}

pub fn write_ack(req_id: &str, ack: &Ack) {
    if let Some(dir) = inbox_dir() {
        crate::native_host::write_json_atomic(&dir.join(format!("{req_id}.ack")), ack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_from_pages_are_bounded() {
        let ok = Request {
            req_id: "abc-123".into(),
            url: "https://dl.example.com/a.zip".into(),
            final_url: Some("javascript:alert(1)".into()),
            referrer: Some("https://example.com/page".into()),
            cookies: Some("a=1; b=2".into()),
            user_agent: Some("Mozilla/5.0\r\nX-Evil: 1".into()),
            ..Default::default()
        };
        let s = sanitize(ok).unwrap();
        assert_eq!(s.final_url, None);
        assert_eq!(s.referrer.as_deref(), Some("https://example.com/page"));
        assert_eq!(s.cookies.as_deref(), Some("a=1; b=2"));
        // Header injection is dropped.
        assert_eq!(s.user_agent, None);
        assert!(sanitize(Request {
            req_id: "../x".into(),
            url: "https://a.b/c".into(),
            ..Default::default()
        })
        .is_none());
        assert!(sanitize(Request {
            req_id: "x".into(),
            url: "file:///etc/passwd".into(),
            ..Default::default()
        })
        .is_none());
        let json = r#"{"reqId":"r1","url":"https://a.b/c.iso","size":5,"force":true}"#;
        let r: Request = serde_json::from_str(json).unwrap();
        assert!(r.force && r.size == Some(5));
    }
}
