//! Pure helpers for DynIs Downloads: file names (Content-Disposition, the
//! URL, the MIME type), safe names on every OS, unique names, and the
//! category folder a file type goes in. No IO here, so it is unit tested.

/// The file types the clipboard catch (and, by default, the extension's
/// takeover) treat as downloads. `r0*`-style patterns match a prefix.
pub const DEFAULT_TYPES: &str = "3gp 7z aac ace aif apk appimage arj asf avi bin bz2 deb dmg doc docx epub exe flac gz gzip img iso jar m4a m4v mkv mov mp3 mp4 mpe mpeg mpg msi msix msu ogg ogv opus pdf pps ppt pptx r0* r1* rar rm rmvb rpm sit sitx tar tgz tif tiff torrent vob wav webm wma wmv xls xlsx xz z zip zst";

/// Decodes %XX escapes (UTF-8, invalid bytes become U+FFFD). `+` is kept.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `s` is an absolute http(s) URL with a host.
pub fn is_http_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    match rest {
        Some(r) => {
            let host = r.split(['/', '?', '#']).next().unwrap_or("");
            !host.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        }
        None => false,
    }
}

/// The last path segment of a URL, decoded ("ubuntu.iso" from
/// "https://x/y/ubuntu.iso?dl=1"). None for a bare host or a trailing slash.
pub fn url_file_name(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let path_start = rest.find('/')?;
    let path = &rest[path_start..];
    let path = path.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(last);
    let trimmed = decoded.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Splits one `;`-separated header into (name, value) pairs, honouring quotes.
fn header_params(header: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in header.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
            cur.push(c);
        } else if c == ';' && !quoted {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
        .into_iter()
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(v);
            Some((k.trim().to_ascii_lowercase(), v.to_string()))
        })
        .collect()
}

/// The file name a Content-Disposition header gives: `filename*` (RFC 5987,
/// `UTF-8''na%C3%AFve.txt`) wins over `filename`.
pub fn content_disposition_name(header: &str) -> Option<String> {
    let params = header_params(header);
    if let Some((_, v)) = params.iter().find(|(k, _)| k == "filename*") {
        let encoded = v.splitn(3, '\'').nth(2).unwrap_or(v);
        let name = percent_decode(encoded);
        if !name.trim().is_empty() {
            return Some(name.trim().to_string());
        }
    }
    let (_, v) = params.iter().find(|(k, _)| k == "filename")?;
    // Some servers percent-encode the plain filename too.
    let name = if v.contains('%') {
        percent_decode(v)
    } else {
        v.clone()
    };
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The extension (lower case, no dot), if the name has a plausible one.
pub fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 10
        && ext.chars().all(|c| c.is_ascii_alphanumeric()))
    .then(|| ext.to_ascii_lowercase())
}

/// An extension for a MIME type, for names that come without one.
pub fn ext_for_mime(mime: &str) -> Option<&'static str> {
    let m = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    Some(match m.as_str() {
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/vnd.rar" | "application/x-rar-compressed" => "rar",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-tar" => "tar",
        "application/pdf" => "pdf",
        "application/x-msdownload"
        | "application/x-msdos-program"
        | "application/vnd.microsoft.portable-executable" => "exe",
        "application/x-msi" | "application/x-ms-installer" => "msi",
        "application/x-iso9660-image" => "iso",
        "application/vnd.debian.binary-package" => "deb",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/quicktime" => "mov",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/wav" | "audio/x-wav" => "wav",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "text/plain" => "txt",
        _ => return None,
    })
}

const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A name that is safe on Windows, macOS and Linux: no folders, no characters
/// Windows rejects, no reserved device names, no trailing dots or spaces, at
/// most 180 characters (extension kept). Never empty.
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut s = cleaned
        .trim()
        .trim_end_matches(['.', ' '])
        .trim_start_matches(['.', ' '])
        .to_string();
    if s.is_empty() {
        s = "download".into();
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if RESERVED.contains(&stem.as_str()) {
        s = format!("_{s}");
    }
    if s.chars().count() > 180 {
        let ext = extension(&s).map(|e| format!(".{e}")).unwrap_or_default();
        let keep = 180 - ext.chars().count();
        let stem_part: String = s.chars().take(keep).collect();
        s = format!("{}{ext}", stem_part.trim_end_matches(['.', ' ']));
    }
    s
}

/// Picks the file name: the browser's name (it already applied the server's
/// headers), else Content-Disposition, else the URL, else "download"; adds an
/// extension from the MIME type when there is none.
pub fn choose_name(
    browser: Option<&str>,
    disposition: Option<&str>,
    url: &str,
    mime: Option<&str>,
) -> String {
    let from_browser = browser
        .map(|b| b.rsplit(['/', '\\']).next().unwrap_or(b).trim().to_string())
        .filter(|b| !b.is_empty());
    let raw = from_browser
        .or_else(|| disposition.and_then(content_disposition_name))
        .or_else(|| url_file_name(url))
        .unwrap_or_else(|| "download".into());
    let mut name = sanitize_file_name(&raw);
    if extension(&name).is_none() {
        if let Some(ext) = mime.and_then(ext_for_mime) {
            name = format!("{name}.{ext}");
        }
    }
    name
}

/// `name`, or "name (1).ext", "name (2).ext"… the first one `taken` refuses.
pub fn unique_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match extension(name) {
        Some(e) => (
            &name[..name.len() - e.len() - 1],
            format!(".{}", &name[name.len() - e.len()..]),
        ),
        None => (name, String::new()),
    };
    // "archive.tar.gz" keeps ".tar.gz" together.
    let (stem, ext) = match stem.strip_suffix(".tar") {
        Some(s) if !s.is_empty() => (s, format!(".tar{ext}")),
        _ => (stem, ext),
    };
    for i in 1..10_000 {
        let candidate = format!("{stem} ({i}){ext}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{stem} ({}){ext}", crate::activities::now_ms())
}

/// The Downloads subfolder a file type goes in (IDM's categories).
pub fn category(name: &str) -> Option<&'static str> {
    let ext = extension(name)?;
    let e = ext.as_str();
    const VIDEOS: [&str; 16] = [
        "3gp", "asf", "avi", "flv", "m4v", "mkv", "mov", "mp4", "mpe", "mpeg", "mpg", "ogv", "rm",
        "rmvb", "webm", "wmv",
    ];
    const MUSIC: [&str; 11] = [
        "aac", "aif", "aiff", "flac", "m4a", "mp3", "ogg", "opus", "ra", "wav", "wma",
    ];
    const COMPRESSED: [&str; 16] = [
        "7z", "ace", "arj", "bz2", "cab", "gz", "gzip", "lzh", "rar", "sit", "sitx", "tar", "tgz",
        "xz", "zip", "zst",
    ];
    const PROGRAMS: [&str; 12] = [
        "apk", "appimage", "bat", "deb", "dmg", "exe", "img", "iso", "msi", "msix", "msu", "rpm",
    ];
    const DOCUMENTS: [&str; 14] = [
        "csv", "doc", "docx", "epub", "md", "odp", "ods", "odt", "pdf", "pps", "ppt", "pptx",
        "xls", "xlsx",
    ];
    if VIDEOS.contains(&e) {
        Some("Videos")
    } else if MUSIC.contains(&e) {
        Some("Music")
    } else if COMPRESSED.contains(&e)
        || (e.len() == 3
            && (e.starts_with("r0") || e.starts_with("r1"))
            && e[1..].chars().all(|c| c.is_ascii_digit()))
    {
        Some("Compressed")
    } else if PROGRAMS.contains(&e) {
        Some("Programs")
    } else if DOCUMENTS.contains(&e) {
        Some("Documents")
    } else {
        None
    }
}

/// Whether the extension is in a space/comma separated list such as
/// "zip rar r0* mp4" (`*` at the end matches a prefix).
pub fn matches_types(ext: &str, types: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    types
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(|t| t.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .any(|t| match t.strip_suffix('*') {
            Some(prefix) => ext.starts_with(prefix),
            None => ext == t,
        })
}

/// The http(s) links in copied text that point at a file of one of `types`,
/// one per line or separated by spaces (at most 20).
pub fn downloadable_links(text: &str, types: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let w =
            word.trim_matches(|c: char| c == '<' || c == '>' || c == '"' || c == '\'' || c == ',');
        if !is_http_url(w) {
            continue;
        }
        let ok = url_file_name(w)
            .and_then(|n| extension(&n))
            .is_some_and(|e| matches_types(&e, types));
        if ok && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
        if out.len() >= 20 {
            break;
        }
    }
    out
}

/// A link to a video page yt-dlp reads (a YouTube watch page, a Vimeo
/// video, a reel…): copying one offers "Download video". Only the paths
/// that are one video, so copying a channel or a home page offers nothing.
pub fn is_video_link(url: &str) -> bool {
    if !is_http_url(url) {
        return false;
    }
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
    let (host, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = host.rsplit('@').next().unwrap_or(host).split(':').next().unwrap_or("").to_ascii_lowercase();
    let is =|d: &str| host == d || host.ends_with(&format!(".{d}"));
    let p = path.to_ascii_lowercase();
    let seg = |s: &str| p.starts_with(s) && p.len() > s.len();
    if is("youtube.com") {
        return (p.starts_with("/watch") && p.contains("v=")) || seg("/shorts/") || seg("/live/");
    }
    if is("youtu.be") || is("streamable.com") {
        return p.len() > 1;
    }
    if is("vimeo.com") {
        return p[1.min(p.len())..].split('/').next().is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
    }
    if is("dailymotion.com") || is("bilibili.com") {
        return seg("/video/");
    }
    if is("tiktok.com") || is("facebook.com") || is("twitch.tv") {
        return p.contains("/video/") || p.contains("/videos/") || p.contains("/reel/") || p.starts_with("/watch") || p.contains("/clip/");
    }
    if is("instagram.com") {
        return seg("/reel/") || seg("/reels/") || seg("/p/") || seg("/tv/");
    }
    if is("x.com") || is("twitter.com") {
        return p.contains("/status/");
    }
    if is("bandcamp.com") {
        return seg("/track/");
    }
    false
}

/// The http(s) links in pasted text (any type), at most 200.
pub fn links_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let w =
            word.trim_matches(|c: char| c == '<' || c == '>' || c == '"' || c == '\'' || c == ',');
        if is_http_url(w) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_links_are_single_videos_only() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://m.youtube.com/watch?app=desktop&v=abc",
            "https://youtube.com/shorts/abc",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://vimeo.com/123456",
            "https://www.instagram.com/reel/Cx1/",
            "https://x.com/someone/status/1",
            "https://www.tiktok.com/@a/video/1",
        ] {
            assert!(is_video_link(url), "{url}");
        }
        for url in [
            "https://www.youtube.com/",
            "https://www.youtube.com/@channel",
            "https://vimeo.com/channels/staff",
            "https://x.com/someone",
            "https://example.com/watch?v=1",
            "ftp://youtube.com/watch?v=1",
        ] {
            assert!(!is_video_link(url), "{url}");
        }
    }

    #[test]
    fn content_disposition_names() {
        assert_eq!(
            content_disposition_name(r#"attachment; filename="report 2024.pdf""#).as_deref(),
            Some("report 2024.pdf")
        );
        assert_eq!(
            content_disposition_name("attachment; filename=setup.exe").as_deref(),
            Some("setup.exe")
        );
        assert_eq!(
            content_disposition_name(
                r#"attachment; filename="fallback.txt"; filename*=UTF-8''na%C3%AFve%20file.txt"#
            )
            .as_deref(),
            Some("naïve file.txt")
        );
        assert_eq!(
            content_disposition_name(r#"attachment; filename="a;b.zip""#).as_deref(),
            Some("a;b.zip")
        );
        assert_eq!(content_disposition_name("inline").as_deref(), None);
        assert_eq!(
            content_disposition_name(r#"attachment; filename="My%20Song.mp3""#).as_deref(),
            Some("My Song.mp3")
        );
    }

    #[test]
    fn url_names_and_hosts() {
        assert_eq!(
            url_file_name("https://cdn.example.com/files/ubuntu-24.04.iso?x=1#y").as_deref(),
            Some("ubuntu-24.04.iso")
        );
        assert_eq!(
            url_file_name("https://example.com/a%20b.zip").as_deref(),
            Some("a b.zip")
        );
        assert_eq!(url_file_name("https://example.com/"), None);
        assert_eq!(url_file_name("https://example.com"), None);
        assert!(is_http_url("https://a.b/c"));
        assert!(is_http_url("HTTP://a.b"));
        assert!(!is_http_url("ftp://a.b/c"));
        assert!(!is_http_url("https:///c"));
        assert!(!is_http_url("https://a.b/c d"));
    }

    #[test]
    fn names_are_safe_everywhere() {
        assert_eq!(sanitize_file_name("..\\..\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name("a:b*c?.txt"), "a_b_c_.txt");
        assert_eq!(sanitize_file_name("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_file_name("name. . "), "name");
        assert_eq!(sanitize_file_name("   "), "download");
        let long = format!("{}.mkv", "x".repeat(400));
        let s = sanitize_file_name(&long);
        assert_eq!(s.chars().count(), 180);
        assert!(s.ends_with(".mkv"));
    }

    #[test]
    fn chooses_the_best_name() {
        assert_eq!(
            choose_name(
                Some("C:\\Users\\k\\Downloads\\film.mp4"),
                None,
                "https://x/y",
                None
            ),
            "film.mp4"
        );
        assert_eq!(
            choose_name(
                None,
                Some("attachment; filename=\"r.pdf\""),
                "https://x/get?id=4",
                None
            ),
            "r.pdf"
        );
        assert_eq!(
            choose_name(None, None, "https://x/files/tool.exe", None),
            "tool.exe"
        );
        assert_eq!(
            choose_name(None, None, "https://x/get", Some("application/zip")),
            "get.zip"
        );
        assert_eq!(choose_name(None, None, "https://x/", None), "download");
    }

    #[test]
    fn unique_names_never_overwrite() {
        let existing = ["a.zip", "a (1).zip", "b.tar.gz", "noext"];
        let taken = |n: &str| existing.contains(&n);
        assert_eq!(unique_name("new.zip", taken), "new.zip");
        assert_eq!(unique_name("a.zip", taken), "a (2).zip");
        assert_eq!(unique_name("b.tar.gz", taken), "b (1).tar.gz");
        assert_eq!(unique_name("noext", taken), "noext (1)");
    }

    #[test]
    fn categories_like_idm() {
        assert_eq!(category("movie.MKV"), Some("Videos"));
        assert_eq!(category("song.mp3"), Some("Music"));
        assert_eq!(category("pack.7z"), Some("Compressed"));
        assert_eq!(category("part.r01"), Some("Compressed"));
        assert_eq!(category("setup.exe"), Some("Programs"));
        assert_eq!(category("paper.pdf"), Some("Documents"));
        assert_eq!(category("photo.jpg"), None);
        assert_eq!(category("README"), None);
    }

    #[test]
    fn file_type_lists_and_clipboard_links() {
        assert!(matches_types("zip", DEFAULT_TYPES));
        assert!(matches_types("r05", DEFAULT_TYPES));
        assert!(matches_types("MP4", "mp4, mkv"));
        assert!(!matches_types("html", DEFAULT_TYPES));
        assert!(!matches_types("jpg", DEFAULT_TYPES));
        let text = "grab https://x.com/a.zip and\nhttps://x.com/page.html \"https://y.org/b.mp4?token=1\" https://x.com/a.zip";
        assert_eq!(
            downloadable_links(text, DEFAULT_TYPES),
            vec!["https://x.com/a.zip", "https://y.org/b.mp4?token=1"]
        );
        assert_eq!(links_in("https://a.b/1 junk http://c.d/2").len(), 2);
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%e2%9c%93"), "✓");
    }
}
