import { describe, expect, test } from "bun:test";

// App.tsx starts Tauri on import, so these read its source.
const src = await Bun.file(new URL("./App.tsx", import.meta.url)).text();

describe("Island clicks", () => {
	test("the hover cards are inside the area that takes clicks", () => {
		// Outside the box sent to update_notch_rect the window is click-through:
		// the downloads card's Pause, Resume, speed limit and Show All got no clicks.
		const sel = src.match(/export const HIT_SELECTORS = \[([^\]]*)\]/);
		expect(sel).toBeTruthy();
		for (const s of [".goal-card", ".dl-sheet"]) expect(sel![1]).toContain(`"${s}"`);
		const rect = src.slice(src.indexOf("const updateRect = () =>"), src.indexOf('invoke("update_notch_rect"'));
		expect(rect).toContain("...hitElements()");
	});

	test("the downloads card closes 1 s after the pointer leaves it", async () => {
		const { DOWNLOADS_CARD_CLOSE_MS } = await import("./hoverIntent");
		expect(DOWNLOADS_CARD_CLOSE_MS).toBe(1_000);
		expect(src).toContain('goalCardIntent.leave(peekKindRef.current === "downloads" ? DOWNLOADS_CARD_CLOSE_MS : undefined)');
		expect(src).toContain("onMouseLeave={leaveCard}");
	});

	test("the pill doesn't slide out from under the pointer when hovered", () => {
		expect(src).toContain("const holdShift = isHovered && !isOpen;");
		expect(src).toContain("const bubbleShift = holdShift ? heldShiftRef.current : liveShift;");
	});

	test("the arrows step through every view, Downloads included, in a fixed order", () => {
		expect(src).toContain('export const NOTCH_PANELS: readonly NotchPanel[] = ["home", "calendar", "command-center", "downloads"];');
		// The Downloads page has no clock beside its arrows: it gets its own.
		expect(src).toContain("onCycle={cyclePanel}");
		// The ← / → keys use the same cycle.
		const keys = src.slice(src.indexOf("// ← / → step through the views"), src.indexOf("// ← / → step through the views") + 400);
		expect(keys).toContain('cyclePanel(e.key === "ArrowRight" ? 1 : -1)');
		// Scrolling the Downloads list doesn't flip past it, and one flick is one step.
		expect(src).toContain('(target.closest(".downloads-view") && !target.closest(".dlm-toolbar"))');
		expect(src).toContain("if (now - lastScrollTime.current < WHEEL_SETTLE_MS) return;");
		expect(Number(src.match(/WHEEL_SETTLE_MS = (\d+)/)![1])).toBeGreaterThanOrEqual(400);
	});
});
