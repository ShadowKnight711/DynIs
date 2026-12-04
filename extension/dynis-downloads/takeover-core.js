// DynIs Downloads takeover: pure helpers shared by the background script,
// the options page and the unit tests (src/takeoverCore.test.ts). No browser
// APIs here. Loaded as a classic script (globalThis.DynIsTakeover) in the
// extension and with require() in tests.
//
// A browser download is handed to DynIs when takeover is on, its file type
// is on the list, it is at least the minimum size (an unknown size counts),
// its site isn't excluded, and Alt wasn't held when the link was clicked.
// The browser's download is cancelled only after DynIs says it has it.

(function (root) {
	"use strict";

	var DEFAULT_TYPES =
		"3gp 7z aac ace aif apk appimage arj asf avi bin bz2 deb dmg doc docx epub exe flac gz gzip img iso jar m4a m4v mkv mov mp3 mp4 mpe mpeg mpg msi msix msu ogg ogv opus pdf pps ppt pptx r0* r1* rar rm rmvb rpm sit sitx tar tgz tif tiff torrent vob wav webm wma wmv xls xlsx xz z zip zst";

	// Like IDM: every download of a listed type, however small.
	var DEFAULTS = { enabled: true, types: DEFAULT_TYPES, minSizeKB: 0, exclusions: "", v: 2 };

	/** Alt held on a link click within this long skips the takeover. */
	var ALT_WINDOW_MS = 5000;

	function normalize(s) {
		var o = s && typeof s === "object" ? s : {};
		var min = Number(o.minSizeKB);
		// Settings saved before v2 hold the old 1 MB default, which left small
		// PDFs and spreadsheets in the browser: that default becomes 0.
		if (o.v !== 2 && min === 1024) min = 0;
		return {
			enabled: o.enabled !== false,
			types: typeof o.types === "string" && o.types.trim() ? o.types : DEFAULT_TYPES,
			minSizeKB: isFinite(min) && min >= 0 ? Math.min(min, 10 * 1024 * 1024) : DEFAULTS.minSizeKB,
			exclusions: typeof o.exclusions === "string" ? o.exclusions : "",
			v: 2
		};
	}

	function baseName(path) {
		return String(path || "").split(/[\\/]/).pop() || "";
	}

	function isHttp(url) {
		return /^https?:\/\/[^\s/?#]+/i.test(String(url || ""));
	}

	function isMagnet(url) {
		return /^magnet:\?[^\s]*xt=urn:bt[im]h:/i.test(String(url || "")) && String(url).length <= 8192;
	}

	function hostOf(url) {
		var m = /^[a-z][a-z0-9+.-]*:\/\/(?:[^@\/?#]*@)?(\[[^\]]*\]|[^:\/?#]*)/i.exec(String(url || ""));
		return m ? m[1].toLowerCase() : "";
	}

	/** The last path segment of a URL, decoded. */
	function urlFileName(url) {
		var m = /^[a-z][a-z0-9+.-]*:\/\/[^\/?#]*(\/[^?#]*)?/i.exec(String(url || ""));
		var path = m && m[1] ? m[1] : "";
		var last = path.split("/").pop() || "";
		try {
			return decodeURIComponent(last);
		} catch (e) {
			return last;
		}
	}

	function extOf(name) {
		var m = /\.([a-z0-9]{1,10})$/i.exec(String(name || ""));
		return m ? m[1].toLowerCase() : "";
	}

	function matchesTypes(ext, types) {
		if (!ext) return false;
		ext = ext.toLowerCase();
		return String(types || "")
			.split(/[\s,;]+/)
			.map(function (t) {
				return t.trim().replace(/^\./, "").toLowerCase();
			})
			.filter(Boolean)
			.some(function (t) {
				return t.charAt(t.length - 1) === "*" ? ext.indexOf(t.slice(0, -1)) === 0 : ext === t;
			});
	}

	/** One site per line (or comma): "example.com" also covers its subdomains. */
	function isExcluded(host, exclusions) {
		if (!host) return false;
		return String(exclusions || "")
			.split(/[\n,;\s]+/)
			.map(function (e) {
				return e
					.trim()
					.toLowerCase()
					.replace(/^[a-z]+:\/\//, "")
					.replace(/^\*\./, "")
					.replace(/[\/:].*$/, "");
			})
			.filter(Boolean)
			.some(function (e) {
				return host === e || host.slice(-(e.length + 1)) === "." + e;
			});
	}

	var DOWNLOAD_MIMES = /^(application\/(octet-stream|zip|x-zip-compressed|x-7z-compressed|vnd\.rar|x-rar-compressed|x-msdownload|x-msi|x-iso9660-image|gzip|x-tar|vnd\.debian\.binary-package|pdf)|video\/|audio\/)/i;

	/** The size the browser knows, or null. */
	function sizeOf(item) {
		var n = item && (item.fileSize > 0 ? item.fileSize : item.totalBytes > 0 ? item.totalBytes : 0);
		return n > 0 ? n : null;
	}

	/**
	 * Whether DynIs should take this browser download over.
	 * `item`: a downloads.DownloadItem. `opts.altAt`: when Alt was last held
	 * on a link click (ms), `opts.now`.
	 */
	function decide(item, settings, opts) {
		var s = normalize(settings);
		opts = opts || {};
		var no = function (reason) {
			return { take: false, reason: reason };
		};
		if (!item) return no("none");
		if (!s.enabled) return no("off");
		if (!isHttp(item.url)) return no("not-http");
		if (item.incognito) return no("private");
		if (item.byExtensionId) return no("extension");
		if (item.state && item.state !== "in_progress") return no("not-running");
		var now = opts.now || 0;
		if (opts.altAt && now - opts.altAt >= 0 && now - opts.altAt <= ALT_WINDOW_MS) return no("alt");
		var host = hostOf(item.finalUrl || item.url);
		if (isExcluded(host, s.exclusions) || isExcluded(hostOf(item.url), s.exclusions) || isExcluded(hostOf(item.referrer), s.exclusions)) {
			return no("excluded");
		}
		var name = baseName(item.filename) || urlFileName(item.finalUrl || item.url);
		var ext = extOf(name) || extOf(urlFileName(item.finalUrl || item.url));
		var typeOk = ext ? matchesTypes(ext, s.types) : DOWNLOAD_MIMES.test(String(item.mime || ""));
		if (!typeOk) return no("type");
		var size = sizeOf(item);
		// .torrent files are tiny; the minimum size doesn't apply to them.
		if (size !== null && size < s.minSizeKB * 1024 && ext !== "torrent") return no("small");
		return { take: true, reason: "ok" };
	}

	var MEDIA_EXT = /\.(mp4|m4v|webm|mov|mkv|m4a|mp3|ogg|oga|opus|flac|wav)$/i;
	// Players fetch these in pieces; yt-dlp reads the page instead.
	var SKIP_HOSTS = /(^|\.)(googlevideo\.com|youtube\.com|ytimg\.com|spotify\.com|scdn\.co|netflix\.com|nflxvideo\.net)$/i;

	/**
	 * A response the video grabber should remember: a whole media file (1 MB
	 * or more when the size is known), an HLS playlist or a DASH manifest.
	 */
	function classifyMedia(url, contentType, size) {
		if (!isHttp(url) || String(url).length > 4096) return null;
		if (SKIP_HOSTS.test(hostOf(url))) return null;
		var type = String(contentType || "").toLowerCase().split(";")[0].trim();
		var name = urlFileName(url).toLowerCase();
		var n = size > 0 ? size : null;
		if (/\.m3u8$/.test(name) || type === "application/vnd.apple.mpegurl" || type === "application/x-mpegurl") return { url: url, kind: "hls", size: null, mime: type || null };
		if (/\.mpd$/.test(name) || type === "application/dash+xml") return { url: url, kind: "dash", size: null, mime: type || null };
		var media = MEDIA_EXT.test(name) || /^(video|audio)\//.test(type);
		// Segments of a stream (.ts, .m4s, byte ranges) aren't files of their own.
		if (!media || /\.(ts|m4s|aac)$/.test(name) || /^(video\/mp2t|audio\/aac)$/.test(type)) return null;
		if (n !== null && n < 1024 * 1024) return null;
		return { url: url, kind: "file", size: n, mime: type || null };
	}

	/** The message that opens DynIs's quality list for a page. */
	function videoMessage(reqId, pageUrl, title, cookies, streams) {
		return {
			type: "takeover",
			kind: "video",
			reqId: reqId,
			url: pageUrl,
			filename: String(title || "").slice(0, 200) || null,
			cookies: cookies || null,
			streams: (streams || []).slice(-10),
			force: true
		};
	}

	/** `name=value; name2=value2` from cookies.getAll(). */
	function cookieHeader(cookies) {
		if (!cookies || !cookies.length) return null;
		var parts = [];
		for (var i = 0; i < cookies.length; i++) {
			var c = cookies[i];
			if (c && c.name !== undefined && /^[^\r\n;]*$/.test(String(c.value)) && /^[^\r\n;=\s]+$/.test(String(c.name))) {
				parts.push(c.name + "=" + c.value);
			}
		}
		return parts.length ? parts.join("; ") : null;
	}

	/** The message the native host gets. */
	function takeoverMessage(reqId, item, cookies, userAgent, force) {
		var size = sizeOf(item);
		return {
			type: "takeover",
			reqId: reqId,
			url: item.url,
			finalUrl: item.finalUrl && isHttp(item.finalUrl) ? item.finalUrl : null,
			filename: baseName(item.filename) || null,
			mime: item.mime || null,
			size: size,
			referrer: item.referrer && isHttp(item.referrer) ? item.referrer : null,
			cookies: cookies || null,
			userAgent: userAgent || null,
			force: !!force
		};
	}

	var api = {
		DEFAULT_TYPES: DEFAULT_TYPES,
		DEFAULTS: DEFAULTS,
		ALT_WINDOW_MS: ALT_WINDOW_MS,
		normalize: normalize,
		baseName: baseName,
		isHttp: isHttp,
		isMagnet: isMagnet,
		hostOf: hostOf,
		urlFileName: urlFileName,
		extOf: extOf,
		matchesTypes: matchesTypes,
		isExcluded: isExcluded,
		sizeOf: sizeOf,
		decide: decide,
		cookieHeader: cookieHeader,
		classifyMedia: classifyMedia,
		videoMessage: videoMessage,
		takeoverMessage: takeoverMessage
	};
	root.DynIsTakeover = api;
	if (typeof module !== "undefined" && module.exports) module.exports = api;
})(typeof globalThis !== "undefined" ? globalThis : this);
