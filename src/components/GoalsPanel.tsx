import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronLeft, ChevronRight, Clock, GraduationCap, MoveRight, Plus, X } from "lucide-react";
import {
	activeGoal,
	bufferOn,
	daySummary,
	doneLate,
	effectiveStatus,
	formatClock,
	formatCountdown,
	goalTimes,
	goalTitle,
	goalsOn,
	localDate,
	nextExam,
	overlapOf,
	timeRange,
	topicName,
	type Goal,
	type GoalsFile
} from "../goals";
import type { useGoals } from "../useGoals";
import { LiveCountdown } from "./LiveCountdown";

type GoalsApi = ReturnType<typeof useGoals>;

export function addDays(date: string, n: number): string {
	const [y, m, d] = date.split("-").map(Number);
	return localDate(new Date(y, m - 1, d + n, 12).getTime());
}

function dayName(date: string, today: string): string {
	if (date === today) return "Today";
	if (date === addDays(today, -1)) return "Yesterday";
	if (date === addDays(today, 1)) return "Tomorrow";
	const [y, m, d] = date.split("-").map(Number);
	return new Date(y, m - 1, d).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

function clock(ms: number): string {
	const d = new Date(ms);
	return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** "M3 compre 8d 15:46:12", ticking: the next compre exam (never a quiz). */
export function CompreChip({ exam, title }: { exam: Goal; title?: string }) {
	const at = goalTimes(exam).start;
	return (
		<span className="goals-compre" title={title ?? `${goalTitle(exam)} at ${exam.start} on ${exam.date}`}>
			<GraduationCap size={12} aria-hidden="true" />
			<span>
				{exam.subject} compre
				<strong>
					<LiveCountdown to={at} format={formatCountdown} />
				</strong>
			</span>
		</span>
	);
}

/** The goal whose "Done?" is waiting: ended, not ticked, not snoozed (oldest first). */
export function pendingAsk(file: GoalsFile, now: number): Goal | null {
	const ask = file.goals
		.filter((g) => (g.kind === "study" || g.kind === "buffer") && !file.status[g.id])
		.filter((g) => {
			const end = goalTimes(g, file).end;
			const snoozed = file.snoozed[g.id];
			return end <= now && now - end < 3 * 60 * 60 * 1000 && (!snoozed || now >= snoozed);
		});
	return ask[0] ?? null;
}

/** Tomorrow's slot for a missed goal: right after tomorrow's last block. */
function tomorrowSlot(file: GoalsFile, g: Goal, today: string): { date: string; start: string; end: string } {
	const date = addDays(g.date > today ? g.date : today, 1);
	const t = goalTimes(g);
	const minutes = Math.max(30, Math.round((t.end - t.start) / 60000));
	const last = goalsOn(file.goals, date).filter((x) => x.kind !== "exam" && x.kind !== "quiz").pop();
	let start = 9 * 60;
	if (last) {
		const [h, m] = last.end.split(":").map(Number);
		start = Math.min(h * 60 + m + 15, 24 * 60 - minutes);
	}
	const fmt = (v: number) => `${String(Math.floor(v / 60)).padStart(2, "0")}:${String(v % 60).padStart(2, "0")}`;
	return { date, start: fmt(start), end: fmt(Math.min(start + minutes, 24 * 60)) };
}

/** "Overlaps DM · B1–B2 by 15 min", for an extended goal. */
export function overlapText(file: GoalsFile, g: Goal): string | null {
	const o = overlapOf(file, g);
	return o ? `Overlaps ${goalTitle(o.goal)} by ${o.minutes} min` : null;
}

export function GoalsPanel({ goals, now }: { goals: GoalsApi; now: number }) {
	const today = localDate(now);
	const [date, setDate] = useState(today);
	const { file } = goals;
	const list = useMemo(() => goalsOn(file.goals, date), [file.goals, date]);
	const summary = daySummary(file, date, now);
	const ask = pendingAsk(file, now);
	const activeId = date === today ? activeGoal(file, now)?.goal.id ?? null : null;
	const exam = nextExam(file.goals, now);
	const days = useMemo(() => [...new Set(file.goals.map((g) => g.date))].sort(), [file.goals]);
	// Long days scroll: open on the current goal (or the next open one).
	const listRef = useRef<HTMLDivElement>(null);
	const focusId = activeId ?? list.find((g) => !file.status[g.id] && goalTimes(g, file).end > now)?.id ?? null;
	useEffect(() => {
		const el = focusId ? listRef.current?.querySelector<HTMLElement>(`[data-goal="${focusId}"]`) : null;
		if (el) el.scrollIntoView({ block: "nearest" });
		else listRef.current?.scrollTo({ top: 0 });
		// eslint-disable-next-line react-hooks/exhaustive-deps
	}, [date, focusId]);
	const canPrev = days.length > 0 && date > days[0];
	const canNext = days.length > 0 && date < days[days.length - 1];

	if (file.goals.length === 0) {
		return (
			<div className="goals-panel goals-empty">
				<GraduationCap size={22} />
				<span>No goals yet. Import your study plan in Settings → Goals.</span>
			</div>
		);
	}

	return (
		<div className="goals-panel" onClick={(e) => e.stopPropagation()}>
			<div className="goals-head">
				<button type="button" className="home-icon-btn" aria-label="Previous day" disabled={!canPrev} onClick={() => setDate(addDays(date, -1))}>
					<ChevronLeft size={16} />
				</button>
				<button type="button" className="goals-day" onClick={() => setDate(today)} aria-label="Back to today">
					<span className="goals-day-name">{dayName(date, today)}</span>
					<span className="goals-day-sub">
						{summary.total ? `${summary.done} of ${summary.total} done` : "Nothing planned"}
						{summary.notDone.length > 0 ? ` · ${summary.notDone.length} incomplete` : ""}
					</span>
				</button>
				<button type="button" className="home-icon-btn" aria-label="Next day" disabled={!canNext} onClick={() => setDate(addDays(date, 1))}>
					<ChevronRight size={16} />
				</button>
				{exam && <CompreChip exam={exam} title={`${goalTitle(exam)}: ${dayName(exam.date, today)} at ${exam.start}`} />}
			</div>

			{ask && date === today && (
				<div className="goals-ask" role="group" aria-label="Did you finish this block?" aria-live="polite">
					<div className="goals-ask-text">
						<span className="goals-ask-title">Done? {goalTitle(ask)}</span>
						<span className="goals-ask-sub">
							{timeRange(ask, file)}
							{topicName(ask) ? ` · ${topicName(ask)}` : ""}
						</span>
					</div>
					<button type="button" className="goals-btn ok" onClick={() => goals.setStatus(ask.id, "done")}>
						<Check size={14} /> Done
					</button>
					<button type="button" className="goals-btn no" onClick={() => goals.setStatus(ask.id, "not-done")}>
						<X size={14} /> Not Done
					</button>
					<button type="button" className="goals-btn" onClick={() => goals.extend(ask.id, 30)} aria-label={`Give ${goalTitle(ask)} 30 more minutes`}>
						<Plus size={13} /> 30 Min
					</button>
					<button type="button" className="goals-btn" onClick={() => goals.snooze(ask.id, 15)} aria-label="Ask again in 15 minutes">
						<Clock size={13} /> Later
					</button>
				</div>
			)}

			<div className="goals-list" role="list" ref={listRef}>
				{list.map((g) => {
					const t = goalTimes(g, file);
					const status = effectiveStatus(g, file, now);
					// The goal counting down (after an early finish, the next one).
					const live = g.id === activeId;
					const tickable = g.kind === "study" || g.kind === "buffer";
					const incomplete = tickable && status === "not-done";
					const buffer = bufferOn(file.goals, g.date);
					const topic = topicName(g);
					const overlap = live && file.extended[g.id] ? overlapText(file, g) : null;
					let sub = timeRange(g, file);
					if (status === "done" && doneLate(g, file)) sub += ` · done late at ${clock(file.doneAt[g.id])}`;
					if (incomplete) sub += " · incomplete";
					return (
						<div key={g.id} data-goal={g.id} role="listitem" className={`goals-row ${live ? "live" : ""} ${status} ${g.kind}`}>
							<div className="goals-what">
								<span className="goals-title">
									{goalTitle(g)}
									{topic ? <span className="goals-topic">: {topic}</span> : null}
								</span>
								<span className="goals-sub">
									{live && <LiveCountdown className="goals-left" to={t.end} format={formatClock} suffix=" left · " />}
									{overlap ? `${sub} · ${overlap}` : sub}
								</span>
							</div>
							{live && tickable && (
								<button type="button" className="goals-btn" onClick={() => goals.extend(g.id, 30)} aria-label={`Give ${goalTitle(g)} 30 more minutes`}>
									<Plus size={13} /> 30 Min
								</button>
							)}
							{incomplete && g.date <= today && (
								<div className="goals-move">
									{buffer && buffer.id !== g.id && goalTimes(buffer, file).end > now && (
										<button type="button" className="goals-btn" onClick={() => goals.move(g.id, buffer.date, buffer.start, buffer.end)} aria-label={`Move ${goalTitle(g)} to the buffer block`}>
											<MoveRight size={13} /> To Buffer
										</button>
									)}
									<button
										type="button"
										className="goals-btn"
										onClick={() => {
											const s = tomorrowSlot(file, g, today);
											goals.move(g.id, s.date, s.start, s.end);
										}}
										aria-label={`Move ${goalTitle(g)} to tomorrow`}
									>
										<MoveRight size={13} /> To Tomorrow
									</button>
								</div>
							)}
							{tickable && (
								<div className="goals-ticks">
									<button
										type="button"
										className={`goals-tick ok ${status === "done" ? "on" : ""}`}
										aria-pressed={status === "done"}
										aria-label={status === "done" ? `Undo done for ${goalTitle(g)}` : `Mark ${goalTitle(g)} done`}
										onClick={() => goals.setStatus(g.id, status === "done" ? null : "done")}
									>
										<Check size={14} />
									</button>
									<button
										type="button"
										className={`goals-tick no ${file.status[g.id] === "not-done" ? "on" : ""}`}
										aria-pressed={file.status[g.id] === "not-done"}
										aria-label={`Mark ${goalTitle(g)} not done`}
										onClick={() => goals.setStatus(g.id, file.status[g.id] === "not-done" ? null : "not-done")}
									>
										<X size={14} />
									</button>
								</div>
							)}
						</div>
					);
				})}
				{list.length === 0 && <span className="goals-none">Nothing planned for this day.</span>}
			</div>

			{exam && (
				<div className="goals-foot">
					<GraduationCap size={13} /> {goalTitle(exam)}: {dayName(exam.date, today)} at {exam.start}
				</div>
			)}
		</div>
	);
}

/**
 * The preview shown while hovering a goal in the closed island: the current
 * block (or the next one), its topic, progress, time left and the compre
 * countdown, with quick ✓ Done and +30 Min. Clicking it opens the Goals view.
 */
export function GoalPeek({ goals, now, onOpen }: { goals: GoalsApi; now: number; onOpen: () => void }) {
	const { file } = goals;
	// The goal counting down now; after an early finish, already the next one.
	const act = activeGoal(file, now);
	const running = act?.goal ?? null;
	const upcoming = running
		? null
		: file.goals
				.filter((g) => g.kind !== "exam" && g.kind !== "quiz" && goalTimes(g, file).start > now)
				.sort((a, b) => goalTimes(a, file).start - goalTimes(b, file).start)[0] ?? null;
	const g = running ?? upcoming;
	const exam = nextExam(file.goals, now);
	if (!g) return null;
	const t = goalTimes(g, file);
	const progress = running && !act?.early ? Math.min(1, Math.max(0, (now - t.start) / Math.max(1, t.end - t.start))) : 0;
	const topic = topicName(g, 140);
	const overlap = running && file.extended[g.id] ? overlapText(file, g) : null;
	// One short line: "2:22:17 left · until 15:45" (the overlap gets its own).
	const when = running ? `until ${clock(t.end)}` : timeRange(g, file);
	return (
		// The whole card opens Goals on click; for keyboard and screen readers
		// the title is the real "open" button, so no button sits inside another.
		<div
			className="goal-peek"
			onClick={(e) => {
				e.stopPropagation();
				onOpen();
			}}
		>
			<div className="goal-peek-top">
				<button
					type="button"
					className="goal-peek-title"
					title={g.text}
					aria-label={`${running ? "Now" : "Next"}: ${goalTitle(g)}, ${when}. Open Goals`}
					onClick={(e) => {
						e.stopPropagation();
						onOpen();
					}}
				>
					{running ? "" : "Next: "}
					{goalTitle(g)}
				</button>
				{exam && <CompreChip exam={exam} />}
			</div>
			{topic && (
				<span className="goal-peek-topic" title={g.text}>
					{topic}
				</span>
			)}
			{running && (
				<div className="goal-peek-bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(progress * 100)} aria-label="Block progress">
					<span style={{ width: `${Math.round(progress * 100)}%` }} />
				</div>
			)}
			{overlap && <span className="goal-peek-overlap">{overlap}</span>}
			<div className="goal-peek-meta">
				<span>
					{running ? (
						<LiveCountdown className="goal-peek-left" to={t.end} format={formatClock} suffix=" left" />
					) : (
						<LiveCountdown to={t.start} format={formatClock} prefix="Starts in " />
					)}
					{` · ${when}`}
				</span>
				{running && (
					<span className="goal-peek-actions">
						<button
							type="button"
							className="goals-btn ok"
							aria-label={`Mark ${goalTitle(g)} done`}
							onClick={(e) => {
								e.stopPropagation();
								goals.setStatus(g.id, "done");
							}}
						>
							<Check size={13} /> Done
						</button>
						<button
							type="button"
							className="goals-btn"
							aria-label={`Give ${goalTitle(g)} 30 more minutes`}
							onClick={(e) => {
								e.stopPropagation();
								goals.extend(g.id, 30);
							}}
						>
							<Plus size={13} /> 30 Min
						</button>
					</span>
				)}
			</div>
		</div>
	);
}
