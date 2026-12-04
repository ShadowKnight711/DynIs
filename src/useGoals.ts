import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
	DEFAULT_NUDGES,
	EMPTY_GOALS,
	extendGoal,
	goalId,
	markStatus,
	moveGoal,
	normalizeGoalsFile,
	parseStudyPlans,
	type Goal,
	type GoalStatus,
	type GoalsFile,
	type NudgeSettings,
	type PlanFile
} from "./goals";
import { useSettingsSync } from "./hooks/useSettingsSync";

/** Settings keys for the reminders (Settings → Goals). */
export const GOAL_KEYS = {
	enabled: "bloom-goals-nudges",
	leadMin: "bloom-goals-lead-min",
	quietStart: "bloom-goals-quiet-start",
	quietEnd: "bloom-goals-quiet-end",
	reviewAt: "bloom-goals-review-at"
} as const;

function readNudges(get: (k: string) => string | null): NudgeSettings {
	const lead = Number(get(GOAL_KEYS.leadMin));
	const time = (k: string, d: string) => {
		const v = get(k);
		return v && /^\d{2}:\d{2}$/.test(v) ? v : d;
	};
	return {
		enabled: get(GOAL_KEYS.enabled) !== "false",
		leadMin: Number.isFinite(lead) && lead > 0 ? Math.min(60, lead) : DEFAULT_NUDGES.leadMin,
		quietStart: time(GOAL_KEYS.quietStart, DEFAULT_NUDGES.quietStart),
		quietEnd: time(GOAL_KEYS.quietEnd, DEFAULT_NUDGES.quietEnd),
		reviewAt: time(GOAL_KEYS.reviewAt, DEFAULT_NUDGES.reviewAt)
	};
}

function storage(k: string): string | null {
	try {
		return localStorage.getItem(k);
	} catch {
		return null;
	}
}

/** The goals file, kept in sync across windows, with the edits the UI needs. */
export function useGoals() {
	const [file, setFile] = useState<GoalsFile>(EMPTY_GOALS);
	const [loaded, setLoaded] = useState(false);
	const fileRef = useRef(file);
	fileRef.current = file;
	const [nudges, setNudges] = useState<NudgeSettings>(() => readNudges(storage));

	useEffect(() => {
		invoke<unknown>("goals_load")
			.then((v) => setFile(normalizeGoalsFile(v)))
			.catch(() => {})
			.finally(() => setLoaded(true));
		const un = listen<unknown>("goals-changed", (e) => setFile(normalizeGoalsFile(e.payload)));
		invoke<Record<string, string>>("load_settings")
			.then((s) => setNudges(readNudges((k) => (s?.[k] != null ? String(s[k]) : storage(k)))))
			.catch(() => {});
		return () => {
			un.then((f) => f());
		};
	}, []);

	const refreshNudges = () => setNudges(readNudges(storage));
	useSettingsSync(Object.fromEntries(Object.values(GOAL_KEYS).map((k) => [k, refreshNudges])));

	const save = useCallback(async (next: GoalsFile) => {
		setFile(next);
		await invoke("goals_save", { data: next });
	}, []);

	/** ✓ / ✗ at any time (late included); null undoes the tick. */
	const setStatus = useCallback(
		(id: string, status: GoalStatus | null) => save(markStatus(fileRef.current, id, status, Date.now())),
		[save]
	);

	/** "+30 min" on the goal's deadline; nothing else moves. */
	const extend = useCallback((id: string, minutes = 30) => save(extendGoal(fileRef.current, id, minutes)), [save]);

	const snooze = useCallback(
		(id: string, minutes = 15) => save({ ...fileRef.current, snoozed: { ...fileRef.current.snoozed, [id]: Date.now() + minutes * 60_000 } }),
		[save]
	);

	/** Imports a .zip, folder or .md plan. Ticks on goals that still exist are kept. */
	const importFrom = useCallback(
		async (path: string) => {
			const files = await invoke<PlanFile[]>("goals_read_plans", { path });
			const imported = parseStudyPlans(files);
			if (imported.length === 0) throw new Error("No timed study blocks were found in those plans.");
			const f = fileRef.current;
			const manual = f.goals.filter((g) => g.source === "manual" && !imported.some((i) => i.id === g.id));
			const ids = new Set([...imported, ...manual].map((g) => g.id));
			const status = Object.fromEntries(Object.entries(f.status).filter(([id]) => ids.has(id)));
			await save(normalizeGoalsFile({ ...f, importedAt: Date.now(), goals: [...imported, ...manual], status }));
			return imported.length;
		},
		[save]
	);

	const upsertGoal = useCallback(
		(goal: Omit<Goal, "id" | "source"> & { id?: string }) => {
			const f = fileRef.current;
			const id = goal.id && f.goals.some((g) => g.id === goal.id) ? goal.id : goalId(goal.date, goal.start, goal.subject);
			const next: Goal = { ...goal, id, source: "manual" };
			return save(normalizeGoalsFile({ ...f, goals: [...f.goals.filter((g) => g.id !== goal.id && g.id !== id), next] }));
		},
		[save]
	);

	const deleteGoal = useCallback(
		(id: string) => {
			const f = fileRef.current;
			const status = { ...f.status };
			delete status[id];
			return save({ ...f, goals: f.goals.filter((g) => g.id !== id), status });
		},
		[save]
	);

	const move = useCallback(
		(id: string, date: string, start: string, end: string) => save(moveGoal(fileRef.current, id, date, start, end)),
		[save]
	);

	return { file, loaded, nudges, save, setStatus, extend, snooze, importFrom, upsertGoal, deleteGoal, move };
}
