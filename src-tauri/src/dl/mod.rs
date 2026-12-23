//! DynIs Downloads: the built-in download manager (an IDM replacement).
//!
//! - `worker`: the HTTP side: up to 16 connections per file over byte
//!   ranges, dynamic segmentation, retries, speed limits.
//! - `segments`, `names`, `schedule`: pure logic (unit tested).
//! - `inbox`: how the browser extension hands downloads over, through the
//!   native messaging host.
//! - this file: the list (history), the queue (max simultaneous), the
//!   scheduler, "when the queue finishes", the clipboard catch, the island
//!   live activity, persistence and the commands the UI calls.
//!
//! State lives in `<app data>/downloads.json` (written every few seconds
//! while something runs) and each unfinished file in `<name>.dynis-part`
//! beside where it will end up, so a download survives an app restart or a
//! reboot and resumes from where it stopped.

pub mod handler;
pub mod inbox;
pub mod names;
pub mod schedule;
pub mod segments;
pub mod torrent;
pub mod video;
mod worker;

use crate::activities::{self, Activity};
use segments::Segment;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

// ── Settings (all optional; see SETTINGS.md) ──

pub const KEY_CONNECTIONS: &str = "bloom-dl-connections";
pub const KEY_CATEGORIES: &str = "bloom-dl-categories";
pub const KEY_FOLDER: &str = "bloom-dl-folder";
pub const KEY_MAX_ACTIVE: &str = "bloom-dl-max-active";
pub const KEY_LIMIT_ON: &str = "bloom-dl-speed-limit-on";
pub const KEY_TORRENT_HANDLER: &str = "bloom-dl-torrent-handler";
pub const KEY_LIMIT: &str = "bloom-dl-speed-limit";
pub const KEY_CLIPBOARD: &str = "bloom-dl-clipboard";
pub const KEY_TYPES: &str = "bloom-dl-file-types";
pub const KEY_TAKEOVER: &str = "bloom-dl-takeover";
pub const KEY_SCHED_ON: &str = "bloom-dl-sched-on";
pub const KEY_SCHED_START: &str = "bloom-dl-sched-start";
pub const KEY_SCHED_STOP: &str = "bloom-dl-sched-stop";
/// IDM's "Download File Info": a captured download waits for Download Now,
/// Later or Cancel in the island.
pub const KEY_ASK: &str = "bloom-dl-ask";

fn setting(key: &str) -> Option<String> {
    crate::platform::setting_str(key).filter(|v| !v.trim().is_empty())
}
fn setting_bool(key: &str, default: bool) -> bool {
    setting(key).map(|v| v == "true").unwrap_or(default)
}
fn setting_num(key: &str, default: u64, min: u64, max: u64) -> u64 {
    setting(key)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}
/// Connections per download: a number from Settings, or 0 for Auto (the
/// default: 4 for small files up to 25 for files over 100 GB).
pub fn connections_setting() -> usize {
    match setting(KEY_CONNECTIONS).as_deref().map(str::trim) {
        None | Some("") | Some("auto") => 0,
        Some(_) => setting_num(KEY_CONNECTIONS, 8, 1, 32) as usize,
    }
}
fn max_active() -> usize {
    setting_num(KEY_MAX_ACTIVE, 3, 1, 10) as usize
}
/// Whether a new download from `source` waits for the user first. Updates
/// (DynIs's own) never ask.
fn ask_first(source: &str) -> bool {
    source != "update" && setting_bool(KEY_ASK, true)
}
fn file_types() -> String {
    setting(KEY_TYPES).unwrap_or_else(|| names::DEFAULT_TYPES.to_string())
}

// ── The record ──

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Downloading,
    Paused,
    Done,
    Failed,
}

/// One download as saved. Cookies and headers stay in the backend (the
/// webview only ever sees `DownloadView`).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub final_url: Option<String>,
    pub file_name: String,
    /// The browser (or the user) chose the name; the server's isn't used.
    #[serde(default)]
    pub name_locked: bool,
    pub dir: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub received: u64,
    pub status: Status,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub resumable: bool,
    #[serde(default)]
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub mime: Option<String>,
    /// "browser", "clipboard", "manual", "update".
    #[serde(default)]
    pub source: String,
    /// Per-download cap, KB/s (the value; `limit_on` says whether it applies).
    #[serde(default)]
    pub speed_limit_kbps: Option<u64>,
    /// IDM's per-download "Use speed limiter". Absent in older records: on
    /// when a cap was set.
    #[serde(default)]
    pub limit_on: Option<bool>,
    pub added_ms: i64,
    #[serde(default)]
    pub finished_ms: Option<i64>,
    /// Queue position (lower starts first).
    #[serde(default)]
    pub order: i64,
    /// Set for torrents (magnet links and .torrent files).
    #[serde(default)]
    pub torrent: Option<torrent::TorrentMeta>,
    /// Just captured, waiting for Download Now / Later / Cancel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
    /// Set for videos and audio fetched with yt-dlp (the grabber).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<video::VideoMeta>,
    /// IDM's Description: a note typed in the New Download sheet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// A category picked in the sheet (else it follows the file type).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Waiting on the Duplicate Download sheet: the id of the download it
    /// repeats ("" when only a file of that name is in the folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    /// "Add the duplicate and overwrite the existing file".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overwrite: bool,
}

impl Download {
    pub fn path(&self) -> PathBuf {
        Path::new(&self.dir).join(&self.file_name)
    }
}

/// What the island and Settings see.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadView {
    pub id: String,
    pub url: String,
    pub file_name: String,
    pub dir: String,
    pub path: String,
    pub size: Option<u64>,
    pub received: u64,
    pub status: Status,
    pub error: Option<String>,
    pub resumable: bool,
    pub speed: u64,
    pub eta_secs: Option<u64>,
    pub connections: u32,
    pub added_ms: i64,
    pub finished_ms: Option<i64>,
    pub order: i64,
    pub speed_limit_kbps: Option<u64>,
    pub limit_on: bool,
    pub source: String,
    pub exists: bool,
    /// Waiting for Download Now / Later / Cancel.
    pub confirm: bool,
    /// The sheet is asking the server for the size and name right now.
    pub checking: bool,
    /// "Videos", "Music"… (picked in the sheet, else the file type's).
    pub category: Option<String>,
    pub description: String,
    /// Waiting on the Duplicate Download sheet (the repeated download's id).
    pub duplicate_of: Option<String>,
    /// For grabbed videos: the quality picked ("1080p", "MP3").
    pub video: Option<String>,
    /// The file's parts, IDM style: where each starts and ends, how much of it
    /// is written, and whether a connection is on it now. Empty once done.
    pub segments: Vec<SegmentView>,
    pub torrent: Option<torrent::TorrentView>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SegmentView {
    pub start: u64,
    pub end: u64,
    pub done: u64,
    pub active: bool,
}

/// The parts for the segment bar, in file order. `busy[i]` = a connection is
/// on `segs[i]`. A part of unknown end is drawn up to `size` (or what's
/// written). At most `MAX_SEGMENT_VIEWS` parts are sent.
pub fn segment_views(segs: &[Segment], busy: &[bool], size: Option<u64>) -> Vec<SegmentView> {
    let mut out: Vec<SegmentView> = segs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let end = if s.end == segments::UNKNOWN_END {
                size.unwrap_or(s.start + s.done).max(s.start + s.done)
            } else {
                s.end
            };
            SegmentView {
                start: s.start,
                end,
                done: s.done.min(end.saturating_sub(s.start)),
                active: busy.get(i).copied().unwrap_or(false),
            }
        })
        .filter(|v| v.end > v.start)
        .collect();
    out.sort_by_key(|v| v.start);
    out.truncate(MAX_SEGMENT_VIEWS);
    out
}

pub const MAX_SEGMENT_VIEWS: usize = 48;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub id: String,
    pub urls: Vec<String>,
    pub name: String,
    pub at: i64,
    /// "file" (links to files), "magnet" or "video" (a video page).
    pub kind: String,
}

/// How long a copied link's offer lasts (the island shows it at least 5 s).
const OFFER_MS: i64 = 30_000;
/// How long the island shows it (Keep Copied puts it away sooner).
const OFFER_SHOW_MS: i64 = 5_000;

/// What a copied text offers: links to files of a download type, else a
/// magnet, else a video page. None when it holds none of them.
fn offer_links(text: &str, types: &str) -> Option<(String, Vec<String>)> {
    let files = names::downloadable_links(text, types);
    if !files.is_empty() {
        return Some(("file".into(), files));
    }
    let words = || {
        text.split_whitespace()
            .map(|w| w.trim_matches(|c: char| c == '<' || c == '>' || c == '"' || c == '\'' || c == ','))
    };
    if let Some(m) = words().find(|w| torrent::is_magnet(w) && w.len() <= 8192) {
        return Some(("magnet".into(), vec![m.to_string()]));
    }
    words()
        .find(|w| names::is_video_link(w))
        .map(|v| ("video".into(), vec![v.to_string()]))
}

/// The offer's name: the file, the torrent, or "this video".
fn offer_name(kind: &str, links: &[String]) -> String {
    let first = match kind {
        "magnet" => names::sanitize_file_name(&torrent::magnet_name(&links[0])),
        "video" => return "this video".into(),
        _ => names::url_file_name(&links[0])
            .map(|n| names::sanitize_file_name(&n))
            .unwrap_or_else(|| "file".into()),
    };
    if links.len() > 1 {
        format!("{first} and {} more", links.len() - 1)
    } else {
        first
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub items: Vec<DownloadView>,
    pub offers: Vec<Offer>,
    /// "nothing", "sleep" or "shutdown" when the queue finishes (one time).
    pub after: String,
    /// Seconds left before sleep/shut down, while counting down.
    pub countdown: Option<i64>,
    pub default_folder: String,
    /// Refresh Download Link, while its sheet waits for a new link.
    pub refresh: Option<RefreshWait>,
}

/// Refresh Download Link (IDM's "Refresh download address"): a failed
/// download waiting for a new link to the same file. While it waits, the
/// next download the browser hands over (or link copied) for that file is
/// caught here instead of starting a new download.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RefreshWait {
    pub id: String,
    pub since: i64,
    /// What was caught: the new link and the browser's details for it.
    pub caught: Option<NewLink>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct NewLink {
    pub url: String,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// How long the sheet waits for the browser (then the catch stops).
const REFRESH_WAIT_MS: i64 = 10 * 60_000;

/// Whether a capture is the file a waiting refresh wants: the same name
/// (ignoring case and the browser's " (1)" copies) or the same size.
pub fn refresh_matches(d: &Download, name: Option<&str>, size: Option<u64>, url: &str) -> bool {
    let base = |n: &str| {
        let n = n.trim().to_lowercase();
        match (n.rfind(" ("), n.rfind(')'), n.rfind('.')) {
            (Some(a), Some(b), Some(dot)) if a < b && b + 1 == dot && n[a + 2..b].chars().all(|c| c.is_ascii_digit()) => {
                format!("{}{}", &n[..a], &n[dot..])
            }
            _ => n,
        }
    };
    let same_size = matches!((d.size, size), (Some(a), Some(b)) if a == b && a > 0);
    let name = name
        .map(str::to_string)
        .unwrap_or_else(|| names::choose_name(None, None, url, None));
    same_size || base(&name) == base(&d.file_name)
}

/// The answer to "is this new link the same file?".
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RefreshCheck {
    /// "same", "maybe" (use anyway?) or "different" (refused).
    pub verdict: String,
    pub reason: Option<String>,
    pub size: Option<u64>,
}

fn gb_or_mb(n: u64) -> String {
    crate::activities::downloads::format_bytes(n)
}

/// Same file: the sizes match. A different size is a different file; a
/// size either side doesn't know, or a link that can't resume part way,
/// is the user's call.
pub fn refresh_verdict(old_size: Option<u64>, received: u64, new_size: Option<u64>, ranges: bool) -> RefreshCheck {
    let check = |verdict: &str, reason: Option<String>| RefreshCheck { verdict: verdict.into(), reason, size: new_size };
    match (old_size, new_size) {
        (Some(a), Some(b)) if a != b => check(
            "different",
            Some(format!("This link is a different file: {} instead of {}", gb_or_mb(b), gb_or_mb(a))),
        ),
        (Some(_), Some(_)) if !ranges && received > 0 => check(
            "maybe",
            Some("This link can't continue part way, so the download would start over".into()),
        ),
        (Some(_), Some(_)) => check("same", None),
        _ => check("maybe", Some("This might be a different file: the server doesn't say its size".into())),
    }
}

/// A failure a new link would fix (expired, refused, gone) says how.
pub fn with_refresh_hint(msg: &str) -> String {
    if msg.starts_with("The server refused") || msg.starts_with("The file isn't on the server") || msg.starts_with(worker::EXPIRED) {
        format!("{msg}. Right-click → Refresh Download Link")
    } else {
        msg.to_string()
    }
}

/// Puts a new link on a download, keeping everything already downloaded,
/// and queues it to carry on.
fn apply_new_link(d: &mut Download, link: &NewLink) {
    d.url = link.url.clone();
    d.final_url = None;
    if link.referrer.is_some() {
        d.referrer = link.referrer.clone();
    }
    if link.cookies.is_some() {
        d.cookies = link.cookies.clone();
    }
    if link.user_agent.is_some() {
        d.user_agent = link.user_agent.clone();
    }
    d.error = None;
    d.status = Status::Queued;
}

#[derive(Serialize, Deserialize, Default)]
struct SavedState {
    #[serde(default)]
    items: Vec<Download>,
    #[serde(default)]
    after: String,
    /// The per-download cap last chosen (KB/s), the default for the next one.
    #[serde(default)]
    item_limit_kbps: Option<u64>,
}

/// The per-download cap a new toggle starts at (KB/s).
pub const DEFAULT_ITEM_LIMIT_KBPS: u64 = 512;

impl Download {
    pub fn limit_enabled(&self) -> bool {
        self.limit_on.unwrap_or(self.speed_limit_kbps.is_some())
    }
    /// Bytes per second for this download's own limiter (0 = no cap).
    pub fn limit_rate(&self) -> u64 {
        if self.limit_enabled() {
            self.speed_limit_kbps.unwrap_or(DEFAULT_ITEM_LIMIT_KBPS) * 1024
        } else {
            0
        }
    }
}

/// A running download's live counters, shared with its connections.
pub struct Job {
    pub stop: AtomicBool,
    /// What the job ends as once stopped (Paused, Queued…); None = removed.
    pub stopped_as: Mutex<Option<Status>>,
    pub removed: AtomicBool,
    pub received: AtomicU64,
    pub connections: AtomicU32,
    pub segs: Mutex<Vec<Segment>>,
    /// Which of `segs` has a connection on it now (for the segment bar).
    pub busy: Mutex<Vec<bool>>,
    pub limiter: worker::Limiter,
    pub last_error: Mutex<Option<String>>,
    /// Set when the download is removed while running: deleted at the end.
    pub remove_path: Mutex<Option<PathBuf>>,
    /// A grabbed video's whole size as yt-dlp reports it.
    pub video_total: Mutex<Option<u64>>,
}

impl Job {
    fn new() -> Self {
        Job {
            stop: AtomicBool::new(false),
            stopped_as: Mutex::new(None),
            removed: AtomicBool::new(false),
            received: AtomicU64::new(0),
            connections: AtomicU32::new(0),
            segs: Mutex::new(Vec::new()),
            busy: Mutex::new(Vec::new()),
            limiter: worker::Limiter::new(),
            last_error: Mutex::new(None),
            remove_path: Mutex::new(None),
            video_total: Mutex::new(None),
        }
    }
    fn stop_as(&self, status: Option<Status>) {
        *self.stopped_as.lock().unwrap_or_else(|e| e.into_inner()) = status;
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Live {
    speed: f64,
    /// The speed smoothed over about 5 s: the pill's time left.
    slow: f64,
    last_received: u64,
    last_at: i64,
}

#[derive(Default)]
pub(crate) struct Engine {
    items: Vec<Download>,
    jobs: HashMap<String, Arc<Job>>,
    live: HashMap<String, Live>,
    offers: Vec<Offer>,
    after: String,
    /// When the countdown ends (ms), while counting down.
    countdown_until: Option<i64>,
    /// Something finished since the queue was last idle.
    finished_since_idle: bool,
    dirty: bool,
    last_saved: i64,
    last_emitted: Option<Snapshot>,
    data_dir: Option<PathBuf>,
    item_limit_kbps: Option<u64>,
    /// Downloads that failed for a reason that passes (the server busy, the
    /// network gone): when each tries again on its own.
    retries: HashMap<String, Retry>,
    refresh: Option<RefreshWait>,
}

/// An automatic retry: how many in a row without progress, when the next
/// one starts, and how much had arrived at the last try.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Retry {
    attempt: u32,
    at: i64,
    received: u64,
}

/// The wait before automatic retry `attempt` (1-based): 2 s, 5 s, 15 s,
/// 30 s, then every 60 s. It never gives up on a passing failure.
fn retry_delay_ms(attempt: u32) -> i64 {
    match attempt {
        0 | 1 => 2_000,
        2 => 5_000,
        3 => 15_000,
        4 => 30_000,
        _ => 60_000,
    }
}

/// Whether a failure is worth trying again on its own: the server or the
/// network having a moment, not a missing file or a full disk.
fn retries_on_its_own(err: &worker::DlError, had_data: bool) -> bool {
    match err {
        worker::DlError::Transient(_) => true,
        // A server that served parts before and now refuses: usually its
        // rate limit (gofile and others), not the link being gone.
        worker::DlError::Fatal(m) => {
            had_data && (m == "The server stopped serving parts of the file" || m.starts_with("The server refused"))
        }
        worker::DlError::Stopped => false,
    }
}

/// A refusal (403) can be a busy server's rate limit, so it is retried, but
/// only a few times in a row without new data: after that it is an expired
/// link, and Refresh Download Link is the fix. Busy servers (429, 5xx) and
/// network trouble are retried for ever.
const REFUSED_RETRIES: u32 = 3;

fn gives_up_retrying(msg: &str, attempt: u32) -> bool {
    msg.starts_with("The server refused") && attempt > REFUSED_RETRIES
}

/// Next state of a download's automatic retry after a failure. Each chunk
/// resumes where it stopped (the segments are kept); new data since the
/// last try starts the waits from 2 s again.
fn next_retry(prev: Option<Retry>, received: u64, now: i64) -> Retry {
    let mut r = prev.unwrap_or_default();
    if received > r.received {
        r.attempt = 0;
    }
    r.attempt += 1;
    r.received = received;
    r.at = now + retry_delay_ms(r.attempt);
    r
}

static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static SEQ: AtomicU32 = AtomicU32::new(0);

pub(crate) fn engine() -> std::sync::MutexGuard<'static, Engine> {
    ENGINE
        .get_or_init(|| Mutex::new(Engine::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    activities::now_ms()
}

fn new_id() -> String {
    format!(
        "{:x}{:03x}",
        now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed) % 4096
    )
}

/// The base folder: the setting, else the system Downloads folder.
/// DynIs's data folder (downloads.json lives there).
pub fn data_dir() -> Option<PathBuf> {
    engine().data_dir.clone()
}

pub fn default_folder() -> PathBuf {
    setting(KEY_FOLDER)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(crate::activities::downloads::downloads_dir)
        .unwrap_or_else(std::env::temp_dir)
}

/// Folders chosen per category ("Remember this path for … category"), as a
/// JSON object in `bloom-dl-category-folders`.
pub const KEY_CATEGORY_FOLDERS: &str = "bloom-dl-category-folders";
/// What to do with a duplicate: "ask" (default), "number", "overwrite", "resume".
pub const KEY_DUPLICATE: &str = "bloom-dl-duplicate";

fn category_folders() -> HashMap<String, String> {
    setting(KEY_CATEGORY_FOLDERS)
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

/// A category's folder: the remembered one, else Downloads\<category> (when
/// categories are on), else Downloads. No category = Downloads.
pub fn folder_for_category(category: Option<&str>) -> PathBuf {
    let base = default_folder();
    let Some(c) = category.filter(|c| !c.is_empty() && *c != "General") else {
        return base;
    };
    if let Some(p) = category_folders().get(c).map(PathBuf::from).filter(|p| p.is_absolute()) {
        return p;
    }
    if setting_bool(KEY_CATEGORIES, true) {
        base.join(c)
    } else {
        base
    }
}

/// Where a file goes: Downloads\Videos, \Music, \Compressed, \Programs,
/// \Documents (when categories are on, or a folder remembered for the
/// category), else Downloads.
pub fn folder_for(name: &str) -> PathBuf {
    folder_for_category(names::category(name))
}

/// For the New Download sheet: the folder a category saves to.
#[tauri::command]
pub fn dl_category_folder(category: Option<String>) -> String {
    folder_for_category(category.as_deref()).to_string_lossy().into_owned()
}

/// The download a new link repeats: the same link, or the same file name in
/// the same folder. `Some("")` when only a file of that name is on disk.
pub fn find_duplicate(items: &[Download], url: &str, dir: &Path, name: &str) -> Option<String> {
    items
        .iter()
        .find(|d| {
            !d.confirm
                && (d.url == url
                    || d.final_url.as_deref() == Some(url)
                    || (Path::new(&d.dir) == dir && d.file_name.eq_ignore_ascii_case(name)))
        })
        .map(|d| d.id.clone())
        .or_else(|| dir.join(name).exists().then(String::new))
}

fn view(d: &Download, live: Option<&Live>, job: Option<&Arc<Job>>, default_kbps: u64) -> DownloadView {
    let speed = if d.status == Status::Downloading {
        live.map(|l| l.speed as u64).unwrap_or(0)
    } else {
        0
    };
    let received = job
        .map(|j| j.received.load(Ordering::Relaxed))
        .unwrap_or(d.received);
    let path = d.path();
    DownloadView {
        id: d.id.clone(),
        url: d.url.clone(),
        file_name: d.file_name.clone(),
        dir: d.dir.clone(),
        path: path.to_string_lossy().into_owned(),
        size: d.size,
        received,
        status: d.status,
        error: d.error.clone(),
        resumable: d.resumable,
        speed,
        eta_secs: segments::eta_secs(received, d.size, speed),
        connections: job
            .map(|j| j.connections.load(Ordering::Relaxed))
            .unwrap_or(0),
        added_ms: d.added_ms,
        finished_ms: d.finished_ms,
        order: d.order,
        speed_limit_kbps: Some(d.speed_limit_kbps.unwrap_or(default_kbps)),
        limit_on: d.limit_enabled(),
        source: d.source.clone(),
        exists: d.status != Status::Done || path.exists(),
        confirm: d.confirm,
        checking: d.confirm && looking_up().lock().unwrap_or_else(|e| e.into_inner()).contains(&d.id),
        category: d.category.clone().or_else(|| names::category(&d.file_name).map(String::from)),
        description: d.description.clone(),
        duplicate_of: d.duplicate_of.clone(),
        video: d.video.as_ref().map(|v| v.label.clone()),
        torrent: d.torrent.as_ref().map(|t| torrent::view(d, t)),
        segments: if d.status == Status::Done || d.torrent.is_some() || d.video.is_some() {
            Vec::new()
        } else if let Some(j) = job {
            let segs = j.segs.lock().unwrap_or_else(|e| e.into_inner());
            let busy = j.busy.lock().unwrap_or_else(|e| e.into_inner());
            segment_views(&segs, &busy, d.size)
        } else {
            segment_views(&d.segments, &[], d.size)
        },
    }
}

fn snapshot_of(e: &Engine) -> Snapshot {
    let mut items: Vec<DownloadView> = e
        .items
        .iter()
        .map(|d| {
            view(
                d,
                e.live.get(&d.id),
                e.jobs.get(&d.id),
                e.item_limit_kbps.unwrap_or(DEFAULT_ITEM_LIMIT_KBPS),
            )
        })
        .collect();
    items.sort_by_key(|d| std::cmp::Reverse(d.added_ms));
    Snapshot {
        items,
        offers: e.offers.clone(),
        after: if e.after.is_empty() {
            "nothing".into()
        } else {
            e.after.clone()
        },
        countdown: e.countdown_until.map(|u| ((u - now_ms()) / 1000).max(0)),
        default_folder: default_folder().to_string_lossy().into_owned(),
        refresh: e.refresh.clone().filter(|r| now_ms() - r.since < REFRESH_WAIT_MS),
    }
}

fn save(e: &mut Engine) {
    let Some(dir) = &e.data_dir else { return };
    let mut items = e.items.clone();
    // Running downloads save how far each connection got.
    for d in items.iter_mut() {
        if let Some(j) = e.jobs.get(&d.id) {
            let segs = j.segs.lock().unwrap_or_else(|x| x.into_inner()).clone();
            if !segs.is_empty() {
                d.segments = segs;
            }
            d.received = j.received.load(Ordering::Relaxed);
        }
    }
    crate::native_host::write_json_atomic(
        &dir.join("downloads.json"),
        &SavedState {
            items,
            after: e.after.clone(),
            item_limit_kbps: e.item_limit_kbps,
        },
    );
    e.dirty = false;
    e.last_saved = now_ms();
}

/// Tells the windows what changed (only when it did).
fn emit(e: &mut Engine) {
    let snap = snapshot_of(e);
    if e.last_emitted.as_ref() == Some(&snap) {
        return;
    }
    if let Some(app) = APP.get() {
        let _ = app.emit("dl-changed", &snap);
    }
    e.last_emitted = Some(snap);
}

// ── Adding ──

#[derive(Default, Clone, Debug)]
pub struct AddOptions {
    pub url: String,
    pub filename: Option<String>,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    /// A fixed folder (no category).
    pub dir: Option<PathBuf>,
    pub source: String,
    /// False adds it paused.
    pub start: bool,
    /// The user already chose it (the quality sheet): no "new download" sheet.
    pub confirmed: bool,
}

pub fn add(opts: AddOptions) -> Result<String, String> {
    if !names::is_http_url(&opts.url) {
        return Err("Only http and https links can be downloaded.".into());
    }
    let name = names::choose_name(
        opts.filename.as_deref(),
        None,
        &opts.url,
        opts.mime.as_deref(),
    );
    let dir = opts.dir.clone().unwrap_or_else(|| folder_for(&name));
    let id = new_id();
    let confirm = opts.start && !opts.confirmed && ask_first(&opts.source);
    let probe = confirm.then(|| worker::Target {
        url: opts.url.clone(),
        referrer: opts.referrer.clone(),
        cookies: opts.cookies.clone(),
        user_agent: opts.user_agent.clone(),
        headers: opts.headers.clone(),
    });
    let auto_dir = opts.dir.is_none();
    let mut e = engine();
    // IDM's Duplicate Download: ask, or follow the remembered choice.
    let mut dup = (opts.source != "update")
        .then(|| find_duplicate(&e.items, &opts.url, &dir, &name))
        .flatten();
    let mut overwrite = false;
    let mut confirm = confirm;
    if let Some(of) = dup.clone() {
        match setting(KEY_DUPLICATE).as_deref().unwrap_or("ask") {
            "number" => dup = None,
            "overwrite" => {
                dup = None;
                overwrite = true;
            }
            "resume" if !of.is_empty() => {
                drop(e);
                return Ok(resume_existing(&of));
            }
            "resume" => dup = None,
            _ => confirm = true,
        }
    }
    let probe = probe.or_else(|| {
        confirm.then(|| worker::Target {
            url: opts.url.clone(),
            referrer: opts.referrer.clone(),
            cookies: opts.cookies.clone(),
            user_agent: opts.user_agent.clone(),
            headers: opts.headers.clone(),
        })
    });
    let order = e.items.iter().map(|d| d.order).max().unwrap_or(0) + 1;
    e.items.push(Download {
        id: id.clone(),
        url: opts.url,
        final_url: None,
        file_name: name,
        name_locked: opts.filename.is_some(),
        dir: dir.to_string_lossy().into_owned(),
        size: opts.size.filter(|s| *s > 0),
        received: 0,
        status: if opts.start && !confirm {
            Status::Queued
        } else {
            Status::Paused
        },
        error: None,
        resumable: false,
        segments: Vec::new(),
        referrer: opts.referrer,
        cookies: opts.cookies,
        user_agent: opts.user_agent,
        headers: opts.headers,
        mime: opts.mime,
        source: opts.source,
        speed_limit_kbps: None,
        limit_on: None,
        added_ms: now_ms(),
        finished_ms: None,
        order,
        torrent: None,
        confirm,
        video: None,
        description: String::new(),
        category: None,
        duplicate_of: dup,
        overwrite,
    });
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    drop(e);
    if let Some(target) = probe {
        looking_up().lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone());
        let id = id.clone();
        tauri::async_runtime::spawn(async move {
            look_up(id.clone(), target, auto_dir).await;
            looking_up().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            // Show the outcome ("Unknown size" once nothing came back).
            let _ = with_item(&id, |_, _| ());
        });
    }
    Ok(id)
}

/// Waiting downloads whose size is being looked up (the sheet shows it).
fn looking_up() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// For the "new download" sheet: asks the server for the size and its name
/// for the file (first response only, nothing is saved).
async fn look_up(id: String, target: worker::Target, auto_dir: bool) {
    let job = Job::new();
    let probe = tokio::time::timeout(std::time::Duration::from_secs(15), worker::probe(&target, &job)).await;
    let Ok(Ok(p)) = probe else { return };
    let (size, disposition, mime) = (p.size, p.disposition, p.mime);
    drop(p.response);
    let mut e = engine();
    let Some(d) = e.items.iter_mut().find(|d| d.id == id && d.confirm) else {
        return;
    };
    apply_lookup(d, size, disposition.as_deref(), mime, auto_dir);
    e.dirty = true;
    emit(&mut e);
}

/// What the lookup learned, applied to a waiting download (its name only
/// when nobody chose one).
fn apply_lookup(d: &mut Download, size: Option<u64>, disposition: Option<&str>, mime: Option<String>, auto_dir: bool) {
    if d.size.is_none() {
        d.size = size.filter(|s| *s > 0);
    }
    if d.mime.is_none() {
        d.mime = mime;
    }
    if !d.name_locked {
        let name = names::choose_name(None, disposition, &d.url, d.mime.as_deref());
        if name != d.file_name {
            if auto_dir && d.dir == folder_for(&d.file_name).to_string_lossy() {
                d.dir = folder_for(&name).to_string_lossy().into_owned();
            }
            d.file_name = name;
        }
    }
}

/// The status and file of a download (for the updater).
pub fn status_of(id: &str) -> Option<(Status, PathBuf, Option<u64>, Option<String>)> {
    let e = engine();
    e.items
        .iter()
        .find(|d| d.id == id)
        .map(|d| (d.status, d.path(), d.size, d.error.clone()))
}

// ── The queue ──

/// Starts queued downloads while fewer than the maximum are running.
fn pump(e: &mut Engine) {
    let Some(app) = APP.get().cloned() else {
        return;
    };
    let mut running = e
        .items
        .iter()
        .filter(|d| d.status == Status::Downloading)
        .count();
    let limit = max_active();
    while running < limit {
        let Some(next) = e
            .items
            .iter()
            .filter(|d| d.status == Status::Queued && !e.jobs.contains_key(&d.id))
            .min_by_key(|d| d.order)
            .map(|d| d.id.clone())
        else {
            break;
        };
        let job = Arc::new(Job::new());
        if let Some(d) = e.items.iter_mut().find(|d| d.id == next) {
            d.status = Status::Downloading;
            d.error = None;
            job.received.store(d.received, Ordering::Relaxed);
            *job.segs.lock().unwrap_or_else(|x| x.into_inner()) = d.segments.clone();
            job.limiter.rate.store(d.limit_rate(), Ordering::Relaxed);
        }
        e.jobs.insert(next.clone(), job.clone());
        e.live.insert(
            next.clone(),
            Live {
                last_at: now_ms(),
                last_received: job.received.load(Ordering::Relaxed),
                ..Default::default()
            },
        );
        e.dirty = true;
        running += 1;
        let app = app.clone();
        let is_torrent = e.items.iter().any(|d| d.id == next && d.torrent.is_some());
        let is_video = e.items.iter().any(|d| d.id == next && d.video.is_some());
        if is_torrent {
            tauri::async_runtime::spawn(run_torrent_job(app, next, job));
        } else if is_video {
            std::thread::spawn(move || run_video_job(app, next, job));
        } else {
            tauri::async_runtime::spawn(run_job(app, next, job));
        }
    }
}

/// Picks the final name and keeps or drops earlier progress, once the
/// server's first answer is in.
fn prepare(
    id: &str,
    probe: &worker::Probe,
) -> Result<(PathBuf, String, Option<Vec<Segment>>), String> {
    let mut e = engine();
    let others: Vec<(String, String)> = e
        .items
        .iter()
        .filter(|d| d.id != id && d.status != Status::Done && d.status != Status::Failed)
        .map(|d| (d.dir.clone(), d.file_name.to_lowercase()))
        .collect();
    let d = e
        .items
        .iter_mut()
        .find(|d| d.id == id)
        .ok_or("The download was removed.")?;
    d.final_url = Some(probe.final_url.clone());
    if d.mime.is_none() {
        d.mime = probe.mime.clone();
    }
    let old_part = worker::part_path(Path::new(&d.dir), &d.file_name);
    let part_len = std::fs::metadata(&old_part).ok().map(|m| m.len());
    let kept = if d.segments.is_empty() {
        None
    } else {
        segments::reconcile_on_resume(&d.segments, d.size, part_len, probe.size, probe.ranges)
    };
    if kept.is_none() {
        // A new start: the name can still follow the server.
        if part_len.is_some() {
            let _ = std::fs::remove_file(&old_part);
        }
        if !d.name_locked {
            let name = names::choose_name(
                None,
                probe.disposition.as_deref(),
                &probe.final_url,
                probe.mime.as_deref(),
            );
            // A name from the server can move it to another category folder.
            if names::category(&name) != names::category(&d.file_name)
                && Path::new(&d.dir) == folder_for(&d.file_name)
            {
                d.dir = folder_for(&name).to_string_lossy().into_owned();
            }
            d.file_name = name;
            d.name_locked = true;
        }
        let dir = PathBuf::from(&d.dir);
        let taken = |n: &str| {
            dir.join(n).exists()
                || worker::part_path(&dir, n).exists()
                || others
                    .iter()
                    .any(|(od, on)| Path::new(od) == dir && *on == n.to_lowercase())
        };
        if !d.overwrite {
            d.file_name = names::unique_name(&d.file_name, taken);
        }
        d.segments.clear();
        d.received = 0;
    }
    d.size = probe.size.or(d.size);
    d.resumable = probe.ranges;
    let out = (PathBuf::from(&d.dir), d.file_name.clone(), kept);
    e.dirty = true;
    save(&mut e);
    Ok(out)
}

async fn run_job(app: AppHandle, id: String, job: Arc<Job>) {
    let target = {
        let e = engine();
        let Some(d) = e.items.iter().find(|d| d.id == id) else {
            return;
        };
        worker::Target {
            url: d.url.clone(),
            referrer: d.referrer.clone(),
            cookies: d.cookies.clone(),
            user_agent: d.user_agent.clone(),
            headers: d.headers.clone(),
        }
    };
    let pid = id.clone();
    let result = worker::run(target, job.clone(), connections_setting(), move |p| {
        prepare(&pid, p)
    })
    .await;
    let mut e = engine();
    e.jobs.remove(&id);
    e.live.remove(&id);
    let removed = job.removed.load(Ordering::Relaxed);
    let segs = job.segs.lock().unwrap_or_else(|x| x.into_inner()).clone();
    let mut finished: Option<(String, bool, String)> = None;
    let mut auto_retry: Option<(String, u64, String)> = None;
    if removed {
        // Cancelled: its part file goes too.
        if let Ok((_, part)) = &result {
            let _ = std::fs::remove_file(part);
        }
        if let Some(part) = job
            .remove_path
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .take()
        {
            let _ = std::fs::remove_file(part);
        }
    } else if let Some(d) = e.items.iter_mut().find(|d| d.id == id) {
        match result {
            Ok((outcome, part)) => {
                let dir = PathBuf::from(&d.dir);
                let mut target = dir.join(&d.file_name);
                if target.exists() && d.overwrite {
                    let _ = std::fs::remove_file(&target);
                }
                if target.exists() {
                    let name = names::unique_name(&d.file_name, |n| dir.join(n).exists());
                    target = dir.join(&name);
                    d.file_name = name;
                }
                match std::fs::rename(&part, &target) {
                    Ok(()) => {
                        d.status = Status::Done;
                        d.error = None;
                        d.finished_ms = Some(now_ms());
                        d.size = outcome.size;
                        d.received = outcome.size.unwrap_or(d.received);
                        d.segments.clear();
                        d.final_url = Some(outcome.final_url);
                        d.resumable = outcome.resumable;
                        finished = Some((d.id.clone(), true, d.file_name.clone()));
                        auto_retry = None;
                    }
                    Err(err) => {
                        d.status = Status::Failed;
                        d.error = Some(format!("Couldn't save the file: {err}"));
                        finished = Some((d.id.clone(), false, d.file_name.clone()));
                    }
                }
            }
            Err(err) => {
                let stopped_as = *job.stopped_as.lock().unwrap_or_else(|x| x.into_inner());
                d.status = worker::status_after(stopped_as, &err);
                d.received =
                    segments::received(&segs).max(if segs.is_empty() { d.received } else { 0 });
                if !segs.is_empty() {
                    d.segments = segs;
                }
                if d.status == Status::Failed {
                    d.error = Some(with_refresh_hint(&err.message()));
                    finished = Some((d.id.clone(), false, d.file_name.clone()));
                    if d.torrent.is_none() && d.video.is_none() && retries_on_its_own(&err, d.received > 0) {
                        auto_retry = Some((d.id.clone(), d.received, err.message()));
                    }
                }
            }
        }
    }
    // A passing failure: try again on its own after a wait, instead of
    // leaving it for the user to resume.
    if let Some((rid, received, msg)) = auto_retry {
        let e = &mut *e;
        let r = next_retry(e.retries.get(&rid).copied(), received, now_ms());
        if gives_up_retrying(&msg, r.attempt) {
            // Refused again and again with nothing new: the link most likely
            // expired. Say how to fix it instead of retrying forever.
            e.retries.remove(&rid);
            if let Some(d) = e.items.iter_mut().find(|d| d.id == rid) {
                d.error = Some(with_refresh_hint(&msg));
            }
        } else {
            e.retries.insert(rid.clone(), r);
            if let Some(d) = e.items.iter_mut().find(|d| d.id == rid) {
                d.error = Some(format!("{msg}. Retrying in {} s", retry_delay_ms(r.attempt) / 1000));
            }
            // Not a failure to announce: it carries on by itself.
            finished = None;
        }
    }
    if let Some((_, true, _)) = &finished {
        e.finished_since_idle = true;
    }
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    drop(e);
    if let Some((fid, ok, name)) = finished {
        // A .torrent the browser handed over opens as a torrent, like uTorrent.
        if ok && torrent_file_from_browser(&fid) {
            if let Some(path) = engine().items.iter().find(|d| d.id == fid).map(|d| d.path()) {
                let _ = add_torrent_file(&path, "browser");
            }
        }
        lift_finished(&app, &fid, ok, name);
    }
}

fn torrent_file_from_browser(id: &str) -> bool {
    engine().items.iter().any(|d| {
        d.id == id && d.source == "browser" && d.torrent.is_none() && d.file_name.to_lowercase().ends_with(".torrent")
    })
}

/// The island's "Downloaded" moment (gone after ~7 s; finished downloads
/// live in the Downloads page and Settings → Downloads).
fn lift_finished(app: &AppHandle, fid: &str, ok: bool, name: String) {
    activities::lift(
        app,
        Activity {
            id: format!("dynis-dl-done-{fid}"),
            kind: "dyn-download-done".into(),
            priority: 4,
            started_ms: 0,
            expires_ms: None,
            lift_until_ms: None,
            signal: Some(if ok { "positive" } else { "alert" }.into()),
            icon: Some(if ok { "download-done" } else { "custom-failed" }.into()),
            title: name,
            value: Some(if ok { "Downloaded" } else { "Failed" }.into()),
            detail: Some(fid.to_string()),
            progress: None,
            action: Some("panel:downloads".into()),
        },
        if ok { 7_000 } else { 10_000 },
    );
}

// ── Torrents ──

async fn run_torrent_job(app: AppHandle, id: String, job: Arc<Job>) {
    let done_app = app.clone();
    let ended = torrent::run(&id, &job, move |fid| {
        // Downloaded: Done now, even while it keeps sharing.
        let name = {
            let mut e = engine();
            e.finished_since_idle = true;
            e.dirty = true;
            let name = e.items.iter_mut().find(|d| d.id == fid).map(|d| {
                d.status = Status::Done;
                d.error = None;
                d.finished_ms = Some(now_ms());
                d.received = d.size.unwrap_or(d.received);
                d.file_name.clone()
            });
            pump(&mut e);
            save(&mut e);
            emit(&mut e);
            name
        };
        if let Some(name) = name {
            lift_finished(&done_app, fid, true, name);
        }
    })
    .await;
    let mut e = engine();
    e.jobs.remove(&id);
    e.live.remove(&id);
    let hash = e
        .items
        .iter()
        .find(|d| d.id == id)
        .and_then(|d| d.torrent.as_ref().map(|t| t.info_hash.clone()))
        .unwrap_or_default();
    torrent::cleanup(&id, &hash, &job);
    let mut failed: Option<String> = None;
    if !job.removed.load(Ordering::Relaxed) {
        let stopped_as = *job.stopped_as.lock().unwrap_or_else(|x| x.into_inner());
        if let Some(d) = e.items.iter_mut().find(|d| d.id == id) {
            if let Some(t) = d.torrent.as_mut() {
                t.seeding = false;
            }
            if d.status != Status::Done {
                d.status = torrent::status_after(stopped_as, &ended);
                if let torrent::Ended::Failed(msg) = &ended {
                    d.error = Some(msg.clone());
                    failed = Some(d.file_name.clone());
                }
            }
        }
    }
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    drop(e);
    if let Some(name) = failed {
        lift_finished(&app, &id, false, name);
    }
}

/// Runs a grabbed video (yt-dlp, on its own thread) and records how it ended.
fn run_video_job(app: AppHandle, id: String, job: Arc<Job>) {
    let ended = video::run(&id, &job);
    let mut e = engine();
    e.jobs.remove(&id);
    e.live.remove(&id);
    let mut lift: Option<(bool, String)> = None;
    if !job.removed.load(Ordering::Relaxed) {
        let stopped_as = *job.stopped_as.lock().unwrap_or_else(|x| x.into_inner());
        if let Some(d) = e.items.iter_mut().find(|d| d.id == id) {
            d.received = job.received.load(Ordering::Relaxed);
            d.status = video::status_after(stopped_as, &ended);
            match &ended {
                video::Ended::Finished(file) => {
                    if let Some(name) = file.as_ref().and_then(|f| f.file_name()) {
                        d.file_name = name.to_string_lossy().into_owned();
                    }
                    let size = std::fs::metadata(d.path()).map(|m| m.len()).ok();
                    d.size = size.or(d.size);
                    d.received = d.size.unwrap_or(d.received);
                    d.error = None;
                    d.finished_ms = Some(now_ms());
                    lift = Some((true, d.file_name.clone()));
                }
                video::Ended::Failed(msg) => {
                    d.error = Some(msg.clone());
                    lift = Some((false, d.file_name.clone()));
                }
                video::Ended::Stopped => {}
            }
        }
    }
    if matches!(lift, Some((true, _))) {
        e.finished_since_idle = true;
    }
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    drop(e);
    if let Some((ok, name)) = lift {
        lift_finished(&app, &id, ok, name);
    }
}

/// Queues a video or audio picked in the quality sheet.
pub fn add_video(name: String, meta: video::VideoMeta, size: Option<u64>) -> Result<String, String> {
    let name = names::sanitize_file_name(&name);
    let id = new_id();
    let mut e = engine();
    let order = e.items.iter().map(|d| d.order).max().unwrap_or(0) + 1;
    e.items.push(Download {
        id: id.clone(),
        url: meta.page_url.clone(),
        final_url: None,
        dir: folder_for(&name).to_string_lossy().into_owned(),
        file_name: name,
        name_locked: true,
        size,
        received: 0,
        status: Status::Queued,
        error: None,
        resumable: true,
        segments: Vec::new(),
        referrer: None,
        cookies: None,
        user_agent: None,
        headers: Vec::new(),
        mime: None,
        source: "video".into(),
        speed_limit_kbps: None,
        limit_on: None,
        added_ms: now_ms(),
        finished_ms: None,
        order,
        torrent: None,
        confirm: false,
        video: Some(meta),
        description: String::new(),
        category: None,
        duplicate_of: None,
        overwrite: false,
    });
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    Ok(id)
}

/// Adds a magnet link as a torrent download.
pub fn add_magnet(magnet: &str, source: &str) -> Result<String, String> {
    if !torrent::is_magnet(magnet) {
        return Err("That isn't a magnet link.".into());
    }
    let hash = torrent::magnet_hash(magnet).ok_or("That magnet link has no torrent hash.")?;
    if let Some(id) = existing_torrent(&hash) {
        return Ok(id);
    }
    let name = torrent::magnet_name(magnet);
    add_torrent_item(
        name,
        torrent::TorrentMeta {
            info_hash: hash,
            magnet: Some(magnet.to_string()),
            ..Default::default()
        },
        None,
        source,
    )
}

/// Adds a .torrent file as a torrent download.
pub fn add_torrent_file(path: &Path, source: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read the .torrent file: {e}"))?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("That .torrent file is too big.".into());
    }
    let summary = torrent::parse_torrent(&bytes)?;
    if let Some(id) = existing_torrent(&summary.info_hash) {
        return Ok(id);
    }
    let file = torrent::store_torrent(&bytes, &summary.info_hash);
    add_torrent_item(
        summary.name.clone(),
        torrent::TorrentMeta {
            info_hash: summary.info_hash.clone(),
            file,
            ..Default::default()
        },
        Some(summary),
        source,
    )
}

fn existing_torrent(hash: &str) -> Option<String> {
    engine()
        .items
        .iter()
        .find(|d| d.torrent.as_ref().is_some_and(|t| t.info_hash.eq_ignore_ascii_case(hash)))
        .map(|d| d.id.clone())
}

fn add_torrent_item(
    name: String,
    meta: torrent::TorrentMeta,
    summary: Option<torrent::Summary>,
    source: &str,
) -> Result<String, String> {
    let id = new_id();
    let url = meta
        .magnet
        .clone()
        .unwrap_or_else(|| format!("magnet:?xt=urn:btih:{}", meta.info_hash));
    let confirm = ask_first(source);
    let mut e = engine();
    let order = e.items.iter().map(|d| d.order).max().unwrap_or(0) + 1;
    let mut d = Download {
        id: id.clone(),
        url,
        final_url: None,
        file_name: names::sanitize_file_name(&name),
        name_locked: false,
        dir: folder_for(&name).to_string_lossy().into_owned(),
        size: None,
        received: 0,
        status: if confirm { Status::Paused } else { Status::Queued },
        error: None,
        resumable: true,
        segments: Vec::new(),
        referrer: None,
        cookies: None,
        user_agent: None,
        headers: Vec::new(),
        mime: Some("application/x-bittorrent".into()),
        source: source.into(),
        speed_limit_kbps: None,
        limit_on: None,
        added_ms: now_ms(),
        finished_ms: None,
        order,
        torrent: Some(meta),
        confirm,
        video: None,
        description: String::new(),
        category: None,
        duplicate_of: None,
        overwrite: false,
    };
    if let Some(s) = &summary {
        let file = d.torrent.as_ref().and_then(|t| t.file.clone());
        torrent::apply_summary(&mut d, s, file);
    }
    // A magnet waiting for its sheet: fetch its file list meanwhile, so the
    // files can be picked before downloading (like uTorrent).
    let prefetch = (confirm && summary.is_none()).then(|| d.torrent.as_ref().and_then(|t| t.magnet.clone())).flatten();
    e.items.push(d);
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    drop(e);
    if let Some(m) = prefetch {
        torrent::prefetch(id.clone(), m);
    }
    Ok(id)
}

#[tauri::command]
pub fn dl_add_torrent_file(path: String) -> Result<String, String> {
    add_torrent_file(Path::new(&path), "manual")
}

/// Which files of a torrent to download (at least one).
#[tauri::command]
pub fn dl_torrent_select(id: String, files: Vec<usize>) -> Result<(), String> {
    if files.is_empty() {
        return Err("Keep at least one file.".into());
    }
    let hash = with_item(&id, |e, i| {
        let d = &mut e.items[i];
        let t = d.torrent.as_mut()?;
        let all = t.files.len();
        let mut chosen: Vec<usize> = files.iter().copied().filter(|f| *f < all.max(1)).collect();
        chosen.sort_unstable();
        chosen.dedup();
        t.only_files = if chosen.len() == all { None } else { Some(chosen) };
        let total: u64 = t
            .files
            .iter()
            .filter(|f| t.only_files.as_ref().is_none_or(|o| o.contains(&f.index)))
            .map(|f| f.size)
            .sum();
        let hash = t.info_hash.clone();
        let only = t.only_files.clone();
        if total > 0 {
            d.size = Some(total);
        }
        Some((hash, only))
    })?;
    if let Some((hash, only)) = hash {
        let all: Vec<usize> = only.unwrap_or_else(|| files.clone());
        torrent::select_files(&hash, &all);
    }
    Ok(())
}

// ── Island live activity ──

/// What the island's downloads bubble shows. Unfinished downloads (running,
/// waiting, paused or failed) keep it there until they finish or are removed,
/// so a paused download can always be found and resumed from the island.
#[derive(Debug, Clone, PartialEq)]
pub struct IslandSummary {
    pub title: String,
    pub value: String,
    pub progress: Option<f32>,
    /// Badge: every unfinished download.
    pub count: usize,
    pub running: bool,
}

/// (status, size, received, speed, name) of each download.
pub fn island_summary(items: &[(Status, Option<u64>, u64, f64, &str)]) -> Option<IslandSummary> {
    let unfinished: Vec<_> = items.iter().filter(|i| i.0 != Status::Done).collect();
    if unfinished.is_empty() {
        return None;
    }
    let active: Vec<_> = unfinished.iter().filter(|i| i.0 == Status::Downloading).collect();
    let queued = unfinished.iter().filter(|i| i.0 == Status::Queued).count();
    let paused = unfinished.iter().filter(|i| i.0 == Status::Paused).count();
    let failed = unfinished.iter().filter(|i| i.0 == Status::Failed).count();
    // The ring: the running downloads, or (when none run) the paused ones.
    let ring: Vec<_> = if active.is_empty() {
        unfinished.iter().filter(|i| i.0 == Status::Paused).collect()
    } else {
        active.clone()
    };
    let progress = (!ring.is_empty() && ring.iter().all(|i| i.1.is_some_and(|s| s > 0))).then(|| {
        let total: u64 = ring.iter().map(|i| i.1.unwrap_or(0)).sum();
        let got: u64 = ring.iter().map(|i| i.2.min(i.1.unwrap_or(0))).sum();
        (got as f32 / total.max(1) as f32).min(1.0)
    });
    let title = match active.len() {
        1 => active[0].4.to_string(),
        n if n > 1 => format!("{n} downloads"),
        _ if queued > 0 => format!("{queued} waiting"),
        _ if paused == 1 && failed == 0 => unfinished.iter().find(|i| i.0 == Status::Paused).map(|i| i.4.to_string()).unwrap_or_default(),
        _ if paused > 0 => format!("{paused} paused"),
        _ => format!("{failed} failed"),
    };
    let value = if !active.is_empty() {
        match progress {
            Some(p) => format!("{}%", (p * 100.0).floor() as u32),
            None => format!(
                "{}/s",
                activities::downloads::format_bytes(active.iter().map(|i| i.3).sum::<f64>() as u64)
            ),
        }
    } else if queued > 0 {
        "Waiting".into()
    } else if paused > 0 {
        "Paused".into()
    } else {
        "Failed".into()
    };
    Some(IslandSummary { title, value, progress, count: unfinished.len(), running: !active.is_empty() || queued > 0 })
}

/// Settings → Downloads → Show in Pill: "eta" (percent and time left, the
/// default), "speed" (percent and speed) or "ring" (the ring only).
pub const KEY_PILL: &str = "bloom-dl-pill";

/// What the downloads pill beside the island shows, always (no hover).
#[derive(Debug, Clone, PartialEq)]
pub struct Pill {
    pub text: String,
    /// running, retrying, waiting, paused or failed.
    pub state: &'static str,
}

/// "<1 min", "12 min", "3h 05m", "2d 4h".
pub fn format_eta(secs: u64) -> String {
    match secs {
        s if s < 60 => "<1 min".into(),
        s if s < 3_600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{}h {:02}m", s / 3_600, (s % 3_600) / 60),
        s => format!("{}d {}h", s / 86_400, (s % 86_400) / 3_600),
    }
}

/// The pill from (status, size, received, speed smoothed over ~5 s) of each
/// download, and the seconds to the soonest automatic retry.
pub fn pill(rows: &[(Status, Option<u64>, u64, f64)], retry_in: Option<i64>, mode: &str) -> Option<Pill> {
    let unfinished: Vec<_> = rows.iter().filter(|r| r.0 != Status::Done).collect();
    if unfinished.is_empty() {
        return None;
    }
    let running: Vec<_> = unfinished.iter().filter(|r| r.0 == Status::Downloading).collect();
    if !running.is_empty() {
        let known = running.iter().all(|r| r.1.is_some_and(|s| s > 0));
        let total: u64 = running.iter().map(|r| r.1.unwrap_or(0)).sum();
        let got: u64 = running.iter().map(|r| r.2.min(r.1.unwrap_or(0))).sum();
        let speed: f64 = running.iter().map(|r| r.3).sum();
        let pct = known.then(|| ((got as f64 / total.max(1) as f64) * 100.0).floor().min(100.0) as u32);
        let rate = format!("{}/s", crate::activities::downloads::format_bytes(speed as u64));
        let text = match (mode, pct) {
            ("ring", _) => String::new(),
            ("speed", Some(p)) => format!("{p}%\u{2009}·\u{2009}{rate}"),
            (_, None) => rate,
            (_, Some(p)) if speed >= 1024.0 => {
                format!("{p}%\u{2009}·\u{2009}{}", format_eta((total.saturating_sub(got) as f64 / speed) as u64))
            }
            (_, Some(p)) => format!("{p}%"),
        };
        return Some(Pill { text, state: "running" });
    }
    let has = |st: Status| unfinished.iter().any(|r| r.0 == st);
    Some(match retry_in {
        Some(secs) if has(Status::Failed) => Pill { text: format!("Retrying {} s", secs.max(1)), state: "retrying" },
        _ if has(Status::Queued) => Pill { text: "Waiting".into(), state: "waiting" },
        _ if has(Status::Paused) => Pill { text: "Paused".into(), state: "paused" },
        _ => Pill { text: "Failed".into(), state: "failed" },
    })
}

fn update_activity(app: &AppHandle, e: &Engine) {
    let rows: Vec<(Status, Option<u64>, u64, f64, &str)> = e
        .items
        .iter()
        .filter(|d| !d.confirm)
        .map(|d| {
            let received = e
                .jobs
                .get(&d.id)
                .map(|j| j.received.load(Ordering::Relaxed))
                .unwrap_or(d.received);
            let speed = e.live.get(&d.id).map(|l| l.speed).unwrap_or(0.0);
            (d.status, d.size, received, speed, d.file_name.as_str())
        })
        .collect();
    let now = now_ms();
    let pill_rows: Vec<(Status, Option<u64>, u64, f64)> = e
        .items
        .iter()
        .filter(|d| !d.confirm)
        .map(|d| {
            let received = e.jobs.get(&d.id).map(|j| j.received.load(Ordering::Relaxed)).unwrap_or(d.received);
            (d.status, d.size, received, e.live.get(&d.id).map(|l| l.slow).unwrap_or(0.0))
        })
        .collect();
    let retry_in = e
        .retries
        .iter()
        .filter(|(id, _)| e.items.iter().any(|d| &d.id == *id && d.status == Status::Failed))
        .map(|(_, r)| (r.at - now + 999) / 1000)
        .min();
    let mode = setting(KEY_PILL).unwrap_or_else(|| "eta".into());
    let pill = pill(&pill_rows, retry_in, &mode).map(|p| {
        // The text changes at most once a second (the same state).
        static LAST: Mutex<(i64, &str, String)> = Mutex::new((0, "", String::new()));
        let mut last = LAST.lock().unwrap_or_else(|x| x.into_inner());
        if last.1 == p.state && now - last.0 < 1_000 {
            Pill { text: last.2.clone(), ..p }
        } else {
            *last = (now, p.state, p.text.clone());
            p
        }
    });
    match island_summary(&rows) {
        None => activities::end(app, "dynis-dl"),
        Some(sum) => activities::upsert(
            app,
            Activity {
                id: "dynis-dl".into(),
                kind: "dyn-download".into(),
                priority: if sum.running { 3 } else { 1 },
                started_ms: 0,
                expires_ms: None,
                lift_until_ms: None,
                // Blue running, amber retrying, red failed, grey paused or waiting.
                signal: Some(
                    match pill.as_ref().map(|p| p.state) {
                        Some("running") => "transfer",
                        Some("retrying") => "timer",
                        Some("failed") => "alert",
                        _ => "none",
                    }
                    .into(),
                ),
                icon: Some(pill.as_ref().map(|p| p.state).unwrap_or("paused").into()),
                title: sum.title,
                value: Some(pill.as_ref().map(|p| p.text.clone()).filter(|t| !t.is_empty()).unwrap_or(sum.value)),
                detail: Some(sum.count.to_string()),
                progress: sum.progress,
                action: Some("panel:downloads".into()),
            },
        ),
    }
    if let Some(until) = e.countdown_until {
        let left = ((until - now_ms()) / 1000).max(0);
        let what = if e.after == "sleep" {
            "Sleeping"
        } else {
            "Shutting down"
        };
        activities::upsert(
            app,
            Activity {
                id: "dynis-dl-after".into(),
                kind: "dyn-download-countdown".into(),
                priority: 6,
                started_ms: 0,
                expires_ms: None,
                // Swells the island for the first seconds of the countdown.
                lift_until_ms: Some(until - 60_000 + 4_000),
                signal: Some("alert".into()),
                icon: Some("timer".into()),
                title: format!("{what} in {left} s"),
                value: Some("Cancel".into()),
                detail: None,
                progress: Some((left as f32 / 60.0).clamp(0.0, 1.0)),
                action: Some("panel:downloads".into()),
            },
        );
    } else {
        activities::end(app, "dynis-dl-after");
    }
}

// ── The ticker: speeds, persistence, scheduler, countdown ──

fn tick(app: &AppHandle, sched: &mut schedule::Tracker) {
    let now = now_ms();
    let limit = if setting_bool(KEY_LIMIT_ON, false) {
        setting_num(KEY_LIMIT, 1024, 16, 10_000_000)
    } else {
        0
    };
    worker::global_limiter()
        .rate
        .store(limit * 1024, Ordering::Relaxed);
    torrent::apply_session_limits(limit * 1024);
    let mut run_after: Option<String> = None;
    {
        let mut e = engine();
        let e = &mut *e;
        for (id, job) in &e.jobs {
            let received = job.received.load(Ordering::Relaxed);
            let live = e.live.entry(id.clone()).or_default();
            let dt = (now - live.last_at) as f64 / 1000.0;
            if dt >= 0.4 {
                let instant = received.saturating_sub(live.last_received) as f64 / dt;
                live.speed = if live.speed == 0.0 {
                    instant
                } else {
                    live.speed * 0.6 + instant * 0.4
                };
                live.slow = if live.slow == 0.0 { instant } else { live.slow * 0.9 + instant * 0.1 };
                live.last_received = received;
                live.last_at = now;
            }
            if let Some(d) = e.items.iter_mut().find(|d| &d.id == id) {
                d.received = received;
                if d.video.is_some() {
                    if let Some(total) = *job.video_total.lock().unwrap_or_else(|x| x.into_inner()) {
                        d.size = Some(total.max(received));
                    }
                }
                let err = job
                    .last_error
                    .lock()
                    .unwrap_or_else(|x| x.into_inner())
                    .take();
                if err.is_some() {
                    d.error = err;
                }
            }
        }
        // Back from sleep (the tick stood still for a while): retry now.
        static LAST_TICK: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
        let last = LAST_TICK.swap(now, Ordering::Relaxed);
        if last > 0 && now - last > 20_000 {
            for r in e.retries.values_mut() {
                r.at = r.at.min(now);
            }
        }
        // Automatic retries that are due go back in the queue. One the user
        // paused, resumed or removed in the meantime is forgotten.
        let due: Vec<String> = e.retries.iter().filter(|(_, r)| r.at <= now).map(|(id, _)| id.clone()).collect();
        for id in due {
            match e.items.iter_mut().find(|d| d.id == id) {
                Some(d) if d.status == Status::Failed => {
                    d.status = Status::Queued;
                    e.dirty = true;
                }
                Some(_) => {}
                None => {
                    e.retries.remove(&id);
                }
            }
        }
        e.retries.retain(|id, _| e.items.iter().any(|d| &d.id == id && matches!(d.status, Status::Failed | Status::Queued | Status::Downloading)));
        if e.dirty {
            pump(e);
            emit(e);
        }
        let running = !e.jobs.is_empty();
        e.offers.retain(|o| now - o.at < OFFER_MS);
        if set_aside_stale(&mut e.items, now, WAITING_MAX_MS) {
            e.dirty = true;
            emit(e);
        }

        // Scheduler: start or stop the queue at the set times.
        if setting_bool(KEY_SCHED_ON, false) {
            match sched.check(
                now,
                setting(KEY_SCHED_START).as_deref(),
                setting(KEY_SCHED_STOP).as_deref(),
            ) {
                Some(schedule::Event::Start) => {
                    for d in e
                        .items
                        .iter_mut()
                        .filter(|d| matches!(d.status, Status::Paused | Status::Failed) && !d.confirm)
                    {
                        d.status = Status::Queued;
                        d.error = None;
                    }
                    e.dirty = true;
                }
                Some(schedule::Event::Stop) => {
                    for d in e
                        .items
                        .iter_mut()
                        .filter(|d| matches!(d.status, Status::Downloading | Status::Queued))
                    {
                        if let Some(j) = e.jobs.get(&d.id) {
                            j.stop_as(Some(Status::Paused));
                        } else {
                            d.status = Status::Paused;
                        }
                    }
                    e.dirty = true;
                }
                None => {}
            }
        } else {
            sched.reset();
        }

        // "When the queue finishes": once, after the last download is done.
        let idle = !e
            .items
            .iter()
            .any(|d| matches!(d.status, Status::Downloading | Status::Queued));
        if idle && e.finished_since_idle {
            e.finished_since_idle = false;
            if (e.after == "sleep" || e.after == "shutdown") && e.countdown_until.is_none() {
                e.countdown_until = Some(now + 60_000);
            }
        }
        if !idle && e.countdown_until.is_some() {
            // New work arrived: don't shut down under it.
            e.countdown_until = None;
        }
        if let Some(until) = e.countdown_until {
            if now >= until {
                e.countdown_until = None;
                run_after = Some(std::mem::take(&mut e.after));
                e.dirty = true;
            }
        }

        pump(e);
        if e.dirty && (now - e.last_saved > 3_000 || !running)
            || (running && now - e.last_saved > 5_000)
        {
            save(e);
        }
        update_activity(app, e);
        emit(e);
    }
    if let Some(action) = run_after {
        schedule::run_after_action(&action);
    }
}

fn load(app: &AppHandle) {
    let dir = app.path().app_data_dir().ok();
    let mut e = engine();
    e.data_dir = dir.clone();
    let Some(dir) = dir else { return };
    let saved: SavedState = std::fs::read(dir.join("downloads.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    e.items = saved.items;
    e.after = saved.after;
    e.item_limit_kbps = saved.item_limit_kbps;
    // Downloads that were running when DynIs closed (or the PC restarted)
    // carry on.
    for d in e.items.iter_mut() {
        if d.status == Status::Downloading {
            d.status = Status::Queued;
        }
    }
    // Captures left waiting when DynIs closed are set aside (paused in the
    // list), never shown again in front of new ones.
    if set_aside_stale(&mut e.items, i64::MAX, 0) {
        e.dirty = true;
    }
}

/// Starts the engine: the saved list, the queue, the ticker, and the inbox
/// the browser extension hands downloads to.
pub fn setup(app: AppHandle) {
    let _ = APP.set(app.clone());
    load(&app);
    // yt-dlp and ffmpeg ship with DynIs (bundle resource `tools/`).
    if let Ok(res) = app.path().resource_dir() {
        video::use_bundled_tools(res.join("tools"));
    }
    // Torrents open in DynIs unless turned off (Settings → Downloads).
    if setting_bool(KEY_TORRENT_HANDLER, true) {
        std::thread::spawn(handler::ensure);
    }
    {
        let mut e = engine();
        pump(&mut e);
    }
    let ticker = app.clone();
    std::thread::Builder::new()
        .name("dynis-dl-ticker".into())
        .spawn(move || {
            let mut sched = schedule::Tracker::default();
            loop {
                tick(&ticker, &mut sched);
                // Twice a second while something moves; every 2 s when idle
                // (the scheduler works in minutes, adds emit at once).
                let busy = {
                    let e = engine();
                    !e.jobs.is_empty() || e.countdown_until.is_some() || e.dirty
                };
                std::thread::sleep(std::time::Duration::from_millis(if busy { 500 } else { 2_000 }));
            }
        })
        .ok();
    std::thread::Builder::new()
        .name("dynis-dl-inbox".into())
        .spawn(move || {
            let mut beat = 0;
            // Woken by new files in the inbox (no 300 ms polling); at least
            // once a second for the heartbeat and old-file sweep.
            let mut watch = inbox::InboxWatch::new();
            loop {
                let now = now_ms();
                if now - beat >= 2_000 {
                    inbox::write_heartbeat(now);
                    beat = now;
                }
                for req in inbox::take_requests() {
                    let started = now_ms();
                    let what = request_summary(&req);
                    // A panic here must not stop the inbox for good.
                    let ack = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| accept_request(req.clone())))
                        .unwrap_or_else(|_| inbox::Ack { ok: false, id: None, error: Some("DynIs hit an error".into()) });
                    let took = now_ms() - started;
                    if inbox::claim_for_app(&req.req_id) {
                        inbox::write_ack(&req.req_id, &ack);
                        crate::diagnostics::record(
                            "takeover",
                            &format!("{what} ok={} ms={took} error={}", ack.ok, ack.error.as_deref().unwrap_or("-")),
                        );
                    } else {
                        // Too late: the browser kept its download, so drop ours.
                        if let Some(id) = ack.id.clone() {
                            let _ = dl_remove(id, Some(false));
                        }
                        crate::diagnostics::record("takeover", &format!("{what} late ms={took}: left to the browser"));
                    }
                }
                watch.wait(1_000);
            }
        })
        .ok();
}

/// For diagnostics.log: what kind of request, from which site, never the
/// full address or cookies.
fn request_summary(req: &inbox::Request) -> String {
    let host = req
        .url
        .split("://")
        .nth(1)
        .and_then(|r| r.split(['/', '?', '#']).next())
        .map(|h| h.rsplit('@').next().unwrap_or(h))
        .unwrap_or("-");
    let ext = req
        .filename
        .as_deref()
        .and_then(|f| Path::new(f).extension())
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "-".into());
    let kind = if req.torrent_file.is_some() {
        "torrent-file"
    } else if torrent::is_magnet(&req.url) {
        "magnet"
    } else {
        req.kind.as_deref().unwrap_or("file")
    };
    let host = if kind == "magnet" || kind == "torrent-file" { "-" } else { host };
    format!("kind={kind} host={host} ext={ext} force={}", req.force)
}

/// A download handed over by the browser extension.
fn accept_request(req: inbox::Request) -> inbox::Ack {
    if !req.force && !setting_bool(KEY_TAKEOVER, true) {
        return inbox::Ack {
            ok: false,
            id: None,
            error: Some("Takeover is off in DynIs".into()),
        };
    }
    if req.kind.as_deref() == Some("video") {
        let Some(app) = APP.get() else {
            return inbox::Ack { ok: false, id: None, error: Some("DynIs is starting".into()) };
        };
        return match video::accept_grab(req.url, req.filename.unwrap_or_default(), req.cookies, req.streams, app) {
            Ok(()) => inbox::Ack { ok: true, id: None, error: None },
            Err(err) => inbox::Ack { ok: false, id: None, error: Some(err) },
        };
    }
    if let Some(f) = req.torrent_file.as_deref() {
        return match add_torrent_file(Path::new(f), "opened") {
            Ok(id) => inbox::Ack { ok: true, id: Some(id), error: None },
            Err(err) => inbox::Ack { ok: false, id: None, error: Some(err) },
        };
    }
    if torrent::is_magnet(&req.url) {
        return match add_magnet(&req.url, "browser") {
            Ok(id) => inbox::Ack { ok: true, id: Some(id), error: None },
            Err(err) => inbox::Ack { ok: false, id: None, error: Some(err) },
        };
    }
    // Refresh Download Link is waiting for this file: the new link goes to
    // it (the browser lets go of its copy), not to a new download.
    {
        let mut e = engine();
        let now = now_ms();
        let waiting = e.refresh.as_ref().filter(|r| r.caught.is_none() && now - r.since < REFRESH_WAIT_MS).map(|r| r.id.clone());
        let hit = waiting.filter(|id| {
            e.items.iter().any(|d| &d.id == id && refresh_matches(d, req.filename.as_deref(), req.size, &req.url))
        });
        if let Some(id) = hit {
            if let Some(r) = e.refresh.as_mut() {
                r.caught = Some(NewLink {
                    url: req.url.clone(),
                    referrer: req.referrer.clone(),
                    cookies: req.cookies.clone(),
                    user_agent: req.user_agent.clone(),
                });
            }
            emit(&mut e);
            return inbox::Ack { ok: true, id: Some(id), error: None };
        }
    }
    match add(AddOptions {
        url: req.url,
        filename: req.filename,
        mime: req.mime,
        size: req.size,
        referrer: req.referrer,
        cookies: req.cookies,
        user_agent: req.user_agent,
        source: "browser".into(),
        start: true,
        ..Default::default()
    }) {
        Ok(id) => inbox::Ack {
            ok: true,
            id: Some(id),
            error: None,
        },
        Err(err) => inbox::Ack {
            ok: false,
            id: None,
            error: Some(err),
        },
    }
}

// ── Clipboard catch ──

/// Called with copied text: a link to a file of a download type, a magnet
/// or a video page offers "Download <name>?" in the island, with Download
/// and Keep Copied (the link stays on the clipboard to paste). The island
/// shows it for 5 s; the Downloads page keeps it for 30 s. True when it
/// offered something.
pub fn clipboard_offer(text: &str) -> bool {
    if !setting_bool(KEY_CLIPBOARD, true) || text.len() > 20_000 {
        return false;
    }
    let mut e = engine();
    let now = now_ms();
    // Refresh Download Link is waiting: a copied link goes to its sheet.
    if e.refresh.as_ref().is_some_and(|r| r.caught.is_none() && now - r.since < REFRESH_WAIT_MS) {
        let t = text.trim();
        if !t.contains(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://")) {
            if let Some(r) = e.refresh.as_mut() {
                r.caught = Some(NewLink { url: t.to_string(), ..Default::default() });
            }
            emit(&mut e);
            return true;
        }
    }
    drop(e);
    let Some((kind, mut links)) = offer_links(text, &file_types()) else { return false };
    let Some(app) = APP.get() else { return false };
    let mut e = engine();
    // Links already in the list (e.g. just taken over from the browser).
    links.retain(|l| {
        !e.items
            .iter()
            .any(|d| &d.url == l && now - d.added_ms < 10 * 60_000)
    });
    if links.is_empty() {
        return false;
    }
    let name = offer_name(&kind, &links);
    let id = new_id();
    e.offers.retain(|o| o.urls != links);
    e.offers.insert(
        0,
        Offer {
            id: id.clone(),
            urls: links,
            name: name.clone(),
            at: now,
            kind: kind.clone(),
        },
    );
    e.offers.truncate(3);
    emit(&mut e);
    drop(e);
    activities::lift(
        app,
        Activity {
            id: "dynis-dl-offer".into(),
            kind: "dyn-download-offer".into(),
            // Above the clipboard's own "Copied" pill.
            priority: 6,
            started_ms: 0,
            expires_ms: None,
            lift_until_ms: None,
            signal: Some("transfer".into()),
            icon: Some(if kind == "magnet" { "magnet" } else { "download" }.into()),
            title: format!("Download {name}?"),
            value: Some("Download".into()),
            detail: Some(id),
            progress: None,
            action: Some("panel:downloads".into()),
        },
        OFFER_SHOW_MS,
    );
    true
}

// ── Commands ──

pub(crate) fn with_item<R>(id: &str, f: impl FnOnce(&mut Engine, usize) -> R) -> Result<R, String> {
    let mut e = engine();
    let idx = e
        .items
        .iter()
        .position(|d| d.id == id)
        .ok_or("That download isn't in the list any more.")?;
    let r = f(&mut e, idx);
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    Ok(r)
}

#[tauri::command]
pub fn dl_snapshot() -> Snapshot {
    snapshot_of(&engine())
}

/// Adds every http(s) link in `text` (one or many, any separator).
#[tauri::command]
pub fn dl_add_urls(
    text: String,
    start: Option<bool>,
    folder: Option<String>,
) -> Result<Vec<String>, String> {
    let magnets: Vec<String> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ',')))
        .filter(|w| torrent::is_magnet(w))
        .map(String::from)
        .collect();
    let mut added: Vec<String> = Vec::new();
    for m in &magnets {
        added.push(add_magnet(m, "manual")?);
    }
    let links = names::links_in(&text);
    if links.is_empty() {
        if !added.is_empty() {
            return Ok(added);
        }
        return Err("No http, https or magnet links were found.".into());
    }
    let dir = folder.map(PathBuf::from).filter(|p| p.is_absolute());
    links
        .into_iter()
        .map(|url| {
            add(AddOptions {
                url,
                dir: dir.clone(),
                source: "manual".into(),
                start: start.unwrap_or(true),
                ..Default::default()
            })
        })
        .collect::<Result<Vec<String>, String>>()
        .map(|mut ids| {
            added.append(&mut ids);
            added
        })
}

#[tauri::command]
pub fn dl_pause(id: String) -> Result<(), String> {
    with_item(&id, |e, i| {
        let d = &mut e.items[i];
        match e.jobs.get(&d.id) {
            Some(j) => j.stop_as(Some(Status::Paused)),
            None if matches!(d.status, Status::Queued | Status::Downloading) => {
                d.status = Status::Paused
            }
            // Waiting to retry on its own: Pause stops that.
            None if d.status == Status::Failed && e.retries.remove(&d.id).is_some() => {
                d.status = Status::Paused;
                d.error = None;
            }
            None => {}
        }
    })
}

#[tauri::command]
pub fn dl_resume(id: String) -> Result<(), String> {
    with_item(&id, |e, i| {
        let d = &mut e.items[i];
        if matches!(d.status, Status::Paused | Status::Failed) && !e.jobs.contains_key(&d.id) {
            d.status = Status::Queued;
            d.error = None;
            d.confirm = false;
        }
    })
}

#[tauri::command]
pub fn dl_pause_all() {
    let mut e = engine();
    let e = &mut *e;
    for d in e.items.iter_mut() {
        match e.jobs.get(&d.id) {
            Some(j) => j.stop_as(Some(Status::Paused)),
            None if d.status == Status::Queued => d.status = Status::Paused,
            None => {}
        }
    }
    e.dirty = true;
    save(e);
    emit(e);
}

#[tauri::command]
pub fn dl_resume_all() {
    let mut e = engine();
    for d in e
        .items
        .iter_mut()
        .filter(|d| d.status == Status::Paused && !d.confirm)
    {
        d.status = Status::Queued;
        d.error = None;
    }
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
}

/// IDM's Start Queue: every paused or failed download goes back in the queue
/// (as the scheduler's start time does).
#[tauri::command]
pub fn dl_start_queue() {
    let mut e = engine();
    for d in e
        .items
        .iter_mut()
        .filter(|d| matches!(d.status, Status::Paused | Status::Failed) && !d.confirm)
    {
        d.status = Status::Queued;
        d.error = None;
    }
    e.dirty = true;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
}

/// IDM's Stop Queue: downloads still waiting are held (paused); the ones
/// already running finish. Stop All (`dl_pause_all`) stops those too.
#[tauri::command]
pub fn dl_stop_queue() {
    let mut e = engine();
    let e = &mut *e;
    for d in e.items.iter_mut().filter(|d| d.status == Status::Queued && !e.jobs.contains_key(&d.id)) {
        d.status = Status::Paused;
    }
    e.dirty = true;
    save(e);
    emit(e);
}

/// Stops and removes a download; an unfinished file is deleted, a finished
/// one only when `delete_file` (the UI asks first).
#[tauri::command]
pub fn dl_remove(id: String, delete_file: Option<bool>) -> Result<(), String> {
    with_item(&id, |e, i| {
        let d = e.items.remove(i);
        if let Some(t) = &d.torrent {
            // Unfinished torrents take their partial data with them; finished
            // ones only when asked.
            let data = (d.status != Status::Done || delete_file.unwrap_or(false)).then(|| d.path());
            match e.jobs.get(&d.id) {
                Some(j) => {
                    j.removed.store(true, Ordering::Relaxed);
                    *j.remove_path.lock().unwrap_or_else(|x| x.into_inner()) = data;
                    j.stop_as(None);
                }
                None => torrent::forget(t.info_hash.clone(), data),
            }
            return;
        }
        if d.video.is_some() {
            match e.jobs.get(&d.id) {
                Some(j) => {
                    j.removed.store(true, Ordering::Relaxed);
                    j.stop_as(None);
                }
                None if d.status != Status::Done => {
                    let stem = Path::new(&d.file_name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Ok(entries) = std::fs::read_dir(&d.dir) {
                        for f in entries.flatten() {
                            if video::is_partial_of(&f.file_name().to_string_lossy(), &stem) {
                                let _ = std::fs::remove_file(f.path());
                            }
                        }
                    }
                }
                None => {}
            }
            if d.status == Status::Done && delete_file.unwrap_or(false) {
                let _ = std::fs::remove_file(d.path());
            }
            return;
        }
        let part = worker::part_path(Path::new(&d.dir), &d.file_name);
        if let Some(j) = e.jobs.get(&d.id) {
            j.removed.store(true, Ordering::Relaxed);
            *j.remove_path.lock().unwrap_or_else(|x| x.into_inner()) = Some(part.clone());
            j.stop_as(None);
        }
        let _ = std::fs::remove_file(&part);
        if d.status == Status::Done && delete_file.unwrap_or(false) {
            let _ = std::fs::remove_file(d.path());
        }
    })
}

/// The "new download" sheet's answer. `start`: Download Now (true) or Later
/// (false: waits, paused, for the scheduler or a tap). The name and folder may
/// have been changed in the sheet.
#[tauri::command]
pub fn dl_confirm(
    id: String,
    name: Option<String>,
    dir: Option<String>,
    start: bool,
    category: Option<String>,
    description: Option<String>,
) -> Result<(), String> {
    let mut e = engine();
    let i = e
        .items
        .iter()
        .position(|d| d.id == id && d.confirm)
        .ok_or("That download is no longer waiting.")?;
    {
        let d = &mut e.items[i];
        if let Some(c) = category.map(|c| c.trim().to_string()) {
            d.category = (!c.is_empty()).then_some(c);
        }
        if let Some(text) = description {
            d.description = text.trim().chars().take(500).collect();
        }
    }
    confirm_item(&mut e, i, name.as_deref(), dir.as_deref(), start)?;
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    Ok(())
}

/// "Download all" / "Later" for every waiting download.
#[tauri::command]
pub fn dl_confirm_all(start: bool) {
    let mut e = engine();
    let waiting: Vec<usize> = (0..e.items.len()).filter(|i| e.items[*i].confirm).collect();
    for i in waiting {
        let _ = confirm_item(&mut e, i, None, None, start);
    }
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
}

/// Cancel in the sheet: the download is dropped (nothing was written yet).
#[tauri::command]
pub fn dl_discard(id: String) -> Result<(), String> {
    let mut e = engine();
    let i = e
        .items
        .iter()
        .position(|d| d.id == id && d.confirm)
        .ok_or("That download is no longer waiting.")?;
    let d = e.items.remove(i);
    if let Some(t) = &d.torrent {
        if !e.items.iter().any(|o| o.torrent.as_ref().is_some_and(|x| x.info_hash == t.info_hash)) {
            torrent::forget(t.info_hash.clone(), None);
        }
    }
    e.dirty = true;
    save(&mut e);
    emit(&mut e);
    Ok(())
}

/// The Duplicate Download sheet's answer: "number" (add it with a numbered
/// name), "overwrite" (add it and replace the file) or "resume" (show the
/// finished one, or carry on with the unfinished one). The added duplicate
/// then goes on to the New Download sheet, if that is on.
#[tauri::command]
pub fn dl_resolve_duplicate(id: String, choice: String) -> Result<(), String> {
    let mut e = engine();
    let i = e
        .items
        .iter()
        .position(|d| d.id == id && d.duplicate_of.is_some())
        .ok_or("That download is no longer waiting.")?;
    let of = e.items[i].duplicate_of.clone().unwrap_or_default();
    match choice.as_str() {
        "resume" if !of.is_empty() => {
            e.items.remove(i);
            e.dirty = true;
            save(&mut e);
            emit(&mut e);
            drop(e);
            resume_existing(&of);
            return Ok(());
        }
        "overwrite" => e.items[i].overwrite = true,
        _ => {}
    }
    e.items[i].duplicate_of = None;
    if !ask_first(&e.items[i].source.clone()) {
        confirm_item(&mut e, i, None, None, true)?;
        pump(&mut e);
    }
    e.dirty = true;
    save(&mut e);
    emit(&mut e);
    Ok(())
}

/// "Resume" for a duplicate: a finished download is shown in the island
/// (`dl-show`), an unfinished one starts again. Returns its id.
fn resume_existing(id: &str) -> String {
    let mut e = engine();
    if let Some(d) = e.items.iter_mut().find(|d| d.id == id) {
        let done = d.status == Status::Done && d.path().exists();
        if done {
            if let Some(app) = APP.get() {
                let _ = app.emit("dl-show", id.to_string());
            }
        } else if matches!(d.status, Status::Paused | Status::Failed | Status::Done) {
            d.status = Status::Queued;
            d.error = None;
            e.dirty = true;
        }
    }
    pump(&mut e);
    save(&mut e);
    emit(&mut e);
    id.to_string()
}

/// How long a capture waits in the New Download sheet before it is set aside.
pub const WAITING_MAX_MS: i64 = 10 * 60 * 1000;

/// Captures nobody answered for `WAITING_MAX_MS` (or left over from the last
/// run) go to the list as paused ("Download Later"), so an old one can never
/// sit in front of new ones. Returns whether any changed.
pub fn set_aside_stale(items: &mut [Download], now: i64, max_age: i64) -> bool {
    let mut changed = false;
    for d in items.iter_mut().filter(|d| d.confirm && now.saturating_sub(d.added_ms) >= max_age) {
        d.confirm = false;
        d.duplicate_of = None;
        if d.status != Status::Done {
            d.status = Status::Paused;
        }
        changed = true;
    }
    changed
}

fn confirm_item(e: &mut Engine, i: usize, name: Option<&str>, dir: Option<&str>, start: bool) -> Result<(), String> {
    let min_order = e.items.iter().map(|d| d.order).min().unwrap_or(0);
    let d = &mut e.items[i];
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        let clean = names::sanitize_file_name(n);
        if clean != d.file_name {
            d.file_name = clean;
            d.name_locked = true;
        }
    }
    if let Some(folder) = dir.map(str::trim).filter(|f| !f.is_empty()) {
        if !Path::new(folder).is_absolute() {
            return Err("Choose a full folder path.".into());
        }
        d.dir = folder.to_string();
    }
    d.confirm = false;
    d.duplicate_of = None;
    if start {
        // Download Now goes to the front of the queue.
        d.status = Status::Queued;
        d.order = min_order - 1;
    } else {
        d.status = Status::Paused;
    }
    e.dirty = true;
    Ok(())
}

/// Clears finished and failed downloads from the list (files stay).
#[tauri::command]
pub fn dl_clear_finished() {
    let mut e = engine();
    e.items.retain(|d| !matches!(d.status, Status::Done));
    e.dirty = true;
    save(&mut e);
    emit(&mut e);
}

/// Downloads it again from the start (a new name if the old file is there).
#[tauri::command]
pub fn dl_redownload(id: String) -> Result<(), String> {
    with_item(&id, |e, i| {
        if e.jobs.contains_key(&e.items[i].id) {
            return;
        }
        let d = &mut e.items[i];
        let _ = std::fs::remove_file(worker::part_path(Path::new(&d.dir), &d.file_name));
        d.segments.clear();
        d.received = 0;
        d.error = None;
        d.finished_ms = None;
        d.status = Status::Queued;
        d.added_ms = now_ms();
    })
}

/// Refresh Download Link: starts waiting for a new link to this download's
/// file and, with `open_page`, opens the page it came from in the browser.
/// True when there was a page to open.
#[tauri::command]
pub fn dl_refresh_wait(id: String, open_page: bool) -> Result<bool, String> {
    let page = with_item(&id, |e, i| {
        let d = &e.items[i];
        if d.torrent.is_some() || d.video.is_some() {
            return Err("Torrents and videos don't have a link to refresh.".to_string());
        }
        let page = d.referrer.clone().filter(|r| r.starts_with("http")).unwrap_or_else(|| d.url.clone());
        e.refresh = Some(RefreshWait { id: id.clone(), since: now_ms(), caught: None });
        Ok(page)
    })??;
    if open_page {
        tauri_plugin_opener::open_url(&page, None::<&str>).map_err(|e| e.to_string())?;
    }
    Ok(open_page)
}

/// Stops waiting (the sheet closed).
#[tauri::command]
pub fn dl_refresh_cancel() {
    let mut e = engine();
    if e.refresh.take().is_some() {
        emit(&mut e);
    }
}

/// Asks the new link's server about the file and compares it with the
/// download's. Nothing changes yet.
#[tauri::command]
pub async fn dl_refresh_check(id: String, link: NewLink) -> Result<RefreshCheck, String> {
    let url = link.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Paste a link that starts with http:// or https://".into());
    }
    let (old_size, received, target) = {
        let e = engine();
        let d = e.items.iter().find(|d| d.id == id).ok_or("Not in the list.")?;
        (
            d.size,
            d.received,
            worker::Target {
                url: url.clone(),
                referrer: link.referrer.clone().or_else(|| d.referrer.clone()),
                cookies: link.cookies.clone().or_else(|| d.cookies.clone()),
                user_agent: link.user_agent.clone().or_else(|| d.user_agent.clone()),
                headers: d.headers.clone(),
            },
        )
    };
    let job = Job::new();
    let probe = tokio::time::timeout(std::time::Duration::from_secs(20), worker::probe(&target, &job))
        .await
        .map_err(|_| "The new link didn't answer in time.".to_string())?
        .map_err(|e| format!("The new link doesn't work: {}", e.message()))?;
    let (size, ranges) = (probe.size.filter(|s| *s > 0), probe.ranges);
    drop(probe.response);
    Ok(refresh_verdict(old_size, received, size, ranges))
}

/// Puts the new link on the download and carries on where it stopped.
#[tauri::command]
pub fn dl_refresh_apply(id: String, link: NewLink) -> Result<(), String> {
    let mut link = link;
    link.url = link.url.trim().to_string();
    with_item(&id, |e, i| {
        if e.jobs.contains_key(&e.items[i].id) {
            return Err("Pause the download first.".to_string());
        }
        apply_new_link(&mut e.items[i], &link);
        e.retries.remove(&id);
        e.refresh = None;
        Ok(())
    })?
}

/// Moves a download up (-1) or down (+1) in the queue.
#[tauri::command]
pub fn dl_move(id: String, delta: i32) -> Result<(), String> {
    with_item(&id, |e, i| {
        let mut order: Vec<usize> = (0..e.items.len())
            .filter(|&k| !matches!(e.items[k].status, Status::Done))
            .collect();
        order.sort_by_key(|&k| e.items[k].order);
        let Some(pos) = order.iter().position(|&k| k == i) else {
            return;
        };
        let to = (pos as i64 + delta as i64).clamp(0, order.len() as i64 - 1) as usize;
        let moved = order.remove(pos);
        order.insert(to, moved);
        for (n, k) in order.into_iter().enumerate() {
            e.items[k].order = n as i64 + 1;
        }
    })
}

/// Per-download speed cap in KB/s (None or 0 = unlimited).
#[tauri::command]
pub fn dl_set_limit(id: String, kbps: Option<u64>) -> Result<(), String> {
    with_item(&id, |e, i| {
        match kbps.filter(|k| *k > 0) {
            // A typed value: this download's cap (applies while its toggle is
            // on) and the default for the next ones.
            // Typing a cap turns the limiter on (downloads start unlimited).
            Some(k) => {
                e.items[i].speed_limit_kbps = Some(k);
                e.items[i].limit_on = Some(true);
                e.item_limit_kbps = Some(k);
            }
            None => e.items[i].limit_on = Some(false),
        }
        apply_item_limit(e, i);
    })
}

/// The one-tap per-download limiter (IDM's "Use speed limiter"): on caps this
/// download at its value (or the last one used), off lets it run free. Takes
/// effect at once, without restarting connections.
#[tauri::command]
pub fn dl_toggle_limit(id: String, on: bool) -> Result<(), String> {
    with_item(&id, |e, i| set_item_limit_on(e, i, on))
}

fn set_item_limit_on(e: &mut Engine, i: usize, on: bool) {
    if on && e.items[i].speed_limit_kbps.is_none() {
        e.items[i].speed_limit_kbps = Some(e.item_limit_kbps.unwrap_or(DEFAULT_ITEM_LIMIT_KBPS));
    }
    e.items[i].limit_on = Some(on);
    apply_item_limit(e, i);
}

fn apply_item_limit(e: &mut Engine, i: usize) {
    let rate = e.items[i].limit_rate();
    if let Some(j) = e.jobs.get(&e.items[i].id) {
        j.limiter.rate.store(rate, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn dl_open(id: String) -> Result<(), String> {
    let path = engine()
        .items
        .iter()
        .find(|d| d.id == id)
        .map(|d| d.path())
        .ok_or("Not in the list.")?;
    if !path.exists() {
        return Err("The file isn't there any more.".into());
    }
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn dl_reveal(id: String) -> Result<(), String> {
    let (path, dir) = engine()
        .items
        .iter()
        .find(|d| d.id == id)
        .map(|d| (d.path(), PathBuf::from(&d.dir)))
        .ok_or("Not in the list.")?;
    if path.exists() {
        tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| e.to_string())
    } else {
        let _ = std::fs::create_dir_all(&dir);
        tauri_plugin_opener::open_path(&dir, None::<&str>).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn dl_open_folder() -> Result<(), String> {
    let dir = default_folder();
    let _ = std::fs::create_dir_all(&dir);
    tauri_plugin_opener::open_path(&dir, None::<&str>).map_err(|e| e.to_string())
}

/// "nothing", "sleep" or "shutdown" when the queue finishes (one time).
#[tauri::command]
pub fn dl_set_after(action: String) -> Result<(), String> {
    if !matches!(action.as_str(), "nothing" | "sleep" | "shutdown") {
        return Err("Unknown action.".into());
    }
    let mut e = engine();
    e.after = if action == "nothing" {
        String::new()
    } else {
        action
    };
    if e.after.is_empty() {
        e.countdown_until = None;
    }
    e.dirty = true;
    save(&mut e);
    emit(&mut e);
    Ok(())
}

/// Cancels a running sleep/shut down countdown (and the one-time action).
#[tauri::command]
pub fn dl_cancel_after() {
    let mut e = engine();
    e.countdown_until = None;
    e.after.clear();
    e.dirty = true;
    save(&mut e);
    emit(&mut e);
    if let Some(app) = APP.get() {
        activities::end(app, "dynis-dl-after");
    }
}

#[tauri::command]
pub fn dl_offer_accept(id: String) -> Result<Vec<String>, String> {
    let offer = {
        let mut e = engine();
        let pos = e
            .offers
            .iter()
            .position(|o| o.id == id)
            .ok_or("That link offer has expired.")?;
        let o = e.offers.remove(pos);
        emit(&mut e);
        o
    };
    if let Some(app) = APP.get() {
        activities::end(app, "dynis-dl-offer");
    }
    match offer.kind.as_str() {
        // The torrent's file list opens to pick from.
        "magnet" => add_magnet(&offer.urls[0], "clipboard").map(|id| vec![id]),
        // The quality list opens.
        "video" => video::video_grab(offer.urls[0].clone(), None).map(|_| Vec::new()),
        // Download was the answer: no "new download" sheet on top.
        _ => offer
            .urls
            .into_iter()
            .map(|url| {
                add(AddOptions {
                    url,
                    source: "clipboard".into(),
                    start: true,
                    confirmed: true,
                    ..Default::default()
                })
            })
            .collect(),
    }
}

#[tauri::command]
pub fn dl_offer_dismiss(id: String) {
    let mut e = engine();
    e.offers.retain(|o| o.id != id);
    emit(&mut e);
    if let Some(app) = APP.get() {
        activities::end(app, "dynis-dl-offer");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_says_percent_and_time_left_without_hovering() {
        let gb = 1_000_000_000u64;
        // 42% of 80 GB, 10 MB/s: 46 GB left, 1h 16m.
        let rows = [(Status::Downloading, Some(80 * gb), 34 * gb, 10_000_000.0)];
        let p = pill(&rows, None, "eta").unwrap();
        assert_eq!((p.text.as_str(), p.state), ("42%\u{2009}·\u{2009}1h 16m", "running"));
        assert!(pill(&rows, None, "speed").unwrap().text.starts_with("42%\u{2009}·\u{2009}"));
        assert_eq!(pill(&rows, None, "ring").unwrap().text, "");
        // Stalled: just the percent.
        assert_eq!(pill(&[(Status::Downloading, Some(100), 50, 0.0)], None, "eta").unwrap().text, "50%");
        assert_eq!(pill(&[(Status::Paused, Some(100), 50, 0.0)], None, "eta").unwrap().text, "Paused");
        let p = pill(&[(Status::Failed, Some(100), 50, 0.0)], Some(5), "eta").unwrap();
        assert_eq!((p.text.as_str(), p.state), ("Retrying 5 s", "retrying"));
        assert_eq!(pill(&[(Status::Failed, Some(100), 50, 0.0)], None, "eta").unwrap().state, "failed");
        assert!(pill(&[(Status::Done, Some(1), 1, 0.0)], None, "eta").is_none());
        assert_eq!(format_eta(30), "<1 min");
        assert_eq!(format_eta(12 * 60), "12 min");
        assert_eq!(format_eta(26 * 3_600 + 60), "1d 2h");
    }

    #[test]
    fn refresh_download_link_keeps_progress_and_checks_the_file() {
        let gb = 1_000_000_000u64;
        // Same size: accepted. A different size: refused, with the reason.
        assert_eq!(refresh_verdict(Some(80 * gb), 12 * gb, Some(80 * gb), true).verdict, "same");
        let r = refresh_verdict(Some(80 * gb), 12 * gb, Some(79 * gb), true);
        assert_eq!(r.verdict, "different");
        assert!(r.reason.unwrap().starts_with("This link is a different file"));
        // Unknown size, or a link that can't continue part way: the user decides.
        assert_eq!(refresh_verdict(Some(80 * gb), 12 * gb, None, true).verdict, "maybe");
        assert_eq!(refresh_verdict(Some(80 * gb), 12 * gb, Some(80 * gb), false).verdict, "maybe");

        // The new link replaces the old; every finished part stays.
        let mut d: Download = serde_json::from_value(serde_json::json!({
            "id": "a", "url": "https://old.example/f.rar", "fileName": "Game.rar", "dir": "C:/d",
            "size": 80 * gb, "received": 12 * gb, "status": "failed",
            "error": "The server refused. Right-click → Refresh Download Link",
            "resumable": true, "source": "browser", "addedMs": 1, "order": 1,
            "segments": [{"start": 0, "end": 40 * gb, "done": 6 * gb}, {"start": 40 * gb, "end": 80 * gb, "done": 6 * gb}]
        }))
        .unwrap();
        let segs = d.segments.clone();
        apply_new_link(&mut d, &NewLink { url: "https://new.example/f.rar?t=2".into(), cookies: Some("s=1".into()), ..Default::default() });
        assert_eq!(d.url, "https://new.example/f.rar?t=2");
        assert_eq!((d.status, d.received, d.error.clone()), (Status::Queued, 12 * gb, None));
        assert_eq!(d.segments, segs);
        assert_eq!(d.cookies.as_deref(), Some("s=1"));

        // The browser's copy of the same file is caught: by name (also a
        // "(1)" copy) or by size; another file isn't.
        assert!(refresh_matches(&d, Some("game (1).rar"), None, "https://x/y"));
        assert!(refresh_matches(&d, Some("other.bin"), Some(80 * gb), "https://x/y"));
        assert!(!refresh_matches(&d, Some("other.bin"), Some(5), "https://x/y"));

        // A 403 is retried a few times, then it says how to fix it.
        assert!(!gives_up_retrying("The server refused (the link may have expired or needs a sign-in)", 3));
        assert!(gives_up_retrying("The server refused (the link may have expired or needs a sign-in)", 4));
        assert!(!gives_up_retrying("The server answered HTTP 429", 100));
        assert!(!retries_on_its_own(&worker::DlError::Fatal(worker::EXPIRED.into()), true));
        assert!(with_refresh_hint(worker::EXPIRED).ends_with("Refresh Download Link"));
        // Link failures say how to fix them; others don't.
        assert!(with_refresh_hint("The file isn't on the server any more").ends_with("Refresh Download Link"));
        assert_eq!(with_refresh_hint("Couldn't write the file"), "Couldn't write the file");
    }

    #[test]
    fn passing_failures_retry_on_their_own_with_growing_waits() {
        use worker::DlError;
        assert!(retries_on_its_own(&DlError::Transient("The server answered HTTP 429".into()), false));
        assert!(retries_on_its_own(&DlError::Fatal("The server stopped serving parts of the file".into()), true));
        assert!(!retries_on_its_own(&DlError::Fatal("The file isn't on the server any more".into()), true));
        assert!(!retries_on_its_own(&DlError::Fatal("Couldn't write the file: disk full".into()), true));
        assert!(!retries_on_its_own(&DlError::Stopped, true));
        let waits: Vec<i64> = (1..=7).map(retry_delay_ms).collect();
        assert_eq!(waits, vec![2_000, 5_000, 15_000, 30_000, 60_000, 60_000, 60_000]);
        // It never gives up; no new data keeps the 60 s wait.
        let mut r = None;
        for _ in 0..100 {
            r = Some(next_retry(r, 100, 0));
        }
        assert_eq!(r.unwrap().at, 60_000);
        // New data since the last try: the waits start from 2 s again.
        let again = next_retry(r, 200, 1_000);
        assert_eq!((again.attempt, again.at), (1, 3_000));
    }

    #[test]
    fn copied_links_offer_files_then_magnets_then_videos() {
        let types = names::DEFAULT_TYPES;
        let (k, l) = offer_links("see https://a.example/x/report.xlsx and https://a.example/b.pdf", types).unwrap();
        assert_eq!((k.as_str(), l.len()), ("file", 2));
        assert_eq!(offer_name(&k, &l), "report.xlsx and 1 more");
        let magnet = "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn=Some+Show";
        let (k, l) = offer_links(&format!("'{magnet}'"), types).unwrap();
        assert_eq!((k.as_str(), l[0].as_str()), ("magnet", magnet));
        assert_eq!(offer_name(&k, &l), "Some Show");
        let (k, _) = offer_links("https://www.youtube.com/watch?v=dQw4w9WgXcQ", types).unwrap();
        assert_eq!(k, "video");
        // An ordinary page, or plain text, offers nothing.
        assert!(offer_links("https://example.com/blog/post", types).is_none());
        assert!(offer_links("just some words", types).is_none());
    }

    #[test]
    fn takeover_log_lines_name_the_site_not_the_address() {
        let r = inbox::Request {
            req_id: "r".into(),
            url: "https://user:pw@lms.example.edu/pluginfile.php/1/Seating%20Charts.xlsx?forcedownload=1".into(),
            filename: Some("Seating Charts.xlsx".into()),
            cookies: Some("MoodleSession=secret".into()),
            ..Default::default()
        };
        let s = request_summary(&r);
        assert_eq!(s, "kind=file host=lms.example.edu ext=xlsx force=false");
        let m = inbox::Request { req_id: "m".into(), url: "magnet:?xt=urn:btih:abc".into(), ..Default::default() };
        assert_eq!(request_summary(&m), "kind=magnet host=- ext=- force=false");
    }

    pub(crate) fn item(status: Status, size: Option<u64>, received: u64) -> Download {
        let mut d: Download = serde_json::from_value(serde_json::json!({
            "id": "x", "url": "https://e.com/a.zip", "fileName": "a.zip", "dir": "C:/d",
            "status": "queued", "addedMs": 0
        }))
        .unwrap();
        d.status = status;
        d.size = size;
        d.received = received;
        d
    }

    #[test]
    fn duplicates_are_found_by_link_or_name() {
        let mut a = item(Status::Done, Some(1), 1);
        a.id = "old".into();
        let items = vec![a];
        let dir = Path::new("C:/d");
        // Same link.
        assert_eq!(find_duplicate(&items, "https://e.com/a.zip", Path::new("C:/other"), "x.zip"), Some("old".into()));
        // Same name in the same folder, whatever the case.
        assert_eq!(find_duplicate(&items, "https://e.com/b", dir, "A.ZIP"), Some("old".into()));
        // A different file.
        assert_eq!(find_duplicate(&items, "https://e.com/c.zip", dir, "c.zip"), None);
        // A waiting (unanswered) download is not a duplicate yet.
        let mut w = item(Status::Paused, None, 0);
        w.confirm = true;
        assert_eq!(find_duplicate(&[w], "https://e.com/a.zip", dir, "a.zip"), None);
    }

    #[test]
    fn new_fields_round_trip_and_stay_out_of_old_records() {
        let mut d = item(Status::Paused, None, 0);
        let plain = serde_json::to_value(&d).unwrap();
        for k in ["description", "category", "duplicateOf", "overwrite"] {
            assert!(plain.get(k).is_none(), "{k} written when unset");
        }
        d.description = "For the course".into();
        d.category = Some("Lectures".into());
        d.duplicate_of = Some("old".into());
        d.overwrite = true;
        let back: Download = serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
        assert_eq!(back.description, "For the course");
        assert_eq!(back.category.as_deref(), Some("Lectures"));
        assert_eq!(back.duplicate_of.as_deref(), Some("old"));
        assert!(back.overwrite);
    }

    #[test]
    fn unanswered_captures_are_set_aside_after_ten_minutes() {
        let mut fresh = item(Status::Paused, None, 0);
        fresh.confirm = true;
        fresh.added_ms = 1_000_000;
        let mut old = fresh.clone();
        old.added_ms = 1_000_000 - WAITING_MAX_MS;
        old.duplicate_of = Some("x".into());
        let mut items = vec![fresh, old];
        assert!(set_aside_stale(&mut items, 1_000_000, WAITING_MAX_MS));
        assert!(items[0].confirm, "a new capture still waits");
        assert!(!items[1].confirm && items[1].duplicate_of.is_none());
        assert_eq!(items[1].status, Status::Paused);
        assert!(!set_aside_stale(&mut items, 1_000_000, WAITING_MAX_MS));
        // At start-up every leftover capture is set aside.
        assert!(set_aside_stale(&mut items, i64::MAX, 0));
        assert!(items.iter().all(|d| !d.confirm));
    }

    #[test]
    fn paused_downloads_stay_on_the_island() {
        let rows = [(Status::Paused, Some(100), 40, 0.0, "a.zip")];
        let s = island_summary(&rows).expect("paused keeps the bubble");
        assert_eq!(s.title, "a.zip");
        assert_eq!(s.value, "Paused");
        assert_eq!(s.progress, Some(0.4));
        assert!(!s.running);
        let rows = [(Status::Failed, None, 0, 0.0, "b"), (Status::Paused, Some(10), 0, 0.0, "c")];
        assert_eq!(island_summary(&rows).unwrap().count, 2);
        // Only finished ones: no bubble.
        assert!(island_summary(&[(Status::Done, Some(1), 1, 0.0, "d")]).is_none());
        // Running wins the ring; paused still count in the badge.
        let rows = [
            (Status::Downloading, Some(100), 50, 10.0, "run"),
            (Status::Paused, Some(100), 0, 0.0, "p"),
        ];
        let s = island_summary(&rows).unwrap();
        assert_eq!((s.title.as_str(), s.value.as_str(), s.count, s.running), ("run", "50%", 2, true));
    }

    #[test]
    fn segment_views_follow_the_parts() {
        let segs = vec![
            Segment { start: 50, end: 100, done: 10 },
            Segment { start: 0, end: 50, done: 50 },
            Segment { start: 100, end: segments::UNKNOWN_END, done: 5 },
        ];
        let v = segment_views(&segs, &[true, false, true], Some(200));
        assert_eq!(v.len(), 3);
        assert_eq!((v[0].start, v[0].end, v[0].done, v[0].active), (0, 50, 50, false));
        assert_eq!((v[1].start, v[1].done, v[1].active), (50, 10, true));
        // Unknown end: drawn up to the size.
        assert_eq!(v[2].end, 200);
        assert!(segment_views(&[], &[], None).is_empty());
    }

    #[test]
    fn new_downloads_start_unlimited() {
        let d = item(Status::Queued, Some(10 << 20), 0);
        assert!(!d.limit_enabled());
        assert_eq!(d.limit_rate(), 0);
    }

    #[test]
    fn the_limit_toggle_applies_mid_transfer() {
        let mut e = Engine::default();
        e.items.push(item(Status::Downloading, Some(10 << 20), 0));
        let job = Arc::new(Job::new());
        e.jobs.insert("x".into(), job.clone());
        // On with no value yet: the default (or last used).
        set_item_limit_on(&mut e, 0, true);
        assert_eq!(job.limiter.rate.load(Ordering::Relaxed), DEFAULT_ITEM_LIMIT_KBPS * 1024);
        // Off: full speed at once, the value is kept.
        set_item_limit_on(&mut e, 0, false);
        assert_eq!(job.limiter.rate.load(Ordering::Relaxed), 0);
        assert_eq!(e.items[0].speed_limit_kbps, Some(DEFAULT_ITEM_LIMIT_KBPS));
        // A typed value while off stays off; on again uses it.
        e.items[0].speed_limit_kbps = Some(300);
        set_item_limit_on(&mut e, 0, true);
        assert_eq!(job.limiter.rate.load(Ordering::Relaxed), 300 * 1024);
        // It survives a save/load (pause, resume, restart).
        let back: Download = serde_json::from_str(&serde_json::to_string(&e.items[0]).unwrap()).unwrap();
        assert!(back.limit_enabled());
        assert_eq!(back.limit_rate(), 300 * 1024);
    }

    #[test]
    fn older_records_keep_their_cap() {
        let mut d = item(Status::Paused, None, 0);
        d.speed_limit_kbps = Some(256);
        assert!(d.limit_enabled());
        d.speed_limit_kbps = None;
        assert!(!d.limit_enabled());
        assert_eq!(d.limit_rate(), 0);
    }

    #[test]
    fn waiting_downloads_stay_off_the_island_and_out_of_the_queue() {
        let mut e = Engine::default();
        let mut d = item(Status::Paused, Some(100), 0);
        d.confirm = true;
        e.items.push(d);
        let rows: Vec<_> = e
            .items
            .iter()
            .filter(|d| !d.confirm)
            .map(|d| (d.status, d.size, d.received, 0.0, d.file_name.as_str()))
            .collect();
        assert!(island_summary(&rows).is_none());
        // Later: paused, no longer waiting.
        confirm_item(&mut e, 0, Some("renamed.iso"), Some(if cfg!(windows) { "C:\\Temp" } else { "/tmp" }), false).unwrap();
        let d = &e.items[0];
        assert!(!d.confirm);
        assert_eq!(d.status, Status::Paused);
        assert_eq!(d.file_name, "renamed.iso");
        assert!(d.name_locked);
        // A relative folder is refused.
        e.items[0].confirm = true;
        assert!(confirm_item(&mut e, 0, None, Some("relative"), true).is_err());
    }

    #[test]
    fn download_now_goes_to_the_front() {
        let mut e = Engine::default();
        let mut a = item(Status::Queued, None, 0);
        a.order = 5;
        let mut b = item(Status::Paused, None, 0);
        b.order = 9;
        b.confirm = true;
        e.items.push(a);
        e.items.push(b);
        confirm_item(&mut e, 1, None, None, true).unwrap();
        assert_eq!(e.items[1].status, Status::Queued);
        assert!(e.items[1].order < e.items[0].order);
    }

    #[test]
    fn the_lookup_fills_in_the_size_and_name() {
        let mut d = item(Status::Paused, None, 0);
        d.url = "https://example.com/get?id=7".into();
        d.file_name = "get".into();
        d.name_locked = false;
        apply_lookup(&mut d, Some(4096), Some("attachment; filename=\"report.pdf\""), None, false);
        assert_eq!(d.size, Some(4096));
        assert_eq!(d.file_name, "report.pdf");
        // A name the browser chose stays.
        let mut d = item(Status::Paused, None, 0);
        d.file_name = "mine.zip".into();
        d.name_locked = true;
        apply_lookup(&mut d, Some(1), Some("attachment; filename=other.zip"), None, false);
        assert_eq!(d.file_name, "mine.zip");
    }

    #[test]
    fn old_records_are_not_waiting() {
        let d: Download = serde_json::from_str(r#"{"id":"a","url":"https://e.com/a","fileName":"a","dir":"C:\\","status":"paused","addedMs":1}"#).unwrap();
        assert!(!d.confirm);
        assert!(!serde_json::to_string(&d).unwrap().contains("confirm"));
    }
}
