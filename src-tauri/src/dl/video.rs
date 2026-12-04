//! The video and audio grabber (IDM's "Download this video").
//!
//! yt-dlp lists a page's formats (`yt-dlp -J`) and downloads the one picked
//! in the island's quality sheet; ffmpeg merges video with audio and makes
//! MP3s. Neither ships in the installer: the first time, the island asks, and
//! DynIs fetches the official builds (yt-dlp's own release, and the ffmpeg
//! build yt-dlp publishes) into `<app data>/tools`, checked against the
//! SHA-256 sums those releases publish. yt-dlp updates itself weekly (`-U`).
//!
//! Sites that sell DRM-protected streams (Netflix, Prime Video, Disney+,
//! Spotify, Apple Music…) are refused up front: "Protected, can't download".
//! Cookies from the browser (only when the grab comes from the extension, for
//! sign-in or age-gated videos) live in memory and in a temporary file that
//! is deleted as soon as yt-dlp exits; they are never saved.

use super::{engine, names, now_ms, Job, Status};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter};

// "bloom-dl-video-offer" (the glyph) and "bloom-dl-video-bubble" are read
// by the island (App.tsx); the default quality here.
pub const KEY_QUALITY: &str = "bloom-dl-video-quality";

const YTDLP_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const FFMPEG_BASE: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/";
const FFMPEG_ZIP: &str = "ffmpeg-master-latest-win64-gpl.zip";
const UPDATE_EVERY_MS: i64 = 7 * 24 * 3600 * 1000;

/// How a grabbed download is fetched (saved with the download).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VideoMeta {
    /// The page (or stream) yt-dlp reads.
    pub page_url: String,
    /// yt-dlp's `-f` selector.
    pub format: String,
    /// "video", "audio" (M4A) or "mp3".
    pub kind: String,
    /// "1080p", "MP3"… for the list.
    pub label: String,
}

/// One row of the quality sheet.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QualityOption {
    pub id: String,
    pub label: String,
    /// "MP4", "M4A · 128 kbps"…
    pub detail: String,
    /// "video", "audio", "mp3" or "file" (a direct file the browser saw).
    pub kind: String,
    pub format: String,
    pub size: Option<u64>,
    pub height: Option<u32>,
    /// For "file": its address.
    pub url: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub title: String,
    pub duration: Option<f64>,
    pub thumbnail: Option<String>,
    pub site: String,
    pub options: Vec<QualityOption>,
}

/// A media file or stream the browser loaded on the page.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    pub url: String,
    /// "file", "hls" or "dash".
    pub kind: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub mime: Option<String>,
}

/// What the quality sheet shows.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GrabView {
    pub id: String,
    pub url: String,
    pub title: String,
    /// "tools" (asks to fetch yt-dlp + ffmpeg), "installing", "loading",
    /// "ready", "error" or "protected".
    pub state: String,
    pub progress: Option<f32>,
    pub error: Option<String>,
    pub info: Option<VideoInfo>,
    /// The option the default quality points at.
    pub preferred: Option<String>,
}

struct Grab {
    view: GrabView,
    cookies: Option<String>,
    streams: Vec<Stream>,
}

static GRAB: Mutex<Option<Grab>> = Mutex::new(None);
static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Cookies for a running grabbed download, by download id (memory only).
static COOKIES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn cookie_store() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    COOKIES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

// ── Pure helpers (unit tested) ──

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    host.split(':').next().unwrap_or("").to_ascii_lowercase()
}

fn host_is(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Sites whose streams are DRM-protected: nothing to offer.
pub fn is_protected(url: &str) -> bool {
    let host = host_of(url);
    const DRM: [&str; 16] = [
        "netflix.com",
        "primevideo.com",
        "disneyplus.com",
        "hotstar.com",
        "spotify.com",
        "music.apple.com",
        "tv.apple.com",
        "hulu.com",
        "max.com",
        "hbomax.com",
        "peacocktv.com",
        "paramountplus.com",
        "tidal.com",
        "deezer.com",
        "music.amazon.com",
        "crunchyroll.com",
    ];
    if DRM.iter().any(|d| host_is(&host, d)) {
        return true;
    }
    // Prime Video inside amazon.<tld>.
    host.split('.').any(|p| p == "amazon") && url.contains("/gp/video")
}

fn num(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64()).filter(|x| x.is_finite() && *x >= 0.0)
}

fn text<'a>(v: &'a serde_json::Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

fn has(v: &serde_json::Value, key: &str) -> bool {
    let s = text(v, key);
    !s.is_empty() && s != "none"
}

fn size_of(f: &serde_json::Value, duration: Option<f64>) -> Option<u64> {
    num(f, "filesize")
        .or_else(|| num(f, "filesize_approx"))
        .or_else(|| Some(num(f, "tbr")? * 1000.0 / 8.0 * duration?))
        .map(|s| s as u64)
        .filter(|s| *s > 0)
}

/// The "p" of a format: the short side, so a vertical 1080×1920 video is 1080p.
fn p_of(f: &serde_json::Value) -> Option<u32> {
    let h = num(f, "height")? as u32;
    Some(num(f, "width").map(|w| (w as u32).min(h)).unwrap_or(h)).filter(|p| *p > 0)
}

const HEIGHTS: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

/// The rung a format belongs on (within ~12% of a standard height).
fn rung(p: u32) -> Option<u32> {
    HEIGHTS
        .iter()
        .copied()
        .find(|h| (p as f64) >= *h as f64 * 0.88 && (p as f64) <= *h as f64 * 1.12)
}

fn mb(size: Option<u64>) -> String {
    match size {
        Some(s) if s >= 1024 * 1024 * 1024 => format!(" · {:.1} GB", s as f64 / 1073741824.0),
        Some(s) => format!(" · {} MB", (s as f64 / 1048576.0).ceil().max(1.0) as u64),
        None => String::new(),
    }
}

/// The quality sheet's rows from yt-dlp's format list: one row per standard
/// height (best format there, MP4/H.264 preferred so it merges into MP4),
/// then the best audio as M4A and as MP3.
pub fn build_options(formats: &[serde_json::Value], duration: Option<f64>) -> Vec<QualityOption> {
    let usable: Vec<&serde_json::Value> = formats
        .iter()
        .filter(|f| {
            let proto = text(f, "protocol");
            !text(f, "format_id").is_empty()
                && !proto.contains("mhtml")
                && text(f, "ext") != "mhtml"
                && !f.get("has_drm").and_then(|d| d.as_bool()).unwrap_or(false)
        })
        .collect();
    let audio: Vec<&serde_json::Value> = usable
        .iter()
        .copied()
        .filter(|f| has(f, "acodec") && !has(f, "vcodec"))
        .collect();
    let score_audio = |f: &&serde_json::Value| -> (bool, u64) {
        (text(f, "ext") == "m4a", num(f, "abr").or_else(|| num(f, "tbr")).unwrap_or(0.0) as u64)
    };
    let best_m4a = audio.iter().copied().filter(|f| text(f, "ext") == "m4a").max_by_key(|f| score_audio(f));
    let best_audio = audio.iter().copied().max_by_key(|f| score_audio(f));

    let mut out = Vec::new();
    for h in HEIGHTS {
        // Video-only formats at this height (to merge with audio), else
        // formats that carry both.
        let at = |f: &&serde_json::Value| has(f, "vcodec") && p_of(f).and_then(rung) == Some(h);
        let score = |f: &&serde_json::Value| -> (bool, u64) {
            let mp4 = text(f, "ext") == "mp4" && text(f, "vcodec").starts_with("avc");
            (mp4, num(f, "tbr").unwrap_or(0.0) as u64)
        };
        let video_only = usable
            .iter()
            .copied()
            .filter(|f| at(f) && !has(f, "acodec"))
            .max_by_key(|f| score(f));
        let muxed = usable
            .iter()
            .copied()
            .filter(|f| at(f) && has(f, "acodec"))
            .max_by_key(|f| score(f));
        let (format, size, ext) = match (video_only, best_m4a.or(best_audio), muxed) {
            (Some(v), Some(a), _) => {
                let size = size_of(v, duration).zip(size_of(a, duration)).map(|(x, y)| x + y);
                let mp4 = text(v, "ext") == "mp4" && text(a, "ext") == "m4a";
                (
                    format!("{}+{}/{}+ba/b", text(v, "format_id"), text(a, "format_id"), text(v, "format_id")),
                    size,
                    if mp4 { "MP4" } else { "MP4/MKV" },
                )
            }
            (_, _, Some(m)) => (
                text(m, "format_id").to_string(),
                size_of(m, duration),
                if text(m, "ext") == "mp4" { "MP4" } else { "Video" },
            ),
            (Some(v), None, None) => (
                text(v, "format_id").to_string(),
                size_of(v, duration),
                "Video only",
            ),
            _ => continue,
        };
        out.push(QualityOption {
            id: format!("v{h}"),
            label: if h == 2160 { "2160p 4K".into() } else { format!("{h}p") },
            detail: format!("{ext}{}", mb(size)),
            kind: "video".into(),
            format,
            size,
            height: Some(h),
            url: None,
        });
    }
    if let Some(a) = best_audio {
        let m4a = best_m4a.unwrap_or(a);
        let abr = num(m4a, "abr").map(|k| format!(" · {} kbps", k.round() as u64)).unwrap_or_default();
        let size = size_of(m4a, duration);
        out.push(QualityOption {
            id: "m4a".into(),
            label: "Audio".into(),
            detail: format!("M4A{abr}{}", mb(size)),
            kind: "audio".into(),
            format: format!("{}/ba[ext=m4a]/ba", text(m4a, "format_id")),
            size,
            height: None,
            url: None,
        });
        let mp3 = duration.map(|d| (d * 192_000.0 / 8.0) as u64);
        out.push(QualityOption {
            id: "mp3".into(),
            label: "MP3".into(),
            detail: format!("192 kbps{}", mb(mp3)),
            kind: "mp3".into(),
            format: "ba/b".into(),
            size: mp3,
            height: None,
            url: None,
        });
    }
    out
}

/// yt-dlp's `-J` answer → what the sheet shows.
pub fn parse_info(json: &serde_json::Value) -> Result<VideoInfo, String> {
    let entry = match json.get("_type").and_then(|t| t.as_str()) {
        // A playlist link: its first video.
        Some("playlist") => json
            .get("entries")
            .and_then(|e| e.as_array())
            .and_then(|e| e.iter().find(|x| x.is_object()))
            .ok_or("That page has no videos.")?,
        _ => json,
    };
    let duration = num(entry, "duration");
    let formats: Vec<serde_json::Value> = match entry.get("formats").and_then(|f| f.as_array()) {
        Some(f) => f.clone(),
        // A single file (no format list).
        None if entry.get("url").is_some() => vec![entry.clone()],
        None => Vec::new(),
    };
    let options = build_options(&formats, duration);
    if options.is_empty() {
        return Err("No downloadable video or audio was found on that page.".into());
    }
    let title = text(entry, "title").trim();
    Ok(VideoInfo {
        title: if title.is_empty() { "Video".into() } else { title.chars().take(200).collect() },
        duration,
        thumbnail: entry
            .get("thumbnail")
            .and_then(|t| t.as_str())
            .filter(|t| t.starts_with("https://"))
            .map(String::from),
        site: text(entry, "extractor_key").to_string(),
        options,
    })
}

/// Which row the default quality setting points at ("best", "1080",
/// "720" or "audio"): that height or the best one under it.
pub fn preferred(options: &[QualityOption], pref: &str) -> Option<String> {
    let videos = || options.iter().filter(|o| o.kind == "video");
    let pick = match pref {
        "audio" => options.iter().find(|o| o.kind == "audio"),
        "1080" | "720" => {
            let cap: u32 = pref.parse().unwrap_or(1080);
            videos()
                .filter(|o| o.height.unwrap_or(0) <= cap)
                .max_by_key(|o| o.height)
                .or_else(|| videos().min_by_key(|o| o.height))
        }
        _ => videos().max_by_key(|o| o.height),
    };
    pick.or_else(|| options.first()).map(|o| o.id.clone())
}

/// Rows for files the browser saw (direct MP4/WebM/M4A/MP3 addresses).
pub fn stream_options(streams: &[Stream]) -> Vec<QualityOption> {
    streams
        .iter()
        .filter(|s| s.kind == "file" && names::is_http_url(&s.url))
        .take(5)
        .enumerate()
        .map(|(i, s)| {
            let name = names::url_file_name(&s.url).unwrap_or_else(|| "file".into());
            let ext = Path::new(&name)
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "File".into());
            QualityOption {
                id: format!("file{i}"),
                label: format!("{ext} file"),
                detail: format!("{}{}", names::sanitize_file_name(&name), mb(s.size)),
                kind: "file".into(),
                format: String::new(),
                size: s.size,
                height: None,
                url: Some(s.url.clone()),
            }
        })
        .collect()
}

/// A cookie header as a Netscape cookies.txt for yt-dlp, scoped to the
/// page's site (and its subdomains).
pub fn netscape_cookies(page_url: &str, header: &str) -> String {
    let host = host_of(page_url);
    // The registrable part: youtube.com for www.youtube.com.
    let parts: Vec<&str> = host.split('.').collect();
    let domain = if parts.len() >= 2 { parts[parts.len() - 2..].join(".") } else { host.clone() };
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for pair in header.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else { continue };
        if name.is_empty() || name.contains(['\t', '\n', '\r']) || value.contains(['\t', '\n', '\r']) {
            continue;
        }
        out.push_str(&format!(".{domain}\tTRUE\t/\tTRUE\t0\t{name}\t{value}\n"));
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Our `--progress-template` line: `[dynis] <downloaded> <total> <estimate>`
/// (yt-dlp writes "NA" for what it doesn't know).
pub fn parse_progress(line: &str) -> Option<Progress> {
    let rest = line.trim().strip_prefix("[dynis]")?;
    let mut it = rest.split_whitespace();
    let n = |s: Option<&str>| s.and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0).map(|v| v as u64);
    let downloaded = n(it.next())?;
    let total = n(it.next());
    let estimate = n(it.next());
    Some(Progress {
        downloaded,
        total: total.or(estimate).filter(|t| *t > 0),
    })
}

/// Adds up progress across the files of one download (video, then audio).
#[derive(Default, Debug)]
pub struct Tally {
    base: u64,
    last: u64,
    last_total: u64,
}

impl Tally {
    /// Bytes so far and the best guess of the whole.
    pub fn add(&mut self, p: &Progress) -> (u64, u64) {
        if p.downloaded + 1024 < self.last {
            // The next file started.
            self.base += self.last_total.max(self.last);
        }
        self.last = p.downloaded;
        if let Some(t) = p.total {
            self.last_total = t;
        }
        (self.base + p.downloaded, self.base + self.last_total.max(p.downloaded))
    }
}

/// A file name for the download from the video's title.
pub fn file_stem(title: &str) -> String {
    // "AC/DC - Song" keeps both halves.
    let title = title.trim().replace(['/', '\\'], "-");
    if title.trim_matches(['.', ' ', '-']).is_empty() {
        return "Video".into();
    }
    let clean = names::sanitize_file_name(&title);
    let stem: String = clean.chars().take(120).collect();
    let stem = stem.trim_end_matches(['.', ' ']).to_string();
    if stem.is_empty() {
        "Video".into()
    } else {
        stem
    }
}

// ── Tools ──

pub fn tools_dir() -> Option<PathBuf> {
    Some(super::data_dir()?.join("tools"))
}
fn ytdlp() -> Option<PathBuf> {
    Some(tools_dir()?.join("yt-dlp.exe"))
}
fn ffmpeg() -> Option<PathBuf> {
    Some(tools_dir()?.join("ffmpeg.exe"))
}
pub fn tools_ready() -> bool {
    let ready = || ytdlp().is_some_and(|p| p.exists()) && ffmpeg().is_some_and(|p| p.exists());
    ready() || (seed_bundled_tools() && ready())
}

/// Where the installer put its copy of yt-dlp, ffmpeg and ffprobe.
static BUNDLED_TOOLS: OnceLock<PathBuf> = OnceLock::new();
const BUNDLED_NAMES: [&str; 3] = ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe"];

/// Remembers the installer's tools folder and puts them in place (in the
/// background), so video downloads never have to fetch anything first.
pub fn use_bundled_tools(resource_tools: PathBuf) {
    let _ = BUNDLED_TOOLS.set(resource_tools);
    std::thread::spawn(|| {
        seed_bundled_tools();
    });
}

/// Links (or copies) each bundled tool that the tools folder lacks. yt-dlp
/// lives in the tools folder, not the install folder, so its weekly `-U`
/// can update it. Returns whether anything was put in place.
fn seed_bundled_tools() -> bool {
    static SEEDING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = SEEDING.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(from), Some(dir)) = (BUNDLED_TOOLS.get(), tools_dir()) else { return false };
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut placed = false;
    for name in BUNDLED_NAMES {
        let (src, dst) = (from.join(name), dir.join(name));
        if dst.exists() || !src.exists() {
            continue;
        }
        let tmp = dir.join(format!("{name}.seed"));
        let _ = std::fs::remove_file(&tmp);
        let ok = std::fs::hard_link(&src, &tmp).is_ok() || std::fs::copy(&src, &tmp).is_ok();
        if ok && std::fs::rename(&tmp, &dst).is_ok() {
            placed = true;
            if name == "yt-dlp.exe" {
                let _ = std::fs::write(dir.join("yt-dlp-updated"), now_ms().to_string());
            }
        } else {
            let _ = std::fs::remove_file(&tmp);
            crate::diagnostics::record("video_tools", &format!("couldn't put the bundled {name} in place"));
        }
    }
    placed
}

fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    c.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The hash a release's checksum file gives for `name`.
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let hash = it.next()?;
        let file = it.next()?.trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Some networks reset connections to GitHub's download servers now and then
/// (os error 10054): one reset must not fail the whole tools download.
const FETCH_TRIES: u32 = 4;

async fn fetch_text(url: &str) -> Result<String, String> {
    let mut last = String::new();
    for attempt in 0..FETCH_TRIES {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(1500 * attempt as u64)).await;
        }
        match fetch_text_once(url).await {
            Ok(t) => return Ok(t),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn fetch_text_once(url: &str) -> Result<String, String> {
    let r = super::worker::client().get(url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}: HTTP {}", r.status()));
    }
    r.text().await.map_err(|e| e.to_string())
}

/// Downloads `url` to `to`, checking its SHA-256. `on` gets the bytes so far.
async fn fetch_checked(url: &str, to: &Path, sha: &str, mut on: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..FETCH_TRIES {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(1500 * attempt as u64)).await;
        }
        match fetch_checked_once(url, to, sha, &mut on).await {
            Ok(()) => return Ok(()),
            // A file that doesn't match its checksum won't match on a retry.
            Err(e) if e.contains("checksum") => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn fetch_checked_once(url: &str, to: &Path, sha: &str, on: &mut impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let mut r = super::worker::client().get(url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("Download failed: HTTP {}", r.status()));
    }
    let total = r.content_length();
    let tmp = to.with_extension("download");
    let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut got = 0u64;
    while let Some(chunk) = r.chunk().await.map_err(|e| e.to_string())? {
        hash.update(&chunk);
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        got += chunk.len() as u64;
        on(got, total);
    }
    drop(file);
    if hex(&hash.finalize()) != sha {
        let _ = std::fs::remove_file(&tmp);
        return Err("The download didn't match its published checksum, so it wasn't used.".into());
    }
    let _ = std::fs::remove_file(to);
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

async fn install_tools(on: impl Fn(f32) + Clone) -> Result<(), String> {
    let dir = tools_dir().ok_or("No app data folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // yt-dlp: ~18 MB of the whole; ffmpeg the rest.
    if !dir.join("yt-dlp.exe").exists() {
        let sums = fetch_text(&format!("{YTDLP_BASE}SHA2-256SUMS")).await?;
        let sha = checksum_for(&sums, "yt-dlp.exe").ok_or("yt-dlp's checksum list has no yt-dlp.exe")?;
        let f = on.clone();
        fetch_checked(&format!("{YTDLP_BASE}yt-dlp.exe"), &dir.join("yt-dlp.exe"), &sha, move |g, t| {
            if let Some(t) = t {
                f(0.15 * g as f32 / t as f32);
            }
        })
        .await?;
        let _ = std::fs::write(dir.join("yt-dlp-updated"), now_ms().to_string());
    }
    if !dir.join("ffmpeg.exe").exists() {
        let sums = fetch_text(&format!("{FFMPEG_BASE}checksums.sha256")).await?;
        let sha = checksum_for(&sums, FFMPEG_ZIP).ok_or("ffmpeg's checksum list has no Windows build")?;
        let zip_path = dir.join(FFMPEG_ZIP);
        let f = on.clone();
        fetch_checked(&format!("{FFMPEG_BASE}{FFMPEG_ZIP}"), &zip_path, &sha, move |g, t| {
            if let Some(t) = t {
                f(0.15 + 0.8 * g as f32 / t as f32);
            }
        })
        .await?;
        on(0.97);
        let result = extract_ffmpeg(&zip_path, &dir);
        let _ = std::fs::remove_file(&zip_path);
        result?;
    }
    on(1.0);
    Ok(())
}

/// Takes ffmpeg.exe and ffprobe.exe out of the build's zip.
fn extract_ffmpeg(zip_path: &Path, dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut found = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().replace('\\', "/");
        let Some(base) = name.rsplit('/').next() else { continue };
        if !name.contains("/bin/") || !(base == "ffmpeg.exe" || base == "ffprobe.exe") {
            continue;
        }
        let tmp = dir.join(format!("{base}.tmp"));
        let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        drop(out);
        std::fs::rename(&tmp, dir.join(base)).map_err(|e| e.to_string())?;
        found += 1;
    }
    if found < 2 {
        return Err("The ffmpeg download didn't contain ffmpeg.exe and ffprobe.exe.".into());
    }
    Ok(())
}

/// `yt-dlp -U` once a week, in the background.
fn update_weekly() {
    let (Some(dir), Some(exe)) = (tools_dir(), ytdlp()) else { return };
    let stamp = dir.join("yt-dlp-updated");
    let last: i64 = std::fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    if !exe.exists() || now_ms() - last < UPDATE_EVERY_MS {
        return;
    }
    let _ = std::fs::write(&stamp, now_ms().to_string());
    std::thread::spawn(move || {
        let _ = command(&exe).arg("-U").stdout(Stdio::null()).stderr(Stdio::null()).status();
    });
}

// ── The quality sheet ──

fn emit() {
    let view = GRAB.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|g| g.view.clone());
    if let Some(app) = super::APP.get() {
        let _ = app.emit("dl-video", &view);
    }
}

fn set_view(id: &str, f: impl FnOnce(&mut GrabView)) {
    if let Some(g) = GRAB.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if g.view.id == id {
            f(&mut g.view);
        }
    }
    emit();
}

fn temp_cookies(page_url: &str, header: Option<&str>) -> Option<PathBuf> {
    let header = header?;
    let dir = tools_dir()?.join("tmp");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("c{}-{}.txt", std::process::id(), super::new_id()));
    std::fs::write(&path, netscape_cookies(page_url, header)).ok()?;
    Some(path)
}

/// Asks yt-dlp what the page offers.
fn look_up(id: String) {
    let (url, cookies, streams) = {
        let g = GRAB.lock().unwrap_or_else(|e| e.into_inner());
        let Some(g) = g.as_ref().filter(|g| g.view.id == id) else { return };
        (g.view.url.clone(), g.cookies.clone(), g.streams.clone())
    };
    set_view(&id, |v| {
        v.state = "loading".into();
        v.error = None;
    });
    update_weekly();
    std::thread::spawn(move || {
        // Without the browser's cookies first: a signed-in YouTube session
        // gets no downloadable formats ("Requested format is not available"),
        // while the same page read anonymously (like a pasted link) works.
        // The cookies are only used when the page needs them (private,
        // members-only, age-restricted), and the download then uses them too.
        let mut result = read_page(&url, None);
        let mut needed_cookies = false;
        if result.is_err() && cookies.is_some() {
            if let Ok(info) = read_page(&url, cookies.as_deref()) {
                result = Ok(info);
                needed_cookies = true;
            }
        }
        if result.is_ok() && !needed_cookies {
            let mut g = GRAB.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(g) = g.as_mut().filter(|g| g.view.id == id) {
                g.cookies = None;
            }
        }
        let extra = stream_options(&streams);
        let pref = super::setting(KEY_QUALITY).unwrap_or_else(|| "best".into());
        set_view(&id, |v| match result {
            Ok(mut info) => {
                info.options.extend(extra);
                v.preferred = preferred(&info.options, &pref);
                if v.title.is_empty() {
                    v.title = info.title.clone();
                }
                v.info = Some(info);
                v.state = "ready".into();
            }
            Err(e) if !extra.is_empty() => {
                // yt-dlp doesn't know the site, but the browser saw files.
                v.preferred = extra.first().map(|o| o.id.clone());
                v.info = Some(VideoInfo {
                    title: v.title.clone(),
                    options: extra,
                    ..Default::default()
                });
                v.state = "ready".into();
                let _ = e;
            }
            Err(e) => {
                v.state = "error".into();
                v.error = Some(e);
            }
        });
    });
}

/// What yt-dlp says the page offers (with the browser's cookies, if given).
fn read_page(url: &str, cookies: Option<&str>) -> Result<VideoInfo, String> {
    let exe = ytdlp().ok_or("No app data folder")?;
    let cookie_file = temp_cookies(url, cookies);
    let mut c = command(&exe);
    c.args(["-J", "--no-playlist", "--no-warnings", "--playlist-items", "1"]);
    if let Some(f) = &cookie_file {
        c.arg("--cookies").arg(f);
    }
    c.arg("--").arg(url).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = c.output().map_err(|e| format!("Couldn't run yt-dlp: {e}"));
    if let Some(f) = cookie_file {
        let _ = std::fs::remove_file(f);
    }
    let out = out?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(friendly_error(&err));
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| "yt-dlp's answer couldn't be read.".to_string())?;
    parse_info(&json)
}

/// yt-dlp's last ERROR line, in plain words where we can.
pub fn friendly_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|l| l.contains("ERROR"))
        .unwrap_or_else(|| stderr.lines().last().unwrap_or(""))
        .trim();
    let l = line.to_lowercase();
    if l.contains("sign in") || l.contains("age") && l.contains("confirm") || l.contains("login") {
        return "This video needs you signed in. Use the DynIs button in your browser on that page.".into();
    }
    if l.contains("drm") {
        return "Protected, can't download.".into();
    }
    if l.contains("unsupported url") {
        return "That page isn't a video DynIs can read.".into();
    }
    if l.contains("private video") || l.contains("unavailable") {
        return "That video is private or unavailable.".into();
    }
    let msg = line.trim_start_matches("ERROR:").trim();
    let msg = msg.split_once("] ").map(|(_, m)| m).unwrap_or(msg);
    // "[site] <video id>: message"
    let msg = match msg.split_once(": ") {
        Some((id, rest)) if !id.contains(' ') => rest,
        _ => msg,
    };
    if msg.is_empty() {
        "yt-dlp couldn't read that page.".into()
    } else {
        msg.chars().take(200).collect()
    }
}

/// Opens the quality sheet for a page (the island's glyph, a pasted link,
/// or the extension's "Download video").
pub fn grab(url: String, title: String, cookies: Option<String>, streams: Vec<Stream>) -> Result<(), String> {
    if !names::is_http_url(&url) {
        return Err("Only http and https pages can be read.".into());
    }
    let id = super::new_id();
    let protected = is_protected(&url);
    let state = if protected {
        "protected"
    } else if tools_ready() {
        "loading"
    } else if INSTALLING.load(Ordering::Relaxed) {
        "installing"
    } else {
        "tools"
    };
    *GRAB.lock().unwrap_or_else(|e| e.into_inner()) = Some(Grab {
        view: GrabView {
            id: id.clone(),
            url,
            title: title.chars().take(200).collect(),
            state: state.into(),
            error: protected.then(|| "Protected, can't download.".into()),
            ..Default::default()
        },
        cookies,
        streams,
    });
    emit();
    if state == "loading" {
        look_up(id);
    }
    Ok(())
}

#[tauri::command]
pub fn video_grab(url: String, title: Option<String>) -> Result<(), String> {
    grab(url.trim().to_string(), title.unwrap_or_default(), None, Vec::new())
}

#[tauri::command]
pub fn video_state() -> Option<GrabView> {
    GRAB.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|g| g.view.clone())
}

#[tauri::command]
pub fn video_cancel() {
    *GRAB.lock().unwrap_or_else(|e| e.into_inner()) = None;
    emit();
}

/// "Download" in the consent sheet: fetches yt-dlp and ffmpeg.
#[tauri::command]
pub fn video_tools_install() {
    if INSTALLING.swap(true, Ordering::Relaxed) {
        return;
    }
    let id = video_state().map(|v| v.id).unwrap_or_default();
    set_view(&id, |v| {
        v.state = "installing".into();
        v.progress = Some(0.0);
        v.error = None;
    });
    tauri::async_runtime::spawn(async move {
        let last = Arc::new(Mutex::new(-1i32));
        let on = {
            let last = last.clone();
            move |p: f32| {
                // Whole percents only, so the island isn't flooded.
                let pct = (p * 100.0) as i32;
                let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
                if pct != *l {
                    *l = pct;
                    let id = video_state().map(|v| v.id).unwrap_or_default();
                    set_view(&id, |v| v.progress = Some(p));
                }
            }
        };
        let result = install_tools(on).await;
        INSTALLING.store(false, Ordering::Relaxed);
        let id = video_state().map(|v| v.id).unwrap_or_default();
        match result {
            Ok(()) => look_up(id),
            Err(e) => set_view(&id, |v| {
                crate::diagnostics::record("video_tools", &format!("install failed: {e}"));
                v.state = "tools".into();
                v.progress = None;
                v.error = Some(e);
            }),
        }
    });
}

/// A row picked in the quality sheet: queued like any download.
#[tauri::command]
pub fn video_pick(option: String) -> Result<String, String> {
    let (view, cookies) = {
        let g = GRAB.lock().unwrap_or_else(|e| e.into_inner());
        let g = g.as_ref().ok_or("The quality list has closed.")?;
        (g.view.clone(), g.cookies.clone())
    };
    let info = view.info.as_ref().ok_or("Still reading the page.")?;
    let o = info.options.iter().find(|o| o.id == option).ok_or("That quality isn't available.")?;
    let title = if view.title.is_empty() { info.title.clone() } else { view.title.clone() };
    let id = if o.kind == "file" {
        // A file the browser saw: DynIs's own multi-connection download.
        super::add(super::AddOptions {
            url: o.url.clone().unwrap_or_default(),
            referrer: Some(view.url.clone()),
            source: "video".into(),
            start: true,
            confirmed: true,
            ..Default::default()
        })?
    } else {
        let ext = match o.kind.as_str() {
            "mp3" => "mp3",
            "audio" => "m4a",
            _ => "mp4",
        };
        let name = format!("{}.{ext}", file_stem(&title));
        let id = super::add_video(
            name,
            VideoMeta {
                page_url: view.url.clone(),
                format: o.format.clone(),
                kind: o.kind.clone(),
                label: o.label.clone(),
            },
            o.size,
        )?;
        if let Some(c) = cookies {
            cookie_store().insert(id.clone(), c);
        }
        id
    };
    video_cancel();
    Ok(id)
}

// ── Running a grabbed download ──

/// yt-dlp's arguments for a download.
pub fn download_args(meta: &VideoMeta, dir: &Path, stem: &str, ffmpeg_dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-f".into(),
        meta.format.clone(),
        "--no-playlist".into(),
        "--continue".into(),
        "--no-mtime".into(),
        "--newline".into(),
        "--progress".into(),
        "--progress-template".into(),
        "download:[dynis] %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s".into(),
        "--print".into(),
        "after_move:[dynis-file]%(filepath)s".into(),
        "--ffmpeg-location".into(),
        ffmpeg_dir.to_string_lossy().into_owned(),
        "-o".into(),
        dir.join(format!("{stem}.%(ext)s")).to_string_lossy().into_owned(),
    ];
    match meta.kind.as_str() {
        "mp3" => a.extend(["-x", "--audio-format", "mp3", "--audio-quality", "0"].map(String::from)),
        "audio" => a.extend(["-x", "--audio-format", "m4a"].map(String::from)),
        _ => a.extend(["--merge-output-format", "mp4/mkv"].map(String::from)),
    }
    a
}

/// What a grabbed download ended as.
pub enum Ended {
    Finished(Option<PathBuf>),
    Stopped,
    Failed(String),
}

/// Runs yt-dlp for download `id` until it ends or is stopped.
pub fn run(id: &str, job: &Arc<Job>) -> Ended {
    let (meta, dir, stem) = {
        let e = engine();
        let Some(d) = e.items.iter().find(|d| d.id == id) else { return Ended::Stopped };
        let Some(meta) = d.video.clone() else { return Ended::Failed("Not a video download".into()) };
        let stem = Path::new(&d.file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Video".into());
        (meta, PathBuf::from(&d.dir), stem)
    };
    let (Some(exe), Some(tools)) = (ytdlp(), tools_dir()) else {
        return Ended::Failed("No app data folder".into());
    };
    if !tools_ready() {
        return Ended::Failed("yt-dlp and ffmpeg aren't installed. Open a video's quality list to get them.".into());
    }
    let _ = std::fs::create_dir_all(&dir);
    let cookies = cookie_store().get(id).cloned();
    let cookie_file = temp_cookies(&meta.page_url, cookies.as_deref());
    let mut c = command(&exe);
    c.args(download_args(&meta, &dir, &stem, &tools));
    if let Some(f) = &cookie_file {
        c.arg("--cookies").arg(f);
    }
    c.arg("--").arg(&meta.page_url).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = c.spawn();
    let ended = match child {
        Err(e) => Ended::Failed(format!("Couldn't run yt-dlp: {e}")),
        Ok(mut child) => watch(&mut child, job),
    };
    if let Some(f) = cookie_file {
        let _ = std::fs::remove_file(f);
    }
    if !matches!(ended, Ended::Stopped) {
        cookie_store().remove(id);
    }
    if job.removed.load(Ordering::Relaxed) {
        remove_partials(&dir, &stem);
    }
    ended
}

fn watch(child: &mut std::process::Child, job: &Arc<Job>) -> Ended {
    let file: Arc<Mutex<Option<PathBuf>>> = Arc::default();
    let error: Arc<Mutex<String>> = Arc::default();
    let tally: Arc<Mutex<Tally>> = Arc::default();
    let mut readers = Vec::new();
    let streams: Vec<Box<dyn Read + Send>> = [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    for s in streams {
        let (file, error, tally, job) = (file.clone(), error.clone(), tally.clone(), job.clone());
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                if let Some(p) = parse_progress(&line) {
                    let (got, total) = tally.lock().unwrap_or_else(|e| e.into_inner()).add(&p);
                    job.received.store(got, Ordering::Relaxed);
                    job.connections.store(1, Ordering::Relaxed);
                    *job.video_total.lock().unwrap_or_else(|e| e.into_inner()) = Some(total);
                } else if let Some(f) = line.trim().strip_prefix("[dynis-file]") {
                    *file.lock().unwrap_or_else(|e| e.into_inner()) = Some(PathBuf::from(f.trim()));
                } else if line.contains("ERROR") {
                    *error.lock().unwrap_or_else(|e| e.into_inner()) = line;
                }
            }
        }));
    }
    let status = loop {
        if job.stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            for r in readers {
                let _ = r.join();
            }
            return Ended::Stopped;
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(e) => return Ended::Failed(e.to_string()),
        }
    };
    for r in readers {
        let _ = r.join();
    }
    if status.success() {
        let f = file.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ended::Finished(f)
    } else {
        let e = error.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Ended::Failed(friendly_error(&e))
    }
}

/// yt-dlp's leftovers for a cancelled download: `<stem>.part`,
/// `<stem>.f137.mp4.part`, `<stem>.temp.mp4`, `.ytdl` files.
pub fn is_partial_of(name: &str, stem: &str) -> bool {
    let Some(rest) = name.strip_prefix(stem).and_then(|r| r.strip_prefix('.')) else {
        return false;
    };
    let fragment = rest
        .strip_prefix('f')
        .is_some_and(|r| r.split('.').next().is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) && r.contains('.'));
    rest.ends_with(".part") || rest.ends_with(".ytdl") || rest.starts_with("temp.") || rest.contains(".part-Frag") || fragment
}

fn remove_partials(dir: &Path, stem: &str) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if is_partial_of(&name, stem) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn status_after(stopped_as: Option<Status>, ended: &Ended) -> Status {
    match ended {
        Ended::Stopped => stopped_as.unwrap_or(Status::Paused),
        Ended::Finished(_) => Status::Done,
        Ended::Failed(_) => Status::Failed,
    }
}

/// Turns the extension's "Download video" into the quality sheet, and
/// brings the island to it.
pub fn accept_grab(url: String, title: String, cookies: Option<String>, streams: Vec<Stream>, app: &AppHandle) -> Result<(), String> {
    grab(url, title, cookies, streams)?;
    let _ = app.emit("dl-video-open", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn yt_formats() -> serde_json::Value {
        json!({
            "title": "A Talk",
            "duration": 600.0,
            "extractor_key": "Youtube",
            "thumbnail": "https://i.ytimg.com/vi/x/maxresdefault.jpg",
            "formats": [
                {"format_id": "sb0", "ext": "mhtml", "protocol": "mhtml", "vcodec": "none", "acodec": "none"},
                {"format_id": "139", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.5", "abr": 48.0, "filesize": 3_600_000},
                {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129.5, "filesize": 9_700_000},
                {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 140.0, "filesize": 9_900_000},
                {"format_id": "18", "ext": "mp4", "vcodec": "avc1.42001E", "acodec": "mp4a.40.2", "width": 640, "height": 360, "tbr": 500.0, "filesize": 37_000_000},
                {"format_id": "136", "ext": "mp4", "vcodec": "avc1.4d401f", "acodec": "none", "width": 1280, "height": 720, "tbr": 1500.0, "filesize": 110_000_000},
                {"format_id": "247", "ext": "webm", "vcodec": "vp9", "acodec": "none", "width": 1280, "height": 720, "tbr": 1600.0, "filesize": 100_000_000},
                {"format_id": "137", "ext": "mp4", "vcodec": "avc1.640028", "acodec": "none", "width": 1920, "height": 1080, "tbr": 4000.0, "filesize_approx": 300_000_000},
                {"format_id": "313", "ext": "webm", "vcodec": "vp9", "acodec": "none", "width": 3840, "height": 2160, "tbr": 18000.0},
                {"format_id": "drm1", "ext": "mp4", "vcodec": "avc1", "acodec": "none", "width": 2560, "height": 1440, "has_drm": true}
            ]
        })
    }

    #[test]
    fn quality_list_from_youtube_formats() {
        let info = parse_info(&yt_formats()).unwrap();
        assert_eq!(info.title, "A Talk");
        assert_eq!(info.site, "Youtube");
        let ids: Vec<&str> = info.options.iter().map(|o| o.id.as_str()).collect();
        // No 1440p (only a DRM format), no storyboard.
        assert_eq!(ids, ["v2160", "v1080", "v720", "v360", "m4a", "mp3"]);
        let o1080 = &info.options[1];
        assert_eq!(o1080.format, "137+140/137+ba/b");
        assert_eq!(o1080.size, Some(309_700_000));
        assert_eq!(o1080.detail, "MP4 · 296 MB");
        // 720p: the H.264 MP4 wins over a slightly bigger VP9.
        assert!(info.options[2].format.starts_with("136+140"));
        // 4K has no size given: estimated from the bitrate? none here (no tbr size) → tbr × duration.
        assert!(info.options[0].size.is_some());
        assert_eq!(info.options[0].detail.split(" · ").next(), Some("MP4/MKV"));
        let audio = &info.options[4];
        assert_eq!(audio.format, "140/ba[ext=m4a]/ba");
        assert_eq!(audio.detail, "M4A · 130 kbps · 10 MB");
        // MP3 at 192 kbps for 10 minutes ≈ 14 MB.
        assert_eq!(info.options[5].size, Some(14_400_000));
    }

    #[test]
    fn vertical_videos_count_by_their_short_side() {
        let f = json!({"formats": [
            {"format_id": "v", "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "width": 1080, "height": 1920}
        ]});
        let info = parse_info(&f).unwrap();
        assert_eq!(info.options[0].id, "v1080");
        assert_eq!(info.options[0].format, "v");
    }

    #[test]
    fn audio_only_sites_offer_audio() {
        let f = json!({"title": "Song", "duration": 200.0, "formats": [
            {"format_id": "hls_mp3_128", "ext": "mp3", "vcodec": "none", "acodec": "mp3", "abr": 128.0},
            {"format_id": "hls_opus_64", "ext": "opus", "vcodec": "none", "acodec": "opus", "abr": 64.0}
        ]});
        let info = parse_info(&f).unwrap();
        let ids: Vec<&str> = info.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["m4a", "mp3"]);
        assert_eq!(preferred(&info.options, "best").as_deref(), Some("m4a"));
    }

    #[test]
    fn empty_pages_and_playlists() {
        assert!(parse_info(&json!({"title": "x", "formats": []})).is_err());
        let pl = json!({"_type": "playlist", "entries": [yt_formats()]});
        assert_eq!(parse_info(&pl).unwrap().title, "A Talk");
    }

    #[test]
    fn default_quality_choice() {
        let o = parse_info(&yt_formats()).unwrap().options;
        assert_eq!(preferred(&o, "best").as_deref(), Some("v2160"));
        assert_eq!(preferred(&o, "1080").as_deref(), Some("v1080"));
        assert_eq!(preferred(&o, "720").as_deref(), Some("v720"));
        assert_eq!(preferred(&o, "audio").as_deref(), Some("m4a"));
        // Nothing at or under 720: the smallest there is.
        let only4k: Vec<QualityOption> = o.iter().filter(|x| x.id == "v2160").cloned().collect();
        assert_eq!(preferred(&only4k, "720").as_deref(), Some("v2160"));
    }

    #[test]
    fn drm_sites_are_skipped() {
        for url in [
            "https://www.netflix.com/watch/8000",
            "https://www.primevideo.com/detail/x",
            "https://www.amazon.de/gp/video/detail/B0",
            "https://www.disneyplus.com/video/1",
            "https://open.spotify.com/track/1",
            "https://music.apple.com/us/album/1",
        ] {
            assert!(is_protected(url), "{url}");
        }
        for url in ["https://www.youtube.com/watch?v=x", "https://www.amazon.com/dp/B0", "https://vimeo.com/1", "https://notnetflix.com/a"] {
            assert!(!is_protected(url), "{url}");
        }
    }

    #[test]
    fn progress_lines() {
        assert_eq!(parse_progress("[dynis] 1048576 4194304 NA"), Some(Progress { downloaded: 1048576, total: Some(4194304) }));
        assert_eq!(parse_progress("[dynis] 2048.0 NA 8192.5"), Some(Progress { downloaded: 2048, total: Some(8192) }));
        assert_eq!(parse_progress("[dynis] NA NA NA"), None);
        assert_eq!(parse_progress("[download] 5.0% of 10MiB"), None);
        let mut t = Tally::default();
        assert_eq!(t.add(&Progress { downloaded: 500_000, total: Some(1_000_000) }), (500_000, 1_000_000));
        assert_eq!(t.add(&Progress { downloaded: 1_000_000, total: Some(1_000_000) }), (1_000_000, 1_000_000));
        // The audio file starts: counted on top.
        assert_eq!(t.add(&Progress { downloaded: 10_000, total: Some(200_000) }), (1_010_000, 1_200_000));
    }

    #[test]
    fn cookies_file() {
        let s = netscape_cookies("https://www.youtube.com/watch?v=1", "SID=abc; PREF=f1=5000; bad\tname=1");
        assert!(s.starts_with("# Netscape HTTP Cookie File\n"));
        assert!(s.contains(".youtube.com\tTRUE\t/\tTRUE\t0\tSID\tabc\n"));
        assert!(s.contains("\tPREF\tf1=5000\n"));
        assert!(!s.contains("bad"));
    }

    #[test]
    fn checksums_and_errors() {
        let sums = format!("{}  yt-dlp\n{}  yt-dlp.exe\n", "a".repeat(64), "B".repeat(64));
        assert_eq!(checksum_for(&sums, "yt-dlp.exe"), Some("b".repeat(64)));
        assert_eq!(checksum_for(&sums, "ffmpeg.zip"), None);
        assert!(friendly_error("ERROR: [youtube] x: Sign in to confirm your age").contains("signed in"));
        assert_eq!(friendly_error("WARNING: x\nERROR: [generic] Unsupported URL: https://e.com"), "That page isn't a video DynIs can read.");
        assert_eq!(friendly_error("ERROR: [vimeo] 1: Something odd"), "Something odd");
    }

    #[test]
    fn arguments_and_leftovers() {
        let meta = VideoMeta { page_url: "https://youtu.be/x".into(), format: "137+140".into(), kind: "video".into(), label: "1080p".into() };
        let a = download_args(&meta, Path::new("C:\\D"), "A Talk", Path::new("C:\\T"));
        assert!(a.windows(2).any(|w| w[0] == "-f" && w[1] == "137+140"));
        assert!(a.windows(2).any(|w| w[0] == "--merge-output-format" && w[1] == "mp4/mkv"));
        assert!(a.iter().any(|x| x.ends_with("A Talk.%(ext)s")));
        let mp3 = VideoMeta { kind: "mp3".into(), ..meta };
        assert!(download_args(&mp3, Path::new("C:\\D"), "s", Path::new("C:\\T")).windows(2).any(|w| w[0] == "--audio-format" && w[1] == "mp3"));
        assert!(is_partial_of("A Talk.f137.mp4.part", "A Talk"));
        assert!(is_partial_of("A Talk.f137.mp4", "A Talk"));
        assert!(is_partial_of("A Talk.temp.mp4", "A Talk"));
        assert!(is_partial_of("A Talk.mp4.part", "A Talk"));
        assert!(!is_partial_of("A Talk.mp4", "A Talk"));
        assert!(!is_partial_of("A Talk 2.mp4.part", "A Talk"));
        assert_eq!(file_stem("  AC/DC: Live?  "), "AC-DC_ Live_");
        assert_eq!(file_stem("..."), "Video");
    }

    #[test]
    fn files_the_browser_saw() {
        let s = vec![
            Stream { url: "https://cdn.e.com/v/clip.mp4?t=1".into(), kind: "file".into(), size: Some(5 * 1048576), mime: None },
            Stream { url: "https://cdn.e.com/master.m3u8".into(), kind: "hls".into(), size: None, mime: None },
        ];
        let o = stream_options(&s);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].label, "MP4 file");
        assert_eq!(o[0].detail, "clip.mp4 · 5 MB");
        assert_eq!(o[0].kind, "file");
    }
}
