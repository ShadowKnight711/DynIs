/**
 * Goals (personal build): timed study blocks imported from markdown study
 * plans, with the logic behind the island's reminders, the Goals panel and
 * the day review. Pure (no Tauri imports) so it is unit-tested.
 *
 * A goal is one timed slot: subject, what to do, pages, start and end (the
 * end is the deadline). Plans are markdown tables with a Time column
 * ("09:00–11:00") and either a Day column ("Sun 22") or a day heading
 * above them ("### Tue 8 Dec"). Meals and "—" rows are skipped.
 */

export type GoalKind = "study" | "exam" | "quiz" | "buffer";
export type GoalStatus = "done" | "not-done";

export interface Goal {
	id: string;
	/** Local date, YYYY-MM-DD. */
	date: string;
	/** HH:MM, 24-hour, local time. */
	start: string;
	/** HH:MM; "24:00" is midnight at the end of `date`. */
	end: string;
	/** Short subject name ("DM"), with the course code when known. */
	subject: string;
	code: string;
	/** Short label for the island: "A6–A7", "Ch 3, Topics 9–16", "S3". */
	label: string;
	/** Everything the plan says to do. */
	text: string;
	pages: string;
	kind: GoalKind;
	/** Imported or added by hand. */
	source: "import" | "manual";
}

export interface GoalsFile {
	version: 1;
	importedAt: number | null;
	goals: Goal[];
	/** Ticks: id → done / not-done. Unanswered past goals count as not done. */
	status: Record<string, GoalStatus>;
	/** Snoozed "Done?" prompts: id → ask again after (ms). */
	snoozed: Record<string, number>;
	/** "+30 min": id → minutes added to the goal's deadline. */
	extended: Record<string, number>;
	/** When a goal was ticked done (ms), to tell "done late" from on time. */
	doneAt: Record<string, number>;
}

export const EMPTY_GOALS: GoalsFile = { version: 1, importedAt: null, goals: [], status: {}, snoozed: {}, extended: {}, doneAt: {} };

/** The parts of the file that change a goal's times. */
type Ext = Pick<GoalsFile, "extended"> | null | undefined;

export const PLAN_YEAR = 2026;

// ── Markdown helpers ──

const MONTHS: Record<string, number> = { jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6, jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12 };
const DAY_RE = /\b(Mon|Tue|Wed|Thu|Fri|Sat|Sun)\w*\s+(\d{1,2})(?:\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\w*)?/i;
const TIME_RE = /(\d{1,2}):(\d{2})\s*[–—-]\s*(\d{1,2}):(\d{2})/;

/** Removes markdown emphasis and code marks. */
export function plain(s: string): string {
	return s.replace(/\*\*|__|`/g, "").replace(/\s+/g, " ").trim();
}

function pad(n: number): string {
	return String(n).padStart(2, "0");
}

/**
 * "Sun 22" / "Tue 8 Dec" → "2026-11-22". Without a month, the day decides:
 * these plans run from late November to mid-December, so 17 and above is
 * November and below is December, unless a month is known from context.
 */
export function parseDay(text: string, contextMonth: number | null = null, year = PLAN_YEAR): string | null {
	const m = DAY_RE.exec(plain(text));
	if (!m) return null;
	const day = Number(m[2]);
	if (day < 1 || day > 31) return null;
	const month = m[3] ? MONTHS[m[3].slice(0, 3).toLowerCase()] : (contextMonth ?? (day >= 17 ? 11 : 12));
	return `${year}-${pad(month)}-${pad(day)}`;
}

/** "09:00–11:00" → ["09:00", "11:00"]. */
export function parseTimeRange(text: string): [string, string] | null {
	const m = TIME_RE.exec(plain(text));
	if (!m) return null;
	const [h1, m1, h2, m2] = [m[1], m[2], m[3], m[4]].map(Number);
	if (h1 > 24 || h2 > 24 || m1 > 59 || m2 > 59) return null;
	return [`${pad(h1)}:${pad(m1)}`, `${pad(h2)}:${pad(m2)}`];
}

function cells(line: string): string[] {
	return line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());
}

const BREAK_RE = /^(lunch|dinner|breakfast|rest|break|light, lunch, travel|light|travel)\b/i;

/** A short label for the island: the part before ":" when short, else the start. */
export function shortLabel(text: string): string {
	const t = plain(text);
	const colon = t.indexOf(":");
	if (colon > 0 && colon <= 34) return t.slice(0, colon).trim();
	const words = t.split(" ");
	let out = "";
	for (const w of words) {
		if ((out + " " + w).trim().length > 34) break;
		out = (out + " " + w).trim();
	}
	return out || t.slice(0, 34);
}

function kindOf(subject: string, text: string): GoalKind {
	if (/\bEXAM\b/.test(text)) return "exam";
	if (/\bQUIZ\b/.test(text)) return "quiz";
	if (/\bbuffer\b/i.test(text) || /^all$/i.test(subject)) return "buffer";
	return "study";
}

/** Stable id from day, start and subject. */
export function goalId(date: string, start: string, subject: string): string {
	let h = 2166136261;
	for (const c of `${date}|${start}|${subject.toLowerCase()}`) {
		h ^= c.charCodeAt(0);
		h = Math.imul(h, 16777619);
	}
	return `g${date.replace(/-/g, "")}${start.replace(":", "")}${(h >>> 0).toString(36)}`;
}

export interface PlanFile {
	name: string;
	text: string;
}

/** Subject short name and course code from a plan's file name and title. */
export function subjectOf(file: PlanFile): { subject: string; code: string } | null {
	const base = file.name.split(/[\\/]/).pop() ?? file.name;
	const m = /^([A-Za-z0-9]+)_(.+)_Plan\.md$/i.exec(base);
	if (!m) return null;
	const title = /^#\s+(.+)$/m.exec(file.text)?.[1] ?? "";
	const code = /\(([A-Z]{2,5}\s?F\d{3})/.exec(title)?.[1] ?? m[2].replace(/_/g, " ").trim();
	return { subject: m[1], code };
}

/**
 * Every timed row of one markdown plan. `subject` is the file's subject;
 * the timetable has none and takes it from its Subject column.
 */
export function parsePlan(file: PlanFile, subject: { subject: string; code: string } | null): Goal[] {
	const goals: Goal[] = [];
	let headingDate: string | null = null;
	let headingMonth: number | null = null;
	let header: string[] | null = null;
	for (const raw of file.text.replace(/\r\n/g, "\n").split("\n")) {
		const line = raw.trim();
		if (line.startsWith("#")) {
			headingDate = parseDay(line);
			// "Part 1: Crude pass (23–24 Nov)" sets the month for "Day" columns.
			const mm = /\b(Nov|Dec)\b/i.exec(line);
			headingMonth = mm ? MONTHS[mm[1].toLowerCase()] : null;
			header = null;
			continue;
		}
		if (!line.startsWith("|")) {
			header = null;
			continue;
		}
		const row = cells(line);
		if (row.every((c) => /^:?-{2,}:?$/.test(c) || c === "")) continue; // |---|---|
		if (!header) {
			header = row.map((c) => plain(c).toLowerCase());
			continue;
		}
		const col = (name: string) => header!.findIndex((h) => h === name || h.startsWith(name));
		const iTime = col("time");
		if (iTime < 0) continue;
		const range = parseTimeRange(row[iTime] ?? "");
		if (!range) continue; // "16:00" alone, "17:30 onward": no deadline
		const iDay = col("day");
		const date = iDay >= 0 ? parseDay(row[iDay] ?? "", headingMonth) : headingDate;
		if (!date) continue;
		const iWhat = header.findIndex((h) => h.startsWith("what"));
		const iSubject = col("subject");
		const iStage = col("stage");
		const iPages = col("pages");
		const what = plain(row[iWhat] ?? "");
		const stage = iStage >= 0 ? plain(row[iStage] ?? "") : "";
		const rowSubject = iSubject >= 0 ? plain(row[iSubject] ?? "") : "";
		if (!what || what === "—" || what === "-" || BREAK_RE.test(what)) continue;
		if (rowSubject === "—" || rowSubject === "-") continue;
		const subj = subject?.subject ?? rowSubject;
		if (!subj) continue;
		const text = stage && stage !== "—" ? `${stage} · ${what}` : what;
		const kind = kindOf(rowSubject, what);
		const label = kind === "exam" ? "Exam" : kind === "quiz" ? "Quiz" : shortLabel(stage && stage !== "—" && what.length > 60 ? `${stage}: ${what}` : what);
		goals.push({
			id: goalId(date, range[0], subj),
			date,
			start: range[0],
			end: range[1],
			subject: subj,
			code: subject?.code ?? "",
			label,
			text,
			pages: iPages >= 0 ? plain(row[iPages] ?? "").replace(/^—$/, "") : "",
			kind,
			source: "import"
		});
	}
	return goals;
}

/** "**Exam:** Tue 1 Dec 2026, 09:30–12:30 (FN), Room G202" and "**Quiz:** …". */
export function parseHeaderEvents(file: PlanFile, subject: { subject: string; code: string }): Goal[] {
	const out: Goal[] = [];
	for (const m of file.text.matchAll(/\*\*(Exam|Quiz):\*\*\s*([^\n]+)/g)) {
		const date = parseDay(m[2]);
		const range = parseTimeRange(m[2]);
		if (!date || !range) continue;
		const room = /Room\s+([A-Z]?\d+)/.exec(m[2])?.[1];
		const kind: GoalKind = m[1] === "Exam" ? "exam" : "quiz";
		out.push({
			id: goalId(date, range[0], subject.subject),
			date,
			start: range[0],
			end: range[1],
			subject: subject.subject,
			code: subject.code,
			label: kind === "exam" ? "Exam" : "Quiz",
			text: `${subject.subject} ${kind === "exam" ? "EXAM" : "QUIZ"}${room ? ` (${room})` : ""}`,
			pages: "",
			kind,
			source: "import"
		});
	}
	return out;
}

function sortGoals(goals: Goal[]): Goal[] {
	return [...goals].sort((a, b) => (a.date + a.start).localeCompare(b.date + b.start) || a.subject.localeCompare(b.subject));
}

/**
 * Every goal from a set of plan files. Subject plans come first (they have
 * the fullest text); a timetable row at the same day and start time as one
 * already found is a duplicate and dropped.
 */
export function parseStudyPlans(files: PlanFile[]): Goal[] {
	const md = files.filter((f) => /\.md$/i.test(f.name));
	const subjects = md.map((f) => ({ file: f, subj: subjectOf(f) }));
	const codes = new Map<string, string>();
	for (const s of subjects) if (s.subj) codes.set(s.subj.subject.toLowerCase(), s.subj.code);
	const seen = new Map<string, Goal>();
	const add = (g: Goal) => {
		const key = `${g.date}|${g.start}`;
		const prev = seen.get(key);
		// Exams and quizzes win over a study row at the same time.
		if (!prev || (g.kind !== "study" && prev.kind === "study" && prev.subject === g.subject)) seen.set(key, g);
	};
	for (const s of subjects.filter((x) => x.subj)) {
		for (const g of parsePlan(s.file, s.subj)) add(g);
		for (const g of parseHeaderEvents(s.file, s.subj!)) add(g);
	}
	for (const s of subjects.filter((x) => !x.subj)) {
		for (const g of parsePlan(s.file, null)) {
			add({ ...g, code: codes.get(g.subject.toLowerCase()) ?? g.code });
		}
	}
	return sortGoals([...seen.values()]);
}

// ── Time ──

/**
 * A goal's start and end as local Date times (ms). With `file`, the end
 * includes any "+30 min" extensions.
 */
export function goalTimes(g: Goal, file?: Ext): { start: number; end: number } {
	const [y, mo, d] = g.date.split("-").map(Number);
	const at = (hm: string) => {
		const [h, m] = hm.split(":").map(Number);
		return new Date(y, mo - 1, d, h, m, 0, 0).getTime();
	};
	const extra = (file?.extended?.[g.id] ?? 0) * 60_000;
	return { start: at(g.start), end: at(g.end) + extra };
}

export function localDate(ms: number): string {
	const d = new Date(ms);
	return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** "2h 05m", "42 min", "8d 3h". */
export function formatLeft(ms: number): string {
	const min = Math.max(0, Math.ceil(ms / 60000));
	if (min < 60) return `${min} min`;
	const h = Math.floor(min / 60);
	if (h < 48) return `${h}h ${pad(min % 60)}m`;
	const d = Math.floor(h / 24);
	return `${d}d ${h % 24}h`;
}

export function goalsOn(goals: Goal[], date: string): Goal[] {
	return sortGoals(goals.filter((g) => g.date === date));
}

/** The goal happening now (the latest-started one if two overlap). */
export function currentGoal(goals: Goal[], now: number, file?: Ext): Goal | null {
	let best: Goal | null = null;
	for (const g of goals) {
		if (g.kind === "exam" || g.kind === "quiz") continue;
		const t = goalTimes(g, file);
		if (t.start <= now && now < t.end && (!best || goalTimes(best).start < t.start)) best = g;
	}
	return best;
}

/**
 * The goal to count down now. Normally the block running now (not yet ticked
 * done). When the latest block today was ticked done before its end, the next
 * unticked block today takes over straight away and counts down to its own
 * scheduled end, so finishing early banks the spare time for the next one.
 */
export function activeGoal(file: Pick<GoalsFile, "goals" | "status" | "extended" | "doneAt">, now: number): { goal: Goal; end: number; early: boolean } | null {
	const today = goalsOn(file.goals, localDate(now)).filter((g) => g.kind === "study" || g.kind === "buffer");
	let last: Goal | null = null;
	for (const g of today) if (goalTimes(g, file).start <= now && (!last || goalTimes(last, file).start <= goalTimes(g, file).start)) last = g;
	if (!last) return null;
	const lastEnd = goalTimes(last, file).end;
	if (now < lastEnd && file.status[last.id] !== "done") return { goal: last, end: lastEnd, early: false };
	const doneAt = file.doneAt[last.id];
	const finishedEarly = file.status[last.id] === "done" && typeof doneAt === "number" && doneAt < lastEnd;
	if (!finishedEarly) return null;
	const lastStart = goalTimes(last, file).start;
	const next = today.find((g) => !file.status[g.id] && goalTimes(g, file).start > lastStart && goalTimes(g, file).end > now);
	return next ? { goal: next, end: goalTimes(next, file).end, early: true } : null;
}
/** Every goal running now (an extended one can run alongside the next). */
export function runningGoals(goals: Goal[], now: number, file?: Ext): Goal[] {
	return sortGoals(
		goals.filter((g) => {
			if (g.kind === "exam" || g.kind === "quiz") return false;
			const t = goalTimes(g, file);
			return t.start <= now && now < t.end;
		})
	);
}

/** "+30 min": pushes the goal's deadline back. Nothing else moves. */
export function extendGoal(file: GoalsFile, id: string, minutes = 30): GoalsFile {
	const extended = { ...file.extended, [id]: (file.extended[id] ?? 0) + minutes };
	const status = { ...file.status };
	// An extended goal is running again, not "not done".
	if (status[id] === "not-done") delete status[id];
	const snoozed = { ...file.snoozed };
	delete snoozed[id];
	return { ...file, extended, status, snoozed };
}

/**
 * The first later goal the extended deadline runs into, and by how much:
 * "Overlaps DM · B1–B2 by 15 min". Nothing is shifted automatically.
 */
export function overlapOf(file: GoalsFile, g: Goal): { goal: Goal; minutes: number } | null {
	const t = goalTimes(g, file);
	const base = goalTimes(g).end;
	if (t.end <= base) return null;
	const later = file.goals
		.filter((x) => x.id !== g.id && x.kind !== "exam" && x.kind !== "quiz")
		.map((x) => ({ x, start: goalTimes(x).start }))
		.filter(({ start }) => start >= base && start < t.end)
		.sort((a, b) => a.start - b.start)[0];
	return later ? { goal: later.x, minutes: Math.round((t.end - later.start) / 60_000) } : null;
}

/**
 * Ticks a goal. Anything can be ticked at any time (late included) and
 * untick with null. "done" records when, so a late tick shows as late.
 */
export function markStatus(file: GoalsFile, id: string, status: GoalStatus | null, now: number): GoalsFile {
	const s = { ...file.status };
	const doneAt = { ...file.doneAt };
	if (status) s[id] = status;
	else delete s[id];
	if (status === "done") doneAt[id] = now;
	else delete doneAt[id];
	const snoozed = { ...file.snoozed };
	delete snoozed[id];
	return { ...file, status: s, doneAt, snoozed };
}

/** Ticked done after its (extended) deadline. */
export function doneLate(g: Goal, file: GoalsFile): boolean {
	const at = file.doneAt[g.id];
	return file.status[g.id] === "done" && typeof at === "number" && at > goalTimes(g, file).end;
}

export function nextGoal(goals: Goal[], now: number): Goal | null {
	let best: Goal | null = null;
	for (const g of goals) {
		const t = goalTimes(g);
		if (t.start > now && (!best || t.start < goalTimes(best).start)) best = g;
	}
	return best;
}

/** The next compre exam. Quizzes are left out of the countdown and reminders. */
export function nextExam(goals: Goal[], now: number): Goal | null {
	return nextGoal(goals.filter((g) => g.kind === "exam"), now);
}

const pad2 = (n: number) => String(n).padStart(2, "0");

/**
 * A goal's live time left: "1:23:45" (always h:mm:ss, so the width never
 * jumps). With reduced motion it ticks per minute instead: "1h 23m".
 */
export function formatClock(ms: number, seconds = true): string {
	if (!seconds) return formatLeft(ms);
	const s = Math.max(0, Math.ceil(ms / 1000));
	return `${Math.floor(s / 3600)}:${pad2(Math.floor(s / 60) % 60)}:${pad2(s % 60)}`;
}

/**
 * The compre countdown: "8d 15:46:12", or "15:46:12" on the last day.
 * With reduced motion: "8d 15h 46m", updated once a minute.
 */
export function formatCountdown(ms: number, seconds = true): string {
	const s = Math.max(0, seconds ? Math.ceil(ms / 1000) : Math.ceil(ms / 60000) * 60);
	const d = Math.floor(s / 86400);
	const h = Math.floor(s / 3600) % 24;
	const m = Math.floor(s / 60) % 60;
	if (!seconds) return d ? `${d}d ${h}h ${pad2(m)}m` : `${h}h ${pad2(m)}m`;
	const hms = `${pad2(h)}:${pad2(m)}:${pad2(s % 60)}`;
	return d ? `${d}d ${hms}` : hms;
}

/**
 * Done, not done (ticked ✗, or unanswered after the deadline), or still
 * open. "Not done" is never locked: ticking ✓ later makes it done (late).
 */
export function effectiveStatus(g: Goal, file: Pick<GoalsFile, "status" | "extended">, now: number): GoalStatus | "open" {
	const s = file.status[g.id];
	if (s) return s;
	return goalTimes(g, file).end <= now ? "not-done" : "open";
}

export interface DaySummary {
	date: string;
	total: number;
	done: number;
	notDone: Goal[];
	open: number;
	percent: number;
}

/** Study and buffer blocks only; exams aren't ticked. */
export function daySummary(file: GoalsFile, date: string, now: number): DaySummary {
	const list = goalsOn(file.goals, date).filter((g) => g.kind === "study" || g.kind === "buffer");
	let done = 0;
	let open = 0;
	const notDone: Goal[] = [];
	for (const g of list) {
		const s = effectiveStatus(g, file, now);
		if (s === "done") done++;
		else if (s === "open") open++;
		else notDone.push(g);
	}
	return { date, total: list.length, done, notDone, open, percent: list.length ? Math.round((done / list.length) * 100) : 0 };
}

/** The island's title: "DM · A6–A7". */
export function goalTitle(g: Goal): string {
	if (g.kind === "exam") return `${g.subject} exam`;
	if (g.kind === "quiz") return `${g.subject} quiz`;
	return `${g.subject} · ${g.label}`;
}

// ── Reminders ──

export interface NudgeSettings {
	enabled: boolean;
	/** Minutes before a block to say what's next. */
	leadMin: number;
	/** "HH:MM"; no nudges between quietStart and quietEnd. */
	quietStart: string;
	quietEnd: string;
	/** "HH:MM": when the day review appears if the last block ends later. */
	reviewAt: string;
}

export const DEFAULT_NUDGES: NudgeSettings = { enabled: true, leadMin: 10, quietStart: "00:30", quietEnd: "07:30", reviewAt: "23:30" };

function minutesOfDay(ms: number): number {
	const d = new Date(ms);
	return d.getHours() * 60 + d.getMinutes();
}

function hm(s: string): number {
	const [h, m] = s.split(":").map(Number);
	return h * 60 + m;
}

export function inQuietHours(now: number, s: NudgeSettings): boolean {
	const t = minutesOfDay(now);
	const a = hm(s.quietStart);
	const b = hm(s.quietEnd);
	return a <= b ? t >= a && t < b : t >= a || t < b;
}

export type Nudge =
	| { key: string; type: "up-next"; goal: Goal }
	| { key: string; type: "started"; goal: Goal }
	| { key: string; type: "ask-done"; goal: Goal }
	| { key: string; type: "exam-soon"; goal: Goal }
	| { key: string; type: "day-review"; date: string };

/**
 * The reminders due at `now` that haven't been shown (`fired` holds their
 * keys). Each fires once; a snoozed "Done?" asks again after the snooze.
 */
export function dueNudges(file: GoalsFile, now: number, fired: Set<string>, s: NudgeSettings): Nudge[] {
	if (!s.enabled || inQuietHours(now, s)) return [];
	const out: Nudge[] = [];
	const today = localDate(now);
	const window = 6 * 60 * 1000; // a nudge missed by more than this (PC asleep) is skipped
	for (const g of file.goals) {
		const t = goalTimes(g, file);
		if (g.kind === "quiz") continue; // no reminders for quizzes
		if (g.kind === "exam") {
			// 60 minutes before a compre exam.
			const at = t.start - 60 * 60 * 1000;
			if (now >= at && now < t.start) {
				const key = `exam:${g.id}`;
				if (!fired.has(key)) out.push({ key, type: "exam-soon", goal: g });
			}
			continue;
		}
		const lead = t.start - s.leadMin * 60 * 1000;
		if (now >= lead && now < t.start && now - lead < window) {
			const key = `next:${g.id}`;
			if (!fired.has(key)) out.push({ key, type: "up-next", goal: g });
		}
		if (now >= t.start && now < t.end && now - t.start < window) {
			const key = `start:${g.id}`;
			if (!fired.has(key)) out.push({ key, type: "started", goal: g });
		}
		if (now >= t.end && !file.status[g.id] && now - t.end < 2 * 60 * 60 * 1000) {
			const snoozedUntil = file.snoozed[g.id];
			// An extended goal asks again at its new deadline.
			const ext = file.extended[g.id] ? `+${file.extended[g.id]}` : "";
			const key = snoozedUntil ? `ask:${g.id}${ext}:${snoozedUntil}` : `ask:${g.id}${ext}`;
			if ((!snoozedUntil || now >= snoozedUntil) && !fired.has(key)) out.push({ key, type: "ask-done", goal: g });
		}
	}
	// The day review: after today's last block, or at the review time.
	const todays = goalsOn(file.goals, today).filter((g) => g.kind === "study" || g.kind === "buffer");
	if (todays.length) {
		const lastEnd = Math.max(...todays.map((g) => goalTimes(g, file).end));
		const reviewAt = new Date(now);
		reviewAt.setHours(Math.floor(hm(s.reviewAt) / 60), hm(s.reviewAt) % 60, 0, 0);
		if (now >= Math.min(lastEnd, reviewAt.getTime())) {
			const key = `review:${today}`;
			if (!fired.has(key)) out.push({ key, type: "day-review", date: today });
		}
	}
	return out;
}

/** Moves a goal to a new day and time (from the day review). */
export function moveGoal(file: GoalsFile, id: string, date: string, start: string, end: string): GoalsFile {
	const goals = file.goals.map((g) => (g.id === id ? { ...g, date, start, end, id: goalId(date, start, g.subject), source: "manual" as const } : g));
	const status = { ...file.status };
	delete status[id];
	const extended = { ...file.extended };
	delete extended[id];
	return { ...file, goals: sortGoals(goals), status, extended };
}

/** The day's buffer block, if it has one (moving a missed goal there). */
export function bufferOn(goals: Goal[], date: string): Goal | null {
	return goalsOn(goals, date).find((g) => g.kind === "buffer") ?? null;
}

/** Normalizes a stored file (older or partial JSON). */
export function normalizeGoalsFile(v: unknown): GoalsFile {
	const o = (v && typeof v === "object" ? v : {}) as Partial<GoalsFile>;
	return {
		version: 1,
		importedAt: typeof o.importedAt === "number" ? o.importedAt : null,
		goals: Array.isArray(o.goals) ? sortGoals(o.goals.filter((g) => g && g.id && g.date && g.start && g.end)) : [],
		status: o.status && typeof o.status === "object" ? (o.status as Record<string, GoalStatus>) : {},
		snoozed: o.snoozed && typeof o.snoozed === "object" ? (o.snoozed as Record<string, number>) : {},
		extended: o.extended && typeof o.extended === "object" ? (o.extended as Record<string, number>) : {},
		doneAt: o.doneAt && typeof o.doneAt === "object" ? (o.doneAt as Record<string, number>) : {}
	};
}

/**
 * The topic in words, without the label or page numbers: "A6–A7: direct,
 * contrapositive, …" → "direct, contrapositive, …" (shortened).
 */
export function topicName(g: Goal, max = 60): string {
	let t = plain(g.text);
	const stage = /^(S\d|P|S\d \+ S\d)\s·\s/.exec(t);
	if (stage) t = t.slice(stage[0].length);
	const colon = t.indexOf(":");
	if (colon > 0 && colon <= 34) t = t.slice(colon + 1).trim();
	else if (t.startsWith(g.label)) t = t.slice(g.label.length).replace(/^[\s:–-]+/, "");
	if (!t || t === g.label) return "";
	return t.length > max ? `${t.slice(0, max - 1).trimEnd()}…` : t;
}

/** "20:00–21:30" (with an extension: "20:00–22:00 (+30)"). */
export function timeRange(g: Goal, file?: Ext): string {
	const ext = file?.extended?.[g.id];
	if (!ext) return `${g.start}–${g.end}`;
	const [h, m] = g.end.split(":").map(Number);
	const end = h * 60 + m + ext;
	return `${g.start}–${pad(Math.floor(end / 60) % 24)}:${pad(end % 60)} (+${ext})`;
}
