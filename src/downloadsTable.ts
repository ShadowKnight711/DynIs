// DynIs Downloads: the pure logic behind the IDM-style Downloads page (the
// categories tree, the table's columns, sorting, selection and the rows on
// screen). Unit tested in downloadsTable.test.ts; drawn by
// components/DownloadsManager.tsx.

import { formatBytes, formatEta, formatSpeed, statusLine, type DownloadItem } from "./downloads";

/** A node of the left-hand tree. "cat:<name>" is a category under All Downloads. */
export type TreeNode = "all" | "unfinished" | "finished" | "queue" | `cat:${string}`;

/** IDM's categories under All Downloads, in its order. */
export const TREE_CATEGORIES = ["Compressed", "Documents", "Music", "Programs", "Videos", "Torrents"] as const;

/** The category a download is listed under: torrents first, then the one
 *  picked in the sheet or given by the file type ("General" when none). */
export function categoryOf(d: Pick<DownloadItem, "category" | "torrent">): string {
	if (d.torrent) return "Torrents";
	return d.category || "General";
}

export function inNode(d: DownloadItem, node: TreeNode): boolean {
	switch (node) {
		case "all":
			return true;
		case "unfinished":
			return d.status !== "done";
		case "finished":
			return d.status === "done";
		case "queue":
			return d.status === "queued" || d.status === "downloading";
		default:
			return categoryOf(d) === node.slice(4);
	}
}

/** How many downloads each node holds (the tree's counts). */
export function nodeCounts(items: DownloadItem[], extraCategories: string[] = []): Record<string, number> {
	const counts: Record<string, number> = { all: 0, unfinished: 0, finished: 0, queue: 0 };
	for (const c of [...TREE_CATEGORIES, ...extraCategories]) counts[`cat:${c}`] = 0;
	for (const d of items) {
		counts.all++;
		if (d.status === "done") counts.finished++;
		else counts.unfinished++;
		if (inNode(d, "queue")) counts.queue++;
		const key = `cat:${categoryOf(d)}`;
		counts[key] = (counts[key] ?? 0) + 1;
	}
	return counts;
}

/** Categories beyond IDM's six that hold downloads (custom ones, General). */
export function extraCategories(items: DownloadItem[]): string[] {
	const out: string[] = [];
	for (const d of items) {
		const c = categoryOf(d);
		if (!(TREE_CATEGORIES as readonly string[]).includes(c) && !out.includes(c)) out.push(c);
	}
	return out.sort((a, b) => (a === "General" ? 1 : b === "General" ? -1 : a.localeCompare(b)));
}

export type ColumnId = "name" | "queue" | "size" | "status" | "eta" | "rate" | "lastTry" | "description";

export interface Column {
	id: ColumnId;
	label: string;
	/** Starting width in CSS px. */
	width: number;
	min: number;
	align?: "end";
}

/** IDM's columns, in its order. "Q" is the place in the queue. */
export const COLUMNS: readonly Column[] = [
	{ id: "name", label: "File Name", width: 250, min: 120 },
	{ id: "queue", label: "Q", width: 34, min: 28, align: "end" },
	{ id: "size", label: "Size", width: 78, min: 54, align: "end" },
	{ id: "status", label: "Status", width: 120, min: 70 },
	{ id: "eta", label: "Time Left", width: 72, min: 54, align: "end" },
	{ id: "rate", label: "Transfer Rate", width: 92, min: 64, align: "end" },
	{ id: "lastTry", label: "Last Try", width: 112, min: 70 },
	{ id: "description", label: "Description", width: 160, min: 70 }
];

export function clampWidth(col: Column, width: number): number {
	return Math.round(Math.max(col.min, Math.min(600, width)));
}

/** The queue position (1 = next) of each unfinished download. */
export function queuePositions(items: DownloadItem[]): Map<string, number> {
	const waiting = items.filter((d) => d.status === "queued" || d.status === "downloading").sort((a, b) => a.order - b.order);
	return new Map(waiting.map((d, i) => [d.id, i + 1]));
}

export function lastTryMs(d: DownloadItem): number {
	return d.finishedMs ?? d.addedMs;
}

/** "Today 14:05", "Yesterday 09:12", "3 Dec 2026". */
export function formatLastTry(ms: number, now = Date.now()): string {
	const at = new Date(ms);
	const today = new Date(now);
	const time = at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
	const dayStart = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
	if (ms >= dayStart) return `Today ${time}`;
	if (ms >= dayStart - 86_400_000) return `Yesterday ${time}`;
	return at.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** The text a cell shows. */
export function cellText(d: DownloadItem, col: ColumnId, queue: Map<string, number>, now = Date.now()): string {
	switch (col) {
		case "name":
			return d.fileName;
		case "queue":
			return queue.has(d.id) ? String(queue.get(d.id)) : "";
		case "size":
			return d.size != null ? formatBytes(d.size) : d.received > 0 ? formatBytes(d.received) : "";
		case "status":
			return statusCell(d);
		case "eta":
			return d.status === "downloading" && d.etaSecs != null ? formatEta(d.etaSecs) : "";
		case "rate":
			return d.status === "downloading" && d.speed > 0 ? formatSpeed(d.speed) : "";
		case "lastTry":
			return formatLastTry(lastTryMs(d), now);
		case "description":
			return d.description ?? "";
	}
}

/** IDM's Status column: "42.5%", "Paused 42%", "Waiting", "Error", "Complete". */
export function statusCell(d: DownloadItem): string {
	const pct = d.size ? `${Math.floor((d.received / d.size) * 1000) / 10}%` : "";
	switch (d.status) {
		case "downloading":
			return pct || formatBytes(d.received);
		case "queued":
			return "Waiting";
		case "paused":
			return pct && d.received > 0 ? `Paused ${pct}` : "Paused";
		case "failed":
			return "Error";
		case "done":
			return d.exists ? "Complete" : statusLine(d);
	}
}

const STATUS_RANK: Record<DownloadItem["status"], number> = { downloading: 0, queued: 1, paused: 2, failed: 3, done: 4 };

function sortValue(d: DownloadItem, col: ColumnId, queue: Map<string, number>): number | string {
	switch (col) {
		case "name":
			return d.fileName.toLowerCase();
		case "queue":
			return queue.get(d.id) ?? Number.MAX_SAFE_INTEGER;
		case "size":
			return d.size ?? d.received;
		case "status":
			return STATUS_RANK[d.status] * 1000 + (d.size ? 1000 - (d.received / d.size) * 1000 : 0);
		case "eta":
			return d.status === "downloading" && d.etaSecs != null ? d.etaSecs : Number.MAX_SAFE_INTEGER;
		case "rate":
			return d.status === "downloading" ? -d.speed : 1;
		case "lastTry":
			return -lastTryMs(d);
		case "description":
			return (d.description ?? "").toLowerCase() || "￿";
	}
}

export interface SortState {
	col: ColumnId;
	asc: boolean;
}

/** The default order: the newest try first. */
export const DEFAULT_SORT: SortState = { col: "lastTry", asc: true };

/** Sorted copy; ties keep the newest first so the order never jumps. */
export function sortRows(items: DownloadItem[], sort: SortState, queue = queuePositions(items)): DownloadItem[] {
	const dir = sort.asc ? 1 : -1;
	return [...items].sort((a, b) => {
		const x = sortValue(a, sort.col, queue);
		const y = sortValue(b, sort.col, queue);
		if (x < y) return -dir;
		if (x > y) return dir;
		return b.addedMs - a.addedMs || a.id.localeCompare(b.id);
	});
}

/** Clicking a header: the same column flips, another one starts ascending. */
export function nextSort(sort: SortState, col: ColumnId): SortState {
	return sort.col === col ? { col, asc: !sort.asc } : { col, asc: true };
}

/** Windows-style selection: a click selects one, Ctrl toggles, Shift selects
 *  the range from the anchor (Ctrl+Shift adds the range). */
export function selectClick(
	ids: string[],
	selected: ReadonlySet<string>,
	anchor: string | null,
	id: string,
	mods: { ctrl: boolean; shift: boolean }
): { selected: Set<string>; anchor: string } {
	if (mods.shift && anchor != null && ids.includes(anchor)) {
		const a = ids.indexOf(anchor);
		const b = ids.indexOf(id);
		const range = ids.slice(Math.min(a, b), Math.max(a, b) + 1);
		const out = mods.ctrl ? new Set(selected) : new Set<string>();
		for (const r of range) out.add(r);
		return { selected: out, anchor };
	}
	if (mods.ctrl) {
		const out = new Set(selected);
		if (out.has(id)) out.delete(id);
		else out.add(id);
		return { selected: out, anchor: id };
	}
	return { selected: new Set([id]), anchor: id };
}

/** Arrow keys: the row above or below the focused one (clamped). */
export function moveFocus(ids: string[], focused: string | null, delta: number): string | null {
	if (ids.length === 0) return null;
	const i = focused != null ? ids.indexOf(focused) : -1;
	if (i < 0) return ids[delta > 0 ? 0 : ids.length - 1];
	return ids[Math.max(0, Math.min(ids.length - 1, i + delta))];
}

/** Which rows to draw: the visible ones plus a few either side. */
export function visibleRange(count: number, scrollTop: number, viewport: number, rowHeight: number, overscan = 6): { start: number; end: number } {
	const start = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
	const end = Math.min(count, Math.ceil((scrollTop + Math.max(viewport, rowHeight)) / rowHeight) + overscan);
	return { start, end: Math.max(start, end) };
}

/** The toolbar's buttons, enabled for what is selected. */
export function toolbarState(items: DownloadItem[], selected: DownloadItem[]) {
	const can = (f: (d: DownloadItem) => boolean) => selected.some(f);
	return {
		resume: can((d) => d.status === "paused" || d.status === "failed"),
		stop: can((d) => d.status === "downloading" || d.status === "queued"),
		stopAll: items.some((d) => d.status === "downloading" || d.status === "queued"),
		delete: selected.length > 0,
		deleteCompleted: items.some((d) => d.status === "done"),
		startQueue: items.some((d) => (d.status === "paused" || d.status === "failed") && !d.confirm),
		stopQueue: items.some((d) => d.status === "queued")
	};
}

/** The page's size: IDM-like 880 × 520, kept inside the island's window. */
export function managerSize(windowWidth: number, windowHeight: number, top = 0): { width: number; height: number } {
	return {
		width: Math.max(500, Math.min(880, Math.floor(windowWidth - 32))),
		height: Math.max(360, Math.min(520, Math.floor(windowHeight - top - 16)))
	};
}
