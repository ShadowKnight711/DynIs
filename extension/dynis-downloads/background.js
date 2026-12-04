// DynIs Downloads & Media: reports in-progress browser downloads and the
// media playing in your tabs to the DynIs app on this PC through native
// messaging (host "com.kevin.dynis"), and runs the island's media controls.
//
// Downloads: only the file name, byte counts and state are sent; no URLs, no
// history. Takeover (1.2): a download of a type on your list is handed to
// DynIs's own download manager instead (its address, name, size, the page it
// came from, and that site's cookies so DynIs can fetch it the same way);
// the browser's copy is cancelled only after DynIs confirms it has it. Media: only now playing and up next (title, artist or channel,
// artwork address, duration, position, playing state) from the supported
// music and video sites, and only for sites turned on in DynIs (Settings →
// Browser). Nothing is sent over the internet.

if (typeof importScripts === "function" && !globalThis.DynIsMedia) importScripts("media-core.js");
if (typeof importScripts === "function" && !globalThis.DynIsTakeover) importScripts("takeover-core.js");

const M = globalThis.DynIsMedia;
const T = globalThis.DynIsTakeover;
const api = globalThis.browser || chrome;
const HOST = "com.kevin.dynis";
let port = null;
let timer = null;
let lastSample = new Map(); // id -> { bytes, at }

// ── Native connection ──

function connect() {
	if (port) return port;
	try {
		port = api.runtime.connectNative(HOST);
		port.onDisconnect.addListener(() => {
			port = null;
			lastSent = null;
			// Questions DynIs can't answer now: the browser keeps those downloads.
			for (const resolve of waiters.values()) resolve({ ok: false, error: "disconnected" });
			waiters.clear();
			// DynIs not running or not installed: try again on the next change.
			stopPolling();
		});
		port.onMessage.addListener(onAppMessage);
	} catch {
		port = null;
	}
	return port;
}

function post(message) {
	const p = connect();
	if (!p) return false;
	try {
		p.postMessage(message);
		return true;
	} catch {
		port = null;
		return false;
	}
}

// ── Downloads ──

function baseName(path) {
	return (path || "").split(/[\\/]/).pop() || "Download";
}

async function report() {
	const items = (await api.downloads.search({ state: "in_progress" })).filter(
		// Downloads handed to DynIs show from DynIs's own engine instead.
		(d) => !pending.has(d.id) && !takenOver.has(d.id)
	);
	const now = Date.now();
	const downloads = items.map((d) => {
		const prev = lastSample.get(d.id);
		const speed = prev && now > prev.at ? ((d.bytesReceived - prev.bytes) * 1000) / (now - prev.at) : 0;
		lastSample.set(d.id, { bytes: d.bytesReceived, at: now });
		return {
			id: String(d.id),
			name: baseName(d.filename),
			received: d.bytesReceived,
			total: d.totalBytes > 0 ? d.totalBytes : null,
			speed: Math.max(0, Math.round(speed)),
			paused: !!d.paused
		};
	});
	post({ type: "downloads", downloads });
	if (downloads.length === 0) stopPolling();
}

function startPolling() {
	if (timer) return;
	report();
	timer = setInterval(report, 1000);
}

function stopPolling() {
	if (timer) clearInterval(timer);
	timer = null;
	lastSample.clear();
}

api.downloads.onCreated.addListener(startPolling);

api.downloads.onChanged.addListener((delta) => {
	if (delta.state && delta.state.current !== "in_progress") {
		// A download DynIs took over was cancelled here on purpose: not a failure.
		if (takenOver.has(delta.id) || pending.has(delta.id)) return;
		api.downloads.search({ id: delta.id }).then(([d]) => {
			if (d) {
				post({
					type: "finished",
					id: String(d.id),
					name: baseName(d.filename),
					state: d.state, // "complete" or "interrupted"
					path: d.state === "complete" ? d.filename : null
				});
			}
		});
	}
	startPolling();
});

// Resume reporting after the browser restarts with downloads still running.
api.runtime.onStartup.addListener(startPolling);
api.runtime.onInstalled.addListener(startPolling);

// ── Media ──

/** tabId -> { tabId, site, state, lastPlayingAt } */
const tabs = new Map();
let config = { sites: M.defaultSites() };
let lastSent = null;
let activeTabId = null;
let browserName = M.browserName(navigator.userAgent, false);

(async () => {
	try {
		if (navigator.brave && (await navigator.brave.isBrave())) browserName = "Brave";
	} catch {
		/* not Brave */
	}
})();

// Remember the sites setting across service-worker restarts.
api.storage?.local?.get("config").then((v) => {
	if (v && v.config && v.config.sites) config = v.config;
	syncGenericScript();
}).catch(() => {});

function publish() {
	const active = M.pickActiveTab([...tabs.values()].filter((t) => M.isSiteEnabled(config, t.site)));
	activeTabId = active ? active.tabId : null;
	// The tab's address lets the island offer "download this video".
	const state = active ? { ...active.state, pageUrl: T.isHttp(active.url) ? active.url : null } : null;
	// Only on change: a new song, play/pause, a seek (new position), or a new queue.
	const changed =
		M.stateChanged(lastSent, state) ||
		(state && lastSent && (state.positionMs !== lastSent.positionMs || state.positionAt !== lastSent.positionAt));
	if (!changed) return;
	// Nothing to report and nothing reported before: don't start DynIs's host.
	if (!state && !lastSent && !port) return;
	if (post(M.mediaMessage(state, browserName))) lastSent = state;
}

function onAppMessage(msg) {
	if (msg && msg.type === "takeover-result" && typeof msg.reqId === "string") {
		const resolve = waiters.get(msg.reqId);
		if (resolve) {
			waiters.delete(msg.reqId);
			resolve({ ok: msg.ok === true, error: msg.error || null });
		}
		return;
	}
	const cfg = M.parseConfig(msg);
	if (cfg) {
		config = cfg;
		api.storage?.local?.set({ config: cfg }).catch(() => {});
		syncGenericScript();
		for (const t of tabs.values()) {
			api.tabs.sendMessage(t.tabId, { kind: "config", config: cfg }).catch(() => {});
		}
		lastSent = null;
		publish();
		return;
	}
	const cmd = M.parseCommand(msg);
	if (cmd && activeTabId !== null) {
		api.tabs.sendMessage(activeTabId, { kind: "command", command: msg }).catch(() => {});
	}
}

api.runtime.onMessage.addListener((msg, sender, reply) => {
	const tabId = sender && sender.tab ? sender.tab.id : null;
	if (!msg || tabId === null || tabId === undefined) return;
	if (msg.kind === "alt-click") {
		altClickAt = Date.now();
		return;
	}
	if (msg.kind === "magnet") {
		if (!T.isMagnet(msg.url) || (sender.tab && sender.tab.incognito) || !takeover.enabled) {
			reply({ ok: false });
			return;
		}
		const item = { url: msg.url, referrer: T.isHttp(sender.tab && sender.tab.url) ? sender.tab.url : null, filename: "", mime: null };
		askDynIs(T.takeoverMessage("", item, null, null, true)).then(reply, () => reply({ ok: false }));
		return true;
	}
	if (msg.kind === "hello") {
		reply({ enabled: M.isSiteEnabled(config, msg.site) });
		return;
	}
	if (msg.kind === "state") {
		if (!msg.state) {
			tabs.delete(tabId);
		} else {
			const prev = tabs.get(tabId);
			tabs.set(tabId, {
				tabId,
				url: sender.tab.url || null,
				site: msg.site,
				state: msg.state,
				lastPlayingAt: msg.state.playing && !(prev && prev.state.playing) ? Date.now() : prev ? prev.lastPlayingAt : 0
			});
		}
		publish();
	}
});

api.tabs.onRemoved.addListener((tabId) => {
	seen.delete(tabId);
	if (tabs.delete(tabId)) publish();
});

// ── Video grabber (1.2.1): media files and streams this tab loaded ──

/** tabId -> [{ url, kind, size, mime }] (newest last, at most 10). */
const seen = new Map();

api.webRequest?.onHeadersReceived.addListener(
	(d) => {
		if (d.tabId < 0) return;
		const header = (n) => {
			const h = (d.responseHeaders || []).find((x) => x.name.toLowerCase() === n);
			return h ? h.value : null;
		};
		const found = T.classifyMedia(d.url, header("content-type"), Number(header("content-length")) || null);
		if (!found) return;
		const list = seen.get(d.tabId) || [];
		if (list.some((x) => x.url === found.url)) return;
		list.push(found);
		if (list.length > 10) list.shift();
		seen.set(d.tabId, list);
	},
	{ urls: ["http://*/*", "https://*/*"], types: ["media", "xmlhttprequest", "other"] },
	["responseHeaders"]
);

// A new page in the tab: forget the last one's media.
api.tabs.onUpdated.addListener((tabId, change) => {
	if (change.url) seen.delete(tabId);
	if (change.url && tabs.has(tabId)) tabs.get(tabId).url = change.url;
});

/** "Download video": DynIs opens its quality list for the tab's page. */
async function grabVideo(tab) {
	if (!tab || !T.isHttp(tab.url) || tab.incognito) return;
	const cookies = await cookiesFor(tab.url);
	const r = await askDynIs(T.videoMessage("", tab.url, tab.title, cookies, seen.get(tab.id) || []));
	if (!r.ok) {
		api.action?.setBadgeText?.({ tabId: tab.id, text: "!" }).catch(() => {});
		api.action?.setTitle?.({ tabId: tab.id, title: `DynIs: ${r.error || "not running"}` }).catch(() => {});
	}
}

api.action?.onClicked.addListener((tab) => {
	grabVideo(tab).catch(() => {});
});

// "Other sites": any page using the Media Session API. Needs the optional
// "all sites" permission (granted from the extension's options page).
async function syncGenericScript() {
	if (!api.scripting || !api.permissions) return;
	try {
		const granted = await api.permissions.contains({ origins: ["<all_urls>"] });
		const want = granted && M.isSiteEnabled(config, "generic");
		const existing = await api.scripting.getRegisteredContentScripts({ ids: ["dynis-generic"] });
		if (want && existing.length === 0) {
			await api.scripting.registerContentScripts([
				{
					id: "dynis-generic",
					matches: ["https://*/*"],
					excludeMatches: [
						"https://www.youtube.com/*",
						"https://music.youtube.com/*",
						"https://open.spotify.com/*",
						"https://music.apple.com/*",
						"https://soundcloud.com/*"
					],
					js: ["media-core.js", "content.js"],
					runAt: "document_idle"
				}
			]);
		} else if (!want && existing.length > 0) {
			await api.scripting.unregisterContentScripts({ ids: ["dynis-generic"] });
		}
	} catch {
		/* not supported here */
	}
}

api.permissions?.onAdded?.addListener(syncGenericScript);
api.permissions?.onRemoved?.addListener(syncGenericScript);

// ── Takeover: DynIs Downloads (1.2) ──

let takeover = T.normalize(null);
/** Download ids handed to DynIs (cancelled here on purpose). */
const takenOver = new Set();
/** Download ids waiting for DynIs's answer. */
const pending = new Set();
/** reqId -> resolve({ ok, error }) */
const waiters = new Map();
let altClickAt = 0;
let reqSeq = 0;

api.storage?.local
	?.get("takeover")
	.then((v) => {
		takeover = T.normalize(v && v.takeover);
	})
	.catch(() => {});
api.storage?.onChanged?.addListener((changes, area) => {
	if (area === "local" && changes.takeover) takeover = T.normalize(changes.takeover.newValue);
});

/** Asks DynIs (through the native host) to take a download. */
function askDynIs(message) {
	return new Promise((resolve) => {
		const reqId = `${Date.now().toString(36)}-${(reqSeq++).toString(36)}`;
		const timer = setTimeout(() => {
			waiters.delete(reqId);
			resolve({ ok: false, error: "timeout" });
		}, 9000);
		waiters.set(reqId, (r) => {
			clearTimeout(timer);
			resolve(r);
		});
		if (!post({ ...message, reqId })) {
			waiters.delete(reqId);
			clearTimeout(timer);
			resolve({ ok: false, error: "DynIs isn't installed or running" });
		}
	});
}

async function cookiesFor(url) {
	try {
		return T.cookieHeader(await api.cookies.getAll({ url }));
	} catch {
		return null;
	}
}

/** Hands the download to DynIs when it should; true when DynIs took it. */
async function consider(item) {
	const decision = T.decide(item, takeover, { altAt: altClickAt, now: Date.now() });
	if (!decision.take) return false;
	pending.add(item.id);
	try {
		const cookies = await cookiesFor(item.url);
		const r = await askDynIs(T.takeoverMessage("", item, cookies, navigator.userAgent, false));
		if (!r.ok) return false;
		takenOver.add(item.id);
		try {
			await api.downloads.cancel(item.id);
		} catch {
			/* already finished or gone */
		}
		try {
			await api.downloads.erase({ id: item.id });
		} catch {
			/* not in the list */
		}
		return true;
	} finally {
		pending.delete(item.id);
	}
}

if (api.downloads.onDeterminingFilename) {
	// Chromium: decide before the browser settles the name, so its own
	// "Save as" never shows for a download DynIs takes.
	api.downloads.onDeterminingFilename.addListener((item, suggest) => {
		if (!T.decide(item, takeover, { altAt: altClickAt, now: Date.now() }).take) return;
		consider(item)
			.then((taken) => {
				if (!taken) suggest();
			})
			.catch(() => suggest());
		return true;
	});
} else {
	// Firefox.
	api.downloads.onCreated.addListener((item) => {
		consider(item).catch(() => {});
	});
}

// Right-click a link: "Download with DynIs" (works with takeover off too).
function createMenu() {
	if (!api.contextMenus) return;
	try {
		api.contextMenus.removeAll(() => {
			api.contextMenus.create({
				id: "dynis-download",
				title: "Download with DynIs",
				contexts: ["link", "video", "audio", "image"]
			});
			api.contextMenus.create({
				id: "dynis-video",
				title: "Download Video with DynIs",
				contexts: ["page", "video", "audio"]
			});
		});
	} catch {
		/* menus not available */
	}
}
api.runtime.onInstalled.addListener(createMenu);
api.runtime.onStartup.addListener(createMenu);

api.contextMenus?.onClicked.addListener(async (info, tab) => {
	if (info.menuItemId === "dynis-video") {
		grabVideo(tab).catch(() => {});
		return;
	}
	if (info.menuItemId !== "dynis-download") return;
	const url = info.linkUrl || info.srcUrl;
	if (!T.isHttp(url)) return;
	if (tab && tab.incognito) {
		api.downloads.download({ url }).catch(() => {});
		return;
	}
	const item = { url, referrer: T.isHttp(info.pageUrl) ? info.pageUrl : null, filename: "", mime: null };
	const r = await askDynIs(T.takeoverMessage("", item, await cookiesFor(url), navigator.userAgent, true));
	// DynIs isn't running: the browser downloads it instead.
	if (!r.ok) api.downloads.download({ url }).catch(() => {});
});
