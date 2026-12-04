import { describe, expect, test } from "bun:test";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

// The extension's takeover rules (a classic script that also exports for tests).
const require = createRequire(import.meta.url);
const T = require("../extension/dynis-downloads/takeover-core.js");

const item = (over: Record<string, unknown> = {}) => ({
	id: 1,
	url: "https://cdn.example.com/files/ubuntu.iso",
	finalUrl: "https://cdn.example.com/files/ubuntu.iso",
	filename: "C:/Users/k/Downloads/ubuntu.iso",
	mime: "application/x-iso9660-image",
	fileSize: 5 * 1024 * 1024 * 1024,
	referrer: "https://example.com/download",
	state: "in_progress",
	...over
});

describe("which downloads DynIs takes over", () => {
	test("big files of a listed type are taken", () => {
		expect(T.decide(item(), null, {}).take).toBe(true);
	});

	test("small files, other types and an unknown size", () => {
		// By default every size is taken, like IDM (a 12 KB spreadsheet too).
		expect(T.decide(item({ fileSize: 12 * 1024 }), null, {}).take).toBe(true);
		// A minimum the user set still applies.
		expect(T.decide(item({ fileSize: 200 * 1024 }), { minSizeKB: 1024, v: 2 }, {}).reason).toBe("small");
		// The old 1 MB default saved before v2 no longer leaves small files behind.
		expect(T.decide(item({ fileSize: 200 * 1024 }), { minSizeKB: 1024 }, {}).take).toBe(true);
		expect(T.decide(item({ filename: "page.html", url: "https://x/page.html", finalUrl: "" }), null, {}).reason).toBe("type");
		// Unknown size counts as big enough.
		expect(T.decide(item({ fileSize: -1, totalBytes: 0 }), null, {}).take).toBe(true);
		// No extension: the MIME type decides.
		expect(T.decide(item({ filename: "", url: "https://x/get?id=4", finalUrl: "", mime: "application/zip" }), null, {}).take).toBe(true);
		expect(T.decide(item({ filename: "", url: "https://x/get?id=4", finalUrl: "", mime: "text/html" }), null, {}).take).toBe(false);
	});

	test("off, excluded sites, Alt, private windows and non-web links stay in the browser", () => {
		expect(T.decide(item(), { enabled: false }, {}).reason).toBe("off");
		expect(T.decide(item(), { exclusions: "example.com" }, {}).reason).toBe("excluded");
		expect(T.decide(item(), { exclusions: "https://other.org/\nfoo.net" }, {}).take).toBe(true);
		expect(T.decide(item(), null, { altAt: 1000, now: 3000 }).reason).toBe("alt");
		expect(T.decide(item(), null, { altAt: 1000, now: 1000 + T.ALT_WINDOW_MS + 1 }).take).toBe(true);
		expect(T.decide(item({ incognito: true }), null, {}).reason).toBe("private");
		expect(T.decide(item({ url: "blob:https://x/1", finalUrl: "" }), null, {}).reason).toBe("not-http");
		expect(T.decide(item({ byExtensionId: "abc" }), null, {}).reason).toBe("extension");
	});

	test("type lists and site matching", () => {
		expect(T.matchesTypes("r07", "zip r0*")).toBe(true);
		expect(T.matchesTypes("MP4", ".mp4, mkv")).toBe(true);
		expect(T.matchesTypes("", "zip")).toBe(false);
		expect(T.isExcluded("dl.example.com", "*.example.com")).toBe(true);
		expect(T.isExcluded("notexample.com", "example.com")).toBe(false);
		expect(T.hostOf("https://user@Files.Example.com:8080/x")).toBe("files.example.com");
		expect(T.urlFileName("https://x/a%20b.zip?x=1")).toBe("a b.zip");
		expect(T.normalize({ minSizeKB: -5, types: " " })).toEqual(T.DEFAULTS);
	});
});

describe("what DynIs is sent", () => {
	test("cookies become one header, unsafe values are dropped", () => {
		expect(T.cookieHeader([{ name: "a", value: "1" }, { name: "b", value: "x y" }])).toBe("a=1; b=x y");
		expect(T.cookieHeader([{ name: "bad", value: "1\r\nX: y" }])).toBe(null);
		expect(T.cookieHeader([])).toBe(null);
	});

	test("the takeover message", () => {
		const m = T.takeoverMessage("r1", item({ referrer: "javascript:1" }), "s=1", "UA", false);
		expect(m).toEqual({
			type: "takeover",
			reqId: "r1",
			url: "https://cdn.example.com/files/ubuntu.iso",
			finalUrl: "https://cdn.example.com/files/ubuntu.iso",
			filename: "ubuntu.iso",
			mime: "application/x-iso9660-image",
			size: 5 * 1024 * 1024 * 1024,
			referrer: null,
			cookies: "s=1",
			userAgent: "UA",
			force: false
		});
	});

	test("the background cancels only after DynIs answers yes", () => {
		const bg = readFileSync(new URL("../extension/dynis-downloads/background.js", import.meta.url), "utf8");
		const consider = bg.slice(bg.indexOf("async function consider"));
		expect(consider.indexOf("if (!r.ok) return false;")).toBeGreaterThan(-1);
		expect(consider.indexOf("if (!r.ok) return false;")).toBeLessThan(consider.indexOf("downloads.cancel"));
	});

	test("both builds are 1.2.1 with cookies and the menu, and match", () => {
		for (const dir of ["dynis-downloads", "dynis-downloads-firefox"]) {
			const m = JSON.parse(readFileSync(new URL(`../extension/${dir}/manifest.json`, import.meta.url), "utf8"));
			expect(m.version).toBe("1.2.1");
			expect(m.permissions).toContain("cookies");
			expect(m.permissions).toContain("contextMenus");
		}
		for (const f of ["background.js", "takeover-core.js", "link-watch.js", "options.js", "options.html"]) {
			const a = readFileSync(new URL(`../extension/dynis-downloads/${f}`, import.meta.url), "utf8");
			const b = readFileSync(new URL(`../extension/dynis-downloads-firefox/${f}`, import.meta.url), "utf8");
			expect(b).toBe(a);
		}
	});

	test("torrent files are taken over however small they are", () => {
		const t = item({ url: "https://tracker.example.org/get/123.torrent", finalUrl: "https://tracker.example.org/get/123.torrent", filename: "C:/Users/a/Downloads/ubuntu.torrent", fileSize: 30_000, totalBytes: 30_000 });
		expect(T.decide(t, null, {}).take).toBe(true);
		const small = item({ url: "https://example.org/a.zip", finalUrl: "https://example.org/a.zip", filename: "a.zip", fileSize: 30_000, totalBytes: 30_000 });
		expect(T.decide(small, { minSizeKB: 1024, v: 2 }, {}).reason).toBe("small");
	});

	test("magnet links are recognised", () => {
		expect(T.isMagnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=x")).toBe(true);
		expect(T.isMagnet("magnet:?xt=urn:btmh:1220abcd")).toBe(true);
		expect(T.isMagnet("magnet:?dn=only-a-name")).toBe(false);
		expect(T.isMagnet("https://example.com/?xt=urn:btih:00")).toBe(false);
		expect(T.isMagnet(null)).toBe(false);
	});
});

describe("video grabber", () => {
	test("media files and streams the page loads", () => {
		expect(T.classifyMedia("https://cdn.example.com/v/clip.mp4?sig=1", "video/mp4", 50_000_000)).toEqual({ url: "https://cdn.example.com/v/clip.mp4?sig=1", kind: "file", size: 50_000_000, mime: "video/mp4" });
		expect(T.classifyMedia("https://cdn.example.com/hls/master.m3u8", null, null)?.kind).toBe("hls");
		expect(T.classifyMedia("https://cdn.example.com/x", "application/vnd.apple.mpegurl", null)?.kind).toBe("hls");
		expect(T.classifyMedia("https://cdn.example.com/a/manifest.mpd", "", null)?.kind).toBe("dash");
		expect(T.classifyMedia("https://cdn.example.com/stream", "audio/mpeg", null)?.kind).toBe("file");
		// Pieces of streams, tiny files, players yt-dlp handles itself.
		expect(T.classifyMedia("https://cdn.example.com/seg-12.ts", "video/mp2t", 900_000)).toBeNull();
		expect(T.classifyMedia("https://cdn.example.com/chunk.m4s", "video/mp4", null)).toBeNull();
		expect(T.classifyMedia("https://cdn.example.com/beep.mp3", "audio/mpeg", 20_000)).toBeNull();
		expect(T.classifyMedia("https://rr1---sn-x.googlevideo.com/videoplayback?itag=22", "video/mp4", 9_000_000)).toBeNull();
		expect(T.classifyMedia("https://example.com/page.html", "text/html", null)).toBeNull();
		expect(T.classifyMedia("blob:https://example.com/1", "video/mp4", null)).toBeNull();
	});

	test("the grab message", () => {
		const m = T.videoMessage("r1", "https://www.youtube.com/watch?v=x", "A Talk", "SID=1", [{ url: "https://e.com/a.mp4", kind: "file", size: null, mime: null }]);
		expect(m).toEqual({
			type: "takeover",
			kind: "video",
			reqId: "r1",
			url: "https://www.youtube.com/watch?v=x",
			filename: "A Talk",
			cookies: "SID=1",
			streams: [{ url: "https://e.com/a.mp4", kind: "file", size: null, mime: null }],
			force: true
		});
	});

	test("the manifest has the button and can see media requests", () => {
		const m = JSON.parse(readFileSync(new URL("../extension/dynis-downloads/manifest.json", import.meta.url), "utf8"));
		expect(m.permissions).toContain("webRequest");
		expect(m.action.default_title).toBe("Download Video with DynIs");
		expect(Object.keys(m.icons)).toEqual(["16", "32", "48", "128"]);
		const ff = JSON.parse(readFileSync(new URL("../extension/dynis-downloads-firefox/manifest.json", import.meta.url), "utf8"));
		expect(ff.action).toEqual(m.action);
	});
});
