import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { DownloadItem } from "./downloads";
import {
	COLUMNS,
	categoryOf,
	cellText,
	clampWidth,
	extraCategories,
	inNode,
	managerSize,
	moveFocus,
	nextSort,
	nodeCounts,
	queuePositions,
	selectClick,
	sortRows,
	statusCell,
	toolbarState,
	visibleRange
} from "./downloadsTable";
import { DownloadsManager } from "./components/DownloadsManager";

const item = (id: string, over: Partial<DownloadItem> = {}): DownloadItem => ({
	id,
	url: `https://example.com/${id}`,
	fileName: `${id}.zip`,
	dir: "C:/D",
	path: `C:/D/${id}.zip`,
	size: 1000,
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
	limitOn: false,
	source: "browser",
	exists: true,
	segments: [],
	category: "Compressed",
	...over
});

const list = [
	item("a", { status: "downloading", received: 500, speed: 2048, etaSecs: 30, order: 2, addedMs: 10 }),
	item("b", { status: "queued", order: 1, addedMs: 20, category: "Videos", fileName: "b.mp4" }),
	item("c", { status: "done", received: 1000, finishedMs: 30, addedMs: 5, category: null }),
	item("d", { status: "failed", error: "Server said 404", addedMs: 15, torrent: { files: [] } as never }),
	item("e", { status: "paused", received: 250, addedMs: 40, category: "Lectures", description: "week 3" })
];

describe("categories tree", () => {
	test("torrents, picked categories and General", () => {
		expect(categoryOf(list[3])).toBe("Torrents");
		expect(categoryOf(list[1])).toBe("Videos");
		expect(categoryOf(list[2])).toBe("General");
	});

	test("nodes and counts", () => {
		const extras = extraCategories(list);
		expect(extras).toEqual(["Lectures", "General"]);
		const c = nodeCounts(list, extras);
		expect(c.all).toBe(5);
		expect(c.unfinished).toBe(4);
		expect(c.finished).toBe(1);
		expect(c.queue).toBe(2);
		expect(c["cat:Compressed"]).toBe(1);
		expect(c["cat:Videos"]).toBe(1);
		expect(c["cat:Music"]).toBe(0);
		expect(c["cat:Torrents"]).toBe(1);
		expect(list.filter((d) => inNode(d, "cat:Lectures")).map((d) => d.id)).toEqual(["e"]);
	});
});

describe("table", () => {
	test("IDM's columns in order", () => {
		expect(COLUMNS.map((c) => c.label)).toEqual(["File Name", "Q", "Size", "Status", "Time Left", "Transfer Rate", "Last Try", "Description"]);
		expect(clampWidth(COLUMNS[0], 10)).toBe(120);
		expect(clampWidth(COLUMNS[0], 5000)).toBe(600);
	});

	test("cells", () => {
		const q = queuePositions(list);
		expect(q.get("b")).toBe(1);
		expect(q.get("a")).toBe(2);
		expect(cellText(list[0], "queue", q)).toBe("2");
		expect(cellText(list[2], "queue", q)).toBe("");
		expect(cellText(list[0], "status", q)).toBe("50%");
		expect(cellText(list[0], "rate", q)).toBe("2 KB/s");
		expect(cellText(list[0], "eta", q)).toBe("30 s");
		expect(cellText(list[4], "description", q)).toBe("week 3");
		expect(statusCell(list[4])).toBe("Paused 25%");
		expect(statusCell(list[3])).toBe("Error");
		expect(statusCell(list[2])).toBe("Complete");
		expect(statusCell({ ...list[2], exists: false })).toBe("Moved or deleted");
	});

	test("sorting flips and stays stable", () => {
		const byName = sortRows(list, { col: "name", asc: true }).map((d) => d.id);
		expect(byName).toEqual(["a", "b", "c", "d", "e"]);
		expect(sortRows(list, { col: "name", asc: false }).map((d) => d.id)).toEqual(["e", "d", "c", "b", "a"]);
		// Newest try first by default.
		expect(sortRows(list, { col: "lastTry", asc: true }).map((d) => d.id)).toEqual(["e", "c", "b", "d", "a"]);
		expect(sortRows(list, { col: "status", asc: true })[0].id).toBe("a");
		expect(nextSort({ col: "size", asc: true }, "size")).toEqual({ col: "size", asc: false });
		expect(nextSort({ col: "size", asc: false }, "name")).toEqual({ col: "name", asc: true });
	});

	test("Ctrl and Shift selection", () => {
		const ids = ["a", "b", "c", "d", "e"];
		let s = selectClick(ids, new Set(), null, "b", { ctrl: false, shift: false });
		expect([...s.selected]).toEqual(["b"]);
		s = selectClick(ids, s.selected, s.anchor, "d", { ctrl: false, shift: true });
		expect([...s.selected].sort()).toEqual(["b", "c", "d"]);
		s = selectClick(ids, s.selected, s.anchor, "c", { ctrl: true, shift: false });
		expect([...s.selected].sort()).toEqual(["b", "d"]);
		s = selectClick(ids, s.selected, s.anchor, "e", { ctrl: true, shift: true });
		expect([...s.selected].sort()).toEqual(["b", "c", "d", "e"]);
		expect(moveFocus(ids, "a", -1)).toBe("a");
		expect(moveFocus(ids, "a", 1)).toBe("b");
		expect(moveFocus(ids, null, 1)).toBe("a");
		expect(moveFocus(ids, "e", 10)).toBe("e");
		expect(moveFocus([], "e", 1)).toBeNull();
	});

	test("only the rows on screen are drawn", () => {
		expect(visibleRange(10_000, 0, 260, 26)).toEqual({ start: 0, end: 16 });
		const mid = visibleRange(10_000, 26 * 5000, 260, 26);
		expect(mid.start).toBe(4994);
		expect(mid.end - mid.start).toBeLessThan(30);
		expect(visibleRange(3, 0, 500, 26)).toEqual({ start: 0, end: 3 });
	});

	test("toolbar buttons follow the selection", () => {
		const t = toolbarState(list, [list[2]]);
		expect(t).toEqual({ resume: false, stop: false, stopAll: true, delete: true, deleteCompleted: true, startQueue: true, stopQueue: true });
		expect(toolbarState(list, [list[3]]).resume).toBe(true);
		expect(toolbarState(list, []).delete).toBe(false);
		expect(toolbarState([], [])).toEqual({ resume: false, stop: false, stopAll: false, delete: false, deleteCompleted: false, startQueue: false, stopQueue: false });
	});

	test("the page is IDM-sized, clamped to the window", () => {
		expect(managerSize(1920, 548, 6)).toEqual({ width: 880, height: 520 });
		expect(managerSize(700, 420, 6)).toEqual({ width: 668, height: 398 });
		expect(managerSize(300, 200, 6)).toEqual({ width: 500, height: 360 });
	});
});

describe("Downloads page", () => {
	const noop = async () => {};
	const actions = new Proxy({}, { get: () => noop }) as never;
	const html = renderToStaticMarkup(
		createElement(DownloadsManager, { items: list, dl: actions, adding: false, onToggleAdd: () => {}, addBox: null, notices: null, onError: () => {} })
	);

	test("toolbar: real buttons, disabled until something is selected", () => {
		for (const label of ["Add URL", "Resume", "Stop", "Stop All", "Delete", "Delete Completed", "Options", "Scheduler", "Start Queue", "Stop Queue"]) {
			expect(html).toMatch(new RegExp(`<button type="button" class="dlm-tool[^"]*"[^>]*title="${label}"`));
		}
		expect(html).toMatch(/<button type="button" class="dlm-tool" disabled="" title="Resume"/);
		expect(html).toMatch(/<button type="button" class="dlm-tool" disabled="" title="Delete"/);
		expect(html).toMatch(/<button type="button" class="dlm-tool" title="Stop All"/);
	});

	test("categories tree with counts", () => {
		for (const label of ["All Downloads", "Compressed", "Documents", "Music", "Programs", "Videos", "Torrents", "Unfinished", "Finished", "Queues", "Lectures"]) {
			expect(html).toContain(`<span class="dlm-node-label">${label}</span>`);
		}
		expect(html).toContain('role="tree"');
		expect(html).toContain('aria-label="Collapse All Downloads"');
	});

	test("an accessible, sortable grid", () => {
		expect(html).toContain('role="grid"');
		expect(html).toContain('aria-multiselectable="true"');
		expect(html).toContain('aria-sort="ascending"');
		expect(html.match(/role="columnheader"/g)).toHaveLength(8);
		expect(html.match(/role="separator" aria-orientation="vertical"/g)).toHaveLength(8);
		expect(html.match(/class="dlm-row /g)).toHaveLength(5);
	});

	test("App grows the panel for the page only, and the window fits it", () => {
		const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
		expect(app).toContain('return modalSheet ? 500 : managerBox.width;');
		expect(app).toContain("(modalSheet ? (torrentSheet ? 540 : 400) : managerBox.height)");
		const services = readFileSync(new URL("../src-tauri/src/services.rs", import.meta.url), "utf8");
		expect(services).toContain("548.0 * bloom_scale");
		const css = readFileSync(new URL("./engine.css", import.meta.url), "utf8");
		expect(css).toMatch(/\.dlm-tool \{[^}]*cursor: pointer/);
		expect(css).toMatch(/\.dlm-menu-item \{[^}]*cursor: pointer/);
		expect(css).toContain(".dlm-tool:focus-visible");
	});
});
