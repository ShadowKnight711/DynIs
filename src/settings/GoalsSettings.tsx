import { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BellRing, Clock, FileArchive, FolderOpen, Moon, Pencil, Plus, Timer, Trash2 } from "lucide-react";
import { SettingRow } from "./SettingRow";
import { GOAL_KEYS, useGoals } from "../useGoals";
import { daySummary, goalTitle, localDate, timeRange, topicName, type Goal, type GoalKind } from "../goals";

function save(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		/* ignore */
	}
	invoke("save_setting", { key, value }).catch(() => {});
}

interface Draft {
	id?: string;
	date: string;
	start: string;
	end: string;
	subject: string;
	label: string;
	text: string;
	kind: GoalKind;
}

const EMPTY_DRAFT = (date: string): Draft => ({ date, start: "09:00", end: "10:00", subject: "", label: "", text: "", kind: "study" });

/** Settings → Goals (personal build): import, reminders, and the goal list. */
export function GoalsSettings() {
	const goals = useGoals();
	const { file, nudges } = goals;
	const [message, setMessage] = useState("");
	const [busy, setBusy] = useState(false);
	const [draft, setDraft] = useState<Draft | null>(null);
	const now = Date.now();
	const today = localDate(now);

	const byDay = useMemo(() => {
		const m = new Map<string, Goal[]>();
		for (const g of file.goals) m.set(g.date, [...(m.get(g.date) ?? []), g]);
		return [...m.entries()];
	}, [file.goals]);

	const subjects = useMemo(() => {
		const m = new Map<string, number>();
		for (const g of file.goals) if (g.kind === "study") m.set(g.subject, (m.get(g.subject) ?? 0) + 1);
		return [...m.entries()].sort((a, b) => b[1] - a[1]);
	}, [file.goals]);

	const doImport = async (folder: boolean) => {
		setMessage("");
		try {
			const { open } = await import("@tauri-apps/plugin-dialog");
			const picked = await open(
				folder
					? { title: "Choose the folder with your study plans", directory: true, multiple: false }
					: { title: "Choose your study plans", multiple: false, filters: [{ name: "Study plans", extensions: ["zip", "md"] }] }
			);
			if (typeof picked !== "string") return;
			setBusy(true);
			const n = await goals.importFrom(picked);
			setMessage(`Imported ${n} goals. Ticks on goals that are still in the plan are kept.`);
		} catch (e) {
			setMessage(String(e).replace(/^Error:\s*/, ""));
		} finally {
			setBusy(false);
		}
	};

	const submitDraft = async () => {
		if (!draft || !draft.subject.trim() || !draft.label.trim() || !/^\d{2}:\d{2}$/.test(draft.start) || !/^\d{2}:\d{2}$/.test(draft.end)) {
			setMessage("A goal needs a subject, a topic, and a start and end time.");
			return;
		}
		await goals.upsertGoal({
			id: draft.id,
			date: draft.date,
			start: draft.start,
			end: draft.end,
			subject: draft.subject.trim(),
			code: "",
			label: draft.label.trim(),
			text: draft.text.trim() || draft.label.trim(),
			pages: "",
			kind: draft.kind
		});
		setDraft(null);
		setMessage("");
	};

	const time = (key: string, value: string) => (
		<input type="time" className="settings-input settings-input--time" value={value} onChange={(e) => save(key, e.target.value)} aria-label={key} />
	);

	return (
		<>
			<div className="setting-group-label">Study Plan</div>
			<div className="setting-group">
				<SettingRow
					icon={FileArchive}
					label={file.goals.length ? `${file.goals.length} goals` : "No goals yet"}
					desc={
						file.goals.length
							? subjects.map(([s, n]) => `${s} ${n}`).join(" · ")
							: "Import a .zip or folder of markdown study plans (tables with Day/Time and What exactly)."
					}
				>
					<button type="button" className="settings-button" onClick={() => doImport(false)} disabled={busy}>
						<FileArchive size={13} /> Import Zip…
					</button>
				</SettingRow>
				<SettingRow icon={FolderOpen} label="Import a Folder" desc="Re-import after you change the plans. Your ticks are kept." divider={false}>
					<button type="button" className="settings-button" onClick={() => doImport(true)} disabled={busy}>
						<FolderOpen size={13} /> Choose Folder…
					</button>
				</SettingRow>
			</div>
			{message && (
				<p className="setting-note" role="status">
					{message}
				</p>
			)}

			<div className="setting-group-label setting-group-label--spaced">Reminders</div>
			<div className="setting-group">
				<SettingRow icon={BellRing} label="Nudges in the Island" desc="Up next, block started, Done?, exam in 1 hour, and the day review. They never take focus.">
					<label className="toggle-switch">
						<input type="checkbox" checked={nudges.enabled} onChange={() => save(GOAL_KEYS.enabled, String(!nudges.enabled))} aria-label="Nudges in the island" />
						<span className="slider"></span>
					</label>
				</SettingRow>
				<SettingRow icon={Timer} label="Up Next" desc={`Say what's next ${nudges.leadMin} minutes before it starts`}>
					<select className="settings-select" value={nudges.leadMin} onChange={(e) => save(GOAL_KEYS.leadMin, e.target.value)} aria-label="Minutes before the next block">
						{[5, 10, 15, 20, 30].map((m) => (
							<option key={m} value={m}>
								{m} min before
							</option>
						))}
					</select>
				</SettingRow>
				<SettingRow icon={Moon} label="Quiet Hours" desc="No nudges between these times">
					<span className="goals-settings-times">
						{time(GOAL_KEYS.quietStart, nudges.quietStart)}
						<span>to</span>
						{time(GOAL_KEYS.quietEnd, nudges.quietEnd)}
					</span>
				</SettingRow>
				<SettingRow icon={Clock} label="Day Review" desc="After the day's last block, or at this time at the latest" divider={false}>
					{time(GOAL_KEYS.reviewAt, nudges.reviewAt)}
				</SettingRow>
			</div>

			<div className="setting-group-label setting-group-label--spaced goals-settings-head">
				<span>Goals</span>
				<button type="button" className="settings-button" onClick={() => setDraft(EMPTY_DRAFT(today))}>
					<Plus size={13} /> Add Goal
				</button>
			</div>

			{draft && (
				<div className="setting-group setting-group--padded goals-editor">
					<div className="goals-editor-grid">
						<label>
							Day
							<input type="date" className="settings-input" value={draft.date} onChange={(e) => setDraft({ ...draft, date: e.target.value })} />
						</label>
						<label>
							From
							<input type="time" className="settings-input" value={draft.start} onChange={(e) => setDraft({ ...draft, start: e.target.value })} />
						</label>
						<label>
							To
							<input type="time" className="settings-input" value={draft.end} onChange={(e) => setDraft({ ...draft, end: e.target.value })} />
						</label>
						<label>
							Subject
							<input className="settings-input" value={draft.subject} placeholder="DM" onChange={(e) => setDraft({ ...draft, subject: e.target.value })} />
						</label>
						<label>
							Topic
							<input className="settings-input" value={draft.label} placeholder="A6–A7" onChange={(e) => setDraft({ ...draft, label: e.target.value })} />
						</label>
						<label>
							Kind
							<select className="settings-select" value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value as GoalKind })}>
								<option value="study">Study</option>
								<option value="buffer">Buffer</option>
								<option value="quiz">Quiz</option>
								<option value="exam">Exam</option>
							</select>
						</label>
						<label className="goals-editor-wide">
							What exactly
							<input className="settings-input" value={draft.text} placeholder="proof methods, plus past-exam questions" onChange={(e) => setDraft({ ...draft, text: e.target.value })} />
						</label>
					</div>
					<div className="goals-editor-actions">
						<button type="button" className="settings-button" onClick={() => setDraft(null)}>
							Cancel
						</button>
						<button type="button" className="settings-button primary" onClick={submitDraft}>
							Save Goal
						</button>
					</div>
				</div>
			)}

			{byDay.map(([date, list]) => {
				const s = daySummary(file, date, now);
				return (
					<div key={date}>
						<div className="setting-group-label setting-group-label--spaced">
							{new Date(`${date}T12:00:00`).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "short" })}
							{s.total ? ` · ${s.done}/${s.total} done` : ""}
							{date === today ? " · today" : ""}
						</div>
						<div className="setting-group">
							{list.map((g, i) => (
								<div key={g.id} className={`setting-item goals-settings-row ${file.status[g.id] ?? ""}`}>
									<div className="setting-info">
										<span className="setting-label">
											{goalTitle(g)}
											{topicName(g, 50) ? `: ${topicName(g, 50)}` : ""}
										</span>
										<span className="setting-desc">
											{timeRange(g, file)}
											{file.status[g.id] === "done" ? " · done" : file.status[g.id] === "not-done" ? " · not done" : ""}
										</span>
									</div>
									<button
										type="button"
										className="settings-icon-button"
										aria-label={`Edit ${goalTitle(g)}`}
										onClick={() => setDraft({ id: g.id, date: g.date, start: g.start, end: g.end, subject: g.subject, label: g.label, text: g.text, kind: g.kind })}
									>
										<Pencil size={13} />
									</button>
									<button
										type="button"
										className="settings-icon-button"
										aria-label={`Delete ${goalTitle(g)}`}
										onClick={async () => {
											// Deleting can't be undone: confirm first.
											const { ask } = await import("@tauri-apps/plugin-dialog");
											const ok = await ask(`Delete "${goalTitle(g)}" (${timeRange(g)})? Re-importing the plan brings imported goals back.`, {
												title: "Delete Goal",
												kind: "warning",
												okLabel: "Delete",
												cancelLabel: "Cancel"
											});
											if (ok) goals.deleteGoal(g.id);
										}}
									>
										<Trash2 size={13} />
									</button>
									{i < list.length - 1 && <span className="goals-settings-divider" />}
								</div>
							))}
						</div>
					</div>
				);
			})}
		</>
	);
}
