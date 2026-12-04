import { describe, expect, test } from "bun:test";
import {
	DEFAULT_NUDGES,
	activeGoal,
	EMPTY_GOALS,
	daySummary,
	doneLate,
	dueNudges,
	effectiveStatus,
	extendGoal,
	formatClock,
	formatCountdown,
	formatLeft,
	goalTimes,
	markStatus,
	moveGoal,
	nextExam,
	normalizeGoalsFile,
	overlapOf,
	parseDay,
	parseStudyPlans,
	parseTimeRange,
	runningGoals,
	shortLabel,
	timeRange,
	topicName,
	type GoalsFile
} from "./goals";

// Small fixtures in the same shapes as real study plans (no personal data).
const TIMETABLE = {
	name: "Plans/Study_Timetable_1-2_Nov.md",
	text: `# Study Timetable

## Mon 23 Nov — Algebra, DM

| Time | Subject | What exactly | Pages |
|---|---|---|---|
| 09:00–09:30 | ERA | Ch 9 crude: Your Turn for 9.1 and 9.2 | 505–527 |
| 12:30–13:15 | — | Lunch | |
| 13:15–15:00 | ERA | **Quiz prep 7.1–7.3:** redo the trickiest Your Turn | 412–456 |
| **15:00–16:00** | **ERA** | **QUIZ** | |
| 20:00–21:30 | DM | A6–A7: direct, contrapositive, contradiction | 73–100 |
| 21:30–22:45 | DM | B1–B2: induction, strong induction | 101–127 |

## Fri 27 Nov — finish

| Time | Subject | What exactly | Pages |
|---|---|---|---|
| 22:15–23:15 | All | Buffer for any block that ran over | — |
`
};

const DM = {
	name: "Plans/DM_MATH_F213_Plan.md",
	text: `# Discrete Mathematics (MATH F213): Study Plan

**Exam:** Thu 3 Dec 2026, 09:30–12:30 (FN), Room G101

## Part 1: Heavy pass (23–27 Nov)

| Day | Time | What exactly | Pages |
|---|---|---|---|
| Mon 23 | 20:00–21:30 | A6–A7: direct, contrapositive, contradiction, cases, disproof by counterexample, plus their past-exam questions | 73–100 |

### Day 1: Tue 1 Dec (after the M3 exam)
| Time | Stage | What exactly | Pages |
|---|---|---|---|
| 16:00–18:00 | S1 | Summary questions; mark green / amber / red | 50 |
| 18:00–18:45 | — | Dinner | |
| 22:00–24:00 | **P** | **Proofs, Day 1:** sup/inf facts | 15–334 |

### Thu 3 Dec: exam day
| Time | What |
|---|---|
| 07:30–08:30 | Theorem sheet + mistake list |
| **09:30–12:30** | **DM EXAM (G101)** |
| 16:00 | Opt revision starts |
`
};

const ERA = {
	name: "ERA_MATH_F214_Plan.md",
	text: `# Elementary Real Analysis (MATH F214): Study Plan

**Exam:** Sat 12 Dec 2026, 09:30–12:30 (FN), Room G201
**Quiz:** Mon 23 Nov, 15:00–16:00, on §7.1–7.3

| Day | Time | What exactly | Pages |
|---|---|---|---|
| Sun 22 | 22:00–24:00 | §7.4 Darboux + Ch 8 crude | 457–504 |
| Mon 23 | 09:00–09:30 | Ch 9 crude: Your Turn for 9.1 and 9.2 | 505–527 |
`
};

const at = (date: string, hm: string) => {
	const [y, m, d] = date.split("-").map(Number);
	const [h, mi] = hm.split(":").map(Number);
	return new Date(y, m - 1, d, h, mi).getTime();
};

describe("reading study plans", () => {
	test("dates, times and labels", () => {
		expect(parseDay("Sun 22")).toBe("2026-11-22");
		expect(parseDay("**Mon 23**")).toBe("2026-11-23");
		expect(parseDay("### Tue 8 Dec")).toBe("2026-12-08");
		expect(parseDay("Day 1: Thu 10 Dec (after the HSS exam)")).toBe("2026-12-10");
		expect(parseDay("Tue 1")).toBe("2026-12-01");
		expect(parseDay("Lunch")).toBeNull();
		expect(parseTimeRange("**15:00–16:00**")).toEqual(["15:00", "16:00"]);
		expect(parseTimeRange("22:00–24:00")).toEqual(["22:00", "24:00"]);
		expect(parseTimeRange("16:00")).toBeNull();
		expect(shortLabel("A6–A7: direct, contrapositive")).toBe("A6–A7");
		expect(shortLabel("Ch 2 part 1: §2.2 subgroup test")).toBe("Ch 2 part 1");
	});

	test("every timed row of each file, without meals or start-only rows", () => {
		const goals = parseStudyPlans([TIMETABLE, DM, ERA]);
		const count = (file: string) => goals.filter((g) => g.subject === file).length;
		// DM: 23 Nov A6–A7 + B1–B2 (timetable), 1 Dec S1 + P, 3 Dec sheet + exam (header exam is the same slot).
		expect(count("DM")).toBe(6);
		// ERA: 22 Nov, 23 Nov 09:00, quiz prep, quiz, 12 Dec exam.
		expect(count("ERA")).toBe(5);
		expect(count("All")).toBe(1);
		expect(goals.some((g) => /lunch|dinner/i.test(g.text))).toBe(false);
		expect(goals.some((g) => /revision starts/.test(g.text))).toBe(false);
	});

	test("a row in both the timetable and a subject plan counts once (the plan's fuller text wins)", () => {
		const goals = parseStudyPlans([TIMETABLE, DM, ERA]);
		const dm = goals.filter((g) => g.date === "2026-11-23" && g.start === "20:00");
		expect(dm).toHaveLength(1);
		expect(dm[0].text).toContain("past-exam questions");
		expect(dm[0].code).toBe("MATH F213");
		const era = goals.filter((g) => g.date === "2026-11-23" && g.start === "09:00");
		expect(era).toHaveLength(1);
		// Timetable-only rows still take the subject's code.
		const b = goals.find((g) => g.label === "B1–B2")!;
		expect(b.code).toBe("MATH F213");
	});

	test("kinds, stages and the midnight end", () => {
		const goals = parseStudyPlans([TIMETABLE, DM, ERA]);
		const quiz = goals.find((g) => g.kind === "quiz")!;
		expect([quiz.subject, quiz.date, quiz.start, quiz.end]).toEqual(["ERA", "2026-11-23", "15:00", "16:00"]);
		expect(goals.filter((g) => g.kind === "exam").map((g) => `${g.subject} ${g.date} ${g.start}`).sort()).toEqual([
			"DM 2026-12-03 09:30",
			"ERA 2026-12-12 09:30"
		]);
		expect(goals.find((g) => g.kind === "buffer")?.subject).toBe("All");
		const proofs = goals.find((g) => g.text.includes("sup/inf"))!;
		expect(proofs.text.startsWith("P · ")).toBe(true);
		const late = goals.find((g) => g.date === "2026-11-22")!;
		const t = goalTimes(late);
		expect(t.end - t.start).toBe(2 * 60 * 60 * 1000);
		expect(new Date(t.end).getDate()).toBe(23); // 24:00 = midnight
	});

	test("the island shows subject, topic and time, never page numbers", () => {
		const goals = parseStudyPlans([TIMETABLE, DM, ERA]);
		const a = goals.find((g) => g.label === "A6–A7")!;
		expect(topicName(a)).toContain("direct, contrapositive");
		expect(topicName(a)).not.toMatch(/73|100/);
		expect(timeRange(a)).toBe("20:00–21:30");
	});
});

function fileWith(...ts: [string, string, string, string][]): GoalsFile {
	return normalizeGoalsFile({
		...EMPTY_GOALS,
		goals: ts.map(([id, date, start, end]) => ({
			id,
			date,
			start,
			end,
			subject: "DM",
			code: "",
			label: id,
			text: id,
			pages: "",
			kind: "study",
			source: "import"
		}))
	});
}

describe("reminders", () => {
	const f = fileWith(["a", "2026-11-23", "20:00", "21:30"], ["b", "2026-11-23", "21:30", "22:45"]);

	test("up next, started, Done? and the day review, once each", () => {
		const fired = new Set<string>();
		const types = (now: number) => dueNudges(f, now, fired, DEFAULT_NUDGES).map((n) => n.type);
		expect(types(at("2026-11-23", "19:51"))).toEqual(["up-next"]);
		expect(types(at("2026-11-23", "20:01"))).toEqual(["started"]);
		const ask = dueNudges(f, at("2026-11-23", "21:31"), fired, DEFAULT_NUDGES);
		expect(ask.map((n) => n.type).sort()).toEqual(["ask-done", "started"]);
		for (const n of ask) fired.add(n.key);
		expect(dueNudges(f, at("2026-11-23", "21:32"), fired, DEFAULT_NUDGES).map((n) => n.type)).toEqual([]);
		expect(types(at("2026-11-23", "22:46"))).toContain("day-review");
	});

	test("quiet hours and off", () => {
		expect(dueNudges(f, at("2026-11-23", "19:51"), new Set(), { ...DEFAULT_NUDGES, quietStart: "19:00", quietEnd: "20:30" })).toEqual([]);
		expect(dueNudges(f, at("2026-11-23", "19:51"), new Set(), { ...DEFAULT_NUDGES, enabled: false })).toEqual([]);
	});

	test("an unanswered block counts as not done", () => {
		const a = f.goals[0];
		expect(effectiveStatus(a, f, at("2026-11-23", "21:00"))).toBe("open");
		expect(effectiveStatus(a, f, at("2026-11-23", "21:31"))).toBe("not-done");
		expect(formatLeft(42 * 60_000)).toBe("42 min");
		expect(formatLeft((2 * 60 + 5) * 60_000)).toBe("2h 05m");
	});
});

describe("+30 min", () => {
	const f = fileWith(["a", "2026-11-23", "20:00", "21:30"], ["b", "2026-11-23", "21:30", "22:45"]);

	test("extends the deadline, can repeat, and moves nothing else", () => {
		const once = extendGoal(f, "a");
		const twice = extendGoal(once, "a");
		expect(goalTimes(f.goals[0], twice).end - goalTimes(f.goals[0]).end).toBe(60 * 60_000);
		expect(goalTimes(f.goals[1], twice)).toEqual(goalTimes(f.goals[1]));
		expect(timeRange(f.goals[0], twice)).toBe("20:00–22:30 (+60)");
	});

	test("says what it overlaps, and both blocks run side by side", () => {
		const ext = extendGoal(f, "a", 15);
		const o = overlapOf(ext, ext.goals[0])!;
		expect(o.goal.id).toBe("b");
		expect(o.minutes).toBe(15);
		expect(overlapOf(f, f.goals[0])).toBeNull();
		expect(runningGoals(ext.goals, at("2026-11-23", "21:40"), ext).map((g) => g.id)).toEqual(["a", "b"]);
	});

	test("asks Done? again at the new deadline, and an extended ✗ goal is running again", () => {
		const fired = new Set<string>();
		for (const n of dueNudges(f, at("2026-11-23", "21:31"), fired, DEFAULT_NUDGES)) fired.add(n.key);
		const ext = extendGoal(markStatus(f, "a", "not-done", at("2026-11-23", "21:31")), "a");
		expect(ext.status.a).toBeUndefined();
		expect(dueNudges(ext, at("2026-11-23", "21:40"), fired, DEFAULT_NUDGES).some((n) => n.type === "ask-done")).toBe(false);
		expect(dueNudges(ext, at("2026-11-23", "22:01"), fired, DEFAULT_NUDGES).some((n) => n.type === "ask-done")).toBe(true);
	});
});

describe("late completion", () => {
	const f = fileWith(["a", "2026-11-23", "20:00", "21:30"], ["b", "2026-11-23", "21:30", "22:45"]);

	test("an incomplete goal can be ticked later, counts as done late, and updates the day", () => {
		const night = at("2026-11-23", "23:50");
		expect(daySummary(f, "2026-11-23", night)).toMatchObject({ done: 0, total: 2, percent: 0 });
		const notDone = markStatus(f, "a", "not-done", at("2026-11-23", "21:31"));
		const late = markStatus(notDone, "a", "done", night);
		expect(late.status.a).toBe("done");
		expect(late.doneAt.a).toBe(night);
		expect(doneLate(late.goals[0], late)).toBe(true);
		expect(daySummary(late, "2026-11-23", night)).toMatchObject({ done: 1, percent: 50 });
		const onTime = markStatus(f, "b", "done", at("2026-11-23", "22:40"));
		expect(doneLate(onTime.goals[1], onTime)).toBe(false);
	});

	test("a tick can be undone", () => {
		const done = markStatus(f, "a", "done", at("2026-11-23", "21:00"));
		const undone = markStatus(done, "a", null, at("2026-11-23", "21:05"));
		expect(undone.status.a).toBeUndefined();
		expect(undone.doneAt.a).toBeUndefined();
	});

	test("a missed goal can move to tomorrow", () => {
		const moved = moveGoal(f, "a", "2026-11-24", "23:00", "23:59");
		const g = moved.goals.find((x) => x.date === "2026-11-24")!;
		expect(g.start).toBe("23:00");
		expect(g.source).toBe("manual");
		expect(moved.goals.find((x) => x.id === "a")).toBeUndefined();
	});
});

describe("live timers", () => {
	test("goal time left is always h:mm:ss, so its width never jumps", () => {
		expect(formatClock((1 * 3600 + 23 * 60 + 45) * 1000)).toBe("1:23:45");
		expect(formatClock(59_000)).toBe("0:00:59");
		expect(formatClock(-5000)).toBe("0:00:00");
		expect(formatClock(1500)).toBe("0:00:02"); // counts down to zero, never shows 0 early
	});
	test("reduced motion drops the seconds", () => {
		expect(formatClock((83 * 60 + 10) * 1000, false)).toBe("1h 24m");
		expect(formatCountdown(((8 * 24 + 15) * 3600 + 46 * 60 + 12) * 1000, false)).toBe("8d 15h 47m");
	});
	test("compre countdown has days, then hh:mm:ss", () => {
		expect(formatCountdown(((8 * 24 + 15) * 3600 + 46 * 60 + 12) * 1000)).toBe("8d 15:46:12");
		expect(formatCountdown((5 * 3600 + 7) * 1000)).toBe("05:00:07");
	});
	test("the countdown skips quizzes and picks the next compre", () => {
		const g = (id: string, kind: "exam" | "quiz", date: string) => ({ id, kind, date, start: "09:30", end: "12:30", subject: id, code: "", label: "", text: "", pages: "" });
		const list = [g("ERA", "quiz", "2026-11-23"), g("M3", "exam", "2026-12-01"), g("DM", "exam", "2026-12-03")];
		expect(nextExam(list, new Date(2026, 10, 22, 12).getTime())?.id).toBe("M3");
		expect(nextExam(list, new Date(2026, 11, 1, 10).getTime())?.id).toBe("DM");
	});
	test("no reminder for a quiz", () => {
		const quiz = { id: "q", kind: "quiz" as const, date: "2026-11-23", start: "15:00", end: "16:00", subject: "ERA", code: "", label: "Quiz", text: "Quiz", pages: "" };
		const file = { ...EMPTY_GOALS, goals: [quiz] };
		const due = dueNudges(file, new Date(2026, 10, 23, 14, 30).getTime(), new Set(), DEFAULT_NUDGES);
		expect(due.filter((n) => n.type === "exam-soon")).toEqual([]);
	});
});
describe("finishing early", () => {
	const mk = (id: string, start: string, end: string) => ({ id, kind: "study" as const, date: "2026-11-23", start, end, subject: id, code: "", label: id, text: id, pages: "" });
	const at = (hhmm: string) => new Date(`2026-11-23T${hhmm}:00`).getTime();
	const base = { ...EMPTY_GOALS, goals: [mk("A", "08:00", "09:30"), mk("B", "11:00", "12:30"), mk("C", "13:00", "14:00")] };

	test("the running block counts down to its own end", () => {
		const a = activeGoal(base, at("09:00"))!;
		expect([a.goal.id, a.end, a.early]).toEqual(["A", at("09:30"), false]);
	});
	test("ticked done early: the next goal takes over at once, counting to its scheduled end", () => {
		const done = markStatus(base, "A", "done", at("09:00"));
		const a = activeGoal(done, at("09:00"))!;
		expect([a.goal.id, a.end, a.early]).toEqual(["B", at("12:30"), true]);
		// Still B after A's slot is over, without waiting for 11:00.
		expect(activeGoal(done, at("10:15"))!.goal.id).toBe("B");
	});
	test("finishing B early too moves on to C", () => {
		let f = markStatus(base, "A", "done", at("09:00"));
		f = markStatus(f, "B", "done", at("10:00"));
		expect(activeGoal(f, at("10:00"))!.goal.id).toBe("C");
	});
	test("done on time (after the end) is not early: wait for the next slot", () => {
		const f = markStatus(base, "A", "done", at("09:40"));
		expect(activeGoal(f, at("10:00"))).toBeNull();
	});
	test("nothing left today after an early finish: no goal (the compre timer shows)", () => {
		const f = markStatus(markStatus(markStatus(base, "A", "done", at("09:00")), "B", "done", at("11:30")), "C", "done", at("13:10"));
		expect(activeGoal(f, at("13:10"))).toBeNull();
	});
});