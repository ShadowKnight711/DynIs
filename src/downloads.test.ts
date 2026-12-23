import { describe, expect, test } from "bun:test";
import {
	bubbleSummary,
	DONE_NOTICE_MS,
	filterDownloads,
	formatBytes,
	formatEta,
	parseLinks,
	percentOf,
	recentlyFinished,
	sortForIsland,
	listedDownloads,
	statusLine,
	waitingDownloads,
	type DownloadItem
} from "./downloads";

const d = (over: Partial<DownloadItem> = {}): DownloadItem => ({
	id: "a",
	url: "https://example.com/file.zip",
	fileName: "file.zip",
	dir: "C:/Users/k/Downloads",
	path: "C:/Users/k/Downloads/file.zip",
	size: 100 * 1024 * 1024,
	received: 0,
	status: "queued",
	error: null,
	resumable: true,
	speed: 0,
	etaSecs: null,
	connections: 8,
	addedMs: 1000,
	finishedMs: null,
	order: 0,
	speedLimitKbps: null,
	source: "browser",
	exists: false,
	...over
});

describe("formatting", () => {
	test("bytes", () => {
		expect(formatBytes(null)).toBe("?");
		expect(formatBytes(512)).toBe("512 B");
		expect(formatBytes(2048)).toBe("2 KB");
		expect(formatBytes(1.5 * 1024 * 1024)).toBe("1.5 MB");
		expect(formatBytes(150 * 1024 * 1024 * 1024)).toBe("150 GB");
	});

	test("time left", () => {
		expect(formatEta(null)).toBe("");
		expect(formatEta(0.2)).toBe("1 s");
		expect(formatEta(240)).toBe("4 min");
		expect(formatEta(3900)).toBe("1 h 05 min");
	});

	test("percent and the status line", () => {
		expect(percentOf({ received: 50, size: 200 })).toBe(25);
		expect(percentOf({ received: 50, size: null })).toBeNull();
		const line = statusLine(d({ status: "downloading", received: 50 * 1024 * 1024, speed: 2 * 1024 * 1024, etaSecs: 25 }));
		expect(line).toBe("50.0 MB of 100 MB · 2.0 MB/s · 25 s left");
		expect(statusLine(d({ status: "failed", error: "HTTP 404" }))).toBe("Failed · HTTP 404");
		expect(statusLine(d({ status: "done", exists: false }))).toBe("Moved or deleted");
		expect(statusLine(d({ status: "paused", received: 10, resumable: false }))).toContain("restarts");
	});
});

describe("lists", () => {
	const items = [
		d({ id: "1", status: "done", finishedMs: 5000, fileName: "old.iso" }),
		d({ id: "2", status: "queued", order: 2 }),
		d({ id: "3", status: "downloading" }),
		d({ id: "4", status: "failed" }),
		d({ id: "5", status: "queued", order: 1 }),
		d({ id: "6", status: "paused" })
	];

	test("filters and search", () => {
		expect(filterDownloads(items, "all")).toHaveLength(6);
		expect(filterDownloads(items, "active").map((x) => x.id)).toEqual(["2", "3", "5", "6"]);
		expect(filterDownloads(items, "done").map((x) => x.id)).toEqual(["1"]);
		expect(filterDownloads(items, "failed").map((x) => x.id)).toEqual(["4"]);
		expect(filterDownloads(items, "all", "OLD").map((x) => x.id)).toEqual(["1"]);
	});

	test("island order: running, queue order, paused, failed, done", () => {
		expect(sortForIsland(items).map((x) => x.id)).toEqual(["3", "5", "2", "6", "4", "1"]);
	});

	test("bubble summary", () => {
		const s = bubbleSummary([d({ status: "downloading", received: 25, size: 100 }), d({ status: "downloading", received: 75, size: 100 }), d({ status: "queued" })]);
		expect(s).toEqual({ percent: 50, count: 3, active: 2 });
		// One download of unknown size: no overall percent (spinner).
		expect(bubbleSummary([d({ status: "downloading", size: null })]).percent).toBeNull();
	});

	test("recently finished leaves out the updater's own download", () => {
		const now = 100_000;
		const r = recentlyFinished([d({ id: "x", status: "done", finishedMs: now - 5000 }), d({ id: "y", status: "done", finishedMs: now - 120_000 }), d({ id: "z", status: "done", finishedMs: now - 1000, source: "update" })], now);
		expect(r.map((x) => x.id)).toEqual(["x"]);
		// Gone from the island after DONE_NOTICE_MS (about 7 s).
		expect(recentlyFinished([d({ status: "done", finishedMs: now - DONE_NOTICE_MS - 1 })], now)).toEqual([]);
		expect(DONE_NOTICE_MS).toBeGreaterThanOrEqual(6000);
		expect(DONE_NOTICE_MS).toBeLessThanOrEqual(8000);
	});
});

test("pasted links", () => {
	const text = `https://a.example/x.zip\n  <https://b.example/y.iso>, ftp://nope/z.zip\nhttps://a.example/x.zip "http://c.example/z.rar"`;
	expect(parseLinks(text)).toEqual(["https://a.example/x.zip", "https://b.example/y.iso", "http://c.example/z.rar"]);
	expect(parseLinks("no links here")).toEqual([]);
});

describe("the new download sheet", () => {
	test("waiting downloads stay out of the list until answered", () => {
		const items = [d({ id: "w2", confirm: true, addedMs: 3 }), d({ id: "w1", confirm: true, addedMs: 2 }), d({ id: "x" }), d({ id: "u", source: "update" })];
		expect(waitingDownloads(items).map((i) => i.id)).toEqual(["w2", "w1"]);
		expect(listedDownloads(items).map((i) => i.id)).toEqual(["x"]);
		expect(filterDownloads(items, "all").map((i) => i.id)).toEqual(["x", "u"]);
	});

	test("labels: size, folder, icon", async () => {
		const { sizeLabel, shortFolder, fileIcon } = await import("./components/NewDownloadSheet");
		expect(sizeLabel({ size: null, torrent: null })).toBe("Unknown size");
		expect(sizeLabel({ size: 2048, torrent: null })).toBe("2 KB");
		// While the sheet asks the server, then the answer.
		expect(sizeLabel({ size: null, torrent: null, checking: true })).toBe("Getting size…");
		expect(sizeLabel({ size: 2048, torrent: null, checking: true })).toBe("2 KB");
		expect(shortFolder(String.raw`C:\Users\k\Downloads\Videos`)).toBe("…" + String.raw`\Downloads\Videos`);
		expect(shortFolder(String.raw`D:\Films`)).toBe(String.raw`D:\Films`);
		const { FileVideo, Magnet, File } = await import("lucide-react");
		expect(fileIcon({ category: "Videos", torrent: null })).toBe(FileVideo);
		expect(fileIcon({ category: null, torrent: null })).toBe(File);
		expect(fileIcon({ category: "Videos", torrent: {} as never })).toBe(Magnet);
	});
});

describe("Downloads pill", () => {
	test("is smaller than the idle clock pill, and Show in Pill defaults to % and time left", async () => {
		const { DL_PILL_WIDTH, pillMode } = await import("./downloads");
		const src = await Bun.file(new URL("./App.tsx", import.meta.url)).text();
		// The idle clock pill: (isPill ? 120 : 140) less the 24-hour trim.
		const idle = src.match(/let w = \(isPill \? (\d+) : (\d+)\) - clock24hTrim/);
		const trim = src.match(/const clock24hTrim = timeFormat24h \? (\d+) : 0/);
		expect(idle && trim).toBeTruthy();
		const smallestClock = Math.min(Number(idle![1]), Number(idle![2])) - Number(trim![1]);
		expect(DL_PILL_WIDTH).toBeLessThan(smallestClock);
		expect(src).toContain("width: DL_PILL_WIDTH");
		expect(pillMode(null)).toBe("eta");
		const { statusLine } = await import("./downloads");
		const base = { status: "failed", received: 0, size: null } as any;
		expect(statusLine({ ...base, error: "The server answered HTTP 429. Retrying in 5 s" })).toBe("Retrying · The server answered HTTP 429. Retrying in 5 s");
		expect(statusLine({ ...base, error: "The file isn't on the server any more" })).toStartWith("Failed · ");
		expect(pillMode("speed")).toBe("speed");
		expect(pillMode("ring")).toBe("ring");
		expect(pillMode("nonsense")).toBe("eta");
	});
});

describe("Refresh Download Link", () => {
	test("is offered for failed and paused links, not torrents, videos or running ones", async () => {
		const { canRefreshLink, looksLikeLink } = await import("./downloads");
		const d = { status: "failed", torrent: null, video: null } as any;
		expect(canRefreshLink(d)).toBe(true);
		expect(canRefreshLink({ ...d, status: "paused" })).toBe(true);
		expect(canRefreshLink({ ...d, status: "downloading" })).toBe(false);
		expect(canRefreshLink({ ...d, status: "done" })).toBe(false);
		expect(canRefreshLink({ ...d, torrent: {} })).toBe(false);
		expect(canRefreshLink({ ...d, video: {} })).toBe(false);
		expect(looksLikeLink(" https://store.example/f.rar?t=1 ")).toBe(true);
		expect(looksLikeLink("two words")).toBe(false);
		expect(looksLikeLink("ftp://x")).toBe(false);
	});
});
