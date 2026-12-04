import { useEffect, useState } from "react";

function prefersReducedMotion(): boolean {
	try {
		return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
	} catch {
		return false;
	}
}

/**
 * Time left until `to`, re-rendered on its own (not the whole island):
 * every second on the second, or once a minute with reduced motion.
 * `format(ms, seconds)` decides the text; digits are tabular via CSS.
 */
export function LiveCountdown({
	to,
	format,
	reduced,
	className,
	prefix = "",
	suffix = ""
}: {
	to: number;
	format: (ms: number, seconds: boolean) => string;
	reduced?: boolean;
	className?: string;
	prefix?: string;
	suffix?: string;
}) {
	const calm = reduced ?? prefersReducedMotion();
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		const step = calm ? 60_000 : 1000;
		let timer = 0;
		const tick = () => {
			const t = Date.now();
			setNow(t);
			// Align to the next whole second (or minute) so it never drifts.
			timer = window.setTimeout(tick, step - (t % step) + 5);
		};
		timer = window.setTimeout(tick, step - (Date.now() % step) + 5);
		return () => window.clearTimeout(timer);
	}, [calm]);
	return (
		<span className={`live-countdown${className ? ` ${className}` : ""}`}>
			{prefix}
			{format(to - now, !calm)}
			{suffix}
		</span>
	);
}
