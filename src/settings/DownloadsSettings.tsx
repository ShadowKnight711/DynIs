import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
	ArrowDown,
	ArrowUp,
	CalendarClock,
	BellRing,
	ClipboardList,
	Film,
	MessageSquareMore,
	MonitorPlay,
	ExternalLink,
	FileType,
	FolderOpen,
	FolderTree,
	Gauge,
	Globe,
	Layers,
	Link2,
	ListOrdered,
	Magnet,
	Share2,
	Pause,
	Play,
	Power,
	RefreshCw,
	Trash2,
	X,
	Files
} from "lucide-react";
import { SettingRow } from "./SettingRow";
import { LimitControl, SegmentBar } from "../components/DownloadsPanel";
import { useDownloads } from "../useDownloads";
import { useSettingsSync } from "../hooks/useSettingsSync";
import {
	DL_KEYS,
	filterDownloads,
	formatBytes,
	parseLinks,
	percentOf,
	statusLine,
	type DownloadFilter,
	type DownloadItem
} from "../downloads";

function save(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		/* ignore */
	}
	invoke("save_setting", { key, value }).catch(() => {});
}

function stored(key: string): string | null {
	try {
		return localStorage.getItem(key);
	} catch {
		return null;
	}
}

const DEFAULT_TYPES =
	"3gp 7z aac ace aif apk appimage arj asf avi bin bz2 deb dmg doc docx epub exe flac gz gzip img iso jar m4a m4v mkv mov mp3 mp4 mpe mpeg mpg msi msix msu ogg ogv opus pdf pps ppt pptx r0* r1* rar rm rmvb rpm sit sitx tar tgz tif tiff torrent vob wav webm wma wmv xls xlsx xz z zip zst";

/** The engine's settings, read like the backend reads them (with its defaults). */
function useDlSettings() {
	const read = (get: (k: string) => string | null) => ({
		connections: get(DL_KEYS.connections) && get(DL_KEYS.connections) !== "auto" ? String(Number(get(DL_KEYS.connections)) || 8) : "auto",
		categories: get(DL_KEYS.categories) !== "false",
		folder: get(DL_KEYS.folder) ?? "",
		maxActive: Number(get(DL_KEYS.maxActive)) || 3,
		limitOn: get(DL_KEYS.limitOn) === "true",
		limit: Number(get(DL_KEYS.limit)) || 1024,
		clipboard: get(DL_KEYS.clipboard) !== "false",
		types: get(DL_KEYS.types) || DEFAULT_TYPES,
		takeover: get(DL_KEYS.takeover) !== "false",
		ask: get(DL_KEYS.ask) !== "false",
		duplicate: get(DL_KEYS.duplicate) || "ask",
		videoOffer: get(DL_KEYS.videoOffer) !== "false",
		videoBubble: get(DL_KEYS.videoBubble) === "true",
		pill: get(DL_KEYS.pill) === "speed" || get(DL_KEYS.pill) === "ring" ? (get(DL_KEYS.pill) as string) : "eta",
		videoQuality: get(DL_KEYS.videoQuality) || "best",
		schedOn: get(DL_KEYS.schedOn) === "true",
		schedStart: get(DL_KEYS.schedStart) || "02:00",
		schedStop: get(DL_KEYS.schedStop) || "07:00",
		seed: get(DL_KEYS.seed) !== "false",
		seedRatio: get(DL_KEYS.seedRatio) || "1.0",
		torrentUpload: Number(get(DL_KEYS.torrentUpload)) || 0,
		// On unless turned off (2.5.0).
		torrentHandler: get(DL_KEYS.torrentHandler) !== "false"
	});
	const [s, setS] = useState(() => read(stored));
	useEffect(() => {
		invoke<Record<string, unknown>>("load_settings")
			.then((all) => setS(read((k) => (all?.[k] != null ? String(all[k]) : stored(k)))))
			.catch(() => {});
		// eslint-disable-next-line react-hooks/exhaustive-deps
	}, []);
	const refresh = () => setS(read(stored));
	useSettingsSync(Object.fromEntries(Object.values(DL_KEYS).map((k) => [k, refresh])));
	const set = (key: string, value: string) => {
		save(key, value);
		refresh();
	};
	return { s, set };
}

function toggle(checked: boolean, onChange: () => void, label: string) {
	return (
		<label className="toggle-switch">
			<input type="checkbox" checked={checked} onChange={onChange} aria-label={label} />
			<span className="slider"></span>
		</label>
	);
}

/** Settings → Downloads: DynIs's own download manager (history and settings). */
export function DownloadsSettings() {
	const dl = useDownloads();
	const { s, set } = useDlSettings();
	const [filter, setFilter] = useState<DownloadFilter>("all");
	const [query, setQuery] = useState("");
	const [links, setLinks] = useState("");
	const [message, setMessage] = useState("");
	const [types, setTypes] = useState(s.types);
	useEffect(() => setTypes(s.types), [s.types]);

	const list = useMemo(() => filterDownloads(dl.snap.items, filter, query), [dl.snap.items, filter, query]);
	const counts = useMemo(
		() => ({
			all: filterDownloads(dl.snap.items, "all").length,
			active: filterDownloads(dl.snap.items, "active").length,
			done: filterDownloads(dl.snap.items, "done").length,
			failed: filterDownloads(dl.snap.items, "failed").length
		}),
		[dl.snap.items]
	);
	const fail = (e: unknown) => setMessage(String((e as Error)?.message ?? e));

	const addLinks = async () => {
		const found = parseLinks(links);
		if (found.length === 0) {
			setMessage("Paste one or more http(s) or magnet links.");
			return;
		}
		try {
			await dl.addUrls(found.join("\n"));
			setLinks("");
			setMessage(found.length === 1 ? "Added 1 download." : `Added ${found.length} downloads.`);
		} catch (e) {
			fail(e);
		}
	};

	const chooseFolder = async () => {
		try {
			const { open } = await import("@tauri-apps/plugin-dialog");
			const picked = await open({ title: "Choose where downloads go", directory: true, multiple: false });
			if (typeof picked === "string") set(DL_KEYS.folder, picked);
		} catch (e) {
			fail(e);
		}
	};

	const remove = async (d: DownloadItem) => {
		if (d.status === "done" && d.exists) {
			const { ask } = await import("@tauri-apps/plugin-dialog");
			const del = await ask(`Also delete "${d.fileName}" from your PC? This can't be undone.`, {
				title: "Remove Download",
				kind: "warning",
				okLabel: "Delete File",
				cancelLabel: "Keep File"
			});
			await dl.remove(d.id, del).catch(fail);
		} else {
			await dl.remove(d.id).catch(fail);
		}
	};

	const after = dl.snap.after;

	return (
		<>
			<div className="setting-group-label">Add Downloads</div>
			<div className="setting-group setting-group--padded dls-add">
				<textarea
					className="settings-input dls-links"
					value={links}
					placeholder={"Paste links or magnet links, one per line"}
					aria-label="Links to download"
					spellCheck={false}
					onChange={(e) => setLinks(e.target.value)}
				/>
				<div className="dls-add-actions">
					<span className="setting-desc">Saved to {s.categories ? "the category folders in " : ""}{dl.snap.defaultFolder || "Downloads"}</span>
					<button type="button" className="settings-button primary" onClick={addLinks} disabled={!links.trim()}>
						<Link2 size={13} /> Download
					</button>
				</div>
			</div>
			{message && (
				<p className="setting-note" role="status">
					{message}
				</p>
			)}

			<div className="setting-group-label setting-group-label--spaced dls-list-head">
				<span>Downloads</span>
				<span className="dls-head-actions">
					<button type="button" className="settings-button" onClick={() => dl.resumeAll().catch(fail)}>
						<Play size={12} /> Resume All
					</button>
					<button type="button" className="settings-button" onClick={() => dl.pauseAll().catch(fail)}>
						<Pause size={12} /> Pause All
					</button>
					<button type="button" className="settings-button" onClick={() => dl.openFolder().catch(fail)}>
						<FolderOpen size={12} /> Folder
					</button>
				</span>
			</div>
			<div className="dls-filter" role="tablist" aria-label="Show">
				{(["all", "active", "done", "failed"] as DownloadFilter[]).map((f) => (
					<button key={f} type="button" role="tab" aria-selected={filter === f} className={`dls-chip${filter === f ? " active" : ""}`} onClick={() => setFilter(f)}>
						{f === "all" ? "All" : f === "active" ? "Active" : f === "done" ? "Done" : "Failed"}
						<span>{counts[f]}</span>
					</button>
				))}
				<input className="settings-input dls-search" placeholder="Search" aria-label="Search downloads" value={query} onChange={(e) => setQuery(e.target.value)} />
			</div>
			<div className="setting-group dls-list">
				{list.length === 0 ? (
					<div className="setting-item">
						<div className="setting-info">
							<span className="setting-desc">Nothing here yet.</span>
						</div>
					</div>
				) : (
					list.slice(0, 200).map((d, i) => {
						const pct = percentOf(d);
						const active = d.status === "downloading" || d.status === "queued";
						return (
							<div key={d.id} className={`setting-item dls-row st-${d.status}`}>
								<div className="setting-info">
									<span className="setting-label" title={d.path}>
										{d.fileName}
									</span>
									<span className="setting-desc" title={d.url}>
										{statusLine(d)}
										{d.status !== "done" && pct != null ? ` · ${pct}%` : ""}
										{d.connections > 1 ? ` · ${d.connections} connections` : ""}
										{d.limitOn && d.speedLimitKbps ? ` · capped at ${d.speedLimitKbps} KB/s` : ""}
									</span>
									{d.status !== "done" && <SegmentBar d={d} />}
								</div>
								<div className="dls-row-actions">
									{d.status === "done" ? (
										<>
											<button type="button" className="settings-icon-button" title="Open" aria-label={`Open ${d.fileName}`} disabled={!d.exists} onClick={() => dl.open(d.id).catch(fail)}>
												<ExternalLink size={13} />
											</button>
											<button type="button" className="settings-icon-button" title="Show in Folder" aria-label={`Show ${d.fileName} in folder`} onClick={() => dl.reveal(d.id).catch(fail)}>
												<FolderOpen size={13} />
											</button>
											<button type="button" className="settings-icon-button" title="Download Again" aria-label={`Download ${d.fileName} again`} onClick={() => dl.redownload(d.id).catch(fail)}>
												<RefreshCw size={13} />
											</button>
										</>
									) : (
										<>
											{(d.status === "queued" || d.status === "paused") && (
												<>
													<button type="button" className="settings-icon-button" title="Move Up" aria-label={`Move ${d.fileName} up the queue`} onClick={() => dl.move(d.id, -1).catch(fail)}>
														<ArrowUp size={13} />
													</button>
													<button type="button" className="settings-icon-button" title="Move Down" aria-label={`Move ${d.fileName} down the queue`} onClick={() => dl.move(d.id, 1).catch(fail)}>
														<ArrowDown size={13} />
													</button>
												</>
											)}
<LimitControl d={d} dl={dl.actions} onError={fail} focusIsland={false} />
											{active ? (
												<button type="button" className="settings-icon-button" title="Pause" aria-label={`Pause ${d.fileName}`} onClick={() => dl.pause(d.id).catch(fail)}>
													<Pause size={13} />
												</button>
											) : (
												<button type="button" className="settings-icon-button" title={d.status === "failed" ? "Retry" : "Resume"} aria-label={`Resume ${d.fileName}`} onClick={() => dl.resume(d.id).catch(fail)}>
													{d.status === "failed" ? <RefreshCw size={13} /> : <Play size={13} />}
												</button>
											)}
										</>
									)}
									<button type="button" className="settings-icon-button" title={d.status === "done" ? "Remove from List" : "Cancel"} aria-label={`Remove ${d.fileName}`} onClick={() => remove(d)}>
										{d.status === "done" ? <Trash2 size={13} /> : <X size={13} />}
									</button>
								</div>
								{i < list.length - 1 && <span className="goals-settings-divider" />}
							</div>
						);
					})
				)}
			</div>
			{counts.done > 0 && (
				<p className="setting-note">
					<button type="button" className="settings-button" onClick={() => dl.clearFinished().catch(fail)}>
						Clear Finished
					</button>{" "}
					Removes finished downloads from the list. The files stay. {formatBytes(dl.snap.items.filter((d) => d.status === "done").reduce((t, d) => t + (d.size ?? 0), 0))} downloaded in total.
				</p>
			)}

			<div className="setting-group-label setting-group-label--spaced">Engine</div>
			<div className="setting-group">
				<SettingRow
					icon={Layers}
					label="Connections per Download"
					desc="Auto uses more for bigger files: 4 under 1 GB, 8 up to 10 GB, 10 over 10 GB, 20 over 50 GB, 25 over 100 GB. Servers that don't allow parts get one."
				>
					<select className="settings-select" value={s.connections} onChange={(e) => set(DL_KEYS.connections, e.target.value)} aria-label="Connections per download">
						<option value="auto">Auto</option>
						{[1, 2, 4, 6, 8, 10, 12, 16, 20, 25, 32].map((n) => (
							<option key={n} value={String(n)}>
								{n}
							</option>
						))}
					</select>
				</SettingRow>
				<SettingRow icon={Layers} label="Show in Pill" desc="The pill beside the island while files download">
					<select className="settings-select" value={s.pill} onChange={(e) => set(DL_KEYS.pill, e.target.value)} aria-label="Show in pill">
						<option value="eta">% and Time Left</option>
						<option value="speed">% and Speed</option>
						<option value="ring">Ring Only</option>
					</select>
				</SettingRow>
				<SettingRow icon={ListOrdered} label="Downloads at Once" desc="The rest wait in the queue">
					<select className="settings-select" value={s.maxActive} onChange={(e) => set(DL_KEYS.maxActive, e.target.value)} aria-label="Downloads at once">
						{[1, 2, 3, 4, 5, 6, 8, 10].map((n) => (
							<option key={n} value={n}>
								{n}
							</option>
						))}
					</select>
				</SettingRow>
				<SettingRow icon={FolderOpen} label="Save To" desc={dl.snap.defaultFolder || "Downloads"}>
					<span className="dls-inline">
						{s.folder && (
							<button type="button" className="settings-button" onClick={() => set(DL_KEYS.folder, "")}>
								Default
							</button>
						)}
						<button type="button" className="settings-button" onClick={chooseFolder}>
							Choose…
						</button>
					</span>
				</SettingRow>
				<SettingRow icon={FolderTree} label="Sort into Folders" desc="Videos, Music, Compressed, Programs and Documents inside the folder above">
					{toggle(s.categories, () => set(DL_KEYS.categories, String(!s.categories)), "Sort into folders")}
				</SettingRow>
				<SettingRow icon={Gauge} label="Speed Limit" desc={s.limitOn ? `All downloads together at most ${s.limit >= 1024 ? `${(s.limit / 1024).toFixed(s.limit % 1024 ? 1 : 0)} MB/s` : `${s.limit} KB/s`}` : "Off. Each download can also have its own cap in the list."}>
					<span className="dls-inline">
						{s.limitOn && (
							<select className="settings-select" value={s.limit} onChange={(e) => set(DL_KEYS.limit, e.target.value)} aria-label="Speed limit">
								{[128, 256, 512, 1024, 2048, 3072, 5120, 10240, 20480].map((k) => (
									<option key={k} value={k}>
										{k >= 1024 ? `${k / 1024} MB/s` : `${k} KB/s`}
									</option>
								))}
							</select>
						)}
						{toggle(s.limitOn, () => set(DL_KEYS.limitOn, String(!s.limitOn)), "Speed limit")}
					</span>
				</SettingRow>
				<SettingRow icon={ClipboardList} label="Catch Copied Links" desc="Copy a link to a file and the island offers to download it">
					{toggle(s.clipboard, () => set(DL_KEYS.clipboard, String(!s.clipboard)), "Catch copied links")}
				</SettingRow>
				<SettingRow
					icon={MessageSquareMore}
					label="Ask Before Downloading"
					desc={s.ask ? "New downloads wait in the island: Start Download, Download Later or Cancel" : "New downloads start right away"}
				>
					{toggle(s.ask, () => set(DL_KEYS.ask, String(!s.ask)), "Ask before downloading")}
				</SettingRow>
				<SettingRow icon={Files} label="Duplicate Links" desc="When a link (or its file) is already in your downloads" divider={false}>
					<select className="settings-select" value={s.duplicate} onChange={(e) => set(DL_KEYS.duplicate, e.target.value)} aria-label="Duplicate links">
						<option value="ask">Ask Every Time</option>
						<option value="number">Add with a Numbered Name</option>
						<option value="overwrite">Add and Overwrite the File</option>
						<option value="resume">Show or Resume the Existing One</option>
					</select>
				</SettingRow>
			</div>
			<div className="setting-group setting-group--padded dls-types">
				<label className="setting-label" htmlFor="dls-types">
					<FileType size={13} /> File types for copied links
				</label>
				<textarea id="dls-types" className="settings-input dls-links" spellCheck={false} value={types} onChange={(e) => setTypes(e.target.value)} onBlur={() => types.trim() && types !== s.types && set(DL_KEYS.types, types.trim())} />
				<span className="setting-desc">
					Extensions separated by spaces; <code>r0*</code> matches r00, r01…{" "}
					<button type="button" className="settings-link" onClick={() => set(DL_KEYS.types, DEFAULT_TYPES)}>
						Defaults
					</button>
				</span>
			</div>

			<div className="setting-group-label setting-group-label--spaced">Schedule</div>
			<div className="setting-group">
				<SettingRow icon={CalendarClock} label="Start and Stop the Queue" desc={s.schedOn ? `Starts paused and waiting downloads at ${s.schedStart}, pauses them at ${s.schedStop}` : "Off"}>
					{toggle(
						s.schedOn,
						() => {
							// The engine needs both times saved, not just shown.
							if (!s.schedOn) {
								if (!stored(DL_KEYS.schedStart)) save(DL_KEYS.schedStart, s.schedStart);
								if (!stored(DL_KEYS.schedStop)) save(DL_KEYS.schedStop, s.schedStop);
							}
							set(DL_KEYS.schedOn, String(!s.schedOn));
						},
						"Schedule"
					)}
				</SettingRow>
				{s.schedOn && (
					<SettingRow icon={CalendarClock} label="Times" desc="Every day">
						<span className="goals-settings-times">
							<input type="time" className="settings-input settings-input--time" value={s.schedStart} onChange={(e) => set(DL_KEYS.schedStart, e.target.value)} aria-label="Start at" />
							<span>to</span>
							<input type="time" className="settings-input settings-input--time" value={s.schedStop} onChange={(e) => set(DL_KEYS.schedStop, e.target.value)} aria-label="Stop at" />
						</span>
					</SettingRow>
				)}
				<SettingRow
					icon={Power}
					label="When the Queue Finishes"
					desc={after === "nothing" ? "Do nothing" : `${after === "sleep" ? "Sleep" : "Shut down"} once, after a 60 s countdown in the island you can cancel`}
					divider={false}
				>
					<select className="settings-select" value={after} onChange={(e) => dl.setAfter(e.target.value as "nothing" | "sleep" | "shutdown").catch(fail)} aria-label="When the queue finishes">
						<option value="nothing">Do Nothing</option>
						<option value="sleep">Sleep</option>
						<option value="shutdown">Shut Down</option>
					</select>
				</SettingRow>
			</div>

			<div className="setting-group-label setting-group-label--spaced">Videos and Music</div>
			<div className="setting-group">
				<SettingRow icon={Film} label="Offer Video Downloads" desc="A download button on what a browser tab is playing (YouTube and others)">
					{toggle(s.videoOffer, () => set(DL_KEYS.videoOffer, String(!s.videoOffer)), "Offer video downloads")}
				</SettingRow>
				<SettingRow icon={BellRing} label="Show a Bubble When a Video Plays" desc="Off: just the button in the island's music card">
					{toggle(s.videoBubble, () => set(DL_KEYS.videoBubble, String(!s.videoBubble)), "Show a bubble when a video plays")}
				</SettingRow>
				<SettingRow icon={MonitorPlay} label="Default Quality" desc="Highlighted in the quality list; Enter picks it" divider={false}>
					<select className="settings-select" value={s.videoQuality} onChange={(e) => set(DL_KEYS.videoQuality, e.target.value)} aria-label="Default quality">
						<option value="best">Best</option>
						<option value="1080">1080p</option>
						<option value="720">720p</option>
						<option value="audio">Audio only</option>
					</select>
				</SettingRow>
			</div>
			<p className="setting-note">
				Videos and songs are fetched with yt-dlp and ffmpeg, which DynIs downloads once (about 100 MB) the first time you ask, from their official
				releases, checked against their published checksums. Sites that protect their streams (Netflix, Prime Video, Disney+, Spotify, Apple Music)
				can't be downloaded.
			</p>

			<div className="setting-group-label setting-group-label--spaced">Torrents</div>
			<div className="setting-group">
				<SettingRow icon={Share2} label="Share After Downloading" desc={s.seed ? `Keeps sharing until you've uploaded ${s.seedRatio}× what you downloaded` : "Stops as soon as the download is done"}>
					<span className="dls-inline">
						{s.seed && (
							<input
								className="settings-input dls-num"
								inputMode="decimal"
								aria-label="Stop sharing at ratio"
								title="Stop sharing at this ratio"
								defaultValue={s.seedRatio}
								key={s.seedRatio}
								onBlur={(e) => {
									const v = Number(e.target.value.replace(",", "."));
									if (Number.isFinite(v) && v >= 0 && v <= 100) set(DL_KEYS.seedRatio, String(Math.round(v * 100) / 100));
									else e.target.value = s.seedRatio;
								}}
								onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
							/>
						)}
						{toggle(s.seed, () => set(DL_KEYS.seed, String(!s.seed)), "Share after downloading")}
					</span>
				</SettingRow>
				<SettingRow icon={Gauge} label="Upload Limit" desc={s.torrentUpload > 0 ? `Torrents upload at most ${s.torrentUpload} KB/s` : "No limit. Type KB/s, 0 for none."}>
					<span className="dls-inline">
						<input
							className="settings-input dls-num"
							inputMode="numeric"
							aria-label="Torrent upload limit, KB/s"
							defaultValue={s.torrentUpload}
							key={s.torrentUpload}
							onBlur={(e) => {
								const t = e.target.value.trim();
								if (t === "" || t === "0") set(DL_KEYS.torrentUpload, "0");
								else if (/^\d+$/.test(t)) set(DL_KEYS.torrentUpload, t);
								else e.target.value = String(s.torrentUpload);
							}}
							onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
						/>
						<span className="setting-desc">KB/s</span>
					</span>
				</SettingRow>
				<SettingRow icon={Magnet} label="Open Torrents with DynIs" desc=".torrent files and magnet links you open in Windows go to DynIs" divider={false}>
					{toggle(
						s.torrentHandler,
						() => {
							const next = !s.torrentHandler;
							invoke("dl_set_torrent_handler", { on: next })
								.then(() => set(DL_KEYS.torrentHandler, String(next)))
								.catch((e) => fail(e));
						},
						"Open torrents with DynIs"
					)}
				</SettingRow>
			</div>
			<p className="setting-note">
				Torrents use the same queue, schedule, speed limits and folders as other downloads. Add one with a magnet link above, or a
				.torrent file from the island's + button. The first time a torrent starts, Windows may ask to let DynIs through the firewall so
				others can connect; Allow it to share.
			</p>

			<div className="setting-group-label setting-group-label--spaced">Browser Takeover</div>
			<div className="setting-group">
				<SettingRow icon={Globe} label="Take Over Browser Downloads" desc="With the DynIs extension 1.2 in Brave, Chrome, Edge or Firefox" divider={false}>
					{toggle(s.takeover, () => set(DL_KEYS.takeover, String(!s.takeover)), "Take over browser downloads")}
				</SettingRow>
			</div>
			<p className="setting-note">
				Which file types, the smallest size (1 MB by default) and sites to leave alone are set in the extension's options (right-click its icon →
				Options). Hold Alt while clicking a link to keep that download in the browser, or right-click a link → Download with DynIs. Replacing IDM:
				turn off IDM's browser extension (IDM Integration Module) first, so only DynIs catches downloads. See docs/DOWNLOADS.md.
			</p>
		</>
	);
}
