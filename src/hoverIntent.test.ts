import { describe, expect, test } from "bun:test";
import { createHoverIntent, createLinger, DOWNLOADS_LINGER_MS, hoverOpens, type IntentClock } from "./hoverIntent";

/** A manual clock: timers fire only when the test advances time. */
function fakeClock() {
	let now = 0;
	let id = 0;
	const timers = new Map<number, { at: number; fn: () => void }>();
	const clock: IntentClock = {
		set(fn, ms) {
			timers.set(++id, { at: now + ms, fn });
			return id;
		},
		clear(i) {
			timers.delete(i);
		}
	};
	const advance = (ms: number) => {
		now += ms;
		for (const [i, t] of [...timers].sort((a, b) => a[1].at - b[1].at)) {
			if (t.at <= now && timers.has(i)) {
				timers.delete(i);
				t.fn();
			}
		}
	};
	return { clock, advance, pending: () => timers.size };
}

function setup() {
	const c = fakeClock();
	const log: boolean[] = [];
	const intent = createHoverIntent((o) => log.push(o), { openMs: 150, closeMs: 250 }, c.clock);
	return { ...c, log, intent };
}

describe("goal card hover intent", () => {
	test("opens only after resting 150ms on the bubble", () => {
		const { intent, advance, log } = setup();
		intent.enter();
		advance(149);
		expect(log).toEqual([]);
		advance(1);
		expect(log).toEqual([true]);
	});
	test("brushing past never opens it", () => {
		const { intent, advance, log, pending } = setup();
		intent.enter();
		advance(80);
		intent.leave();
		advance(1000);
		expect(log).toEqual([]);
		expect(pending()).toBe(0);
	});
	test("moving from the bubble to the card keeps it open", () => {
		const { intent, advance, log } = setup();
		intent.enter();
		advance(150);
		intent.leave(); // left the bubble...
		advance(100);
		intent.enter(); // ...onto the card
		advance(1000);
		expect(log).toEqual([true]);
	});
	test("closes 250ms after leaving both", () => {
		const { intent, advance, log } = setup();
		intent.enter();
		advance(150);
		intent.leave();
		advance(249);
		expect(log).toEqual([true]);
		advance(1);
		expect(log).toEqual([true, false]);
		expect(intent.isOpen()).toBe(false);
	});
	test("closeNow is the safety exit and leaves nothing pending", () => {
		const { intent, advance, log, pending } = setup();
		intent.enter();
		advance(150);
		intent.closeNow();
		expect(log).toEqual([true, false]);
		expect(pending()).toBe(0);
		// A pending open is dropped too.
		intent.enter();
		intent.closeNow();
		advance(500);
		expect(log).toEqual([true, false]);
	});
});

describe("hover targets", () => {
	test("only the goal bubble and the album art open something", () => {
		expect(hoverOpens("goal-bubble")).toBe("goal-card");
		expect(hoverOpens("album-art")).toBe("music-player");
		expect(hoverOpens("pill")).toBeNull();
	});
	test("brushing the album art on the way across the pill doesn't open the player", () => {
		const { intent, advance, log } = setup();
		intent.enter(); // crossed the art...
		advance(90);
		intent.leave(); // ...and moved on to the clock
		advance(1000);
		expect(log).toEqual([]);
	});
});

describe("Downloads page linger", () => {
	test("stays open 3 s after the pointer leaves, and coming back keeps it", () => {
		expect(DOWNLOADS_LINGER_MS).toBe(3_000);
		const { clock, advance } = fakeClock();
		const linger = createLinger(DOWNLOADS_LINGER_MS, clock);
		let closed = 0;
		linger.leave(() => closed++);
		advance(2_500);
		expect(closed).toBe(0);
		linger.cancel(); // back over the page
		advance(6_000);
		expect(closed).toBe(0);
		linger.leave(() => closed++);
		advance(DOWNLOADS_LINGER_MS);
		expect(closed).toBe(1);
		expect(linger.pending()).toBe(false);
	});
});

describe("Downloads card", () => {
	test("crossing from the pill to the card keeps it; leaving the card closes it after 1 s", () => {
		const { clock, advance } = fakeClock();
		const log: boolean[] = [];
		const intent = createHoverIntent((open) => log.push(open), {}, clock);
		intent.enter();
		advance(200);
		expect(log).toEqual([true]);
		intent.leave(); // off the pill, on the way to the card...
		advance(100);
		intent.enter(); // ...and on it: still open
		advance(5_000);
		expect(log).toEqual([true]);
		intent.leave(1_000); // the pointer left the card
		advance(900);
		expect(log).toEqual([true]);
		advance(200);
		expect(log).toEqual([true, false]);
	});
});
