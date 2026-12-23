/**
 * Hover intent for a hover-opened surface (the goal card): it opens only after
 * the pointer rests on its trigger for `openMs` (brushing past does nothing),
 * and closes `closeMs` after the pointer has left both the trigger and the
 * surface, so moving from one to the other never closes it. `closeNow` is the
 * safety exit (Esc, the window losing the pointer, the watchdog).
 */
export interface HoverIntent {
	/** Pointer entered the trigger or the surface. */
	enter(): void;
	/** Pointer left the trigger or the surface (closes after `closeMs`, or the given wait). */
	leave(closeMs?: number): void;
	/** Close at once and forget any pending open. */
	closeNow(): void;
	isOpen(): boolean;
}

export interface IntentClock {
	set(fn: () => void, ms: number): number;
	clear(id: number): void;
}

export const GOAL_CARD_OPEN_MS = 150;
export const GOAL_CARD_CLOSE_MS = 250;

const windowClock: IntentClock = {
	set: (fn, ms) => window.setTimeout(fn, ms),
	clear: (id) => window.clearTimeout(id)
};

export function createHoverIntent(
	setOpen: (open: boolean) => void,
	{ openMs = GOAL_CARD_OPEN_MS, closeMs = GOAL_CARD_CLOSE_MS } = {},
	clock: IntentClock = windowClock
): HoverIntent {
	let open = false;
	let openTimer: number | null = null;
	let closeTimer: number | null = null;
	const clearOpen = () => {
		if (openTimer !== null) clock.clear(openTimer);
		openTimer = null;
	};
	const clearClose = () => {
		if (closeTimer !== null) clock.clear(closeTimer);
		closeTimer = null;
	};
	return {
		enter() {
			clearClose();
			if (open || openTimer !== null) return;
			openTimer = clock.set(() => {
				openTimer = null;
				open = true;
				setOpen(true);
			}, openMs);
		},
		leave(wait = closeMs) {
			clearOpen();
			if (!open) return;
			clearClose();
			closeTimer = clock.set(() => {
				closeTimer = null;
				open = false;
				setOpen(false);
			}, wait);
		},
		closeNow() {
			clearOpen();
			clearClose();
			if (open) {
				open = false;
				setOpen(false);
			}
		},
		isOpen: () => open
	};
}

/**
 * What hovering each part of the collapsed island opens. Only the goal bubble
 * and the spinning album art open something; the rest of the pill (waveform,
 * clock, headphones, status widgets) keeps the normal hover view.
 */
export type HoverTarget = "pill" | "goal-bubble" | "album-art";
export function hoverOpens(target: HoverTarget): "goal-card" | "music-player" | null {
	if (target === "goal-bubble") return "goal-card";
	if (target === "album-art") return "music-player";
	return null;
}

/** How long the open Downloads page stays after the pointer leaves it
 * (while the pointer is on it, it never closes). The small downloads card
 * from the pill closes sooner (DOWNLOADS_CARD_CLOSE_MS). */
export const DOWNLOADS_LINGER_MS = 3_000;

/** How long the small downloads card from the pill stays after the pointer
 * leaves it. */
export const DOWNLOADS_CARD_CLOSE_MS = 1_000;

/**
 * A grace period after the pointer leaves a surface: `leave(close)` closes it
 * `ms` later unless the pointer comes back (`cancel`) first. The Downloads
 * page uses it so its buttons can be reached without racing the close.
 */
export function createLinger(ms = DOWNLOADS_LINGER_MS, clock: IntentClock = windowClock) {
	let timer: number | null = null;
	const cancel = () => {
		if (timer !== null) clock.clear(timer);
		timer = null;
	};
	return {
		leave(close: () => void) {
			cancel();
			timer = clock.set(() => {
				timer = null;
				close();
			}, ms);
		},
		cancel,
		pending: () => timer !== null
	};
}
