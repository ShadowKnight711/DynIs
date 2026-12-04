/**
 * Which features DynIs offers. DynIs is Windows-only, where every released
 * feature is available; unreleased ones are hidden everywhere: setup,
 * Settings, Control Center and widgets.
 */

export type Feature =
	| "media"
	| "battery"
	| "headphones"
	| "notifications"
	| "downloads"
	| "idm"
	| "keep-awake"
	| "snap"
	| "clipboard"
	| "stats"
	| "volume"
	| "brightness"
	| "wifi"
	| "bluetooth"
	| "dock"
	| "live-blur"
	| "app-volume"
	| "lock"
	| "screenshot"
	| "calendar"
	| "spotify";

/**
 * Features that are not finished and stay hidden on every platform. Empty in
 * 2.1.0: Spotify shipped (it was hidden in 2.0.1).
 */
export const UNRELEASED_FEATURES: Feature[] = [];

export function has(feature: Feature): boolean {
	return !UNRELEASED_FEATURES.includes(feature);
}

/** Control Center tiles that need a feature. */
const CC_NEEDS: Record<string, Feature> = {
	wifi: "wifi",
	bluetooth: "bluetooth",
	brightness: "brightness",
	"dock-mode": "dock",
	tray: "dock",
	notifications: "notifications",
	focus: "notifications",
	"battery-saver": "brightness"
};

export function ccKindSupported(kind: string): boolean {
	const need = CC_NEEDS[kind];
	return !need || has(need);
}
