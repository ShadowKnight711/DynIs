//! The network side of one download: a first request that also tells
//! whether the server serves byte ranges, then up to N connections, each
//! writing its segment straight into `<name>.dynis-part` at its offset. A
//! connection that finishes takes half of the busiest remaining segment
//! (dynamic segmentation). Network errors retry with back-off; the speed
//! limiters are token buckets shared by every connection.

use super::segments::{self, Segment, MIN_SEGMENT, UNKNOWN_END};
use super::{Job, Status};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, CONTENT_DISPOSITION, CONTENT_RANGE, CONTENT_TYPE, COOKIE,
    RANGE, REFERER, USER_AGENT,
};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const MAX_RETRIES: u32 = 8;

#[derive(Debug)]
pub enum DlError {
    /// Paused or cancelled.
    Stopped,
    /// Worth trying again (network, timeouts, 5xx, 429).
    Transient(String),
    /// Won't get better by retrying (404, 403, disk errors…).
    Fatal(String),
}

impl DlError {
    pub fn message(&self) -> String {
        match self {
            DlError::Stopped => "Stopped".into(),
            DlError::Transient(m) | DlError::Fatal(m) => m.clone(),
        }
    }
}

pub(crate) fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .unwrap_or_default()
    })
}

/// What a request needs: where, and who the browser was.
#[derive(Clone, Debug)]
pub struct Target {
    pub url: String,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
}

fn headers_for(t: &Target, range: Option<(u64, u64)>) -> HeaderMap {
    let mut h = HeaderMap::new();
    let ua = t
        .user_agent
        .clone()
        .unwrap_or_else(|| format!("DynIs/{}", env!("CARGO_PKG_VERSION")));
    if let Ok(v) = HeaderValue::from_str(&ua) {
        h.insert(USER_AGENT, v);
    }
    if let Some(v) = t
        .referrer
        .as_deref()
        .and_then(|r| HeaderValue::from_str(r).ok())
    {
        h.insert(REFERER, v);
    }
    if let Some(v) = t
        .cookies
        .as_deref()
        .filter(|c| !c.is_empty())
        .and_then(|c| HeaderValue::from_str(c).ok())
    {
        h.insert(COOKIE, v);
    }
    for (k, v) in &t.headers {
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            h.insert(k, v);
        }
    }
    if let Some((from, to)) = range {
        let value = if to == UNKNOWN_END {
            format!("bytes={from}-")
        } else {
            format!("bytes={from}-{}", to - 1)
        };
        if let Ok(v) = HeaderValue::from_str(&value) {
            h.insert(RANGE, v);
        }
    }
    h
}

fn classify_status(code: u16) -> DlError {
    let msg = match code {
        401 | 403 => {
            "The server refused (the link may have expired or needs a sign-in)".to_string()
        }
        404 | 410 => "The file isn't on the server any more".to_string(),
        416 => "The server rejected the byte range".to_string(),
        _ => format!("The server answered HTTP {code}"),
    };
    if code == 408 || code == 429 || code >= 500 {
        DlError::Transient(msg)
    } else {
        DlError::Fatal(msg)
    }
}

fn net_error(e: reqwest::Error) -> DlError {
    let what = if e.is_timeout() {
        "The connection timed out"
    } else if e.is_connect() {
        "Couldn't connect"
    } else {
        "The connection dropped"
    };
    DlError::Transient(what.to_string())
}

/// `bytes 0-99/1234` → 1234.
pub fn content_range_total(v: &str) -> Option<u64> {
    v.rsplit('/').next()?.trim().parse().ok()
}

/// What the first response says about the file.
pub struct Probe {
    pub response: reqwest::Response,
    pub size: Option<u64>,
    pub ranges: bool,
    pub final_url: String,
    pub disposition: Option<String>,
    pub mime: Option<String>,
}

async fn send(t: &Target, range: Option<(u64, u64)>) -> Result<reqwest::Response, DlError> {
    let resp = client()
        .get(&t.url)
        .headers(headers_for(t, range))
        .send()
        .await
        .map_err(net_error)?;
    let code = resp.status().as_u16();
    if !(200..300).contains(&code) {
        return Err(classify_status(code));
    }
    Ok(resp)
}

/// First request, `Range: bytes=0-`: a 206 means ranges work and gives the
/// size; a 200 means one connection only.
pub async fn probe(t: &Target, job: &Job) -> Result<Probe, DlError> {
    let mut attempt = 0;
    loop {
        if job.stop.load(Ordering::Relaxed) {
            return Err(DlError::Stopped);
        }
        match send(t, Some((0, UNKNOWN_END))).await {
            Ok(resp) => {
                let h = resp.headers();
                let header = |n| {
                    h.get(n)
                        .and_then(|v: &HeaderValue| v.to_str().ok())
                        .map(str::to_string)
                };
                let partial = resp.status().as_u16() == 206;
                let size = if partial {
                    header(CONTENT_RANGE)
                        .as_deref()
                        .and_then(content_range_total)
                } else {
                    resp.content_length()
                };
                // A 200 to a range request means the server ignores ranges,
                // whatever its Accept-Ranges says.
                let ranges = partial && size.is_some();
                return Ok(Probe {
                    final_url: resp.url().to_string(),
                    disposition: header(CONTENT_DISPOSITION),
                    mime: header(CONTENT_TYPE),
                    size,
                    ranges,
                    response: resp,
                });
            }
            Err(DlError::Transient(m)) => {
                attempt += 1;
                if attempt > MAX_RETRIES {
                    return Err(DlError::Transient(m));
                }
                wait_or_stop(job, segments::backoff_secs(attempt)).await?;
            }
            Err(e) => return Err(e),
        }
    }
}

async fn wait_or_stop(job: &Job, secs: u64) -> Result<(), DlError> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if job.stop.load(Ordering::Relaxed) {
            return Err(DlError::Stopped);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}

/// A speed limit shared by connections. `rate` is bytes/s, 0 = unlimited.
pub struct Limiter {
    state: Mutex<(f64, Instant)>,
    pub rate: std::sync::atomic::AtomicU64,
}

impl Limiter {
    pub fn new() -> Self {
        Limiter {
            state: Mutex::new((0.0, Instant::now())),
            rate: std::sync::atomic::AtomicU64::new(0),
        }
    }
    /// How long to wait after taking `n` bytes.
    pub fn take(&self, n: u64) -> Duration {
        let rate = self.rate.load(Ordering::Relaxed) as f64;
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let (tokens, wait) =
            segments::bucket_take(s.0, rate, now.duration_since(s.1).as_secs_f64(), n as f64);
        *s = (tokens, now);
        Duration::from_secs_f64(wait.min(5.0))
    }
}

pub fn global_limiter() -> &'static Limiter {
    static L: OnceLock<Limiter> = OnceLock::new();
    L.get_or_init(Limiter::new)
}

pub fn part_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.dynis-part"))
}

struct Ctx {
    target: Target,
    part: PathBuf,
    job: Arc<Job>,
    ranges: bool,
}

/// One connection: keeps its segment's bytes flowing into the part file
/// until the segment is complete, retrying on network errors.
async fn connection(
    ctx: Arc<Ctx>,
    idx: usize,
    mut first: Option<reqwest::Response>,
) -> Result<(), DlError> {
    let mut attempt = 0;
    let job = &ctx.job;
    loop {
        if job.stop.load(Ordering::Relaxed) {
            return Err(DlError::Stopped);
        }
        let (pos, end) = {
            let mut segs = job.segs.lock().unwrap_or_else(|e| e.into_inner());
            let s = &mut segs[idx];
            if s.is_complete() {
                return Ok(());
            }
            // Without ranges a broken connection means starting over.
            if !ctx.ranges && s.done > 0 && first.is_none() {
                job.received.fetch_sub(
                    s.done.min(job.received.load(Ordering::Relaxed)),
                    Ordering::Relaxed,
                );
                s.done = 0;
            }
            (s.pos(), s.end)
        };
        let resp = match first.take() {
            Some(r) => Ok(r),
            None => send(&ctx.target, ctx.ranges.then_some((pos, end))).await,
        };
        let result = match resp {
            Ok(r) if ctx.ranges && pos > 0 && r.status().as_u16() != 206 => Err(DlError::Fatal(
                "The server stopped serving parts of the file".into(),
            )),
            Ok(r) => pump(&ctx, idx, r).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(true) => return Ok(()),
            // Made progress then dropped: the retry count starts again.
            Ok(false) => attempt = 0,
            Err(DlError::Transient(m)) => {
                attempt += 1;
                if attempt > MAX_RETRIES {
                    return Err(DlError::Transient(m));
                }
                *job.last_error.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(format!("{m}, retrying"));
                wait_or_stop(job, segments::backoff_secs(attempt)).await?;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Copies a response body into the segment. Ok(true) when the segment is
/// done, Ok(false) when the body ended early after some progress.
async fn pump(ctx: &Ctx, idx: usize, mut resp: reqwest::Response) -> Result<bool, DlError> {
    let job = &ctx.job;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(&ctx.part)
        .map_err(|e| DlError::Fatal(format!("Couldn't open the file: {e}")))?;
    let mut progressed = false;
    loop {
        let chunk = match resp.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => {
                let mut segs = job.segs.lock().unwrap_or_else(|e| e.into_inner());
                let s = &mut segs[idx];
                if s.end == UNKNOWN_END {
                    // The server said nothing about the size: its end is the end.
                    s.end = s.pos();
                    return Ok(true);
                }
                if s.is_complete() {
                    return Ok(true);
                }
                return if progressed {
                    Ok(false)
                } else {
                    Err(DlError::Transient("The connection closed early".into()))
                };
            }
            Err(e) => {
                return if progressed {
                    Ok(false)
                } else {
                    Err(net_error(e))
                };
            }
        };
        if job.stop.load(Ordering::Relaxed) {
            return Err(DlError::Stopped);
        }
        let (written, complete) = {
            let mut segs = job.segs.lock().unwrap_or_else(|e| e.into_inner());
            let s = &mut segs[idx];
            let room = s.remaining();
            let n = (chunk.len() as u64).min(room) as usize;
            if n > 0 {
                file.seek(SeekFrom::Start(s.pos()))
                    .and_then(|_| file.write_all(&chunk[..n]))
                    .map_err(|e| DlError::Fatal(format!("Couldn't write the file: {e}")))?;
                s.done += n as u64;
            }
            (n as u64, s.is_complete())
        };
        if written > 0 {
            progressed = true;
            job.received.fetch_add(written, Ordering::Relaxed);
            let wait = global_limiter()
                .take(written)
                .max(job.limiter.take(written));
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        if complete {
            return Ok(true);
        }
    }
}

/// What `run` learned that the record should keep.
pub struct Outcome {
    pub final_url: String,
    pub size: Option<u64>,
    pub resumable: bool,
}

/// Runs a download to the end (or until stopped). `prepare` is called once
/// the first response is in: it picks the final file name (from the
/// response's headers) and returns the folder and name to write to, plus the
/// segments to keep from an earlier run (None = start over).
pub async fn run(
    target: Target,
    job: Arc<Job>,
    connections: usize,
    prepare: impl FnOnce(&Probe) -> Result<(PathBuf, String, Option<Vec<Segment>>), String>,
) -> Result<(Outcome, PathBuf), DlError> {
    let probe = probe(&target, &job).await?;
    let (dir, name, kept) = prepare(&probe).map_err(DlError::Fatal)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| DlError::Fatal(format!("Couldn't create the folder: {e}")))?;
    let part = part_path(&dir, &name);
    let fresh = kept.is_none();
    let segs = match kept {
        Some(k) => k,
        None => {
            // Start over: an empty part file of the right size.
            let f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part)
                .map_err(|e| DlError::Fatal(format!("Couldn't create the file: {e}")))?;
            if let Some(size) = probe.size {
                let _ = f.set_len(size);
            }
            segments::initial_segments(
                if probe.ranges { probe.size } else { None },
                if probe.ranges { connections } else { 1 },
                MIN_SEGMENT,
            )
            .into_iter()
            .map(|mut s| {
                // A server without ranges that still sent a size.
                if !probe.ranges && s.end == UNKNOWN_END {
                    if let Some(size) = probe.size {
                        s.end = size;
                    }
                }
                s
            })
            .collect()
        }
    };
    job.received
        .store(segments::received(&segs), Ordering::Relaxed);
    *job.segs.lock().unwrap_or_else(|e| e.into_inner()) = segs;
    let outcome = Outcome {
        final_url: probe.final_url.clone(),
        size: probe.size,
        resumable: probe.ranges,
    };
    // Later connections ask for the address the redirects ended at.
    let ctx = Arc::new(Ctx {
        target: Target {
            url: probe.final_url.clone(),
            ..target
        },
        part: part.clone(),
        job: job.clone(),
        ranges: probe.ranges,
    });
    let mut first = if fresh { Some(probe.response) } else { None };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(usize, Result<(), DlError>)>();
    let mut busy: Vec<bool> = Vec::new();
    let spawn = |idx: usize, resp: Option<reqwest::Response>, busy: &mut Vec<bool>| {
        if busy.len() <= idx {
            busy.resize(idx + 1, false);
        }
        busy[idx] = true;
        let ctx = ctx.clone();
        let tx = tx.clone();
        tauri::async_runtime::spawn(async move {
            let r = connection(ctx, idx, resp).await;
            let _ = tx.send((idx, r));
        });
    };
    let max = if probe.ranges { connections.max(1) } else { 1 };
    let mut failure: Option<DlError> = None;
    loop {
        // Fill free connections: idle segments first, then split busy ones.
        if failure.is_none() && !job.stop.load(Ordering::Relaxed) {
            loop {
                let active = busy.iter().filter(|b| **b).count();
                if active >= max {
                    break;
                }
                let next = {
                    let mut segs = job.segs.lock().unwrap_or_else(|e| e.into_inner());
                    busy.resize(segs.len(), false);
                    match segments::next_idle(&segs, &busy) {
                        Some(i) => Some(i),
                        None if probe.ranges && active > 0 => {
                            segments::split_largest(&mut segs, &busy, MIN_SEGMENT)
                        }
                        None => None,
                    }
                };
                match next {
                    // The first response serves the segment that starts at 0.
                    Some(i) => {
                        let resp = if first.is_some()
                            && job.segs.lock().map(|s| s[i].start == 0).unwrap_or(false)
                        {
                            first.take()
                        } else {
                            None
                        };
                        spawn(i, resp, &mut busy);
                    }
                    None => break,
                }
            }
        }
        job.connections.store(
            busy.iter().filter(|b| **b).count() as u32,
            Ordering::Relaxed,
        );
        busy.clone_into(&mut job.busy.lock().unwrap_or_else(|e| e.into_inner()));
        if !busy.iter().any(|b| *b) {
            break;
        }
        let Some((idx, result)) = rx.recv().await else {
            break;
        };
        busy[idx] = false;
        if let Err(e) = result {
            if failure.is_none() {
                // One connection gave up: stop the rest, keep what is written.
                if !matches!(e, DlError::Stopped) {
                    job.stop.store(true, Ordering::Relaxed);
                }
                failure = Some(e);
            }
        }
    }
    job.connections.store(0, Ordering::Relaxed);
    if job.stop.load(Ordering::Relaxed) && failure.is_none() {
        failure = Some(DlError::Stopped);
    }
    if let Some(e) = failure {
        return Err(e);
    }
    let segs = job.segs.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !segments::all_complete(&segs) {
        return Err(DlError::Transient(
            "The download ended before the whole file arrived".into(),
        ));
    }
    let total = segments::received(&segs);
    // Unknown or wrong size: the part file is exactly what arrived.
    if probe.size != Some(total) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&part) {
            let _ = f.set_len(total);
        }
    }
    Ok((
        Outcome {
            size: Some(total),
            ..outcome
        },
        part,
    ))
}

/// The status a stopped job ends in is set by whoever stopped it.
pub fn status_after(stopped_as: Option<Status>, err: &DlError) -> Status {
    match err {
        DlError::Stopped => stopped_as.unwrap_or(Status::Paused),
        _ => Status::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_size_from_content_range() {
        assert_eq!(content_range_total("bytes 0-99/1234"), Some(1234));
        assert_eq!(content_range_total("bytes 0-99/*"), None);
    }

    #[test]
    fn range_headers() {
        let t = Target {
            url: "https://a.b/c".into(),
            referrer: Some("https://a.b/".into()),
            cookies: Some("s=1".into()),
            user_agent: None,
            headers: vec![("X-Test".into(), "1".into())],
        };
        let h = headers_for(&t, Some((100, 200)));
        assert_eq!(h.get(RANGE).unwrap(), "bytes=100-199");
        assert_eq!(h.get(COOKIE).unwrap(), "s=1");
        assert_eq!(h.get(REFERER).unwrap(), "https://a.b/");
        assert_eq!(h.get("x-test").unwrap(), "1");
        assert!(h
            .get(USER_AGENT)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("DynIs/"));
        let open = headers_for(&t, Some((5, UNKNOWN_END)));
        assert_eq!(open.get(RANGE).unwrap(), "bytes=5-");
        assert!(matches!(classify_status(503), DlError::Transient(_)));
        assert!(matches!(classify_status(404), DlError::Fatal(_)));
        assert!(matches!(classify_status(429), DlError::Transient(_)));
    }

    /// A tiny HTTP/1.1 server: serves `body`, with or without byte ranges,
    /// `delay_ms` between 64 KB writes. Returns its address.
    fn serve(body: Arc<Vec<u8>>, ranges: bool, delay_ms: u64) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut range: Option<(u64, Option<u64>)> = None;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        let lower = line.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse().unwrap(), b.parse().ok()));
                        }
                    }
                    let total = body.len() as u64;
                    let mut out = stream;
                    let (from, to, head) = match range.filter(|_| ranges) {
                        Some((a, b)) => {
                            let to = b.map(|b| b + 1).unwrap_or(total).min(total);
                            (a, to, format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{}/{total}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"served.bin\"\r\nConnection: close\r\n\r\n", to - 1, to - a))
                        }
                        None => (0, total, format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n")),
                    };
                    if out.write_all(head.as_bytes()).is_err() {
                        return;
                    }
                    for chunk in body[from as usize..to as usize].chunks(64 * 1024) {
                        if out.write_all(chunk).is_err() {
                            return;
                        }
                        if delay_ms > 0 {
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                    }
                });
            }
        });
        format!("http://{addr}/files/test.bin")
    }

    fn body(len: usize) -> Arc<Vec<u8>> {
        Arc::new((0..len).map(|i| (i * 31 % 251) as u8).collect())
    }

    fn target(url: &str) -> Target {
        Target {
            url: url.into(),
            referrer: None,
            cookies: None,
            user_agent: None,
            headers: vec![],
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dynis-dl-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn downloads_with_several_connections_and_splits_segments() {
        let data = body(6 * 1024 * 1024 + 123);
        let url = serve(data.clone(), true, 1);
        let dir = temp_dir("multi");
        let job = Arc::new(super::super::Job::new());
        let d2 = dir.clone();
        let (out, part) =
            tauri::async_runtime::block_on(run(target(&url), job.clone(), 4, move |p| {
                assert!(p.ranges);
                assert_eq!(p.size, Some(6 * 1024 * 1024 + 123));
                assert_eq!(
                    p.disposition.as_deref(),
                    Some("attachment; filename=\"served.bin\"")
                );
                Ok((d2, "test.bin".into(), None))
            }))
            .unwrap();
        assert!(out.resumable);
        assert_eq!(std::fs::read(&part).unwrap(), *data);
        // Free connections took halves of busy segments.
        assert!(job.segs.lock().unwrap().len() >= 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn falls_back_to_one_connection_without_ranges() {
        let data = body(2 * 1024 * 1024 + 7);
        let url = serve(data.clone(), false, 0);
        let dir = temp_dir("single");
        let job = Arc::new(super::super::Job::new());
        let d2 = dir.clone();
        let (out, part) =
            tauri::async_runtime::block_on(run(target(&url), job.clone(), 8, move |p| {
                assert!(!p.ranges);
                Ok((d2, "one.bin".into(), None))
            }))
            .unwrap();
        assert!(!out.resumable);
        assert_eq!(job.segs.lock().unwrap().len(), 1);
        assert_eq!(std::fs::read(&part).unwrap(), *data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pauses_and_resumes_from_the_saved_segments() {
        let data = body(4 * 1024 * 1024);
        let url = serve(data.clone(), true, 60);
        let dir = temp_dir("resume");
        // First run: stopped after a while (a pause, or DynIs closing).
        let job = Arc::new(super::super::Job::new());
        let stopper = job.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            stopper.stop.store(true, Ordering::Relaxed);
        });
        let d2 = dir.clone();
        let first = tauri::async_runtime::block_on(run(target(&url), job.clone(), 4, move |_| {
            Ok((d2, "r.bin".into(), None))
        }));
        assert!(
            matches!(first, Err(DlError::Stopped)),
            "{:?}",
            first.as_ref().err()
        );
        let saved = job.segs.lock().unwrap().clone();
        let got = segments::received(&saved);
        assert!(got > 0 && got < data.len() as u64, "got {got}");
        // As saved to downloads.json and read back after a restart.
        let saved: Vec<Segment> =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        let part_len = std::fs::metadata(part_path(&dir, "r.bin"))
            .ok()
            .map(|m| m.len());
        let job2 = Arc::new(super::super::Job::new());
        let d3 = dir.clone();
        let (_, part) =
            tauri::async_runtime::block_on(run(target(&url), job2.clone(), 4, move |p| {
                let kept = segments::reconcile_on_resume(
                    &saved,
                    Some(4 * 1024 * 1024),
                    part_len,
                    p.size,
                    p.ranges,
                );
                assert!(kept.is_some());
                Ok((d3, "r.bin".into(), kept))
            }))
            .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), *data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_per_download_limit_caps_speed() {
        let data = body(1024 * 1024);
        let url = serve(data.clone(), true, 0);
        let dir = temp_dir("limit");
        let job = Arc::new(super::super::Job::new());
        job.limiter.rate.store(512 * 1024, Ordering::Relaxed);
        let d2 = dir.clone();
        let started = Instant::now();
        let (_, part) = tauri::async_runtime::block_on(run(target(&url), job, 4, move |_| {
            Ok((d2, "l.bin".into(), None))
        }))
        .unwrap();
        // 1 MB at 512 KB/s (a quarter second of burst allowed).
        assert!(
            started.elapsed() >= Duration::from_millis(1600),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(std::fs::read(&part).unwrap(), *data);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
