// DynIs Downloads: IDM's "Duplicate download link" sheet. A new link that is
// already in the list (or whose file is already in the folder) waits here:
// add it with a numbered name, add it and overwrite, or show / resume the
// one you have. "Remember" stores the choice (Settings → Downloads → Duplicate
// Links). Enter = OK, Esc = Cancel, arrow keys move between the choices.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Files, X } from "lucide-react";
import { DL_KEYS, type DownloadItem, type DuplicateChoice } from "../downloads";
import type { DownloadActions } from "../useDownloads";

export const DUPLICATE_CHOICES: { id: DuplicateChoice; label: string }[] = [
	{ id: "number", label: "Add the duplicate with a numbered file name" },
	{ id: "overwrite", label: "Add the duplicate and overwrite the existing file" },
	{ id: "resume", label: "If the existing file is complete, show it; otherwise resume it" }
];

export function DuplicateSheet({
	d,
	existing,
	dl,
	onPinChange
}: {
	d: DownloadItem;
	/** The download it repeats, when that is in the list. */
	existing: DownloadItem | null;
	dl: DownloadActions;
	onPinChange: (pinned: boolean) => void;
}) {
	const [choice, setChoice] = useState<DuplicateChoice>("number");
	const [remember, setRemember] = useState(false);
	const [error, setError] = useState("");
	const busy = useRef(false);
	// "Resume" needs a download in the list to resume or show.
	const choices = DUPLICATE_CHOICES.filter((c) => c.id !== "resume" || !!existing);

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
	const ok = () =>
		run(async () => {
			if (remember) {
				try {
					localStorage.setItem(DL_KEYS.duplicate, choice);
				} catch {
					/* ignore */
				}
				await invoke("save_setting", { key: DL_KEYS.duplicate, value: choice }).catch(() => {});
			}
			await dl.resolveDuplicate(d.id, choice);
		});
	const cancel = () => run(() => dl.discard(d.id));

	const keys = useRef({ ok, cancel, move: (_n: number) => {} });
	keys.current = {
		ok,
		cancel,
		move: (n: number) => {
			const i = Math.max(0, choices.findIndex((c) => c.id === choice));
			setChoice(choices[(i + n + choices.length) % choices.length].id);
		}
	};
	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			const t = e.target as HTMLElement | null;
			if (e.key === "Enter" && t && (t.tagName === "BUTTON" || t.tagName === "SELECT" || t.tagName === "A")) return;
			if (e.key === "Enter" && !e.isComposing) {
				e.preventDefault();
				keys.current.ok();
			} else if (e.key === "Escape") {
				e.preventDefault();
				keys.current.cancel();
			} else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
				// Capture: the island's own arrow keys switch pages.
				e.preventDefault();
				e.stopPropagation();
				keys.current.move(e.key === "ArrowDown" ? 1 : -1);
			}
		};
		window.addEventListener("keydown", onKey, true);
		return () => window.removeEventListener("keydown", onKey, true);
	}, []);

	useEffect(() => {
		onPinChange(true);
		return () => {
			onPinChange(false);
			invoke("restore_foreground").catch(() => {});
		};
	}, [onPinChange]);

	return (
		<div className="dl-sheet" role="dialog" aria-modal="true" aria-labelledby="dup-title" aria-describedby="dup-desc" onClick={(e) => e.stopPropagation()}>
			<div className="dl-sheet-head dup-head">
				<span className="dl-sheet-icon dup-icon" aria-hidden="true">
					<Files size={22} strokeWidth={1.6} />
				</span>
				<span className="vs-head-text">
					<span id="dup-title" className="dl-sheet-title">
						Duplicate Download
					</span>
					<span id="dup-desc" className="dl-sheet-meta">
						{existing ? `"${existing.fileName}" is already in your downloads.` : `A file named "${d.fileName}" is already in that folder.`}
					</span>
				</span>
				<button type="button" className="home-icon-btn dl-sheet-close" aria-label="Close" title="Close" onClick={cancel}>
					<X size={14} />
				</button>
			</div>
			<input className="dl-info-input dl-info-url" value={d.url} readOnly title={d.url} aria-label="Link" onFocus={(e) => e.currentTarget.select()} />
			<div className="dup-choices" role="radiogroup" aria-label="What to do">
				{choices.map((c) => (
					<label key={c.id} className={`dup-choice${choice === c.id ? " selected" : ""}`}>
						<input type="radio" name="dup-choice" value={c.id} checked={choice === c.id} onChange={() => setChoice(c.id)} />
						<span>{c.label}</span>
					</label>
				))}
			</div>
			<label className="dl-info-check">
				<input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
				<span>Remember my choice and don't ask again</span>
			</label>
			{error && (
				<p className="dl-sheet-error" role="alert">
					{error}
				</p>
			)}
			<div className="dl-sheet-actions">
				<span className="dl-sheet-spacer" />
				<button type="button" className="goals-btn" onClick={cancel}>
					Cancel
				</button>
				<button type="button" className="goals-btn primary" onClick={ok}>
					OK
				</button>
			</div>
		</div>
	);
}
