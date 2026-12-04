import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowUpCircle, ExternalLink, RefreshCw, SkipForward } from "lucide-react";
import { SettingRow } from "./SettingRow";
import { useUpdateStatus } from "../useDownloads";
import { DL_KEYS } from "../downloads";
import { useSettingsSync } from "../hooks/useSettingsSync";

function ago(ms: number | null | undefined, now: number): string {
	if (!ms) return "Never";
	const s = Math.max(0, Math.round((now - ms) / 1000));
	if (s < 60) return "Just now";
	if (s < 3600) return `${Math.round(s / 60)} min ago`;
	if (s < 86400) return `${Math.round(s / 3600)} h ago`;
	return new Date(ms).toLocaleString();
}

/** Settings → About → Updates: GitHub release check, notes and install. */
export function UpdatesSection() {
	const up = useUpdateStatus();
	const u = up.status;
	const [auto, setAuto] = useState(() => {
		try {
			return localStorage.getItem(DL_KEYS.updateAuto) !== "false";
		} catch {
			return true;
		}
	});
	const [busy, setBusy] = useState(false);
	const [note, setNote] = useState("");
	const [now, setNow] = useState(Date.now());
	useEffect(() => {
		const t = setInterval(() => setNow(Date.now()), 30_000);
		return () => clearInterval(t);
	}, []);
	useEffect(() => {
		invoke<Record<string, unknown>>("load_settings")
			.then((all) => {
				const v = all?.[DL_KEYS.updateAuto];
				if (v != null) setAuto(String(v) !== "false");
			})
			.catch(() => {});
	}, []);
	useSettingsSync({ [DL_KEYS.updateAuto]: (v: unknown) => setAuto(v !== false && v !== "false") });

	const toggleAuto = () => {
		const next = !auto;
		setAuto(next);
		try {
			localStorage.setItem(DL_KEYS.updateAuto, String(next));
		} catch {
			/* ignore */
		}
		invoke("save_setting", { key: DL_KEYS.updateAuto, value: String(next) }).catch(() => {});
	};

	const checkNow = async () => {
		setBusy(true);
		setNote("");
		try {
			await up.check();
		} catch (e) {
			setNote(String(e));
		} finally {
			setBusy(false);
		}
	};

	const install = async () => {
		setNote("");
		try {
			await up.install();
		} catch (e) {
			setNote(String(e));
		}
	};

	const state = !u
		? "Checking…"
		: u.checking || busy
			? "Checking…"
			: u.error
				? u.error
				: u.available
					? `DynIs ${u.latest} is available${u.skipped ? " (skipped)" : ""}`
					: u.latest
						? `Up to date. The newest release is ${u.latest}.`
						: "Not checked yet";

	const downloadLine =
		u?.download === "downloading"
			? `Downloading the update${u.progress != null ? ` · ${Math.round(u.progress * 100)}%` : ""}`
			: u?.download === "ready"
				? "Downloaded and checked. Install restarts DynIs."
				: u?.download === "installing"
					? "Installing…"
					: u?.download === "failed"
						? "The download failed. Try again."
						: null;

	return (
		<>
			<div className="setting-group-label setting-group-label--spaced">Updates</div>
			<div className="setting-group">
				<SettingRow icon={RefreshCw} label={state} desc={`You have ${u?.current ?? "…"} · Last checked ${ago(u?.checkedMs, now)}`}>
					<button type="button" className="settings-button" onClick={checkNow} disabled={busy || !!u?.checking}>
						Check Now
					</button>
				</SettingRow>
				{u?.available && (
					<SettingRow
						icon={ArrowUpCircle}
						label={u.title || `DynIs ${u.latest}`}
						desc={downloadLine ?? (u.canInstall ? "Downloads the installer, checks it and installs it quietly" : "Opens the release page")}
					>
						<span className="dls-inline">
							<button type="button" className="settings-button primary" onClick={install} disabled={u.download === "downloading" || u.download === "installing"}>
								{u.canInstall ? (u.download === "ready" ? "Install" : "Update") : "Download"}
							</button>
							{!u.skipped && (
								<button type="button" className="settings-icon-button" title="Skip This Version" aria-label="Skip this version" onClick={() => up.skip().catch(() => {})}>
									<SkipForward size={13} />
								</button>
							)}
							<button type="button" className="settings-icon-button" title="Release Page" aria-label="Open the release page" onClick={() => up.openPage().catch(() => {})}>
								<ExternalLink size={13} />
							</button>
						</span>
					</SettingRow>
				)}
				<SettingRow icon={RefreshCw} label="Check for Updates Automatically" desc="Checks GitHub 30 s after DynIs starts and every 6 hours. A new version downloads in the background; you choose when to install." divider={false}>
					<label className="toggle-switch">
						<input type="checkbox" checked={auto} onChange={toggleAuto} aria-label="Check for updates automatically" />
						<span className="slider"></span>
					</label>
				</SettingRow>
			</div>
			{u?.available && u.notes && (
				<div className="setting-group setting-group--padded">
					<pre className="dls-update-notes">{u.notes}</pre>
				</div>
			)}
			{note && (
				<p className="setting-note" role="status">
					{note}
				</p>
			)}
		</>
	);
}
