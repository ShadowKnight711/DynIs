import { memo, useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
	ArrowDownToLine,
	ArrowUp,
	ChevronDown,
	CircleAlert,
	CircleCheck,
	ExternalLink,
	FileUp,
	FolderOpen,
	Gauge,
	Link2,
	Magnet,
	Pause,
	Play,
	RefreshCw,
	Timer,
	Users,
	X
} from "lucide-react";
import {
	DONE_NOTICE_MS,
	bubbleSummary,
	formatBytes,
	formatSpeed,
	isVideoPage,
	listedDownloads,
	parseKbps,
	parseLinks,
	percentOf,
	recentlyFinished,
	segmentBar,
	sortForIsland,
	statusLine,
	waitingDownloads,
	type DownloadItem
} from "../downloads";
import { NewDownloadSheet } from "./NewDownloadSheet";
import { DuplicateSheet } from "./DuplicateSheet";
import { VideoSheet } from "./VideoSheet";
import { DownloadsManager } from "./DownloadsManager";
import type { DownloadActions, DownloadsApi, useUpdateStatus } from "../useDownloads";

type UpdateApi = ReturnType<typeof useUpdateStatus>;

/** Re-renders every `ms` while `on` (a finished notice has to leave on time
 *  even when nothing else changes). Stops when off: no idle timers. */
function useClock(on: boolean, ms = 1000): number {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		if (!on) return;
		setNow(Date.now());
		const t = window.setInterval(() => setNow(Date.now()), ms);
		return () => window.clearInterval(t);
	}, [on, ms]);
	return now;
}

function Ring({ value }: { value: number | null }) {
	return (
		<svg className="dlp-ring" viewBox="0 0 32 32" aria-hidden="true">
			<circle className="dlp-ring-track" cx="16" cy="16" r="13" />
			{value != null && (
				<circle className="dlp-ring-fill" cx="16" cy="16" r="13" strokeDasharray={`${(Math.max(0, Math.min(100, value)) / 100) * 81.68} 81.68`} />
			)}
		</svg>
	);
}

/** IDM's "download status" bar: the file as one bar cut into its parts, each
 *  filling as its connection writes. Busy parts carry a bright leading edge. */
export function SegmentBar({ d }: { d: DownloadItem }) {
	const parts = segmentBar(d.segments ?? [], d.size);
	if (parts.length === 0) return null;
	const pct = percentOf(d);
	return (
		<span
			className={`dl-seg${d.status === "downloading" ? " live" : ""}`}
			role="img"
			aria-label={`${parts.length} parts${pct != null ? `, ${pct}% downloaded` : ""}`}
		>
			{parts.map((p, i) => (
				<span key={i} className={`dl-seg-part${p.active ? " active" : ""}`} style={{ left: `${p.left * 100}%`, width: `${p.width * 100}%` }}>
					<span className="dl-seg-fill" style={{ transform: `scaleX(${p.fill})` }} />
				</span>
			))}
		</span>
	);
}

/** The per-connection table under the bar: which part, how much, and what it's doing. */
function ConnectionTable({ d }: { d: DownloadItem }) {
	const segs = (d.segments ?? []).slice(0, 16);
	if (segs.length === 0) return null;
	return (
		<table className="dl-conn">
			<thead>
				<tr>
					<th scope="col">#</th>
					<th scope="col">Downloaded</th>
					<th scope="col">Status</th>
				</tr>
			</thead>
			<tbody>
				{segs.map((s, i) => {
					const len = s.end - s.start;
					const status = s.done >= len ? "Done" : s.active ? "Receiving data…" : d.status === "paused" ? "Paused" : "Waiting";
					return (
						<tr key={i} className={s.active ? "active" : undefined}>
							<td>{i + 1}</td>
							<td>
								{formatBytes(s.done)} <span className="dl-conn-of">of {formatBytes(len)}</span>
							</td>
							<td>{status}</td>
						</tr>
					);
				})}
			</tbody>
		</table>
	);
}

/** One-tap limiter for one download (IDM's "Use speed limiter"), with the
 *  cap typed in KB/s beside it. Downloads start Unlimited: typing a number
 *  (Enter or leaving the box) caps it, clearing the box lifts the cap. */
export function LimitControl({
	d,
	dl,
	onError,
	focusIsland = true
}: {
	d: DownloadItem;
	dl: DownloadActions;
	onError: (m: string) => void;
	/** In the island the window has to take focus before typing. */
	focusIsland?: boolean;
}) {
	const value = d.speedLimitKbps ?? 512;
	const shown = d.limitOn ? String(value) : "";
	const [text, setText] = useState(shown);
	const [editing, setEditing] = useState(false);
	useEffect(() => {
		if (!editing) setText(shown);
	}, [shown, editing]);
	const apply = () => {
		setEditing(false);
		const fail = (p: Promise<unknown>) => p.catch((e) => onError(String(e.message ?? e)));
		if (!text.trim()) {
			// Cleared: back to Unlimited.
			setText("");
			if (d.limitOn) fail(dl.setLimit(d.id, null));
			return;
		}
		const n = parseKbps(text);
		if (n == null) {
			setText(shown);
			onError("Type a whole number of KB/s, like 500, or clear it for Unlimited.");
			return;
		}
		if (n !== value || !d.limitOn) fail(dl.setLimit(d.id, n));
	};
	return (
		<span className={`dl-limit${d.limitOn ? " on" : ""}`} onClick={(e) => e.stopPropagation()}>
			<button
				type="button"
				className="dl-limit-toggle"
				aria-pressed={d.limitOn}
				aria-label={d.limitOn ? `Speed limit on for ${d.fileName}. Turn off` : `${d.fileName} is unlimited. Limit to ${value} KB/s`}
				title={d.limitOn ? `Limited to ${value} KB/s. Tap for Unlimited` : `Unlimited. Tap to limit to ${value} KB/s`}
				onClick={() => dl.toggleLimit(d.id, !d.limitOn).catch((e) => onError(String(e.message ?? e)))}
			>
				<Gauge size={13} />
			</button>
			<input
				className="dl-limit-input"
				inputMode="numeric"
				value={text}
				placeholder="Unlimited"
				aria-label={`Speed limit for ${d.fileName}, KB/s (empty for Unlimited)`}
				onFocus={(e) => {
					setEditing(true);
					e.currentTarget.select();
				}}
				onPointerDown={(e) => {
					e.stopPropagation();
					if (!focusIsland) return;
					const el = e.currentTarget;
					invoke("focus_island")
						.catch(() => {})
						.finally(() => setTimeout(() => el.focus(), 30));
				}}
				onChange={(e) => setText(e.target.value.replace(/[^\d]/g, "").slice(0, 7))}
				onBlur={apply}
				onKeyDown={(e) => {
					if (e.key === "Enter") e.currentTarget.blur();
					if (e.key === "Escape") {
						setText(shown);
						setEditing(false);
						e.currentTarget.blur();
					}
				}}
			/>
			{(d.limitOn || editing) && (
				<span className="dl-limit-unit" aria-hidden="true">
					KB/s
				</span>
			)}
		</span>
	);
}

function TorrentLine({ d }: { d: DownloadItem }) {
	const t = d.torrent;
	if (!t) return null;
	const total = (n: number, all: number | null) => (all != null && all >= n ? `${n} (${all})` : `${n}`);
	return (
		<span className="dl-torrent">
			<span title="Seeds connected (seeds in swarm)">
				<ArrowDownToLine size={11} aria-hidden="true" /> {total(t.seeds, t.seedsTotal)} seeds
			</span>
			<span title="Peers connected (peers in swarm)">
				<Users size={11} aria-hidden="true" /> {total(t.peers, t.peersTotal)} peers
			</span>
			<span title="Upload speed">
				<ArrowUp size={11} aria-hidden="true" /> {formatSpeed(t.upSpeed) || "0 B/s"}
			</span>
			<span title="Share ratio">Ratio {t.ratio.toFixed(2)}</span>
		</span>
	);
}

function TorrentFiles({ d, dl, onError }: { d: DownloadItem; dl: DownloadActions; onError: (m: string) => void }) {
	const files = d.torrent?.files ?? [];
	if (files.length < 2) return null;
	const toggle = (index: number) => {
		const next = files.filter((f) => (f.index === index ? !f.selected : f.selected)).map((f) => f.index);
		if (next.length === 0) {
			onError("Keep at least one file.");
			return;
		}
		dl.selectFiles(d.id, next).catch((e) => onError(String(e.message ?? e)));
	};
	return (
		<ul className="dl-files" aria-label="Files in this torrent">
			{files.slice(0, 100).map((f) => (
				<li key={f.index}>
					<label>
						<input type="checkbox" checked={f.selected} onChange={() => toggle(f.index)} />
						<span className="dl-file-name">{f.name}</span>
						<span className="dl-file-size">{formatBytes(f.size)}</span>
					</label>
				</li>
			))}
		</ul>
	);
}

/** One download: ring, name, status, the segment bar and its controls.
 *  Tapping the row opens its connections (and a torrent's files). */
export const Row = memo(function Row({
	d,
	dl,
	onError,
	detail = true
}: {
	d: DownloadItem;
	dl: DownloadActions;
	onError: (m: string) => void;
	detail?: boolean;
}) {
	const [open, setOpen] = useState(false);
	const pct = percentOf(d);
	const run = (p: Promise<unknown>) => p.catch((e) => onError(String(e.message ?? e)));
	const running = d.status === "downloading" || d.status === "queued";
	const unfinished = d.status !== "done";
	const hasDetail = detail && unfinished && ((d.segments?.length ?? 0) > 0 || (d.torrent?.files.length ?? 0) > 1);
	return (
		<div className={`dlp-row st-${d.status}${open ? " open" : ""}${d.torrent ? " is-torrent" : ""}`}>
			<div className="dlp-row-main">
				<span className="dlp-icon">
					{d.status === "done" ? (
						<CircleCheck size={16} />
					) : d.status === "failed" ? (
						<CircleAlert size={16} />
					) : (
						<>
							<Ring value={pct} />
							<span className="dlp-pct">{pct != null ? pct : ""}</span>
						</>
					)}
				</span>
				<button
					type="button"
					className="dlp-what"
					aria-expanded={hasDetail ? open : undefined}
					disabled={!hasDetail}
					title={d.url}
					onClick={() => setOpen(!open)}
				>
					<span className="dlp-name">
						{d.torrent && <Magnet size={11} className="dlp-kind" aria-label="Torrent" />}
						{d.fileName}
						{hasDetail && <ChevronDown size={12} className="dlp-chevron" aria-hidden="true" />}
					</span>
					<span className="dlp-sub">{statusLine(d)}</span>
				</button>
				<span className="dlp-actions">
					{d.status === "done" && !d.torrent?.seeding ? (
						<>
							<button type="button" className="goals-btn" disabled={!d.exists} onClick={() => run(dl.open(d.id))}>
								<ExternalLink size={12} /> Open
							</button>
							<button type="button" className="home-icon-btn" aria-label={`Show ${d.fileName} in folder`} title="Show in Folder" onClick={() => run(dl.reveal(d.id))}>
								<FolderOpen size={14} />
							</button>
						</>
					) : (
						<>
							{unfinished && <LimitControl d={d} dl={dl} onError={onError} />}
							{running || d.torrent?.seeding ? (
								<button type="button" className="home-icon-btn" aria-label={`Pause ${d.fileName}`} title="Pause" onClick={() => run(dl.pause(d.id))}>
									<Pause size={14} />
								</button>
							) : (
								<button type="button" className="home-icon-btn" aria-label={`Resume ${d.fileName}`} title={d.status === "failed" ? "Retry" : "Resume"} onClick={() => run(dl.resume(d.id))}>
									{d.status === "failed" ? <RefreshCw size={14} /> : <Play size={14} />}
								</button>
							)}
							<button type="button" className="home-icon-btn" aria-label={`Cancel ${d.fileName}`} title="Cancel" onClick={() => run(dl.remove(d.id))}>
								<X size={14} />
							</button>
						</>
					)}
				</span>
			</div>
			{unfinished && <SegmentBar d={d} />}
			{d.torrent && <TorrentLine d={d} />}
			{open && hasDetail && (
				<div className="dlp-detail">
					<ConnectionTable d={d} />
					<TorrentFiles d={d} dl={dl} onError={onError} />
				</div>
			)}
		</div>
	);
});

function AddBox({ dl, onPinChange, onDone, onMessage }: { dl: DownloadActions; onPinChange: (p: boolean) => void; onDone: () => void; onMessage: (m: string) => void }) {
	const [text, setText] = useState("");
	const submit = async () => {
		const links = parseLinks(text);
		if (links.length === 0) {
			onMessage("Paste http(s) or magnet links.");
			return;
		}
		try {
			// A video page (YouTube, Vimeo…): the quality sheet instead of the page itself.
			if (links.length === 1 && isVideoPage(links[0])) {
				await dl.videoGrab(links[0]);
				setText("");
				onDone();
				return;
			}
			await dl.addUrls(links.join("\n"));
			setText("");
			onDone();
			onMessage(links.length === 1 ? "Added." : `Added ${links.length} downloads.`);
			invoke("restore_foreground").catch(() => {});
		} catch (e) {
			onMessage(String((e as Error).message ?? e));
		}
	};
	const openTorrent = async () => {
		try {
			const { open } = await import("@tauri-apps/plugin-dialog");
			const picked = await open({ title: "Open a torrent", multiple: false, filters: [{ name: "Torrent", extensions: ["torrent"] }] });
			if (typeof picked === "string") {
				await dl.addTorrentFile(picked);
				onDone();
				onMessage("Torrent added.");
			}
		} catch (e) {
			onMessage(String((e as Error).message ?? e));
		}
	};
	return (
		<div className="dlp-add">
			<Link2 size={14} aria-hidden="true" />
			<input
				value={text}
				placeholder="Paste links, a video page or a magnet link"
				aria-label="Links to download"
				onChange={(e) => setText(e.target.value)}
				onPointerDown={(e) => {
					e.stopPropagation();
					const el = e.currentTarget;
					invoke("focus_island")
						.catch(() => {})
						.finally(() => setTimeout(() => el.focus(), 30));
				}}
				onPaste={(e) => {
					// Many lines pasted into one line keep their separators.
					const t = e.clipboardData.getData("text");
					if (t.includes("\n")) {
						e.preventDefault();
						setText((prev) => `${prev} ${t.replace(/\s+/g, " ")}`.trim());
					}
				}}
				onFocus={() => onPinChange(true)}
				onBlur={() => onPinChange(false)}
				onKeyDown={(e) => {
					if (e.key === "Enter") submit();
					if (e.key === "Escape") {
						onDone();
						invoke("restore_foreground").catch(() => {});
					}
				}}
			/>
			<button type="button" className="home-icon-btn" aria-label="Open a .torrent file" title="Open a .torrent File" onClick={openTorrent}>
				<FileUp size={14} />
			</button>
			<button type="button" className="goals-btn primary" onClick={submit} disabled={!text.trim()}>
				Download
			</button>
		</div>
	);
}

/** The island's Downloads page (one of the pill's pages, next to Home,
 *  Calendar and Command Center): the sheets first (duplicate, new download,
 *  video quality), else the IDM-style manager (DownloadsManager.tsx) with
 *  the notices above its table. */
export function DownloadsPanel({
	dl,
	update,
	onPinChange,
	showSheet = true,
	onReview,
	onCycle
}: {
	dl: DownloadsApi;
	update: UpdateApi;
	onPinChange: (pinned: boolean) => void;
	/** Show the New Download / Duplicate sheet for waiting captures (a new
	 *  capture asks for it; opening the page yourself shows the list). */
	showSheet?: boolean;
	/** "Review" on the waiting notice: show the sheet again. */
	onReview?: () => void;
	/** Previous / next island view. */
	onCycle?: (direction: 1 | -1) => void;
}) {
	const { snap } = dl;
	const [adding, setAdding] = useState(false);
	const [message, setMessage] = useState("");
	const anyRecent = snap.items.some((d) => d.status === "done" && d.finishedMs != null && Date.now() - d.finishedMs < DONE_NOTICE_MS + 1000);
	const now = useClock(anyRecent);
	const items = useMemo(() => listedDownloads(snap.items), [snap.items]);
	const finished = recentlyFinished(snap.items, now).slice(0, 1);
	const u = update.status;
	const showUpdate = !!u && u.available && !u.skipped;
	const err = useCallback((m: string) => setMessage(m), []);
	const waiting = waitingDownloads(snap.items);

	// The video arrow's quality sheet is always what was just asked for.
	if (dl.grab) return <VideoSheet key={dl.grab.id} grab={dl.grab} dl={dl.actions} onPinChange={onPinChange} />;
	if (showSheet) {
		// A duplicate is asked about first (IDM order), one at a time.
		const dup = waiting.find((d) => d.duplicateOf != null);
		if (dup) {
			const existing = snap.items.find((d) => d.id === dup.duplicateOf) ?? null;
			return <DuplicateSheet key={dup.id} d={dup} existing={existing} dl={dl.actions} onPinChange={onPinChange} />;
		}
		if (waiting.length > 0) return <NewDownloadSheet waiting={waiting} dl={dl.actions} onPinChange={onPinChange} />;
	}

	const notices = (
		<>
			{waiting.length > 0 && (
				<div className="dlp-notice" role="status">
					<ArrowDownToLine size={15} />
					<span className="dlp-notice-text">
						<strong>{waiting.length === 1 ? `${waiting[0].fileName} is waiting` : `${waiting.length} downloads are waiting`}</strong>
						<span>Not started yet. Review to choose where they go.</span>
					</span>
					<button type="button" className="goals-btn primary" onClick={onReview}>
						Review
					</button>
					<button type="button" className="goals-btn" onClick={() => dl.confirmAll(false).catch((e) => err(String(e.message ?? e)))}>
						Later
					</button>
				</div>
			)}
			{snap.countdown != null && (
				<div className="dlp-notice alert" role="alert">
					<Timer size={15} />
					<span className="dlp-notice-text">
						<strong>
							{snap.after === "sleep" ? "Sleeping" : "Shutting down"} in {snap.countdown} s
						</strong>
						<span>The download queue finished.</span>
					</span>
					<button type="button" className="goals-btn primary" onClick={() => dl.cancelAfter().catch(() => {})}>
						Cancel
					</button>
				</div>
			)}

			{showUpdate && u && (
				<div className="dlp-notice">
					<RefreshCw size={15} />
					<span className="dlp-notice-text">
						<strong>DynIs {u.latest} is available</strong>
						<span>
							{u.download === "downloading"
								? `Downloading the update${u.progress != null ? ` · ${Math.round(u.progress * 100)}%` : ""}`
								: u.download === "ready"
									? "Ready to install. DynIs reopens after the update."
									: u.download === "installing"
										? "Installing…"
										: u.download === "failed"
											? (u.error ?? "The download failed. Try again.")
											: `You have ${u.current}.`}
						</span>
					</span>
					<button type="button" className="goals-btn primary" disabled={u.download === "installing"} onClick={() => update.install().catch((e) => err(String(e)))}>
						{u.download === "ready" ? "Install" : "Update"}
					</button>
					<button type="button" className="goals-btn" onClick={() => update.later().catch(() => {})}>
						Later
					</button>
					<button type="button" className="goals-btn" title="Skip This Version" onClick={() => update.skip().catch(() => {})}>
						Skip
					</button>
				</div>
			)}

			{snap.offers.slice(0, 1).map((o) => (
				<div key={o.id} className="dlp-notice">
					<Link2 size={15} />
					<span className="dlp-notice-text">
						<strong>Download {o.name}?</strong>
						<span>{o.kind === "magnet" ? "From the magnet link you copied" : "From the link you copied"}</span>
					</span>
					<button type="button" className="goals-btn" onClick={() => dl.dismissOffer(o.id).catch(() => {})}>
						Keep Copied
					</button>
					<button type="button" className="goals-btn primary" onClick={() => dl.acceptOffer(o.id).catch((e) => err(String(e.message ?? e)))}>
						Download
					</button>
				</div>
			))}

			{finished.map((d) => (
				<div key={d.id} className="dlp-notice done">
					<CircleCheck size={15} />
					<span className="dlp-notice-text">
						<strong>{d.fileName}</strong>
						<span>Downloaded · {formatBytes(d.size)}</span>
					</span>
					<button type="button" className="goals-btn primary" onClick={() => dl.open(d.id).catch((e) => err(String(e.message ?? e)))}>
						Open
					</button>
					<button type="button" className="goals-btn" onClick={() => dl.reveal(d.id).catch((e) => err(String(e.message ?? e)))}>
						Show in Folder
					</button>
				</div>
			))}

			{message && (
				<p className="dlp-message" role="status" onClick={() => setMessage("")}>
					{message}
				</p>
			)}
		</>
	);

	return (
		<DownloadsManager
			items={items}
			dl={dl.actions}
			adding={adding}
			onToggleAdd={() => setAdding(!adding)}
			addBox={<AddBox dl={dl.actions} onPinChange={onPinChange} onDone={() => setAdding(false)} onMessage={setMessage} />}
			notices={notices}
			onError={err}
			refresh={dl.snap.refresh ?? null}
			onCycle={onCycle}
		/>
	);
}

/** The hover card that grows out of the downloads bubble (like the goal
 *  card): every unfinished download (paused ones too) with controls, and a
 *  finished one for a few seconds. */
export function DownloadsPeek({ dl, onOpen }: { dl: DownloadsApi; onOpen: () => void }) {
	const [message, setMessage] = useState("");
	const anyRecent = dl.snap.items.some((d) => d.status === "done" && d.finishedMs != null && Date.now() - d.finishedMs < DONE_NOTICE_MS + 1000);
	const now = useClock(anyRecent);
	const items = sortForIsland(listedDownloads(dl.snap.items));
	const unfinished = items.filter((d) => d.status !== "done");
	const live = unfinished.slice(0, 4);
	const finished = recentlyFinished(dl.snap.items, now).slice(0, Math.max(0, 4 - live.length));
	const sum = bubbleSummary(dl.snap.items);
	const paused = unfinished.filter((d) => d.status === "paused" || d.status === "failed").length;
	const more = unfinished.length - live.length;
	return (
		<div className="dlp dl-peek" onClick={(e) => e.stopPropagation()}>
			<div className="dlp-head">
				<span className="dlp-title">
					<ArrowDownToLine size={14} />
					<span>Downloads</span>
					<span className="dlp-count">
						{sum.active > 0 ? `${sum.active} running` : ""}
						{sum.count - sum.active > 0 ? `${sum.active > 0 ? " · " : ""}${sum.count - sum.active} waiting` : ""}
						{paused > 0 ? `${sum.count > 0 ? " · " : ""}${paused} paused` : ""}
					</span>
				</span>
				<button type="button" className="goals-btn" onClick={onOpen}>
					Show All
				</button>
			</div>
			{message && (
				<p className="dlp-message" role="status" onClick={() => setMessage("")}>
					{message}
				</p>
			)}
			<div className="dlp-list">
				{live.length === 0 && finished.length === 0 ? (
					<div className="dlp-empty">
						<span>Nothing downloading.</span>
					</div>
				) : (
					[...live, ...finished].map((d) => <Row key={d.id} d={d} dl={dl.actions} onError={setMessage} detail={false} />)
				)}
				{more > 0 && (
					<button type="button" className="dlp-more" onClick={onOpen}>
						{more} more…
					</button>
				)}
			</div>
		</div>
	);
}
