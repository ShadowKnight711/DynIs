// DynIs Downloads: the video quality sheet (IDM's "Download this video").
// Opened from the island's download glyph on what's playing, a pasted video
// page, or the browser extension's "Download Video with DynIs". The first
// time, it asks to fetch yt-dlp and ffmpeg. Enter downloads the highlighted
// row, Esc closes.

import { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AudioLines, Check, CircleAlert, Film, Link2, LockKeyhole, Music2, Wrench, X } from "lucide-react";
import type { QualityOption, VideoGrab } from "../downloads";
import type { DownloadActions } from "../useDownloads";

function optionIcon(o: QualityOption) {
	if (o.kind === "video") return Film;
	if (o.kind === "file") return Link2;
	return o.kind === "mp3" ? Music2 : AudioLines;
}

export function VideoSheet({ grab, dl, onPinChange }: { grab: VideoGrab; dl: DownloadActions; onPinChange: (pinned: boolean) => void }) {
	const [chosen, setChosen] = useState<string | null>(null);
	const [error, setError] = useState("");
	const busy = useRef(false);
	const options = grab.info?.options ?? [];
	const selected = chosen && options.some((o) => o.id === chosen) ? chosen : grab.preferred;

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
	const close = () => run(() => dl.videoCancel());
	const pick = (id: string | null) => id && run(() => dl.videoPick(id));
	const primary = () => {
		if (grab.state === "ready") pick(selected);
		else if (grab.state === "tools") run(() => dl.videoInstall());
		else if (grab.state === "error" || grab.state === "protected") close();
	};

	const keys = useRef({ primary, close, move: (_d: number) => {} });
	keys.current = {
		primary,
		close,
		move: (d: number) => {
			if (options.length === 0) return;
			const i = Math.max(0, options.findIndex((o) => o.id === selected));
			setChosen(options[(i + d + options.length) % options.length].id);
		}
	};
	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			// A focused button answers Enter itself (Cancel stays Cancel).
			const t = e.target as HTMLElement | null;
			if (e.key === "Enter" && t && (t.tagName === "BUTTON" || t.tagName === "SELECT" || t.tagName === "A")) return;
			if (e.key === "Enter" && !e.isComposing) {
				e.preventDefault();
				keys.current.primary();
			} else if (e.key === "Escape") {
				e.preventDefault();
				keys.current.close();
			} else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
				e.preventDefault();
				e.stopPropagation();
				keys.current.move(e.key === "ArrowDown" ? 1 : -1);
			}
		};
		// Capture: the island's own arrow keys switch pages; here they move the choice.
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

	const title = grab.title || grab.info?.title || "Video";
	return (
		<div className="dl-sheet vs" role="dialog" aria-modal="true" aria-labelledby="vs-title" onClick={(e) => e.stopPropagation()}>
			<div className="vs-head">
				{grab.info?.thumbnail ? (
					<img className="vs-thumb" src={grab.info.thumbnail} alt="" draggable={false} onError={(e) => (e.currentTarget.style.visibility = "hidden")} />
				) : (
					<span className="vs-thumb vs-thumb-empty" aria-hidden="true">
						<Film size={20} />
					</span>
				)}
				<span className="vs-head-text">
					<span id="vs-title" className="dl-sheet-title vs-title" title={title}>
						{title}
					</span>
					<span className="dl-sheet-meta">{grab.state === "ready" ? "Choose a quality" : (grab.info?.site ?? "")}</span>
				</span>
				<button type="button" className="home-icon-btn dl-sheet-close" aria-label="Close" title="Close" onClick={close}>
					<X size={14} />
				</button>
			</div>

			{grab.state === "protected" && (
				<div className="vs-state" role="status">
					<LockKeyhole size={22} aria-hidden="true" />
					<strong>Protected, can't download</strong>
					<span>This site protects its videos and songs (DRM).</span>
				</div>
			)}

			{grab.state === "tools" && (
				<div className="vs-state" role="status">
					<Wrench size={22} aria-hidden="true" />
					<strong>Video downloads need yt-dlp + ffmpeg</strong>
					<span>About 100 MB, fetched once from their official releases and checked. Download?</span>
				</div>
			)}

			{grab.state === "installing" && (
				<div className="vs-state" role="status" aria-live="polite">
					<strong>Getting yt-dlp and ffmpeg…</strong>
					<span className="vs-bar" aria-hidden="true">
						<span style={{ transform: `scaleX(${grab.progress ?? 0})` }} />
					</span>
					<span>{Math.round((grab.progress ?? 0) * 100)}%</span>
				</div>
			)}

			{grab.state === "loading" && (
				<div className="vs-state" role="status" aria-live="polite">
					<span className="vs-spinner" aria-hidden="true" />
					<span>Reading the page…</span>
				</div>
			)}

			{grab.state === "error" && (
				<div className="vs-state" role="alert">
					<CircleAlert size={22} aria-hidden="true" />
					<strong>Can't download this</strong>
					<span>{grab.error}</span>
				</div>
			)}

			{grab.state === "ready" && (
				<ul className="vs-list" role="listbox" tabIndex={0} aria-label="Quality, use the arrow keys" aria-activedescendant={selected ? `vs-${selected}` : undefined}>
					{options.map((o) => (
						<OptionRow key={o.id} o={o} selected={o.id === selected} onSelect={() => setChosen(o.id)} onPick={() => pick(o.id)} />
					))}
				</ul>
			)}

			{error && (
				<p className="dl-sheet-error" role="alert">
					{error}
				</p>
			)}

			<div className="dl-sheet-actions">
				{grab.state !== "error" && grab.state !== "protected" && (
					<button type="button" className="goals-btn" onClick={close} title={grab.state === "installing" ? "The download keeps going" : undefined}>
						{grab.state === "installing" ? "Hide" : "Cancel"}
					</button>
				)}
				<span className="dl-sheet-spacer" />
				{grab.state === "tools" && (
					<button type="button" className="goals-btn primary" onClick={primary}>
						Download
					</button>
				)}
				{grab.state === "ready" && (
					<button type="button" className="goals-btn primary" onClick={primary} disabled={!selected}>
						Download
					</button>
				)}
				{(grab.state === "error" || grab.state === "protected") && (
					<button type="button" className="goals-btn primary" onClick={close}>
						OK
					</button>
				)}
			</div>
		</div>
	);
}

const OptionRow = memo(function OptionRow({ o, selected, onSelect, onPick }: { o: QualityOption; selected: boolean; onSelect: () => void; onPick: () => void }) {
	const Icon = optionIcon(o);
	return (
		<li
			id={`vs-${o.id}`}
			role="option"
			aria-selected={selected}
			className={`vs-row${selected ? " selected" : ""}`}
			onClick={onSelect}
			onDoubleClick={onPick}
		>
			<Icon size={15} aria-hidden="true" />
			<span className="vs-label">{o.label}</span>
			<span className="vs-detail">{o.detail}</span>
			<Check size={14} className="vs-check" aria-hidden="true" />
		</li>
	);
});
