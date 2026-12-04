import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { sheetIsModal, type DownloadItem, type VideoGrab } from "./downloads";
import { NewDownloadSheet } from "./components/NewDownloadSheet";
import { VideoSheet } from "./components/VideoSheet";
import { DuplicateSheet, DUPLICATE_CHOICES } from "./components/DuplicateSheet";
import { categoryList, cleanCategory, joinSavePath, splitSavePath, withCategoryFolder } from "./downloads";

const noop = async () => {};
const actions = new Proxy({}, { get: () => noop }) as never;

const item = (id: string): DownloadItem => ({
	id,
	url: "https://example.com/a.zip",
	fileName: `${id}.zip`,
	dir: "C:/Users/k/Downloads",
	path: `C:/Users/k/Downloads/${id}.zip`,
	size: 1024,
	received: 0,
	status: "paused",
	error: null,
	resumable: true,
	speed: 0,
	etaSecs: null,
	connections: 8,
	addedMs: 1,
	finishedMs: null,
	order: 0,
	speedLimitKbps: null,
	source: "browser",
	exists: false,
	confirm: true
});

const grab = (state: VideoGrab["state"]): VideoGrab => ({ id: "g", state, url: "https://www.youtube.com/watch?v=x", title: "A video", info: null, preferred: null, progress: 0.4, error: "Nope" }) as VideoGrab;

/** Every action in a sheet is a real <button type="button"> with its label. */
function buttons(html: string): string[] {
	return [...html.matchAll(/<button type="button"[^>]*>(.*?)<\/button>/g)].map((m) => m[1].replace(/<[^>]+>/g, ""));
}

describe("download sheets stay clickable", () => {
	test("a waiting download or a video grab makes the island modal", () => {
		expect(sheetIsModal(0, null)).toBe(false);
		expect(sheetIsModal(1, null)).toBe(true);
		expect(sheetIsModal(0, "g")).toBe(true);
	});

	test("the sheets are part of the island's region and hit box", () => {
		const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
		expect(app).toContain('[".dl-sheet", 4]');
		expect(app).toContain('document.querySelector(".dl-sheet")');
		expect(app).toMatch(/!startupAnimating &&\s*!sheetModal &&/);
		expect(app).toContain('invoke("set_island_modal", { on: modalSheet })');
	});

	test("New Download: real buttons for every answer", () => {
		const one = renderToStaticMarkup(createElement(NewDownloadSheet, { waiting: [item("a")], dl: actions, onPinChange: () => {} }));
		// Close (×), copy link, add category, choose folder, then the answers.
		expect(buttons(one)).toEqual(["", "", "", "…", "Cancel", "Download Later", "Start Download"]);
		expect(one).toContain('aria-label="Close and keep for later"');
		for (const label of ["Copy link", "Add a category", "Choose a folder"]) expect(one).toContain(`aria-label="${label}"`);
		// IDM's Download File Info fields.
		for (const field of [">URL<", ">Category<", ">Save As<", "Remember this path for", ">Description<"]) expect(one).toContain(field);
		expect(one).toContain(String.raw`value="C:/Users/k/Downloads\a.zip"`);
		const two = renderToStaticMarkup(createElement(NewDownloadSheet, { waiting: [item("a"), item("b")], dl: actions, onPinChange: () => {} }));
		expect(buttons(two)).toEqual(["", "Later", "Now", "", "Later", "Now", "", "Cancel All", "Download Later", "Download All"]);
	});

	test("New Download: a torrent shows its files to choose from, like uTorrent", () => {
		const torrent = (files: { index: number; name: string; size: number; selected: boolean }[], extra = {}) => ({
			...item("t"),
			fileName: "Show S01",
			torrent: { infoHash: "ab", seeds: 0, peers: 0, seedsTotal: null, peersTotal: null, upSpeed: 0, uploaded: 0, ratio: 0, seeding: false, files, ...extra }
		});
		const sheet = (d: DownloadItem) => renderToStaticMarkup(createElement(NewDownloadSheet, { waiting: [d], dl: actions, onPinChange: () => {} }));
		expect(sheet(torrent([], { fetching: true }))).toContain("Getting the file list from peers");
		expect(sheet(torrent([], { fetchError: "No peers answered" }))).toContain("No peers answered");
		const html = sheet(
			torrent([
				{ index: 0, name: "Show S01/E01.mkv", size: 1024 * 1024, selected: true },
				{ index: 1, name: "Show S01/E02.mkv", size: 1024 * 1024, selected: false }
			])
		);
		expect(html).toContain('aria-label="Files in this torrent"');
		expect(html).toContain("Show S01/E02.mkv");
		expect(html).toContain("1 of 2");
		expect(html).toContain("Select All");
		expect(html).toContain("Select None");
		expect((html.match(/type="checkbox"/g) ?? []).length).toBe(3); // Remember + two files
	});

	test("duplicate sheet: three choices, remember, OK and Cancel", () => {
		const dupe = { ...item("n"), duplicateOf: "a" };
		const html = renderToStaticMarkup(createElement(DuplicateSheet, { d: dupe, existing: item("a"), dl: actions, onPinChange: () => {} }));
		expect(buttons(html)).toEqual(["", "Cancel", "OK"]);
		expect(html).toContain('aria-label="Close"');
		for (const c of DUPLICATE_CHOICES) expect(html).toContain(c.label);
		expect(html).toContain('role="radiogroup"');
		expect(html).toContain("Remember my choice");
		// Only a file of that name on disk: nothing to resume.
		const fileOnly = renderToStaticMarkup(createElement(DuplicateSheet, { d: { ...dupe, duplicateOf: "" }, existing: null, dl: actions, onPinChange: () => {} }));
		expect(fileOnly).not.toContain(DUPLICATE_CHOICES[2].label);
		expect(fileOnly).toContain("already in that folder");
	});

	test("video sheet: consent, installing, error and protected have real buttons", () => {
		const html = (s: VideoGrab["state"]) => renderToStaticMarkup(createElement(VideoSheet, { grab: grab(s), dl: actions, onPinChange: () => {} }));
		expect(buttons(html("tools"))).toEqual(["", "Cancel", "Download"]);
		expect(buttons(html("installing"))).toEqual(["", "Hide"]);
		expect(buttons(html("loading"))).toEqual(["", "Cancel"]);
		expect(buttons(html("error"))).toEqual(["", "OK"]);
		expect(buttons(html("protected"))).toEqual(["", "OK"]);
	});

	test("sheet buttons show a pointer, a pressed state and a focus ring", () => {
		const css = readFileSync(new URL("./engine.css", import.meta.url), "utf8");
		expect(css).toMatch(/\.goals-btn \{[^}]*cursor: pointer/);
		expect(css).toContain(".goals-btn:active");
		expect(css).toMatch(/\.dl-sheet-link \{[^}]*cursor: pointer/);
		expect(css).toContain(".dl-sheet-link:active");
		expect(css).toMatch(/\.goals-btn:focus-visible/);
	});
});

describe("sheets can never get stuck", () => {
	test("a press outside, ×, or ten minutes set a capture aside", () => {
		const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
		expect(app).toContain('listen("island-press-outside"');
		expect(app).toContain("sheetIsModal(sheetShown ? waitingCount : 0, grabId)");
		const rs = readFileSync(new URL("../src-tauri/src/dl/mod.rs", import.meta.url), "utf8");
		expect(rs).toContain("pub const WAITING_MAX_MS: i64 = 10 * 60 * 1000;");
		expect(rs).toContain("set_aside_stale(&mut e.items, now, WAITING_MAX_MS)");
		const panel = readFileSync(new URL("./components/DownloadsPanel.tsx", import.meta.url), "utf8");
		// The video arrow's sheet comes before any waiting capture.
		expect(panel.indexOf("if (dl.grab) return <VideoSheet")).toBeLessThan(panel.indexOf("if (showSheet) {"));
	});

	test("the island window's layer is rebuilt when it grows", () => {
		// Windows hit-tests a layered window by the layer made when the style
		// was set; the island is made layered at its config size and then
		// grown, which left the bottom of tall sheets unclickable.
		const main = readFileSync(new URL("../src-tauri/src/main.rs", import.meta.url), "utf8");
		expect(main).toMatch(/WindowEvent::Resized\(size\) = e[\s\S]{0,200}refresh_layer_on_resize\(hwnd, &main_layer_size/);
		const dock = readFileSync(new URL("../src-tauri/src/commands.rs", import.meta.url), "utf8");
		expect(dock).toContain("refresh_layer_on_resize(hwnd, &layer_size");
	});
});

describe("categories and Save As", () => {
	test("built-in categories, then custom ones without repeats", () => {
		expect(categoryList(null).slice(0, 7)).toEqual(["General", "Compressed", "Documents", "Music", "Programs", "Videos", "Torrents"]);
		expect(categoryList('["Lectures","music"," Lectures ","a/b"]').slice(7)).toEqual(["Lectures", "ab"]);
		expect(categoryList("not json")).toHaveLength(7);
		expect(cleanCategory(" My:Stuff* ")).toBe("MyStuff");
	});

	test("remembered folders merge per category", () => {
		const one = withCategoryFolder(null, "Music", String.raw`D:\Music`);
		expect(JSON.parse(withCategoryFolder(one, "Videos", String.raw`E:\Films`))).toEqual({ Music: String.raw`D:\Music`, Videos: String.raw`E:\Films` });
		expect(JSON.parse(withCategoryFolder("[1]", "Music", "X"))).toEqual({ Music: "X" });
	});

	test("Save As splits into folder and name", () => {
		expect(splitSavePath(String.raw`C:\Downloads\Videos\a.mp4`)).toEqual({ dir: String.raw`C:\Downloads\Videos`, name: "a.mp4" });
		expect(splitSavePath(String.raw`D:\a.zip`)).toEqual({ dir: "D:\\", name: "a.zip" });
		expect(joinSavePath("D:\\", "a.zip")).toBe(String.raw`D:\a.zip`);
		expect(joinSavePath(String.raw`C:\x`, "a.zip")).toBe(String.raw`C:\x\a.zip`);
	});
});
