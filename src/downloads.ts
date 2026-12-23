// DynIs Downloads: the types the engine (src-tauri/src/dl) sends, and the
// pure helpers the island and Settings use to show them. Unit tested in
// downloads.test.ts.

export type DownloadStatus = "queued" | "downloading" | "paused" | "done" | "failed";

export interface DownloadItem {
	id: string;
	url: string;
	fileName: string;
	dir: string;
	path: string;
	size: number | null;
	received: number;
	status: DownloadStatus;
	error: string | null;
	resumable: boolean;
	speed: number;
	etaSecs: number | null;
	connections: number;
	addedMs: number;
	finishedMs: number | null;
	order: number;
	/** This download's cap in KB/s (applies while `limitOn`). */
	speedLimitKbps: number | null;
	limitOn: boolean;
	source: string;
	exists: boolean;
	/** The file's parts, IDM style (empty once done). */
	segments: DownloadSegment[];
	/** Present for torrents. */
	torrent?: TorrentInfo | null;
	/** Just captured: waiting for Download Now / Later / Cancel in the island. */
	confirm?: boolean;
	/** The sheet is asking the server for the size and name right now. */
	checking?: boolean;
	/** "Videos", "Music", "Compressed", "Programs", "Documents" (null: General). */
	category?: string | null;
	/** Grabbed with yt-dlp: the quality picked ("1080p", "MP3"). */
	video?: string | null;
	/** IDM's Description, typed in the New Download sheet. */
	description?: string;
	/** Waiting on the Duplicate Download sheet: the id it repeats ("" = only a file of that name). */
	duplicateOf?: string | null;
}

/** One row of the video quality sheet (src-tauri/src/dl/video.rs). */
export interface QualityOption {
	id: string;
	label: string;
	detail: string;
	kind: "video" | "audio" | "mp3" | "file";
	format: string;
	size: number | null;
	height: number | null;
	url: string | null;
}

export interface VideoInfo {
	title: string;
	duration: number | null;
	thumbnail: string | null;
	site: string;
	options: QualityOption[];
}

/** The quality sheet's state (`dl-video` event). */
export interface VideoGrab {
	id: string;
	url: string;
	title: string;
	state: "tools" | "installing" | "loading" | "ready" | "error" | "protected";
	progress: number | null;
	error: string | null;
	info: VideoInfo | null;
	preferred: string | null;
}

function hostOf(url: string): string {
	const m = /^[a-z][a-z0-9+.-]*:\/\/(?:[^@/?#]*@)?([^:/?#]*)/i.exec(url);
	return m ? m[1].toLowerCase() : "";
}

const hostIs = (host: string, domain: string) => host === domain || host.endsWith(`.${domain}`);

/** Pages a pasted link opens the quality sheet for (sites yt-dlp reads). */
export function isVideoPage(url: string): boolean {
	if (!/^https?:\/\//i.test(url)) return false;
	const host = hostOf(url);
	return [
		"youtube.com",
		"youtu.be",
		"vimeo.com",
		"dailymotion.com",
		"soundcloud.com",
		"twitch.tv",
		"x.com",
		"twitter.com",
		"tiktok.com",
		"instagram.com",
		"facebook.com",
		"reddit.com",
		"bilibili.com",
		"bandcamp.com",
		"streamable.com"
	].some((d) => hostIs(host, d));
}

/** DRM sites: no download glyph (the sheet says "Protected, can't download"). Same list as video.rs. */
export function isProtectedPage(url: string): boolean {
	const host = hostOf(url);
	const drm = [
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
		"crunchyroll.com"
	];
	return drm.some((d) => hostIs(host, d)) || (host.split(".").includes("amazon") && url.includes("/gp/video"));
}

export interface DownloadSegment {
	start: number;
	end: number;
	done: number;
	active: boolean;
}

export interface TorrentInfo {
	/** Hex info hash. */
	infoHash: string;
	seeds: number;
	peers: number;
	/** Seeders/leechers the trackers report (null when unknown). */
	seedsTotal: number | null;
	peersTotal: number | null;
	upSpeed: number;
	uploaded: number;
	ratio: number;
	seeding: boolean;
	files: TorrentFile[];
	/** A magnet's file list is being fetched from peers (New Download sheet). */
	fetching?: boolean;
	/** Why the file list couldn't be fetched. */
	fetchError?: string | null;
}

export interface TorrentFile {
	index: number;
	name: string;
	size: number;
	selected: boolean;
}

export interface DownloadOffer {
	id: string;
	urls: string[];
	name: string;
	at: number;
	/** What the copied link is: files, a magnet or a video page. */
	kind?: "file" | "magnet" | "video";
}

export interface DownloadsSnapshot {
	items: DownloadItem[];
	offers: DownloadOffer[];
	after: "nothing" | "sleep" | "shutdown";
	countdown: number | null;
	defaultFolder: string;
	/** Refresh Download Link, while its sheet waits for a new link. */
	refresh?: RefreshWait | null;
}

/** A new link for a download, with the browser's details when it was caught. */
export interface NewLink {
	url: string;
	referrer?: string | null;
	cookies?: string | null;
	userAgent?: string | null;
}
export interface RefreshWait {
	id: string;
	since: number;
	caught: NewLink | null;
}
/** "same" (go), "maybe" (Use Anyway?) or "different" (refused). */
export interface RefreshCheck {
	verdict: "same" | "maybe" | "different";
	reason: string | null;
	size: number | null;
}
/** Downloads whose link can be refreshed: plain links that aren't running. */
export function canRefreshLink(d: DownloadItem): boolean {
	return !d.torrent && !d.video && (d.status === "failed" || d.status === "paused");
}
/** Looks like one web link (for pasting from the clipboard). */
export function looksLikeLink(text: string): boolean {
	const t = text.trim();
	return /^https?:\/\/\S+$/i.test(t) && t.length < 8000;
}

export const EMPTY_DOWNLOADS: DownloadsSnapshot = { items: [], offers: [], after: "nothing", countdown: null, defaultFolder: "" };

export interface UpdateStatus {
	current: string;
	latest: string | null;
	available: boolean;
	title: string | null;
	notes: string | null;
	page: string | null;
	checkedMs: number | null;
	checking: boolean;
	error: string | null;
	skipped: boolean;
	download: "none" | "downloading" | "ready" | "failed" | "installing";
	progress: number | null;
	canInstall: boolean;
}

/** Settings keys (all strings, see SETTINGS.md). */
export const DL_KEYS = {
	connections: "bloom-dl-connections",
	categories: "bloom-dl-categories",
	folder: "bloom-dl-folder",
	maxActive: "bloom-dl-max-active",
	limitOn: "bloom-dl-speed-limit-on",
	limit: "bloom-dl-speed-limit",
	clipboard: "bloom-dl-clipboard",
	types: "bloom-dl-file-types",
	takeover: "bloom-dl-takeover",
	ask: "bloom-dl-ask",
	videoOffer: "bloom-dl-video-offer",
	videoBubble: "bloom-dl-video-bubble",
	/** The downloads pill beside the island: "eta" (default), "speed" or "ring". */
	pill: "bloom-dl-pill",
	videoQuality: "bloom-dl-video-quality",
	schedOn: "bloom-dl-sched-on",
	schedStart: "bloom-dl-sched-start",
	schedStop: "bloom-dl-sched-stop",
	updateAuto: "bloom-update-auto",
	seed: "bloom-dl-seed",
	seedRatio: "bloom-dl-seed-ratio",
	torrentUpload: "bloom-dl-torrent-upload-limit",
	torrentHandler: "bloom-dl-torrent-handler",
	/** JSON object: category → folder ("Remember this path for … category"). */
	categoryFolders: "bloom-dl-category-folders",
	/** JSON array of category names added with "+" in the New Download sheet. */
	customCategories: "bloom-dl-custom-categories",
	/** Duplicate links: "ask", "number", "overwrite" or "resume". */
	duplicate: "bloom-dl-duplicate"
} as const;

export function formatBytes(bytes: number | null | undefined): string {
	if (bytes == null || !isFinite(bytes) || bytes < 0) return "?";
	const kb = 1024;
	const mb = kb * 1024;
	const gb = mb * 1024;
	if (bytes >= gb) return `${(bytes / gb).toFixed(bytes >= 100 * gb ? 0 : 1)} GB`;
	if (bytes >= mb) return `${(bytes / mb).toFixed(bytes >= 100 * mb ? 0 : 1)} MB`;
	if (bytes >= kb) return `${Math.round(bytes / kb)} KB`;
	return `${Math.round(bytes)} B`;
}

export function formatSpeed(bytesPerSec: number): string {
	return bytesPerSec > 0 ? `${formatBytes(bytesPerSec)}/s` : "";
}

/** "3 s", "4 min", "1 h 05 min". */
export function formatEta(secs: number | null | undefined): string {
	if (secs == null || !isFinite(secs) || secs < 0) return "";
	if (secs < 60) return `${Math.max(1, Math.round(secs))} s`;
	if (secs < 3600) return `${Math.round(secs / 60)} min`;
	const h = Math.floor(secs / 3600);
	const m = Math.round((secs % 3600) / 60);
	return `${h} h ${String(m).padStart(2, "0")} min`;
}

/** The segment bar: each part's place and fill as fractions of the file
 *  (0–1), for drawing IDM's "download status" bar. */
export function segmentBar(segments: DownloadSegment[], size: number | null): { left: number; width: number; fill: number; active: boolean }[] {
	const total = size && size > 0 ? size : segments.reduce((m, s) => Math.max(m, s.end), 0);
	if (total <= 0) return [];
	return segments
		.filter((s) => s.end > s.start)
		.map((s) => ({
			left: Math.min(1, s.start / total),
			width: Math.min(1, (s.end - s.start) / total),
			fill: Math.max(0, Math.min(1, s.done / (s.end - s.start))),
			active: s.active
		}));
}

/** A typed KB/s value: a positive whole number, or null when it isn't one. */
export function parseKbps(text: string): number | null {
	const t = text.trim();
	if (!/^\d+$/.test(t)) return null;
	const n = Number(t);
	return n > 0 && n <= 10_000_000 ? n : null;
}

export function percentOf(d: Pick<DownloadItem, "received" | "size">): number | null {
	if (!d.size || d.size <= 0) return null;
	return Math.min(100, Math.floor((d.received / d.size) * 100));
}

/** The line under a download's name. */
export function statusLine(d: DownloadItem): string {
	const size = d.size ? formatBytes(d.size) : null;
	switch (d.status) {
		case "downloading": {
			const got = size ? `${formatBytes(d.received)} of ${size}` : formatBytes(d.received);
			const speed = formatSpeed(d.speed);
			const eta = formatEta(d.etaSecs);
			return [got, speed, eta && `${eta} left`].filter(Boolean).join(" · ");
		}
		case "queued":
			return d.received > 0 && size ? `Waiting · ${formatBytes(d.received)} of ${size}` : "Waiting";
		case "paused":
			return size ? `Paused · ${formatBytes(d.received)} of ${size}${d.resumable || d.received === 0 ? "" : " · restarts"}` : "Paused";
		case "failed":
			// Waiting to try again on its own: not a failure yet.
			if (d.error && /Retrying in \d+ s$/.test(d.error)) return `Retrying · ${d.error}`;
			return d.error ? `Failed · ${d.error}` : "Failed";
		case "done":
			return d.exists ? (size ?? "Done") : "Moved or deleted";
	}
}

export type DownloadFilter = "all" | "active" | "done" | "failed";

/** Downloads waiting in the "new download" sheet, oldest first. */
export function waitingDownloads(items: DownloadItem[]): DownloadItem[] {
	// Newest first: a new capture always shows on top, never behind an old one.
	return items.filter((d) => d.confirm).sort((a, b) => b.addedMs - a.addedMs);
}

/** The list the island and Settings show: not DynIs's own updates, not ones still waiting. */
export function listedDownloads(items: DownloadItem[]): DownloadItem[] {
	return items.filter((d) => d.source !== "update" && !d.confirm);
}

export function filterDownloads(items: DownloadItem[], filter: DownloadFilter, query = ""): DownloadItem[] {
	const q = query.trim().toLowerCase();
	return items.filter((d) => {
		if (d.confirm) return false;
		const okFilter =
			filter === "all" ||
			(filter === "active" && (d.status === "downloading" || d.status === "queued" || d.status === "paused")) ||
			(filter === "done" && d.status === "done") ||
			(filter === "failed" && d.status === "failed");
		return okFilter && (!q || d.fileName.toLowerCase().includes(q) || d.url.toLowerCase().includes(q));
	});
}

/** Running first, then waiting in queue order, then paused/failed, then finished (newest first). */
export function sortForIsland(items: DownloadItem[]): DownloadItem[] {
	const rank = (d: DownloadItem) => ({ downloading: 0, queued: 1, paused: 2, failed: 3, done: 4 })[d.status];
	return [...items].sort((a, b) => {
		const r = rank(a) - rank(b);
		if (r !== 0) return r;
		if (a.status === "queued") return a.order - b.order;
		return (b.finishedMs ?? b.addedMs) - (a.finishedMs ?? a.addedMs);
	});
}

/** What the closed island's bubble shows: overall percent and how many. */
export function bubbleSummary(items: DownloadItem[]): { percent: number | null; count: number; active: number } {
	const active = items.filter((d) => d.status === "downloading");
	const waiting = items.filter((d) => d.status === "queued").length;
	const sized = active.filter((d) => d.size && d.size > 0);
	const total = sized.reduce((s, d) => s + (d.size ?? 0), 0);
	const got = sized.reduce((s, d) => s + Math.min(d.received, d.size ?? 0), 0);
	const percent = active.length > 0 && sized.length === active.length && total > 0 ? Math.floor((got / total) * 100) : null;
	return { percent, count: active.length + waiting, active: active.length };
}

/** Links pasted in a box: one per line or separated by spaces (http, https and magnet). */
export function parseLinks(text: string): string[] {
	const out: string[] = [];
	for (const w of text.split(/\s+/)) {
		const t = w.replace(/^[<"']+|[>"',]+$/g, "");
		if ((/^https?:\/\/[^\s/?#]+/i.test(t) || /^magnet:\?/i.test(t)) && !out.includes(t)) out.push(t);
	}
	return out;
}

/** How long a finished download stays on the island (its "Open / Show in
 *  folder" notice and in the hover card). After that it lives only in the
 *  Downloads page and Settings → Downloads. */
export const DONE_NOTICE_MS = 7_000;

/** A download that finished in the last `withinMs` (for the island's "Open / Show in folder"). */
export function recentlyFinished(items: DownloadItem[], now: number, withinMs = DONE_NOTICE_MS): DownloadItem[] {
	return items.filter((d) => d.status === "done" && d.finishedMs != null && now - d.finishedMs < withinMs && d.source !== "update");
}

/**
 * True while a download sheet waits for an answer: a New Download (one or
 * more waiting items) or the video sheet (a grab in progress). The island then
 * stays shown and takes clicks even over a full-screen app.
 */
export function sheetIsModal(waitingCount: number, grabId: string | null): boolean {
	return waitingCount > 0 || !!grabId;
}

/** IDM's categories. "General" saves to the download folder itself. */
export const BUILT_IN_CATEGORIES = ["General", "Compressed", "Documents", "Music", "Programs", "Videos", "Torrents"] as const;

/** Built-in categories, then the ones added with "+" (no repeats, no blanks). */
export function categoryList(customJson: string | null | undefined): string[] {
	let custom: unknown = [];
	try {
		custom = JSON.parse(customJson || "[]");
	} catch {
		custom = [];
	}
	const out: string[] = [...BUILT_IN_CATEGORIES];
	if (Array.isArray(custom)) {
		for (const c of custom) {
			const name = typeof c === "string" ? cleanCategory(c) : "";
			if (name && !out.some((o) => o.toLowerCase() === name.toLowerCase())) out.push(name);
		}
	}
	return out;
}

/** A category name usable as a folder name: trimmed, no path characters, 40 chars at most. */
export function cleanCategory(name: string): string {
	return name.replace(/[\\/:*?"<>|]/g, "").trim().slice(0, 40);
}

/** "Remember this path": the category-folder map with this one set. */
export function withCategoryFolder(json: string | null | undefined, category: string, folder: string): string {
	let map: Record<string, string> = {};
	try {
		const v = JSON.parse(json || "{}");
		if (v && typeof v === "object" && !Array.isArray(v)) map = v as Record<string, string>;
	} catch {
		map = {};
	}
	return JSON.stringify({ ...map, [category]: folder });
}

/** Splits "C:\\Downloads\\file.zip" into its folder and file name. */
export function splitSavePath(full: string): { dir: string; name: string } {
	const t = full.trim();
	const i = Math.max(t.lastIndexOf("\\"), t.lastIndexOf("/"));
	if (i < 0) return { dir: "", name: t };
	const dir = t.slice(0, i);
	// "C:" alone is the drive's root.
	return { dir: /^[A-Za-z]:$/.test(dir) ? dir + "\\" : dir, name: t.slice(i + 1) };
}

export function joinSavePath(dir: string, name: string): string {
	return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : `${dir}\\${name}`;
}

/** Duplicate Download choices (IDM's three). */
export type DuplicateChoice = "number" | "overwrite" | "resume";

/** Show in Pill: what the downloads pill beside the island shows. */
export type PillMode = "eta" | "speed" | "ring";
export function pillMode(v: unknown): PillMode {
	return v === "speed" || v === "ring" ? v : "eta";
}
/** The downloads pill's width: smaller than the idle clock pill (120, or
 *  104 with the 24-hour clock), at the same height. */
export const DL_PILL_WIDTH = 100;
