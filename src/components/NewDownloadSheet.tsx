// DynIs Downloads: the "new download" sheet (IDM's Download File Info). A
// captured download waits here for Start Download, Download Later or Cancel,
// with its link, category, where it's saved and a description. Several in a
// row stack, with Download All. Enter = Start Download (All), Esc = Cancel.
// Turned off with Settings → Downloads → Ask Before Downloading.

import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Copy, File, FileArchive, FileAudio, FileText, FileVideo, Folder, LoaderCircle, Magnet, Package, Plus, X } from "lucide-react";
import {
	categoryList,
	cleanCategory,
	DL_KEYS,
	formatBytes,
	joinSavePath,
	splitSavePath,
	withCategoryFolder,
	type DownloadItem
} from "../downloads";
import type { DownloadActions } from "../useDownloads";

export function fileIcon(d: Pick<DownloadItem, "category" | "torrent">) {
	if (d.torrent) return Magnet;
	switch (d.category) {
		case "Videos":
			return FileVideo;
		case "Music":
			return FileAudio;
		case "Compressed":
			return FileArchive;
		case "Programs":
			return Package;
		case "Documents":
			return FileText;
		default:
			return File;
	}
}

/** "Getting size…" while the server is asked, then the size (or "Unknown size"). */
export function sizeLabel(d: Pick<DownloadItem, "size" | "torrent" | "checking">): string {
	if (d.size && d.size > 0) return formatBytes(d.size);
	if (d.torrent) return d.torrent.fetching ? "Getting size…" : "Size known once the torrent connects";
	return d.checking ? "Getting size…" : "Unknown size";
}

/** The last two parts of a folder, for a one-line label. */
export function shortFolder(dir: string): string {
	const parts = dir.split(/[\\/]+/).filter(Boolean);
	return parts.length <= 2 ? dir : `…\\${parts.slice(-2).join("\\")}`;
}

async function pickFolder(current: string): Promise<string | null> {
	const { open } = await import("@tauri-apps/plugin-dialog");
	const picked = await open({ title: "Save to", directory: true, multiple: false, defaultPath: current });
	return typeof picked === "string" ? picked : null;
}

function readSetting(key: string): string | null {
	try {
		return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
	} catch {
		return null;
	}
}

function saveSetting(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		/* ignore */
	}
	invoke("save_setting", { key, value }).catch(() => {});
}

/** What the sheet sends for one download, from its form. */
interface Form {
	category: string;
	savePath: string;
	remember: boolean;
	description: string;
	/** The user typed in Save As (a category change then keeps the folder). */
	pathEdited: boolean;
}

function initialForm(d: DownloadItem): Form {
	return {
		category: d.category || (d.torrent ? "Torrents" : "General"),
		savePath: joinSavePath(d.dir, d.fileName),
		remember: false,
		description: d.description ?? "",
		pathEdited: false
	};
}

export function NewDownloadSheet({
	waiting,
	dl,
	onPinChange
}: {
	waiting: DownloadItem[];
	dl: DownloadActions;
	onPinChange: (pinned: boolean) => void;
}) {
	const [forms, setForms] = useState<Record<string, Form>>({});
	const [error, setError] = useState("");
	// Select None in a torrent's file list: nothing ticked yet (the server
	// keeps at least one, so this lives here until a file is ticked).
	const [noFiles, setNoFiles] = useState(false);
	const busy = useRef(false);
	const single = waiting.length === 1 ? waiting[0] : null;
	const singleId = single?.id;
	useEffect(() => setNoFiles(false), [singleId]);

	const run = async (f: () => Promise<unknown>) => {
		if (busy.current) return;
		busy.current = true;
		setError("");
		try {
			await f();
		} catch (e) {
			setError(String((e as Error).message ?? e));
		} finally {
			busy.current = false;
		}
	};

	// One download's answer, with what was changed in its form.
	const answerOne = async (d: DownloadItem, start: boolean) => {
		if (noFiles && d.torrent && waiting.length === 1) throw new Error("Tick at least one file to download.");
		const f = forms[d.id];
		if (!f) return dl.confirm(d.id, start);
		const { dir, name } = splitSavePath(f.savePath);
		if (!dir || !/^[A-Za-z]:[\\/]|^\\\\/.test(dir)) throw new Error("Save As needs a full path, like C:\\Downloads\\file.zip.");
		if (!name) throw new Error("Save As needs a file name.");
		if (f.remember && f.category !== "General") {
			saveSetting(DL_KEYS.categoryFolders, withCategoryFolder(readSetting(DL_KEYS.categoryFolders), f.category, dir));
		}
		return dl.confirm(d.id, start, name, dir, f.category === "General" ? "" : f.category, f.description);
	};
	const answer = (d: DownloadItem, start: boolean) => run(() => answerOne(d, start));
	const cancel = (d: DownloadItem) => run(() => dl.discard(d.id));
	const all = (start: boolean) =>
		run(async () => {
			for (const d of waiting) if (forms[d.id]) await answerOne(d, start);
			await dl.confirmAll(start);
		});
	const cancelAll = () => run(async () => Promise.all(waiting.map((d) => dl.discard(d.id))));

	// Enter and Esc work anywhere in the sheet (the island has focus while it shows).
	const keys = useRef({ now: () => {}, cancel: () => {} });
	keys.current = single ? { now: () => answer(single, true), cancel: () => cancel(single) } : { now: () => all(true), cancel: cancelAll };
	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			// A focused button, menu or link answers Enter itself (Cancel stays Cancel).
			const t = e.target as HTMLElement | null;
			if (e.key === "Enter" && t && (t.tagName === "BUTTON" || t.tagName === "SELECT" || t.tagName === "A")) return;
			if (e.key === "Enter" && !e.isComposing) {
				e.preventDefault();
				keys.current.now();
			} else if (e.key === "Escape") {
				e.preventDefault();
				keys.current.cancel();
			}
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, []);

	useEffect(() => {
		onPinChange(true);
		return () => {
			onPinChange(false);
			invoke("restore_foreground").catch(() => {});
		};
	}, [onPinChange]);

	return (
		<div className="dl-sheet" role="dialog" aria-modal="true" aria-labelledby="dl-sheet-title" onClick={(e) => e.stopPropagation()}>
			<div className="dl-sheet-head">
				<span id="dl-sheet-title" className="dl-sheet-title">
					{single ? "New Download" : `${waiting.length} New Downloads`}
				</span>
				<span className="dl-sheet-spacer" />
				{/* Closing keeps everything for later (paused in the list), so
				    the sheet can never be stuck in front of new captures. */}
				<button
					type="button"
					className="home-icon-btn dl-sheet-close"
					aria-label="Close and keep for later"
					title="Close (Keep for Later)"
					onClick={single ? () => answer(single, false) : () => all(false)}
				>
					<X size={14} />
				</button>
			</div>
			{single ? (
				<FileInfo
					d={single}
					form={forms[single.id] ?? initialForm(single)}
					onForm={(f) => setForms((prev) => ({ ...prev, [single.id]: f }))}
					dl={dl}
					onError={setError}
				/>
			) : null}
			{single?.torrent ? <TorrentPicker d={single} dl={dl} onError={setError} none={noFiles} onNone={setNoFiles} /> : null}
			{single ? null : (
				<ul className="dl-sheet-list">
					{waiting.map((d) => (
						<StackRow key={d.id} d={d} onNow={() => answer(d, true)} onLater={() => answer(d, false)} onCancel={() => cancel(d)} />
					))}
				</ul>
			)}
			{error && (
				<p className="dl-sheet-error" role="alert">
					{error}
				</p>
			)}
			<div className="dl-sheet-actions">
				<button type="button" className="goals-btn" onClick={single ? () => cancel(single) : cancelAll}>
					{single ? "Cancel" : "Cancel All"}
				</button>
				<span className="dl-sheet-spacer" />
				<button type="button" className="goals-btn" onClick={single ? () => answer(single, false) : () => all(false)}>
					Download Later
				</button>
				<button type="button" className="goals-btn primary" onClick={single ? () => answer(single, true) : () => all(true)}>
					{single ? "Start Download" : "Download All"}
				</button>
			</div>
		</div>
	);
}

/** IDM's Download File Info, one download: link, category, Save As, description. */
function FileInfo({
	d,
	form,
	onForm,
	dl,
	onError
}: {
	d: DownloadItem;
	form: Form;
	onForm: (f: Form) => void;
	dl: DownloadActions;
	onError: (m: string) => void;
}) {
	const Icon = fileIcon({ category: form.category === "General" ? null : form.category, torrent: d.torrent });
	const [categories, setCategories] = useState(() => categoryList(readSetting(DL_KEYS.customCategories)));
	const [adding, setAdding] = useState<string | null>(null);
	const [copied, setCopied] = useState(false);
	const { dir } = splitSavePath(form.savePath);
	// The latest form, for async folder lookups that finish after more edits.
	const formRef = useRef(form);
	formRef.current = form;

	const takeFocus = (el: HTMLElement) => {
		invoke("focus_island")
			.catch(() => {})
			.finally(() => setTimeout(() => el.focus(), 30));
	};

	const chooseCategory = (category: string) => {
		const name = splitSavePath(formRef.current.savePath).name;
		onForm({ ...formRef.current, category });
		if (formRef.current.pathEdited) return;
		dl.categoryFolder(category === "General" ? null : category)
			.then((folder) => {
				if (formRef.current.category === category && !formRef.current.pathEdited) onForm({ ...formRef.current, savePath: joinSavePath(folder, name) });
			})
			.catch(() => {});
	};

	const addCategory = () => {
		const name = cleanCategory(adding ?? "");
		setAdding(null);
		if (!name) return;
		if (!categories.some((c) => c.toLowerCase() === name.toLowerCase())) {
			const custom = categories.slice(7).concat(name);
			saveSetting(DL_KEYS.customCategories, JSON.stringify(custom));
			setCategories(categoryList(JSON.stringify(custom)));
		}
		chooseCategory(categories.find((c) => c.toLowerCase() === name.toLowerCase()) ?? name);
	};

	const copyUrl = () => {
		navigator.clipboard
			?.writeText(d.url)
			.then(() => {
				setCopied(true);
				setTimeout(() => setCopied(false), 1500);
			})
			.catch(() => {});
	};

	return (
		<div className="dl-info">
			<div className="dl-info-fields">
				<label className="dl-info-row">
					<span className="dl-info-label">URL</span>
					<input className="dl-info-input dl-info-url" value={d.url} readOnly title={d.url} aria-label="Link" onFocus={(e) => e.currentTarget.select()} />
					<button type="button" className="home-icon-btn dl-info-btn" onClick={copyUrl} aria-label={copied ? "Link copied" : "Copy link"} title={copied ? "Copied" : "Copy link"}>
						<Copy size={13} />
					</button>
				</label>
				<div className="dl-info-row">
					<label className="dl-info-label" htmlFor="dl-info-category">
						Category
					</label>
					{adding === null ? (
						<>
							<select id="dl-info-category" className="dl-info-input dl-info-select" value={form.category} onChange={(e) => chooseCategory(e.target.value)}>
								{categories.map((c) => (
									<option key={c} value={c}>
										{c}
									</option>
								))}
							</select>
							<button type="button" className="home-icon-btn dl-info-btn" onClick={() => setAdding("")} aria-label="Add a category" title="Add a category">
								<Plus size={14} />
							</button>
						</>
					) : (
						<>
							<input
								className="dl-info-input"
								autoFocus
								placeholder="New category"
								aria-label="New category name"
								value={adding}
								maxLength={40}
								onChange={(e) => setAdding(e.target.value)}
								onKeyDown={(e) => {
									if (e.key === "Enter") {
										e.preventDefault();
										e.stopPropagation();
										addCategory();
									} else if (e.key === "Escape") {
										e.preventDefault();
										e.stopPropagation();
										setAdding(null);
									}
								}}
							/>
							<button type="button" className="goals-btn" onClick={addCategory}>
								Add
							</button>
						</>
					)}
				</div>
				<div className="dl-info-row">
					<label className="dl-info-label" htmlFor="dl-info-save">
						Save As
					</label>
					<input
						id="dl-info-save"
						className="dl-info-input"
						value={form.savePath}
						spellCheck={false}
						title={form.savePath}
						onChange={(e) => onForm({ ...form, savePath: e.target.value, pathEdited: true })}
						onPointerDown={(e) => {
							e.stopPropagation();
							takeFocus(e.currentTarget);
						}}
					/>
					<button
						type="button"
						className="home-icon-btn dl-info-btn"
						aria-label="Choose a folder"
						title="Choose a folder"
						onClick={() =>
							pickFolder(dir)
								.then((p) => p && onForm({ ...formRef.current, savePath: joinSavePath(p, splitSavePath(formRef.current.savePath).name), pathEdited: true }))
								.catch((e) => onError(String(e)))
						}
					>
						…
					</button>
				</div>
				<label className="dl-info-check">
					<input type="checkbox" checked={form.remember} disabled={form.category === "General"} onChange={(e) => onForm({ ...form, remember: e.target.checked })} />
					<span>
						Remember this path for {form.category === "General" ? "a category" : <strong>{form.category}</strong>}
						<span className="dl-info-path" title={dir}>
							{shortFolder(dir)}
						</span>
					</span>
				</label>
				<label className="dl-info-row">
					<span className="dl-info-label">Description</span>
					<input
						className="dl-info-input"
						value={form.description}
						maxLength={500}
						placeholder="Optional"
						onChange={(e) => onForm({ ...form, description: e.target.value })}
						onPointerDown={(e) => {
							e.stopPropagation();
							takeFocus(e.currentTarget);
						}}
					/>
				</label>
			</div>
			<div className="dl-info-file" aria-label={`${d.fileName}, ${sizeLabel(d)}`}>
				<span className="dl-sheet-icon" aria-hidden="true">
					<Icon size={26} strokeWidth={1.6} />
				</span>
				<span className="dl-info-size">{sizeLabel(d)}</span>
			</div>
		</div>
	);
}

/** Like uTorrent's Add Torrent: what's inside (fetched from peers for a magnet)
 *  and which files to get. Unticked files are never downloaded. */
export function TorrentPicker({
	d,
	dl,
	onError,
	none = false,
	onNone = () => {}
}: {
	d: DownloadItem;
	dl: DownloadActions;
	onError: (m: string) => void;
	/** Select None was pressed: show every file unticked. */
	none?: boolean;
	onNone?: (none: boolean) => void;
}) {
	const t = d.torrent;
	if (!t) return null;
	if (t.files.length === 0) {
		return (
			<div className="dl-pick" aria-live="polite">
				{t.fetchError ? (
					<p className="dl-pick-note">Couldn't get the file list: {t.fetchError}. You can still start it and choose files later in Downloads.</p>
				) : t.fetching ? (
					<p className="dl-pick-note">
						<LoaderCircle size={13} className="dl-pick-spin" aria-hidden="true" /> Getting the file list from peers…
					</p>
				) : (
					<p className="dl-pick-note">The file list shows once the torrent connects.</p>
				)}
			</div>
		);
	}
	const chosen = none ? [] : t.files.filter((f) => f.selected);
	const total = chosen.reduce((n, f) => n + f.size, 0);
	const all = t.files.reduce((n, f) => n + f.size, 0);
	const pick = (next: number[]) => {
		if (next.length === 0) {
			onError("Keep at least one file.");
			return;
		}
		onError("");
		onNone(false);
		dl.selectFiles(d.id, next).catch((e) => onError(String(e.message ?? e)));
	};
	const toggle = (index: number) =>
		pick(none ? [index] : t.files.filter((f) => (f.index === index ? !f.selected : f.selected)).map((f) => f.index));
	const multi = t.files.length > 1;
	return (
		<div className="dl-pick">
			<div className="dl-pick-head">
				<Folder size={13} aria-hidden="true" />
				<span className="dl-pick-title" title={d.fileName}>
					{multi ? d.fileName : "1 file"}
				</span>
				<span className="dl-pick-sum">
					{chosen.length} of {t.files.length} · {formatBytes(total)}
					{total !== all ? ` of ${formatBytes(all)}` : ""}
				</span>
				{multi && (
					<>
						<button type="button" className="dl-sheet-link" onClick={() => pick(t.files.map((f) => f.index))} disabled={chosen.length === t.files.length}>
							Select All
						</button>
						<button type="button" className="dl-sheet-link" onClick={() => onNone(true)} disabled={chosen.length === 0}>
							Select None
						</button>
					</>
				)}
			</div>
			<ul className="dl-pick-list" aria-label="Files in this torrent">
				{t.files.slice(0, 500).map((f) => (
					<li key={f.index}>
						<label>
							<input type="checkbox" checked={!none && f.selected} disabled={!multi} onChange={() => toggle(f.index)} />
							<span className="dl-file-name" title={f.name}>
								{f.name}
							</span>
							<span className="dl-file-size">{formatBytes(f.size)}</span>
						</label>
					</li>
				))}
			</ul>
		</div>
	);
}

const StackRow = memo(function StackRow({ d, onNow, onLater, onCancel }: { d: DownloadItem; onNow: () => void; onLater: () => void; onCancel: () => void }) {
	const Icon = fileIcon(d);
	return (
		<li className="dl-sheet-row">
			<Icon size={16} strokeWidth={1.8} aria-hidden="true" />
			<span className="dl-sheet-row-text">
				<span className="dl-sheet-row-name" title={d.fileName}>
					{d.fileName}
				</span>
				<span className="dl-sheet-meta">
					{sizeLabel(d)}
					{d.category ? ` · ${d.category}` : ""}
				</span>
			</span>
			<button type="button" className="dl-sheet-link" onClick={onLater} aria-label={`Download ${d.fileName} later`}>
				Later
			</button>
			<button type="button" className="dl-sheet-link strong" onClick={onNow} aria-label={`Download ${d.fileName} now`}>
				Now
			</button>
			<button type="button" className="home-icon-btn" onClick={onCancel} aria-label={`Cancel ${d.fileName}`} title="Cancel">
				<X size={13} />
			</button>
		</li>
	);
});
