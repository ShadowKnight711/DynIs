import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { EMPTY_DOWNLOADS, type DownloadsSnapshot, type NewLink, type RefreshCheck, type UpdateStatus, type VideoGrab } from "./downloads";

/** The DynIs Downloads list and its actions, kept live in every window. */
export function useDownloads() {
	const [snap, setSnap] = useState<DownloadsSnapshot>(EMPTY_DOWNLOADS);
	/** The video quality sheet, while open. */
	const [grab, setGrab] = useState<VideoGrab | null>(null);
	useEffect(() => {
		invoke<DownloadsSnapshot>("dl_snapshot")
			.then(setSnap)
			.catch(() => {});
		const un = listen<DownloadsSnapshot>("dl-changed", (e) => setSnap(e.payload));
		invoke<VideoGrab | null>("video_state")
			.then((g) => setGrab(g ?? null))
			.catch(() => {});
		const unGrab = listen<VideoGrab | null>("dl-video", (e) => setGrab(e.payload ?? null));
		return () => {
			un.then((f) => f());
			unGrab.then((f) => f());
		};
	}, []);

	const call = useCallback(async (cmd: string, args: Record<string, unknown> = {}) => {
		try {
			return await invoke(cmd, args);
		} catch (e) {
			throw new Error(String(e).replace(/^Error:\s*/, ""));
		}
	}, []);

	// The actions never change, so rows (memoised) don't re-render for them.
	const actions = useMemo(
		() => ({
			pause: (id: string) => call("dl_pause", { id }),
			resume: (id: string) => call("dl_resume", { id }),
			remove: (id: string, deleteFile = false) => call("dl_remove", { id, deleteFile }),
			redownload: (id: string) => call("dl_redownload", { id }),
			/** Refresh Download Link: wait for a new link (and open the page it came from). */
			refreshWait: (id: string, openPage: boolean) => call("dl_refresh_wait", { id, openPage }) as Promise<boolean>,
			refreshCancel: () => call("dl_refresh_cancel"),
			/** Is the new link the same file? Nothing changes yet. */
			refreshCheck: (id: string, link: NewLink) => call("dl_refresh_check", { id, link }) as Promise<RefreshCheck>,
			/** Uses the new link and carries on where it stopped. */
			refreshApply: (id: string, link: NewLink) => call("dl_refresh_apply", { id, link }),
			move: (id: string, delta: number) => call("dl_move", { id, delta }),
			/** Sets this download's cap in KB/s (null turns the limiter off). */
			setLimit: (id: string, kbps: number | null) => call("dl_set_limit", { id, kbps }),
			/** The one-tap limiter: on caps at the typed value, off = full speed. */
			toggleLimit: (id: string, on: boolean) => call("dl_toggle_limit", { id, on }),
			open: (id: string) => call("dl_open", { id }),
			reveal: (id: string) => call("dl_reveal", { id }),
			openFolder: () => call("dl_open_folder"),
			pauseAll: () => call("dl_pause_all"),
			resumeAll: () => call("dl_resume_all"),
			/** IDM's Start Queue: paused and failed downloads go back in the queue. */
			startQueue: () => call("dl_start_queue"),
			/** IDM's Stop Queue: waiting downloads are held, running ones finish. */
			stopQueue: () => call("dl_stop_queue"),
			clearFinished: () => call("dl_clear_finished"),
			addUrls: (text: string, folder?: string | null) => call("dl_add_urls", { text, start: true, folder: folder ?? null }) as Promise<string[]>,
			addTorrentFile: (path: string) => call("dl_add_torrent_file", { path }) as Promise<string>,
			selectFiles: (id: string, files: number[]) => call("dl_torrent_select", { id, files }),
			setAfter: (action: "nothing" | "sleep" | "shutdown") => call("dl_set_after", { action }),
			cancelAfter: () => call("dl_cancel_after"),
			/** The "new download" sheet: Download Now (start) or Later, with the name and folder as edited. */
			confirm: (id: string, start: boolean, name?: string | null, dir?: string | null, category?: string | null, description?: string | null) =>
				call("dl_confirm", { id, start, name: name ?? null, dir: dir ?? null, category: category ?? null, description: description ?? null }),
			/** The Duplicate Download sheet's answer. */
			resolveDuplicate: (id: string, choice: "number" | "overwrite" | "resume") => call("dl_resolve_duplicate", { id, choice }),
			/** The folder a category saves to (remembered, or Downloads\\<category>). */
			categoryFolder: (category: string | null) => call("dl_category_folder", { category }) as Promise<string>,
			confirmAll: (start: boolean) => call("dl_confirm_all", { start }),
			discard: (id: string) => call("dl_discard", { id }),
			/** Opens the quality sheet for a page (a video or song). */
			videoGrab: (url: string, title?: string | null) => call("video_grab", { url, title: title ?? null }),
			videoCancel: () => call("video_cancel"),
			videoInstall: () => call("video_tools_install"),
			videoPick: (option: string) => call("video_pick", { option }) as Promise<string>,
			acceptOffer: (id: string) => call("dl_offer_accept", { id }),
			dismissOffer: (id: string) => call("dl_offer_dismiss", { id })
		}),
		[call]
	);
	return useMemo(() => ({ snap, grab, ...actions, actions }), [snap, grab, actions]);
}

export type DownloadsApi = ReturnType<typeof useDownloads>;
/** Just the actions (a stable object), for memoised rows. */
export type DownloadActions = DownloadsApi["actions"];

/** The update checker's state (Settings → About and the island). */
export function useUpdateStatus() {
	const [status, setStatus] = useState<UpdateStatus | null>(null);
	useEffect(() => {
		invoke<UpdateStatus>("update_status")
			.then(setStatus)
			.catch(() => {});
		const un = listen<UpdateStatus>("update-status", (e) => setStatus(e.payload));
		return () => {
			un.then((f) => f());
		};
	}, []);
	return {
		status,
		check: () => invoke<UpdateStatus>("update_check").then(setStatus),
		install: () => invoke<string>("update_install"),
		later: () => invoke("update_later"),
		skip: () => invoke("update_skip"),
		openPage: () => invoke("update_open_page")
	};
}
