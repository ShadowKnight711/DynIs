//! Update checker: asks GitHub for the latest DynIs release
//! (ShadowKnight711/DynIs, no token), 30 s after start and every 6 hours.
//! When a newer version is out the island shows "DynIs x.y.z is available"
//! (Update / Later / Skip this version) and Settings → About shows its notes.
//!
//! Windows: the `DynIs_<version>_x64-setup.exe` asset is fetched with the
//! DynIs download engine into %TEMP%\DynIs-updates, checked against the size
//! and the sha256 digest GitHub publishes, and Update runs it silently
//! (`/S /UPDATE /R`: installs over this copy, keeps settings, and reopens
//! DynIs). Linux: the release page opens instead (.deb / .AppImage).
//! The Tauri updater plugin isn't used: the releases aren't signed for it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

const API: &str = "https://api.github.com/repos/ShadowKnight711/DynIs/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/ShadowKnight711/DynIs/releases/latest";
pub const KEY_AUTO: &str = "bloom-update-auto";
const SIX_HOURS: i64 = 6 * 60 * 60 * 1000;

/// (major, minor, patch, pre-release) from "v2.1.3", "2.2.0-beta.1".
pub fn parse_version(s: &str) -> Option<(u64, u64, u64, Option<String>)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split('+').next()?;
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (s, None),
    };
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().unwrap_or("0").parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

/// Semver order: numbers first; a pre-release is older than its release.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse_version(candidate), parse_version(current)) else {
        return false;
    };
    match (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (&a.3, &b.3) {
            (None, Some(_)) => true,
            (Some(x), Some(y)) => x > y,
            _ => false,
        },
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// "sha256:…" (GitHub adds it to new uploads).
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

/// The Windows installer: `DynIs_<version>_x64-setup.exe`.
pub fn pick_asset(assets: &[GhAsset]) -> Option<&GhAsset> {
    assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        n.starts_with("dynis_")
            && n.ends_with("_x64-setup.exe")
            && a.browser_download_url.starts_with("https://")
    })
}

/// The hex sha256 from GitHub's "sha256:…" digest.
pub fn digest_sha256(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?.trim().to_ascii_lowercase();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex)
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub page: Option<String>,
    pub checked_ms: Option<i64>,
    pub checking: bool,
    pub error: Option<String>,
    pub skipped: bool,
    /// "none", "downloading", "ready", "failed", "installing".
    pub download: String,
    pub progress: Option<f32>,
    pub can_install: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    last_checked: i64,
    #[serde(default)]
    skip_version: String,
    #[serde(default)]
    later_until: i64,
}

#[derive(Default)]
struct State {
    status: UpdateStatus,
    saved: Saved,
    asset: Option<GhAsset>,
    dl_id: Option<String>,
    file: Option<PathBuf>,
    install_when_ready: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE
        .get_or_init(|| Mutex::new(State::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    crate::activities::now_ms()
}

fn saved_path() -> Option<PathBuf> {
    Some(APP.get()?.path().app_data_dir().ok()?.join("update.json"))
}

fn persist(s: &State) {
    if let Some(p) = saved_path() {
        crate::native_host::write_json_atomic(&p, &s.saved);
    }
}

fn publish(s: &mut State) {
    s.status.current = env!("CARGO_PKG_VERSION").to_string();
    s.status.checked_ms = (s.saved.last_checked > 0).then_some(s.saved.last_checked);
    s.status.skipped = s
        .status
        .latest
        .as_deref()
        .is_some_and(|l| l == s.saved.skip_version);
    s.status.can_install = cfg!(windows) && s.asset.is_some();
    let Some(app) = APP.get() else { return };
    let _ = app.emit("update-status", &s.status);
    let show = s.status.available && !s.status.skipped && now_ms() >= s.saved.later_until;
    if show {
        let v = s.status.latest.clone().unwrap_or_default();
        let value = match s.status.download.as_str() {
            "downloading" => format!("{}%", (s.status.progress.unwrap_or(0.0) * 100.0) as u32),
            "installing" => "Installing".into(),
            "ready" => "Install".into(),
            _ => "Update".into(),
        };
        crate::activities::upsert(
            app,
            crate::activities::Activity {
                id: "dynis-update".into(),
                kind: "dyn-update".into(),
                priority: 2,
                started_ms: 0,
                expires_ms: None,
                lift_until_ms: None,
                signal: Some("positive".into()),
                icon: Some("update".into()),
                title: format!("DynIs {v} is available"),
                value: Some(value),
                detail: None,
                progress: None,
                action: Some("panel:downloads".into()),
            },
        );
    } else {
        crate::activities::end(app, "dynis-update");
    }
}

fn auto_enabled() -> bool {
    crate::platform::setting_str(KEY_AUTO)
        .map(|v| v != "false")
        .unwrap_or(true)
}

/// Asks GitHub. `manual` = the "Check Now" button (also shows the island
/// alert again after "Later").
pub async fn check(manual: bool) -> UpdateStatus {
    {
        let mut s = state();
        s.status.checking = true;
        s.status.error = None;
        publish(&mut s);
    }
    let result = fetch_latest().await;
    let mut s = state();
    s.status.checking = false;
    s.saved.last_checked = now_ms();
    match result {
        Ok(Some(rel)) => {
            let tag = rel
                .tag_name
                .trim()
                .trim_start_matches(['v', 'V'])
                .to_string();
            let newer = !rel.draft && !rel.prerelease && is_newer(&tag, env!("CARGO_PKG_VERSION"));
            let was = s.status.latest.clone();
            s.status.latest = Some(tag.clone());
            s.status.available = newer;
            s.status.title = rel.name.clone().filter(|n| !n.trim().is_empty());
            s.status.notes = rel.body.clone().map(|b| b.chars().take(20_000).collect());
            s.status.page = rel
                .html_url
                .clone()
                .filter(|u| u.starts_with("https://github.com/"));
            if newer {
                if was.as_deref() != Some(tag.as_str()) {
                    s.asset = pick_asset(&rel.assets).cloned();
                    s.dl_id = None;
                    s.file = None;
                    s.status.download = "none".into();
                }
                if manual {
                    s.saved.later_until = 0;
                }
            } else {
                s.asset = None;
            }
        }
        Ok(None) => {
            s.status.available = false;
            s.status.latest = None;
        }
        Err(e) => s.status.error = Some(e),
    }
    persist(&s);
    let start_download = cfg!(windows)
        && s.status.available
        && !s.status.skipped_for(&s.saved)
        && s.asset.is_some()
        && s.dl_id.is_none();
    publish(&mut s);
    let out = s.status.clone();
    drop(s);
    if start_download {
        start_download_now();
    }
    out
}

impl UpdateStatus {
    fn skipped_for(&self, saved: &Saved) -> bool {
        self.latest
            .as_deref()
            .is_some_and(|l| l == saved.skip_version)
    }
}

async fn fetch_latest() -> Result<Option<GhRelease>, String> {
    let resp = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?
        .get(API)
        .header("User-Agent", "DynIs-Updater")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "Couldn't reach GitHub.".to_string())?;
    match resp.status().as_u16() {
        200 => resp
            .json::<GhRelease>()
            .await
            .map(Some)
            .map_err(|_| "GitHub sent something unexpected.".into()),
        404 => Ok(None),
        // The anonymous API allows 60 requests an hour; try again later.
        403 | 429 => Err("GitHub is busy right now. DynIs will check again later.".into()),
        code => Err(format!("GitHub answered HTTP {code}.")),
    }
}

fn updates_dir() -> PathBuf {
    std::env::temp_dir().join("DynIs-updates")
}

/// Fetches the installer with the DynIs download engine and checks it.
fn start_download_now() {
    let asset = {
        let s = state();
        match &s.asset {
            Some(a) => a.clone(),
            None => return,
        }
    };
    let dir = updates_dir();
    let _ = std::fs::create_dir_all(&dir);
    // A file from an earlier try is checked again before it is trusted.
    let existing = dir.join(&asset.name);
    if existing.exists() {
        if verify(&existing, &asset).is_ok() {
            let mut s = state();
            s.file = Some(existing);
            s.status.download = "ready".into();
            publish(&mut s);
            return;
        }
        let _ = std::fs::remove_file(&existing);
    }
    let id = crate::dl::add(crate::dl::AddOptions {
        url: asset.browser_download_url.clone(),
        filename: Some(asset.name.clone()),
        size: Some(asset.size),
        dir: Some(dir),
        source: "update".into(),
        start: true,
        ..Default::default()
    });
    let Ok(id) = id else {
        let mut s = state();
        s.status.download = "failed".into();
        publish(&mut s);
        return;
    };
    {
        let mut s = state();
        s.dl_id = Some(id.clone());
        s.status.download = "downloading".into();
        s.status.progress = Some(0.0);
        publish(&mut s);
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let Some((status, path, size, err)) = crate::dl::status_of(&id) else {
            let mut s = state();
            s.dl_id = None;
            s.status.download = "none".into();
            publish(&mut s);
            return;
        };
        match status {
            crate::dl::Status::Done => {
                let ok = verify(&path, &asset);
                let mut s = state();
                match ok {
                    Ok(()) => {
                        s.file = Some(path);
                        s.status.download = "ready".into();
                        s.status.error = None;
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&path);
                        s.status.download = "failed".into();
                        s.status.error = Some(e);
                        s.dl_id = None;
                    }
                }
                let go = s.install_when_ready && s.status.download == "ready";
                publish(&mut s);
                drop(s);
                if go {
                    let _ = install_now();
                }
                return;
            }
            crate::dl::Status::Failed => {
                let mut s = state();
                s.status.download = "failed".into();
                s.status.error = err;
                s.dl_id = None;
                publish(&mut s);
                return;
            }
            _ => {
                let snapshot = crate::dl::dl_snapshot();
                let got = snapshot
                    .items
                    .iter()
                    .find(|d| d.id == id)
                    .map(|d| d.received)
                    .unwrap_or(0);
                let mut s = state();
                let p = size
                    .filter(|t| *t > 0)
                    .map(|t| (got as f32 / t as f32).min(1.0));
                if s.status.progress != p {
                    s.status.progress = p;
                    publish(&mut s);
                }
            }
        }
    });
}

/// Size and sha256 must match what GitHub published.
fn verify(path: &std::path::Path, asset: &GhAsset) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if asset.size > 0 && len != asset.size {
        return Err(format!(
            "The installer is {len} bytes, GitHub says {}.",
            asset.size
        ));
    }
    if let Some(want) = asset.digest.as_deref().and_then(digest_sha256) {
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if got != want {
            return Err("The installer's checksum doesn't match GitHub's. It was deleted.".into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn install_now() -> Result<(), String> {
    let file = state()
        .file
        .clone()
        .ok_or("The installer isn't downloaded yet.")?;
    let app = APP.get().cloned().ok_or("Not ready.")?;
    {
        let mut s = state();
        s.status.download = "installing".into();
        publish(&mut s);
    }
    // /S silent, /UPDATE in place, /R reopen DynIs when done.
    std::process::Command::new(&file)
        .args(["/S", "/UPDATE", "/R"])
        .spawn()
        .map_err(|e| format!("Couldn't start the installer: {e}"))?;
    crate::diagnostics::record("update", "running the installer and exiting");
    crate::commands::restore_taskbar_and_exit(&app);
    Ok(())
}

#[cfg(not(windows))]
fn install_now() -> Result<(), String> {
    Err("Install updates from the release page.".into())
}

#[tauri::command]
pub fn update_status() -> UpdateStatus {
    let mut s = state();
    s.status.current = env!("CARGO_PKG_VERSION").to_string();
    s.status.can_install = cfg!(windows) && s.asset.is_some();
    s.status.checked_ms = (s.saved.last_checked > 0).then_some(s.saved.last_checked);
    if s.status.download.is_empty() {
        s.status.download = "none".into();
    }
    s.status.clone()
}

#[tauri::command]
pub async fn update_check() -> UpdateStatus {
    check(true).await
}

/// Update: runs the installer now, or as soon as it is downloaded. On
/// Linux it opens the release page.
#[tauri::command]
pub fn update_install() -> Result<String, String> {
    if !cfg!(windows) {
        let page = state()
            .status
            .page
            .clone()
            .unwrap_or_else(|| RELEASES_PAGE.into());
        tauri_plugin_opener::open_url(&page, None::<&str>).map_err(|e| e.to_string())?;
        return Ok("opened".into());
    }
    let (ready, has_dl) = {
        let mut s = state();
        s.install_when_ready = true;
        (
            s.status.download == "ready" && s.file.is_some(),
            s.dl_id.is_some(),
        )
    };
    if ready {
        install_now()?;
        return Ok("installing".into());
    }
    if !has_dl {
        start_download_now();
    }
    Ok("downloading".into())
}

/// Later: hides the island alert for 6 hours (until the next check).
#[tauri::command]
pub fn update_later() {
    let mut s = state();
    s.saved.later_until = now_ms() + SIX_HOURS;
    s.install_when_ready = false;
    persist(&s);
    publish(&mut s);
}

/// Skip this version: no alert until a newer one.
#[tauri::command]
pub fn update_skip() {
    let mut s = state();
    if let Some(v) = s.status.latest.clone() {
        s.saved.skip_version = v;
    }
    s.install_when_ready = false;
    persist(&s);
    publish(&mut s);
}

#[tauri::command]
pub fn update_open_page() -> Result<(), String> {
    let page = state()
        .status
        .page
        .clone()
        .unwrap_or_else(|| RELEASES_PAGE.into());
    tauri_plugin_opener::open_url(&page, None::<&str>).map_err(|e| e.to_string())
}

/// Checks 30 s after start, then every 6 hours (when automatic checks are on).
pub fn setup(app: AppHandle) {
    let _ = APP.set(app);
    {
        let mut s = state();
        s.saved = saved_path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.status.download = "none".into();
        s.status.current = env!("CARGO_PKG_VERSION").to_string();
    }
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        let mut first = true;
        loop {
            let due = now_ms() - state().saved.last_checked >= SIX_HOURS;
            if auto_enabled() && (first || due) {
                check(false).await;
                first = false;
            }
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_like_semver() {
        // The public release is 2.1.0; this build is newer: up to date.
        assert!(!is_newer("v2.1.0", "2.1.3"));
        assert!(!is_newer("2.1.3", "2.1.3"));
        assert!(is_newer("v2.1.4", "2.1.3"));
        assert!(is_newer("2.2.0", "2.1.3"));
        assert!(is_newer("3.0.0", "2.9.9"));
        assert!(is_newer("2.10.0", "2.9.0"));
        assert!(!is_newer("2.2.0-beta.1", "2.2.0"));
        assert!(is_newer("2.2.0", "2.2.0-beta.1"));
        assert!(is_newer("2.2.0-beta.2", "2.2.0-beta.1"));
        assert!(!is_newer("garbage", "2.1.3"));
        assert_eq!(parse_version("V2.1"), Some((2, 1, 0, None)));
        assert_eq!(parse_version("2.1.3+build5"), Some((2, 1, 3, None)));
        assert_eq!(parse_version("1.2.3.4"), None);
    }

    #[test]
    fn picks_the_windows_installer_and_reads_its_digest() {
        let asset = |name: &str| GhAsset {
            name: name.into(),
            browser_download_url: format!("https://github.com/x/{name}"),
            size: 1,
            digest: None,
        };
        let assets = vec![
            asset("DynIs_2.2.0_amd64.deb"),
            asset("DynIs_2.2.0_amd64.AppImage"),
            asset("DynIs_2.2.0_x64_en-US.msi"),
            asset("DynIs_2.2.0_x64-setup.exe"),
            asset("DynIs_2.2.0_x64-setup.exe.sig"),
        ];
        assert_eq!(
            pick_asset(&assets).unwrap().name,
            "DynIs_2.2.0_x64-setup.exe"
        );
        assert!(pick_asset(&assets[..3]).is_none());
        let hex = "a".repeat(64);
        assert_eq!(digest_sha256(&format!("sha256:{hex}")), Some(hex.clone()));
        assert_eq!(digest_sha256("md5:abc"), None);
        assert_eq!(digest_sha256("sha256:xyz"), None);
        let json = r#"{"tag_name":"v2.1.0","name":"DynIs 2.1.0","body":"notes","html_url":"https://github.com/ShadowKnight711/DynIs/releases/tag/v2.1.0","draft":false,"prerelease":false,"assets":[{"name":"DynIs_2.1.0_x64-setup.exe","browser_download_url":"https://github.com/a/b","size":10,"digest":null}]}"#;
        let rel: GhRelease = serde_json::from_str(json).unwrap();
        assert_eq!(rel.assets.len(), 1);
        assert!(!is_newer(&rel.tag_name, "2.1.3"));
    }
}
