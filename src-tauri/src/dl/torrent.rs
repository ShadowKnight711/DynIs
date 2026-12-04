//! Torrents for DynIs Downloads, on librqbit (Apache-2.0), the open-source
//! BitTorrent engine of rqbit. Nothing here comes from uTorrent: BitTorrent
//! is an open protocol (BEP 3, DHT BEP 5, PEX BEP 11, magnet BEP 9).
//!
//! A torrent is a download like any other: it waits in the same queue, is
//! paused and resumed the same way, follows the speed limits, lands in the
//! category folders and shows in the island. The BitTorrent session (DHT,
//! listening socket) only starts once a torrent runs, so DynIs costs nothing
//! extra for people who never use torrents.
//!
//! A torrent's own speed cap works mid-download without reconnecting: its
//! files are written through `ThrottledStorage`, which waits on the
//! download's limiter before each write, and the peers slow down with it.

use super::{worker, Download, Job, Status};
use librqbit::dht::{DhtPersistenceConfig, Id20};
use librqbit::limits::LimitsConfig;
use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerOptions,
    ManagedTorrent, ManagedTorrentShared, Session, SessionOptions, TorrentMetadata,
    TorrentStatsState,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const KEY_SEED: &str = "bloom-dl-seed";
pub const KEY_SEED_RATIO: &str = "bloom-dl-seed-ratio";
pub const KEY_UPLOAD_LIMIT: &str = "bloom-dl-torrent-upload-limit";

/// What a torrent download keeps in `downloads.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentMeta {
    /// Hex info hash ("" until a magnet link's metadata arrives).
    #[serde(default)]
    pub info_hash: String,
    #[serde(default)]
    pub magnet: Option<String>,
    /// The .torrent kept in DynIs's data folder.
    #[serde(default)]
    pub file: Option<String>,
    /// Chosen files (None = all).
    #[serde(default)]
    pub only_files: Option<Vec<usize>>,
    #[serde(default)]
    pub files: Vec<TorrentFile>,
    #[serde(default)]
    pub uploaded: u64,
    /// Finished and still sharing.
    #[serde(default)]
    pub seeding: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFile {
    pub index: usize,
    pub name: String,
    pub size: u64,
}

/// Live numbers for one torrent (seeds, peers, upload).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub seeds: u32,
    pub peers: u32,
    pub peers_total: Option<u32>,
    pub up_speed: f64,
}

/// What the webview gets for a torrent row.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentView {
    pub info_hash: String,
    pub seeds: u32,
    pub peers: u32,
    pub seeds_total: Option<u32>,
    pub peers_total: Option<u32>,
    pub up_speed: u64,
    pub uploaded: u64,
    pub ratio: f64,
    pub seeding: bool,
    pub files: Vec<TorrentFileView>,
    /// A magnet link's file list is being fetched from peers (for the New
    /// Download sheet, like uTorrent's "Retrieving metadata").
    pub fetching: bool,
    /// Why the file list couldn't be fetched, if it couldn't.
    pub fetch_error: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFileView {
    pub index: usize,
    pub name: String,
    pub size: u64,
    pub selected: bool,
}

fn live_map() -> &'static Mutex<HashMap<String, Live>> {
    static M: OnceLock<Mutex<HashMap<String, Live>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// The job currently driving each torrent (by info hash), so its storage
/// always throttles with the live limiter, even after pause and resume.
fn jobs_by_hash() -> &'static Mutex<HashMap<String, Arc<Job>>> {
    static M: OnceLock<Mutex<HashMap<String, Arc<Job>>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

pub fn view(d: &Download, t: &TorrentMeta) -> TorrentView {
    let live = live_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&d.id)
        .cloned()
        .unwrap_or_default();
    let selected: Option<HashSet<usize>> = t.only_files.as_ref().map(|v| v.iter().copied().collect());
    // One lock, released here: taking it twice in the struct below deadlocks.
    let prefetch: Option<Option<String>> = prefetch_map().lock().unwrap_or_else(|e| e.into_inner()).get(&d.id).cloned();
    TorrentView {
        info_hash: t.info_hash.clone(),
        seeds: live.seeds,
        peers: live.peers,
        seeds_total: None,
        peers_total: live.peers_total,
        up_speed: live.up_speed as u64,
        uploaded: t.uploaded,
        ratio: ratio(t.uploaded, d.size),
        seeding: t.seeding,
        fetching: matches!(prefetch, Some(None)),
        fetch_error: prefetch.flatten(),
        files: t
            .files
            .iter()
            .map(|f| TorrentFileView {
                index: f.index,
                name: f.name.clone(),
                size: f.size,
                selected: selected.as_ref().is_none_or(|s| s.contains(&f.index)),
            })
            .collect(),
    }
}

pub fn ratio(uploaded: u64, size: Option<u64>) -> f64 {
    match size {
        Some(s) if s > 0 => uploaded as f64 / s as f64,
        _ => 0.0,
    }
}

/// Keep sharing after it's done? Until the ratio reaches the setting (1.0).
pub fn keep_seeding(uploaded: u64, size: Option<u64>, enabled: bool, target: f64) -> bool {
    enabled && target > 0.0 && ratio(uploaded, size) < target
}

fn seed_target() -> f64 {
    crate::platform::setting_str(KEY_SEED_RATIO)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(1.0)
}

fn seed_enabled() -> bool {
    crate::platform::setting_str(KEY_SEED)
        .map(|v| v != "false")
        .unwrap_or(true)
}

fn upload_limit_bps() -> Option<NonZeroU32> {
    let kbps = crate::platform::setting_str(KEY_UPLOAD_LIMIT)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);
    NonZeroU32::new((kbps * 1024).min(u32::MAX as u64) as u32)
}

pub fn is_magnet(s: &str) -> bool {
    s.len() > 20 && s[..8].eq_ignore_ascii_case("magnet:?") && s.contains("xt=urn:")
}

/// What a .torrent holds: its hash, name and files.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub info_hash: String,
    pub name: String,
    pub files: Vec<TorrentFile>,
}

impl Summary {
    #[cfg(test)]
    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

pub fn parse_torrent(bytes: &[u8]) -> Result<Summary, String> {
    let t = librqbit::torrent_from_bytes(bytes).map_err(|_| "That isn't a valid .torrent file.".to_string())?;
    let info_hash = t.info_hash.as_string();
    let info = t
        .info
        .data
        .validate()
        .map_err(|_| "That .torrent file is damaged.".to_string())?;
    let name = info
        .name()
        .map(|n| n.to_string())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| info_hash.clone());
    let files = info
        .iter_file_details()
        .enumerate()
        .map(|(index, f)| TorrentFile {
            index,
            name: f.filename.to_vec().join("/"),
            size: f.len,
        })
        .collect();
    Ok(Summary {
        info_hash,
        name: super::names::sanitize_file_name(&name),
        files,
    })
}

/// The name a magnet link carries (dn=), or its hash.
pub fn magnet_name(magnet: &str) -> String {
    librqbit::Magnet::parse(magnet)
        .ok()
        .and_then(|m| m.name.clone().or_else(|| m.as_id20().map(|h| h.as_string())))
        .map(|n| super::names::sanitize_file_name(&n))
        .unwrap_or_else(|| "Torrent".into())
}

pub fn magnet_hash(magnet: &str) -> Option<String> {
    librqbit::Magnet::parse(magnet).ok()?.as_id20().map(|h| h.as_string())
}

/// The category a torrent goes in: that of its largest file.
pub fn category_name(s: &Summary) -> String {
    let biggest = s.files.iter().max_by_key(|f| f.size).map(|f| f.name.clone());
    if s.files.len() == 1 {
        s.name.clone()
    } else {
        biggest.unwrap_or_else(|| s.name.clone())
    }
}

fn torrents_dir() -> Option<PathBuf> {
    super::data_dir().map(|d| d.join("torrents"))
}

/// Keeps a copy of the .torrent so the download survives restarts.
pub fn store_torrent(bytes: &[u8], info_hash: &str) -> Option<String> {
    let dir = torrents_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{info_hash}.torrent"));
    std::fs::write(&path, bytes).ok()?;
    Some(path.to_string_lossy().into_owned())
}

// ── The session ──

static SESSION: tokio::sync::OnceCell<Arc<Session>> = tokio::sync::OnceCell::const_new();

async fn session() -> Result<Arc<Session>, String> {
    SESSION
        .get_or_try_init(|| async {
            let base = super::default_folder();
            let dht_file = super::data_dir().map(|d| d.join("torrent-dht.json"));
            let opts = SessionOptions {
                dht: Some(DhtSessionConfig {
                    persistence: Some(DhtPersistenceConfig {
                        config_filename: dht_file,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                // Others can connect to us (needed to share back).
                listen: Some(ListenerOptions::default()),
                ratelimits: LimitsConfig {
                    upload_bps: upload_limit_bps(),
                    download_bps: None,
                },
                ..Default::default()
            };
            Session::new_with_opts(base, opts)
                .await
                .map_err(|e| format!("Couldn't start torrents: {e:#}"))
        })
        .await
        .cloned()
}

/// The global DynIs speed limit (bytes/s, 0 = none) and the upload limit
/// setting, applied to the BitTorrent session (if it runs).
pub fn apply_session_limits(download_bps: u64) {
    if let Some(s) = SESSION.get() {
        s.ratelimits
            .set_download_bps(NonZeroU32::new(download_bps.min(u32::MAX as u64) as u32));
        s.ratelimits.set_upload_bps(upload_limit_bps());
    }
}

// ── Per-torrent speed cap through storage ──

#[derive(Clone)]
struct ThrottledFactory {
    hash: String,
    inner: FilesystemStorageFactory,
}

impl StorageFactory for ThrottledFactory {
    type Storage = ThrottledStorage;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<Self::Storage> {
        Ok(ThrottledStorage {
            hash: self.hash.clone(),
            inner: Box::new(self.inner.create(shared, metadata)?),
        })
    }

    fn is_type_id(&self, type_id: std::any::TypeId) -> bool {
        self.inner.is_type_id(type_id)
    }

    fn clone_box(&self) -> librqbit::storage::BoxStorageFactory {
        self.clone().boxed()
    }
}

struct ThrottledStorage {
    hash: String,
    inner: Box<dyn TorrentStorage>,
}

impl ThrottledStorage {
    /// Waits as long as this torrent's own cap asks (writes run on a
    /// blocking thread, so a short sleep here holds nothing else up).
    fn throttle(&self, n: usize) {
        let job = jobs_by_hash()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.hash)
            .cloned();
        if let Some(job) = job {
            if job.limiter.rate.load(Ordering::Relaxed) > 0 {
                let wait = job.limiter.take(n as u64);
                if !wait.is_zero() {
                    std::thread::sleep(wait.min(Duration::from_secs(2)));
                }
            }
        }
    }
}

impl TorrentStorage for ThrottledStorage {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.inner.pread_exact(file_id, offset, buf)
    }
    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.throttle(buf.len());
        self.inner.pwrite_all(file_id, offset, buf)
    }
    fn pwrite_all_vectored(&self, file_id: usize, offset: u64, bufs: [std::io::IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        self.throttle(bufs[0].len() + bufs[1].len());
        self.inner.pwrite_all_vectored(file_id, offset, bufs)
    }
    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.inner.remove_file(file_id, filename)
    }
    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.inner.remove_directory_if_empty(path)
    }
    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        self.inner.ensure_file_length(file_id, length)
    }
    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(ThrottledStorage {
            hash: self.hash.clone(),
            inner: self.inner.take()?,
        }))
    }
}

// ── Running a torrent ──

pub enum Ended {
    /// Done (and finished sharing, or sharing was stopped).
    Finished,
    /// Paused, removed or put back in the queue.
    Stopped,
    Failed(String),
}

fn find<T>(id: &str, f: impl FnOnce(&mut Download) -> T) -> Option<T> {
    let mut e = super::engine();
    e.items.iter_mut().find(|d| d.id == id).map(f)
}

/// Waits for `fut` unless the job is stopped first.
async fn unless_stopped<F: std::future::Future>(job: &Job, fut: F) -> Option<F::Output> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            r = &mut fut => return Some(r),
            _ = tokio::time::sleep(Duration::from_millis(400)) => {
                if job.stop.load(Ordering::Relaxed) {
                    return None;
                }
            }
        }
    }
}

/// Magnet links whose file list is being fetched before the user answers the
/// New Download sheet: id -> None while fetching, Some(error) if it failed.
fn prefetch_map() -> &'static Mutex<HashMap<String, Option<String>>> {
    static M: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// How long to look for peers that have a magnet link's metadata.
const PREFETCH_TIMEOUT: Duration = Duration::from_secs(120);

/// Fetches a magnet link's metadata (names and sizes of its files) while its
/// New Download sheet is up, so the files can be picked before anything
/// downloads. Nothing but the metadata is fetched.
pub fn prefetch(id: String, magnet: String) {
    {
        let mut m = prefetch_map().lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&id).is_some_and(|r| r.is_none()) {
            return;
        }
        m.insert(id.clone(), None);
    }
    tauri::async_runtime::spawn(async move {
        let result = async {
            let s = session().await?;
            let add = s.add_torrent(
                AddTorrent::from_url(magnet),
                Some(AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                }),
            );
            // Stop looking as soon as the sheet is answered (cancelled, or
            // started: the download fetches it itself), so no peer search
            // keeps running for nothing.
            let answered = {
                let id = id.clone();
                async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        let waiting = super::engine().items.iter().any(|d| d.id == id && d.confirm);
                        if !waiting {
                            break;
                        }
                    }
                }
            };
            let add = async {
                tokio::select! {
                    r = add => Some(r),
                    _ = answered => None,
                }
            };
            match tokio::time::timeout(PREFETCH_TIMEOUT, add).await {
                Err(_) => Err("No peers sent the file list yet. It will be fetched when the download starts.".to_string()),
                Ok(None) => Err(String::new()),
                Ok(Some(r)) => match r.map_err(|e| format!("Couldn't get the torrent's details: {e:#}"))? {
                    AddTorrentResponse::ListOnly(l) => Ok(l.torrent_bytes.to_vec()),
                    _ => Err("Couldn't get the torrent's details.".to_string()),
                },
            }
        }
        .await;
        let outcome = result.and_then(|bytes| {
            let summary = parse_torrent(&bytes)?;
            let file = store_torrent(&bytes, &summary.info_hash);
            Ok((summary, file))
        });
        let error = match outcome {
            Ok((summary, file)) => {
                let _ = super::with_item(&id, |e, i| {
                    let d = &mut e.items[i];
                    // Only fill in what the run hasn't already.
                    if d.torrent.as_ref().is_some_and(|t| t.files.is_empty()) {
                        apply_summary(d, &summary, file);
                    }
                });
                None
            }
            // Answered before the list came: nothing to show.
            Err(e) if e.is_empty() => {
                prefetch_map().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                return;
            }
            Err(e) => Some(e),
        };
        {
            let mut m = prefetch_map().lock().unwrap_or_else(|e| e.into_inner());
            match &error {
                None => {
                    m.remove(&id);
                }
                Some(_) => {
                    m.insert(id.clone(), error.clone());
                }
            }
        }
        // Show the result (the sheet updates from the snapshot).
        let _ = super::with_item(&id, |_, _| ());
    });
}

/// Gets the .torrent (from the saved file, or a magnet link's metadata from
/// peers), and fills in the name, files and folder the first time.
async fn metadata(id: &str, job: &Job, s: &Arc<Session>) -> Result<Option<Vec<u8>>, String> {
    let (file, magnet) = find(id, |d| {
        let t = d.torrent.clone().unwrap_or_default();
        (t.file.clone(), t.magnet.clone())
    })
    .ok_or("That download isn't in the list any more.")?;
    if let Some(f) = file.as_deref() {
        if let Ok(bytes) = std::fs::read(f) {
            return Ok(Some(bytes));
        }
    }
    let magnet = magnet.ok_or("The .torrent file is missing.")?;
    let add = s.add_torrent(
        AddTorrent::from_url(magnet),
        Some(AddTorrentOptions {
            list_only: true,
            ..Default::default()
        }),
    );
    let Some(r) = unless_stopped(job, add).await else {
        return Ok(None);
    };
    match r.map_err(|e| format!("Couldn't get the torrent's details: {e:#}"))? {
        AddTorrentResponse::ListOnly(l) => {
            let bytes = l.torrent_bytes.to_vec();
            let summary = parse_torrent(&bytes)?;
            let file = store_torrent(&bytes, &summary.info_hash);
            find(id, |d| apply_summary(d, &summary, file));
            Ok(Some(bytes))
        }
        _ => Err("Couldn't get the torrent's details.".into()),
    }
}

/// Name, size, files and category folder from a torrent's metadata.
pub fn apply_summary(d: &mut Download, s: &Summary, file: Option<String>) {
    let t = d.torrent.get_or_insert_with(Default::default);
    t.info_hash = s.info_hash.clone();
    if file.is_some() {
        t.file = file;
    }
    t.files = s.files.clone();
    if !d.name_locked {
        let base = PathBuf::from(&d.dir);
        // Still in the folder chosen from the magnet's name: re-sort by content.
        if base == super::folder_for(&d.file_name) {
            d.dir = super::folder_for(&category_name(s)).to_string_lossy().into_owned();
        }
        d.file_name = s.name.clone();
        d.name_locked = true;
    }
    let total = selected_total(s, t.only_files.as_deref());
    d.size = Some(total);
}

fn selected_total(s: &Summary, only: Option<&[usize]>) -> u64 {
    s.files
        .iter()
        .filter(|f| only.is_none_or(|o| o.contains(&f.index)))
        .map(|f| f.size)
        .sum()
}

/// Runs one torrent until it's paused, removed, fails, or is done sharing.
pub async fn run(id: &str, job: &Arc<Job>, on_done: impl Fn(&str)) -> Ended {
    match drive(id, job, on_done).await {
        Ok(e) => e,
        Err(msg) => Ended::Failed(msg),
    }
}

async fn drive(id: &str, job: &Arc<Job>, on_done: impl Fn(&str)) -> Result<Ended, String> {
    let s = session().await?;
    let Some(bytes) = metadata(id, job, &s).await? else {
        return Ok(Ended::Stopped);
    };
    let summary = parse_torrent(&bytes)?;
    let (out, only, seeding_already) = find(id, |d| {
        let multi = summary.files.len() > 1;
        let out = if multi {
            d.path()
        } else {
            PathBuf::from(&d.dir)
        };
        let t = d.torrent.clone().unwrap_or_default();
        (out, t.only_files, t.seeding)
    })
    .ok_or("That download isn't in the list any more.")?;
    let _ = std::fs::create_dir_all(&out);
    let hash = summary.info_hash.clone();
    jobs_by_hash()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(hash.clone(), job.clone());

    let handle = match s.get(Id20::from_str(&hash).map_err(|_| "Bad torrent hash.")?.into()) {
        Some(h) => {
            if h.is_paused() {
                s.unpause(&h).await.map_err(|e| format!("{e:#}"))?;
            }
            h
        }
        None => {
            let add = s.add_torrent(
                AddTorrent::from_bytes(bytes),
                Some(AddTorrentOptions {
                    output_folder: Some(out.to_string_lossy().into_owned()),
                    only_files: only.clone(),
                    // Picks up what's already on disk (resume after restart).
                    overwrite: true,
                    storage_factory: Some(
                        ThrottledFactory {
                            hash: hash.clone(),
                            inner: FilesystemStorageFactory::default(),
                        }
                        .boxed(),
                    ),
                    ..Default::default()
                }),
            );
            let Some(r) = unless_stopped(job, add).await else {
                return Ok(Ended::Stopped);
            };
            r.map_err(|e| format!("Couldn't start the torrent: {e:#}"))?
                .into_handle()
                .ok_or("Couldn't start the torrent.")?
        }
    };

    let mut marked_done = seeding_already;
    let mut uploaded_base = find(id, |d| d.torrent.as_ref().map(|t| t.uploaded).unwrap_or(0)).unwrap_or(0);
    let mut last_session_uploaded = 0u64;
    loop {
        if job.stop.load(Ordering::Relaxed) {
            stop(&s, &handle, job).await;
            return Ok(if marked_done { Ended::Finished } else { Ended::Stopped });
        }
        let st = handle.stats();
        if matches!(st.state, TorrentStatsState::Error) {
            let msg = st.error.clone().unwrap_or_else(|| "The torrent stopped with an error.".into());
            let _ = s.pause(&handle).await;
            return Err(msg);
        }
        // Uploaded counts from 0 each time the torrent starts: keep a total.
        if st.uploaded_bytes < last_session_uploaded {
            uploaded_base += last_session_uploaded;
        }
        last_session_uploaded = st.uploaded_bytes;
        let uploaded = uploaded_base + st.uploaded_bytes;
        job.received.store(st.progress_bytes, Ordering::Relaxed);
        let live = st.live.as_ref();
        let (seeds, peers, seen) = live
            .map(|l| {
                let p = &l.snapshot.peer_stats;
                (p.live_seeders, p.live.saturating_sub(p.live_seeders), p.seen)
            })
            .unwrap_or((0, 0, 0));
        let up = live.map(|l| l.upload_speed.mbps * 1024.0 * 1024.0).unwrap_or(0.0);
        live_map().lock().unwrap_or_else(|e| e.into_inner()).insert(
            id.to_string(),
            Live {
                seeds,
                peers,
                peers_total: (seen > 0).then_some(seen),
                up_speed: up,
            },
        );
        let size = (st.total_bytes > 0).then_some(st.total_bytes);
        find(id, |d| {
            if size.is_some() {
                d.size = size;
            }
            d.received = st.progress_bytes;
            if let Some(t) = d.torrent.as_mut() {
                t.uploaded = uploaded;
            }
        });
        if st.finished {
            if !marked_done {
                marked_done = true;
                on_done(id);
            }
            if !keep_seeding(uploaded, size, seed_enabled(), seed_target()) {
                let _ = s.pause(&handle).await;
                find(id, |d| {
                    if let Some(t) = d.torrent.as_mut() {
                        t.seeding = false;
                    }
                });
                return Ok(Ended::Finished);
            }
            find(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.seeding = true;
                }
            });
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
    }
}

async fn stop(s: &Arc<Session>, handle: &Arc<ManagedTorrent>, job: &Job) {
    if job.removed.load(Ordering::Relaxed) {
        let delete = job
            .remove_path
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let _ = s.delete(handle.id().into(), delete).await;
    } else {
        let _ = s.pause(handle).await;
    }
}

/// After a torrent's job ends.
pub fn cleanup(id: &str, info_hash: &str, job: &Arc<Job>) {
    live_map().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    let mut m = jobs_by_hash().lock().unwrap_or_else(|e| e.into_inner());
    if m.get(info_hash).is_some_and(|j| Arc::ptr_eq(j, job)) {
        m.remove(info_hash);
    }
}

/// A torrent removed while nothing runs it: drop it from the session, and
/// its data when asked.
pub fn forget(info_hash: String, data: Option<PathBuf>) {
    tauri::async_runtime::spawn(async move {
        if let (Some(s), Ok(h)) = (SESSION.get(), Id20::from_str(&info_hash)) {
            if let Some(t) = s.get(h.into()) {
                let _ = s.delete(t.id().into(), data.is_some()).await;
            }
        }
        if let Some(p) = data {
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    });
}

/// Chooses which files of a torrent download (applies at once if running).
pub fn select_files(info_hash: &str, files: &[usize]) {
    let set: HashSet<usize> = files.iter().copied().collect();
    let hash = info_hash.to_string();
    tauri::async_runtime::spawn(async move {
        if let (Some(s), Ok(h)) = (SESSION.get(), Id20::from_str(&hash)) {
            if let Some(t) = s.get(h.into()) {
                let _ = s.update_only_files(&t, &set).await;
            }
        }
    });
}

/// The status a stopped torrent job leaves its download in.
pub fn status_after(stopped_as: Option<Status>, ended: &Ended) -> Status {
    match ended {
        Ended::Finished => Status::Done,
        Ended::Failed(_) => Status::Failed,
        Ended::Stopped => worker::status_after(stopped_as, &worker::DlError::Stopped),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny single-file .torrent, built by hand (bencoded).
    fn fixture(name: &str, len: u64) -> Vec<u8> {
        let pieces = [7u8; 20];
        let mut info = Vec::new();
        info.extend_from_slice(format!("d6:lengthi{len}e4:name{}:{}12:piece lengthi16384e6:pieces20:", name.len(), name).as_bytes());
        info.extend_from_slice(&pieces);
        info.extend_from_slice(b"e");
        let mut t = Vec::new();
        t.extend_from_slice(b"d8:announce31:http://tracker.invalid/announce4:info");
        t.extend_from_slice(&info);
        t.extend_from_slice(b"e");
        t
    }

    /// A two-file torrent.
    fn fixture_multi() -> Vec<u8> {
        let mut pieces = Vec::new();
        pieces.extend_from_slice(&[1u8; 20]);
        pieces.extend_from_slice(&[2u8; 20]);
        let mut info = Vec::new();
        info.extend_from_slice(b"d5:filesld6:lengthi20000e4:pathl9:movie.mkveed6:lengthi100e4:pathl4:subs7:eng.srteee4:name6:Series12:piece lengthi16384e6:pieces40:");
        info.extend_from_slice(&pieces);
        info.extend_from_slice(b"e");
        let mut t = b"d4:info".to_vec();
        t.extend_from_slice(&info);
        t.extend_from_slice(b"e");
        t
    }

    #[test]
    fn reads_a_torrent_file() {
        let s = parse_torrent(&fixture("ubuntu.iso", 10_000)).expect("parses");
        assert_eq!(s.name, "ubuntu.iso");
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.total(), 10_000);
        assert_eq!(s.info_hash.len(), 40);
        assert_eq!(category_name(&s), "ubuntu.iso");
        // Same bytes, same hash.
        assert_eq!(parse_torrent(&fixture("ubuntu.iso", 10_000)).unwrap().info_hash, s.info_hash);
        assert!(parse_torrent(b"not a torrent").is_err());
    }

    #[test]
    fn reads_a_multi_file_torrent() {
        let s = parse_torrent(&fixture_multi()).expect("parses");
        assert_eq!(s.name, "Series");
        assert_eq!(s.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["movie.mkv", "subs/eng.srt"]);
        assert_eq!(s.total(), 20_100);
        // Sorted by its biggest file: a video.
        assert_eq!(super::super::names::category(&category_name(&s)), Some("Videos"));
        assert_eq!(selected_total(&s, Some(&[1])), 100);
    }

    #[test]
    fn adding_a_torrent_file_queues_it_once() {
        let dir = std::env::temp_dir().join(format!("dynis-torrent-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture.torrent");
        std::fs::write(&path, fixture("fixture-test.iso", 12_345)).unwrap();
        let id = super::super::add_torrent_file(&path, "manual").expect("adds");
        // The same torrent again: the same download, not a second one.
        assert_eq!(super::super::add_torrent_file(&path, "manual").unwrap(), id);
        {
            let e = super::super::engine();
            let d = e.items.iter().find(|d| d.id == id).expect("listed");
            assert_eq!(d.file_name, "fixture-test.iso");
            assert_eq!(d.size, Some(12_345));
            // Queued, or waiting in the "new download" sheet (Ask before downloading).
            assert!(d.status == Status::Queued || (d.confirm && d.status == Status::Paused));
            let t = d.torrent.as_ref().unwrap();
            assert_eq!(t.files.len(), 1);
            assert!(d.dir.ends_with("Programs"));
        }
        let _ = super::super::dl_remove(id, Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_magnet_fetching_its_file_list_shows_so_without_freezing() {
        let mut d = super::super::tests::item(Status::Paused, None, 0);
        d.id = "prefetch-view-test".into();
        let t = TorrentMeta::default();
        prefetch_map().lock().unwrap().insert(d.id.clone(), None);
        let v = view(&d, &t);
        assert!(v.fetching && v.fetch_error.is_none());
        prefetch_map().lock().unwrap().insert(d.id.clone(), Some("No peers".into()));
        let v = view(&d, &t);
        assert!(!v.fetching && v.fetch_error.as_deref() == Some("No peers"));
        prefetch_map().lock().unwrap().remove(&d.id);
        assert!(!view(&d, &t).fetching);
    }

    #[test]
    fn magnet_links() {
        let m = "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn=Some+Show";
        assert!(is_magnet(m));
        assert!(!is_magnet("https://example.com/a.torrent"));
        assert_eq!(magnet_hash(m).as_deref(), Some("c12fe1c06bba254a9dc9f519b335aa7c1367a88a"));
        assert!(magnet_name(m).starts_with("Some"));
    }

    #[test]
    fn seeding_stops_at_the_ratio() {
        assert!(keep_seeding(0, Some(100), true, 1.0));
        assert!(keep_seeding(99, Some(100), true, 1.0));
        assert!(!keep_seeding(100, Some(100), true, 1.0));
        assert!(!keep_seeding(0, Some(100), false, 1.0));
        assert!(!keep_seeding(0, Some(100), true, 0.0));
        assert!((ratio(50, Some(100)) - 0.5).abs() < 1e-9);
        assert_eq!(ratio(5, None), 0.0);
    }
}
