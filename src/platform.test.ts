import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { UNRELEASED_FEATURES, ccKindSupported, has } from "./platform";

describe("platform features (Windows-only)", () => {
	test("every released feature is on", () => {
		for (const f of ["media", "idm", "live-blur", "dock", "wifi", "notifications", "spotify"] as const) expect(has(f)).toBe(!UNRELEASED_FEATURES.includes(f));
		for (const k of ["wifi", "bluetooth", "brightness", "dock-mode", "notifications", "volume", "now-playing"]) expect(ccKindSupported(k)).toBe(true);
	});

	test("the backend has no macOS or Linux code left", () => {
		const rust = readFileSync(new URL("../src-tauri/src/platform/mod.rs", import.meta.url), "utf8");
		expect(rust).not.toMatch(/target_os = "(macos|linux)"/);
		const conf = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
		expect(conf.bundle.targets).toEqual(["nsis", "msi"]);
	});
});
