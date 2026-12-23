// DynIs Downloads: the island's Downloads page, laid out like IDM's main
// window: a toolbar, the categories tree on the left, the downloads table
// (sortable, resizable columns, Ctrl/Shift selection, right-click menu,
// keyboard) and a details strip for the selected download. The pure logic
// is in ../downloadsTable.ts.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
	CalendarClock,
	ChevronDown,
	ChevronLeft,
	ChevronRight,
	CircleStop,
	FolderOpen,
	Folders,
	ListChecks,
	ListEnd,
	ListStart,
	ListX,
	PanelLeft,
	Pause,
	Play,
	Plus,
	SlidersHorizontal,
	Trash2,
	X
} from "lucide-react";
import { readText } from "@tauri-apps/plugin-clipboard-manager";
import { canRefreshLink, formatBytes, formatSpeed, looksLikeLink, statusLine, type DownloadItem, type NewLink, type RefreshCheck, type RefreshWait } from "../downloads";
import {
	COLUMNS,
	DEFAULT_SORT,
	TREE_CATEGORIES,
	cellText,
	clampWidth,
	extraCategories,
	inNode,
	moveFocus,
	nextSort,
	nodeCounts,
	queuePositions,
	selectClick,
	sortRows,
	toolbarState,
	visibleRange,
	type ColumnId,
	type SortState,
	type TreeNode
} from "../downloadsTable";
import type { DownloadActions } from "../useDownloads";
import { fileIcon } from "./NewDownloadSheet";
import { LimitControl, SegmentBar } from "./DownloadsPanel";

export const ROW_HEIGHT = 26;

/** Opens Settings on the Downloads tab (Options and Scheduler). */
export function openDownloadSettings() {
	try {
		localStorage.setItem("bloom-settings-open-tab", "downloads");
	} catch {
		/* ignore */
	}
	invoke("open_settings_window").catch(() => {});
}

type MenuState = { x: number; y: number } | null;
type Ask = { ids: string[]; anyDone: boolean } | null;

export function DownloadsManager({
	items,
	dl,
	adding,
	onToggleAdd,
	addBox,
	notices,
	onError,
	refresh = null,
	onCycle
}: {
	/** The listed downloads (waiting ones excluded). */
	items: DownloadItem[];
	dl: DownloadActions;
	adding: boolean;
	onToggleAdd: () => void;
	addBox: ReactNode;
	notices: ReactNode;
	onError: (m: string) => void;
	/** Refresh Download Link, while it waits (from the snapshot). */
	refresh?: RefreshWait | null;
	/** The island's previous / next view (the other pages have these arrows
	 *  beside the clock; this page has no clock, so they sit here). */
	onCycle?: (direction: 1 | -1) => void;
}) {
	const [refreshing, setRefreshing] = useState<string | null>(null);
	const [node, setNode] = useState<TreeNode>("all");
	const [allOpen, setAllOpen] = useState(true);
	const [showTree, setShowTree] = useState(true);
	const [sort, setSort] = useState<SortState>(DEFAULT_SORT);
	const [widths, setWidths] = useState<Record<ColumnId, number>>(() => Object.fromEntries(COLUMNS.map((c) => [c.id, c.width])) as Record<ColumnId, number>);
	const [selected, setSelected] = useState<Set<string>>(() => new Set());
	const [anchor, setAnchor] = useState<string | null>(null);
	const [focused, setFocused] = useState<string | null>(null);
	const [menu, setMenu] = useState<MenuState>(null);
	const [ask, setAsk] = useState<Ask>(null);
	const [props, setProps] = useState<string | null>(null);
	const rootRef = useRef<HTMLDivElement>(null);
	const gridRef = useRef<HTMLDivElement>(null);
	const tookFocus = useRef(false);
	const run = useCallback((p: Promise<unknown>) => p.catch((e) => onError(String((e as Error).message ?? e))), [onError]);

	const extras = useMemo(() => extraCategories(items), [items]);
	const counts = useMemo(() => nodeCounts(items, extras), [items, extras]);
	const queue = useMemo(() => queuePositions(items), [items]);
	const rows = useMemo(() => sortRows(items.filter((d) => inNode(d, node)), sort, queue), [items, node, sort, queue]);
	const ids = useMemo(() => rows.map((d) => d.id), [rows]);
	const byId = useMemo(() => new Map(items.map((d) => [d.id, d])), [items]);
	const picked = useMemo(() => ids.filter((id) => selected.has(id)).map((id) => byId.get(id)!), [ids, selected, byId]);
	const tools = toolbarState(items, picked);
	const one = picked.length === 1 ? picked[0] : focused && selected.has(focused) ? (byId.get(focused) ?? null) : null;

	// Drop ids that left the list (removed, or filtered out by the tree).
	useEffect(() => {
		setSelected((s) => {
			const keep = [...s].filter((id) => ids.includes(id));
			return keep.length === s.size ? s : new Set(keep);
		});
	}, [ids]);

	// Give the window back when the page closes, if the table took focus.
	useEffect(
		() => () => {
			if (tookFocus.current) invoke("restore_foreground").catch(() => {});
		},
		[]
	);

	const focusGrid = () => {
		if (document.activeElement && gridRef.current?.contains(document.activeElement)) return;
		tookFocus.current = true;
		invoke("focus_island")
			.catch(() => {})
			.finally(() => setTimeout(() => gridRef.current?.focus({ preventScroll: true }), 30));
	};

	// ── Virtual rows ──
	const [scrollTop, setScrollTop] = useState(0);
	const [viewport, setViewport] = useState(300);
	useLayoutEffect(() => {
		const el = gridRef.current;
		if (!el) return;
		const ro = new ResizeObserver(() => setViewport(el.clientHeight));
		ro.observe(el);
		setViewport(el.clientHeight);
		return () => ro.disconnect();
	}, []);
	const frame = useRef(0);
	const onScroll = () => {
		if (frame.current) return;
		frame.current = requestAnimationFrame(() => {
			frame.current = 0;
			setScrollTop(gridRef.current?.scrollTop ?? 0);
			setMenu(null);
		});
	};
	useEffect(() => () => cancelAnimationFrame(frame.current), []);
	const { start, end } = visibleRange(rows.length, Math.max(0, scrollTop - ROW_HEIGHT), viewport - ROW_HEIGHT, ROW_HEIGHT);
	const template = COLUMNS.map((c) => `${widths[c.id]}px`).join(" ");
	const totalWidth = COLUMNS.reduce((n, c) => n + widths[c.id], 0);

	const scrollIntoView = (id: string) => {
		const el = gridRef.current;
		const i = ids.indexOf(id);
		if (!el || i < 0) return;
		const top = i * ROW_HEIGHT;
		const visible = el.clientHeight - ROW_HEIGHT;
		if (top < el.scrollTop) el.scrollTop = top;
		else if (top + ROW_HEIGHT > el.scrollTop + visible) el.scrollTop = top + ROW_HEIGHT - visible;
	};

	// ── Actions ──
	const resume = (list: DownloadItem[]) => list.filter((d) => d.status === "paused" || d.status === "failed").forEach((d) => run(dl.resume(d.id)));
	const stop = (list: DownloadItem[]) => list.filter((d) => d.status === "downloading" || d.status === "queued" || d.torrent?.seeding).forEach((d) => run(dl.pause(d.id)));
	const askDelete = (list: DownloadItem[]) => list.length > 0 && setAsk({ ids: list.map((d) => d.id), anyDone: list.some((d) => d.status === "done" && d.exists) });
	const doDelete = (withFiles: boolean) => {
		if (!ask) return;
		ask.ids.forEach((id) => run(dl.remove(id, withFiles)));
		setAsk(null);
		setSelected(new Set());
	};
	const openItem = (d: DownloadItem) => {
		if (d.status === "done") run(dl.open(d.id));
		else setProps(d.id);
	};

	const onRowPointer = (e: React.MouseEvent, d: DownloadItem) => {
		focusGrid();
		if (e.button === 2) {
			// Right-click keeps a selection that already has the row.
			if (!selected.has(d.id)) {
				setSelected(new Set([d.id]));
				setAnchor(d.id);
			}
			setFocused(d.id);
			return;
		}
		const next = selectClick(ids, selected, anchor, d.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey });
		setSelected(next.selected);
		setAnchor(next.anchor);
		setFocused(d.id);
	};
	// Stable handlers, so memoised rows only redraw when their download changes.
	const handlers = useRef({ onRowPointer, openItem });
	handlers.current = { onRowPointer, openItem };
	const rowPointer = useCallback((e: React.MouseEvent, d: DownloadItem) => handlers.current.onRowPointer(e, d), []);
	const rowOpen = useCallback((d: DownloadItem) => handlers.current.openItem(d), []);
	const openMenu = (e: React.MouseEvent) => {
		e.preventDefault();
		const box = rootRef.current?.getBoundingClientRect();
		if (!box) return;
		// Client rects are zoomed with the island; offsets inside it are not.
		const z = box.width / (rootRef.current!.offsetWidth || box.width);
		setMenu({ x: (e.clientX - box.left) / z, y: (e.clientY - box.top) / z });
	};

	const onKey = (e: React.KeyboardEvent) => {
		if (menu || ask || props) return;
		const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : e.key === "PageDown" ? 10 : e.key === "PageUp" ? -10 : 0;
		if (step || e.key === "Home" || e.key === "End") {
			e.preventDefault();
			e.stopPropagation();
			const to = e.key === "Home" ? ids[0] : e.key === "End" ? ids[ids.length - 1] : moveFocus(ids, focused, step);
			if (!to) return;
			const next = selectClick(ids, selected, anchor, to, { ctrl: false, shift: e.shiftKey });
			setSelected(next.selected);
			setAnchor(e.shiftKey ? next.anchor : to);
			setFocused(to);
			scrollIntoView(to);
		} else if (e.key === "Enter" && one) {
			e.preventDefault();
			if (one.status === "done") run(dl.open(one.id));
			else if (one.status === "paused" || one.status === "failed") run(dl.resume(one.id));
			else setProps(one.id);
		} else if (e.key === "Delete") {
			e.preventDefault();
			askDelete(picked);
		} else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
			e.preventDefault();
			setSelected(new Set(ids));
		} else if (e.key === "ContextMenu" && picked.length > 0) {
			e.preventDefault();
			setMenu({ x: 220, y: 90 });
		}
	};

	// ── Column resizing ──
	const startResize = (e: React.PointerEvent, col: (typeof COLUMNS)[number]) => {
		e.preventDefault();
		e.stopPropagation();
		const el = e.currentTarget as HTMLElement;
		el.setPointerCapture(e.pointerId);
		const from = e.clientX;
		const base = widths[col.id];
		const z = (rootRef.current?.getBoundingClientRect().width ?? 1) / (rootRef.current?.offsetWidth || 1);
		const move = (ev: PointerEvent) => setWidths((w) => ({ ...w, [col.id]: clampWidth(col, base + (ev.clientX - from) / (z || 1)) }));
		const up = () => {
			el.removeEventListener("pointermove", move);
			el.removeEventListener("pointerup", up);
			el.removeEventListener("pointercancel", up);
		};
		el.addEventListener("pointermove", move);
		el.addEventListener("pointerup", up);
		el.addEventListener("pointercancel", up);
	};

	const propsItem = props ? (byId.get(props) ?? null) : null;

	return (
		<div className="dlp dlm" ref={rootRef} onClick={(e) => e.stopPropagation()}>
			<div className="dlm-toolbar" role="toolbar" aria-label="Downloads">
				{onCycle && (
					<>
						<ToolButton icon={<ChevronLeft size={15} />} label="Previous Panel" onClick={() => onCycle(-1)} iconOnly />
						<ToolButton icon={<ChevronRight size={15} />} label="Next Panel" onClick={() => onCycle(1)} iconOnly />
						<span className="dlm-sep" aria-hidden="true" />
					</>
				)}
				<ToolButton icon={<PanelLeft size={15} />} label={showTree ? "Hide Categories" : "Show Categories"} pressed={showTree} onClick={() => setShowTree(!showTree)} iconOnly />
				<span className="dlm-sep" aria-hidden="true" />
				<ToolButton icon={<Plus size={15} />} label="Add URL" pressed={adding} onClick={onToggleAdd} />
				<ToolButton icon={<Play size={14} />} label="Resume" disabled={!tools.resume} onClick={() => resume(picked)} />
				<ToolButton icon={<Pause size={14} />} label="Stop" disabled={!tools.stop} onClick={() => stop(picked)} />
				<ToolButton icon={<CircleStop size={14} />} label="Stop All" disabled={!tools.stopAll} onClick={() => run(dl.pauseAll())} />
				<span className="dlm-sep" aria-hidden="true" />
				<ToolButton icon={<Trash2 size={14} />} label="Delete" disabled={!tools.delete} onClick={() => askDelete(picked)} />
				<ToolButton icon={<ListX size={15} />} label="Delete Completed" disabled={!tools.deleteCompleted} onClick={() => run(dl.clearFinished())} />
				<span className="dlm-sep" aria-hidden="true" />
				<ToolButton icon={<SlidersHorizontal size={14} />} label="Options" onClick={openDownloadSettings} />
				<ToolButton icon={<CalendarClock size={14} />} label="Scheduler" onClick={openDownloadSettings} />
				<ToolButton icon={<ListStart size={15} />} label="Start Queue" disabled={!tools.startQueue} onClick={() => run(dl.startQueue())} />
				<ToolButton icon={<ListEnd size={15} />} label="Stop Queue" disabled={!tools.stopQueue} onClick={() => run(dl.stopQueue())} />
			</div>

			{adding && addBox}
			{notices}

			<div className="dlm-body">
				{showTree && (
					<nav className="dlm-tree" aria-label="Categories">
						<ul role="tree" aria-label="Categories">
							<TreeItem label="All Downloads" icon={<Folders size={14} />} count={counts.all} active={node === "all"} onSelect={() => setNode("all")} expanded={allOpen} onToggle={() => setAllOpen(!allOpen)}>
								{allOpen &&
									[...TREE_CATEGORIES, ...extras].map((c) => (
										<TreeItem key={c} label={c} icon={<CategoryIcon category={c} />} count={counts[`cat:${c}`] ?? 0} active={node === `cat:${c}`} onSelect={() => setNode(`cat:${c}`)} level={2} />
									))}
							</TreeItem>
							<TreeItem label="Unfinished" icon={<Pause size={13} />} count={counts.unfinished} active={node === "unfinished"} onSelect={() => setNode("unfinished")} />
							<TreeItem label="Finished" icon={<ListChecks size={14} />} count={counts.finished} active={node === "finished"} onSelect={() => setNode("finished")} />
							<TreeItem label="Queues" icon={<ListStart size={14} />} count={counts.queue} active={node === "queue"} onSelect={() => setNode("queue")} title="Main download queue" />
						</ul>
					</nav>
				)}

				<div
					className="dlm-grid"
					ref={gridRef}
					role="grid"
					aria-label="Downloads"
					aria-multiselectable="true"
					aria-rowcount={rows.length + 1}
					aria-colcount={COLUMNS.length}
					tabIndex={0}
					onScroll={onScroll}
					onKeyDown={onKey}
					onContextMenu={(e) => (picked.length > 0 ? openMenu(e) : e.preventDefault())}
					onPointerDown={(e) => {
						if (e.target === e.currentTarget) {
							focusGrid();
							setSelected(new Set());
						}
					}}
				>
					<div className="dlm-head" role="row" aria-rowindex={1} style={{ gridTemplateColumns: template, width: totalWidth }}>
						{COLUMNS.map((c) => (
							<div key={c.id} role="columnheader" className={`dlm-th${c.align ? " end" : ""}`} aria-sort={sort.col === c.id ? (sort.asc ? "ascending" : "descending") : "none"}>
								<button type="button" className="dlm-th-btn" onClick={() => setSort(nextSort(sort, c.id))} title={`Sort by ${c.label}`}>
									<span>{c.label}</span>
									{sort.col === c.id && <ChevronDown size={11} className={`dlm-sort${sort.asc ? "" : " desc"}`} aria-hidden="true" />}
								</button>
								<span className="dlm-resize" role="separator" aria-orientation="vertical" aria-label={`Resize ${c.label}`} onPointerDown={(e) => startResize(e, c)} />
							</div>
						))}
					</div>
					<div className="dlm-rows" role="rowgroup" style={{ height: rows.length * ROW_HEIGHT, width: totalWidth }}>
						{rows.slice(start, end).map((d, k) => (
							<GridRow
								key={d.id}
								d={d}
								index={start + k}
								template={template}
								selected={selected.has(d.id)}
								focused={focused === d.id}
								queuePos={queue.get(d.id)}
								onPointer={rowPointer}
								onOpen={rowOpen}
							/>
						))}
					</div>
					{rows.length === 0 && (
						<div className="dlm-empty">{items.length === 0 ? "No downloads yet. Big browser downloads come here, or use Add URL." : "Nothing in this category."}</div>
					)}
				</div>
			</div>

			<Details d={one} count={picked.length} items={items} dl={dl} onError={onError} onOpen={openItem} />

			{menu && picked.length > 0 && (
				<ContextMenu
					at={menu}
					root={rootRef}
					onClose={() => {
						setMenu(null);
						gridRef.current?.focus({ preventScroll: true });
					}}
					items={menuItems(picked, dl, run, { resume, stop, askDelete, setProps, refreshLink: setRefreshing })}
				/>
			)}

			{refreshing && byId.get(refreshing) && (
				<RefreshLink
					d={byId.get(refreshing)!}
					dl={dl}
					wait={refresh?.id === refreshing ? refresh : null}
					onClose={() => {
						setRefreshing(null);
						gridRef.current?.focus({ preventScroll: true });
					}}
				/>
			)}

			{ask && (
				<div className="dlm-ask" role="alertdialog" aria-modal="true" aria-labelledby="dlm-ask-title">
					<span id="dlm-ask-title" className="dlm-ask-text">
						<strong>
							Delete {ask.ids.length === 1 ? `"${byId.get(ask.ids[0])?.fileName ?? "this download"}"` : `${ask.ids.length} downloads`}?
						</strong>
						<span>Unfinished files are deleted with it.{ask.anyDone ? " Finished files stay unless you delete them too." : ""}</span>
					</span>
					<AskButtons anyDone={ask.anyDone} onCancel={() => setAsk(null)} onDelete={doDelete} />
				</div>
			)}

			{propsItem && <Properties d={propsItem} onClose={() => setProps(null)} />}
		</div>
	);
}

function ToolButton({
	icon,
	label,
	onClick,
	disabled,
	pressed,
	iconOnly
}: {
	icon: ReactNode;
	label: string;
	onClick: () => void;
	disabled?: boolean;
	pressed?: boolean;
	iconOnly?: boolean;
}) {
	return (
		<button
			type="button"
			className={`dlm-tool${pressed ? " pressed" : ""}${iconOnly ? " icon-only" : ""}`}
			disabled={disabled}
			aria-pressed={pressed}
			aria-label={iconOnly ? label : undefined}
			title={label}
			onClick={onClick}
		>
			{icon}
			{!iconOnly && <span>{label}</span>}
		</button>
	);
}

function CategoryIcon({ category }: { category: string }) {
	const Icon = fileIcon({ category, torrent: category === "Torrents" ? ({} as never) : null });
	return <Icon size={13} />;
}

function TreeItem({
	label,
	icon,
	count,
	active,
	onSelect,
	expanded,
	onToggle,
	level = 1,
	title,
	children
}: {
	label: string;
	icon: ReactNode;
	count: number;
	active: boolean;
	onSelect: () => void;
	expanded?: boolean;
	onToggle?: () => void;
	level?: number;
	title?: string;
	children?: ReactNode;
}) {
	return (
		<li role="treeitem" aria-selected={active} aria-expanded={onToggle ? expanded : undefined} aria-level={level}>
			<div className={`dlm-node${active ? " active" : ""}${level > 1 ? " child" : ""}`}>
				{onToggle ? (
					<button type="button" className="dlm-twisty" aria-label={expanded ? `Collapse ${label}` : `Expand ${label}`} onClick={onToggle}>
						{expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
					</button>
				) : (
					<span className="dlm-twisty" aria-hidden="true" />
				)}
				<button type="button" className="dlm-node-btn" onClick={onSelect} title={title ?? label}>
					<span className="dlm-node-icon" aria-hidden="true">
						{icon}
					</span>
					<span className="dlm-node-label">{label}</span>
					<span className="dlm-node-count">{count}</span>
				</button>
			</div>
			{children && <ul role="group">{children}</ul>}
		</li>
	);
}

const GridRow = memo(function GridRow({
	d,
	index,
	template,
	selected,
	focused,
	queuePos,
	onPointer,
	onOpen
}: {
	d: DownloadItem;
	index: number;
	template: string;
	selected: boolean;
	focused: boolean;
	queuePos: number | undefined;
	onPointer: (e: React.MouseEvent, d: DownloadItem) => void;
	onOpen: (d: DownloadItem) => void;
}) {
	const Icon = fileIcon(d);
	const q = new Map(queuePos != null ? [[d.id, queuePos]] : []);
	return (
		<div
			role="row"
			aria-rowindex={index + 2}
			aria-selected={selected}
			className={`dlm-row st-${d.status}${selected ? " selected" : ""}${focused ? " focused" : ""}`}
			style={{ top: index * ROW_HEIGHT, gridTemplateColumns: template }}
			onMouseDown={(e) => onPointer(e, d)}
			onDoubleClick={() => onOpen(d)}
			title={d.status === "failed" && d.error ? d.error : undefined}
		>
			{COLUMNS.map((c) =>
				c.id === "name" ? (
					<div key={c.id} role="gridcell" className="dlm-td dlm-name">
						<Icon size={13} className="dlm-file-icon" aria-hidden="true" />
						<span>{d.fileName}</span>
					</div>
				) : (
					<div key={c.id} role="gridcell" className={`dlm-td${c.align ? " end" : ""}${c.id === "status" ? " dlm-status" : ""}`}>
						{cellText(d, c.id, q)}
					</div>
				)
			)}
		</div>
	);
});

/** The strip under the table: the selected download's parts and speed limit,
 *  or a summary of the list. */
function Details({
	d,
	count,
	items,
	dl,
	onError,
	onOpen
}: {
	d: DownloadItem | null;
	count: number;
	items: DownloadItem[];
	dl: DownloadActions;
	onError: (m: string) => void;
	onOpen: (d: DownloadItem) => void;
}) {
	if (!d) {
		const running = items.filter((x) => x.status === "downloading");
		const speed = running.reduce((n, x) => n + x.speed, 0);
		return (
			<div className="dlm-details summary" role="status">
				<span>
					{count > 1 ? `${count} selected · ` : ""}
					{items.length} {items.length === 1 ? "download" : "downloads"}
					{running.length > 0 ? ` · ${running.length} running${speed > 0 ? ` at ${formatSpeed(speed)}` : ""}` : ""}
				</span>
			</div>
		);
	}
	const unfinished = d.status !== "done";
	return (
		<div className="dlm-details" aria-label={`Details for ${d.fileName}`}>
			<div className="dlm-details-line">
				<span className="dlm-details-name" title={d.path}>
					{d.fileName}
				</span>
				<span className="dlm-details-sub">{statusLine(d)}</span>
				<span className="dlm-details-actions">
					{unfinished ? (
						<LimitControl d={d} dl={dl} onError={onError} />
					) : (
						<>
							<button type="button" className="goals-btn" disabled={!d.exists} onClick={() => onOpen(d)}>
								Open
							</button>
							<button type="button" className="home-icon-btn" aria-label={`Show ${d.fileName} in folder`} title="Open Folder" onClick={() => dl.reveal(d.id).catch((e) => onError(String(e.message ?? e)))}>
								<FolderOpen size={14} />
							</button>
						</>
					)}
				</span>
			</div>
			{unfinished && <SegmentBar d={d} />}
		</div>
	);
}

type MenuEntry = { label: string; onSelect: () => void; disabled?: boolean; danger?: boolean; checked?: boolean } | "sep";

function menuItems(
	picked: DownloadItem[],
	dl: DownloadActions,
	run: (p: Promise<unknown>) => void,
	act: {
		resume: (l: DownloadItem[]) => void;
		stop: (l: DownloadItem[]) => void;
		askDelete: (l: DownloadItem[]) => void;
		setProps: (id: string) => void;
		refreshLink: (id: string) => void;
	}
): MenuEntry[] {
	const first = picked[0];
	const single = picked.length === 1;
	const running = picked.some((d) => d.status === "downloading" || d.status === "queued");
	const resumable = picked.some((d) => d.status === "paused" || d.status === "failed");
	const unfinished = picked.filter((d) => d.status !== "done");
	const limitOn = unfinished.length > 0 && unfinished.every((d) => d.limitOn);
	return [
		{ label: "Open", disabled: !single || first.status !== "done" || !first.exists, onSelect: () => run(dl.open(first.id)) },
		{ label: "Open Folder", disabled: !single, onSelect: () => run(dl.reveal(first.id)) },
		"sep",
		running ? { label: "Pause", onSelect: () => act.stop(picked) } : { label: "Resume", disabled: !resumable, onSelect: () => act.resume(picked) },
		{ label: "Speed Limiter", checked: limitOn, disabled: unfinished.length === 0, onSelect: () => unfinished.forEach((d) => run(dl.toggleLimit(d.id, !limitOn))) },
		{ label: "Refresh Download Link…", disabled: !single || !canRefreshLink(first), onSelect: () => act.refreshLink(first.id) },
		{ label: "Redownload", disabled: picked.some((d) => d.status === "downloading"), onSelect: () => picked.forEach((d) => run(dl.redownload(d.id))) },
		"sep",
		{ label: "Move to Top of Queue", disabled: unfinished.length === 0, onSelect: () => [...unfinished].reverse().forEach((d) => run(dl.move(d.id, -100_000))) },
		{ label: "Move Up in Queue", disabled: unfinished.length === 0, onSelect: () => unfinished.forEach((d) => run(dl.move(d.id, -1))) },
		{ label: "Move Down in Queue", disabled: unfinished.length === 0, onSelect: () => [...unfinished].reverse().forEach((d) => run(dl.move(d.id, 1))) },
		"sep",
		{ label: "Delete", danger: true, onSelect: () => act.askDelete(picked) },
		{ label: "Properties", disabled: !single, onSelect: () => act.setProps(first.id) }
	];
}

function ContextMenu({ at, root, items, onClose }: { at: { x: number; y: number }; root: React.RefObject<HTMLDivElement | null>; items: MenuEntry[]; onClose: () => void }) {
	const ref = useRef<HTMLDivElement>(null);
	const [pos, setPos] = useState(at);
	// Kept inside the page (and so inside the island's clickable region).
	useLayoutEffect(() => {
		const m = ref.current;
		const r = root.current;
		if (!m || !r) return;
		setPos({ x: Math.max(4, Math.min(at.x, r.offsetWidth - m.offsetWidth - 4)), y: Math.max(4, Math.min(at.y, r.offsetHeight - m.offsetHeight - 4)) });
		m.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus({ preventScroll: true });
	}, [at, root]);
	useEffect(() => {
		const down = (e: PointerEvent) => {
			if (!ref.current?.contains(e.target as Node)) onClose();
		};
		const key = (e: KeyboardEvent) => {
			if (e.key === "Escape") {
				e.preventDefault();
				e.stopPropagation();
				onClose();
			}
		};
		window.addEventListener("pointerdown", down, true);
		window.addEventListener("keydown", key, true);
		window.addEventListener("blur", onClose);
		return () => {
			window.removeEventListener("pointerdown", down, true);
			window.removeEventListener("keydown", key, true);
			window.removeEventListener("blur", onClose);
		};
	}, [onClose]);
	const onKey = (e: React.KeyboardEvent) => {
		if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
		e.preventDefault();
		e.stopPropagation();
		const all = [...(ref.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
		const i = all.indexOf(document.activeElement as HTMLButtonElement);
		all[(i + (e.key === "ArrowDown" ? 1 : -1) + all.length) % all.length]?.focus();
	};
	return (
		<div className="dlm-menu" ref={ref} role="menu" aria-label="Download actions" style={{ left: pos.x, top: pos.y }} onKeyDown={onKey} onContextMenu={(e) => e.preventDefault()}>
			{items.map((it, i) =>
				it === "sep" ? (
					<div key={i} className="dlm-menu-sep" role="separator" />
				) : (
					<button
						key={it.label}
						type="button"
						role={it.checked != null ? "menuitemcheckbox" : "menuitem"}
						aria-checked={it.checked}
						className={`dlm-menu-item${it.danger ? " danger" : ""}`}
						disabled={it.disabled}
						onClick={() => {
							onClose();
							it.onSelect();
						}}
					>
						<span className="dlm-menu-check" aria-hidden="true">
							{it.checked ? "✓" : ""}
						</span>
						{it.label}
					</button>
				)
			)}
		</div>
	);
}

function AskButtons({ anyDone, onCancel, onDelete }: { anyDone: boolean; onCancel: () => void; onDelete: (withFiles: boolean) => void }) {
	const first = useRef<HTMLButtonElement>(null);
	useEffect(() => {
		first.current?.focus({ preventScroll: true });
		const key = (e: KeyboardEvent) => {
			if (e.key === "Escape") {
				e.preventDefault();
				e.stopPropagation();
				onCancel();
			}
		};
		window.addEventListener("keydown", key, true);
		return () => window.removeEventListener("keydown", key, true);
	}, [onCancel]);
	return (
		<span className="dlm-ask-actions">
			<button type="button" className="goals-btn" ref={first} onClick={onCancel}>
				Cancel
			</button>
			{anyDone && (
				<button type="button" className="goals-btn" onClick={() => onDelete(true)}>
					Delete with Files
				</button>
			)}
			<button type="button" className="goals-btn primary danger" onClick={() => onDelete(false)}>
				Delete
			</button>
		</span>
	);
}

function Properties({ d, onClose }: { d: DownloadItem; onClose: () => void }) {
	useEffect(() => {
		const key = (e: KeyboardEvent) => {
			if (e.key === "Escape" || e.key === "Enter") {
				e.preventDefault();
				e.stopPropagation();
				onClose();
			}
		};
		window.addEventListener("keydown", key, true);
		return () => window.removeEventListener("keydown", key, true);
	}, [onClose]);
	const rows: [string, string][] = [
		["File", d.fileName],
		["Status", statusLine(d)],
		["Size", d.size != null ? formatBytes(d.size) : "Unknown"],
		["Saved to", d.path],
		["Address", d.url],
		["Category", d.torrent ? "Torrents" : (d.category ?? "General")],
		["Added", new Date(d.addedMs).toLocaleString()],
		...(d.finishedMs ? [["Finished", new Date(d.finishedMs).toLocaleString()] as [string, string]] : []),
		["Connections", String(d.connections)],
		["Resumable", d.resumable ? "Yes" : "No"],
		...(d.description ? [["Description", d.description] as [string, string]] : [])
	];
	return (
		<div className="dlm-props" role="dialog" aria-modal="true" aria-labelledby="dlm-props-title">
			<div className="dlm-props-head">
				<span id="dlm-props-title" className="dlm-props-title">
					Properties
				</span>
				<button type="button" className="home-icon-btn" aria-label="Close" title="Close" onClick={onClose}>
					<X size={14} />
				</button>
			</div>
			<dl className="dlm-props-list">
				{rows.map(([k, v]) => (
					<div key={k} className="dlm-props-row">
						<dt>{k}</dt>
						<dd title={v}>{v}</dd>
					</div>
				))}
			</dl>
		</div>
	);
}

/** Refresh Download Link (IDM's "Refresh download address"): a new link to
 *  the same file, from a paste or from the browser, and the download carries
 *  on where it stopped. The new link is checked first: the same size goes,
 *  a different size is refused, an unknown one asks. */
function RefreshLink({ d, dl, wait, onClose }: { d: DownloadItem; dl: DownloadActions; wait: RefreshWait | null; onClose: () => void }) {
	const [url, setUrl] = useState("");
	const [link, setLink] = useState<NewLink | null>(null);
	const [busy, setBusy] = useState(false);
	const [opened, setOpened] = useState(false);
	const [check, setCheck] = useState<RefreshCheck | null>(null);
	const [error, setError] = useState("");
	const inputRef = useRef<HTMLInputElement>(null);

	// Wait for the browser (or a copied link) while the sheet is open; a link
	// on the clipboard fills the box.
	useEffect(() => {
		dl.refreshWait(d.id, false).catch((e) => setError(String((e as Error).message ?? e)));
		readText()
			.then((t) => {
				if (t && looksLikeLink(t) && t.trim() !== d.url) setUrl(t.trim());
			})
			.catch(() => {});
		setTimeout(() => inputRef.current?.focus({ preventScroll: true }), 30);
		return () => {
			dl.refreshCancel().catch(() => {});
		};
	}, [d.id]);

	const verify = async (next: NewLink) => {
		setBusy(true);
		setError("");
		setCheck(null);
		setLink(next);
		try {
			const c = await dl.refreshCheck(d.id, next);
			if (c.verdict === "same") {
				await dl.refreshApply(d.id, next);
				onClose();
				return;
			}
			setCheck(c);
		} catch (e) {
			setError(String((e as Error).message ?? e));
		} finally {
			setBusy(false);
		}
	};

	// The browser handed over this file: check it straight away.
	useEffect(() => {
		if (wait?.caught && !busy) {
			setUrl(wait.caught.url);
			verify(wait.caught);
		}
	}, [wait?.caught?.url]);

	const useAnyway = async () => {
		if (!link) return;
		setBusy(true);
		try {
			await dl.refreshApply(d.id, link);
			onClose();
		} catch (e) {
			setError(String((e as Error).message ?? e));
			setBusy(false);
		}
	};

	useEffect(() => {
		const key = (e: KeyboardEvent) => {
			if (e.key === "Escape") {
				e.preventDefault();
				e.stopPropagation();
				onClose();
			}
		};
		window.addEventListener("keydown", key, true);
		return () => window.removeEventListener("keydown", key, true);
	}, [onClose]);

	const openPage = () => {
		setError("");
		dl.refreshWait(d.id, true)
			.then(() => setOpened(true))
			.catch((e) => setError(String((e as Error).message ?? e)));
	};

	return (
		<div className="dlm-props dlm-refresh" role="dialog" aria-modal="true" aria-labelledby="dlm-refresh-title">
			<div className="dlm-props-head">
				<span id="dlm-refresh-title" className="dlm-props-title">
					Refresh Download Link
				</span>
				<button type="button" className="home-icon-btn" aria-label="Close" title="Close" onClick={onClose}>
					<X size={14} />
				</button>
			</div>
			<p className="dlm-refresh-text">
				Paste a new link to <strong>{d.fileName}</strong>, or open the page and start the download again: DynIs catches it and carries on from{" "}
				{formatBytes(d.received)}
				{d.size ? ` of ${formatBytes(d.size)}` : ""}.
			</p>
			<form
				className="dlm-refresh-row"
				onSubmit={(e) => {
					e.preventDefault();
					if (url.trim()) verify({ url: url.trim() });
				}}
			>
				<input
					ref={inputRef}
					className="dl-info-input"
					value={url}
					placeholder="https://…"
					aria-label="New link"
					spellCheck={false}
					onChange={(e) => {
						setUrl(e.target.value);
						setCheck(null);
						setError("");
					}}
				/>
				<button type="submit" className="goals-btn primary" disabled={busy || !url.trim()}>
					{busy ? "Checking…" : "Use Link"}
				</button>
			</form>
			<div className="dlm-refresh-row">
				<button type="button" className="goals-btn" onClick={openPage} disabled={busy}>
					Open Page
				</button>
				<span className="dlm-refresh-note" role="status">
					{opened && !wait?.caught ? "Waiting for the browser… start the download there again." : ""}
				</span>
			</div>
			{check && (
				<div className={`dlm-refresh-check ${check.verdict}`} role="alert">
					<span>{check.reason}</span>
					{check.verdict === "maybe" && (
						<span className="dlm-ask-actions">
							<button type="button" className="goals-btn" onClick={() => setCheck(null)}>
								Cancel
							</button>
							<button type="button" className="goals-btn primary" onClick={useAnyway} disabled={busy}>
								Use Anyway
							</button>
						</span>
					)}
				</div>
			)}
			{error && (
				<p className="dlm-refresh-check different" role="alert">
					{error}
				</p>
			)}
		</div>
	);
}
