// DynIs Downloads: remembers when a link is clicked with Alt held, so that
// download stays in the browser instead of going to DynIs (like IDM's Alt
// bypass). Only that a modified click happened is sent, with the link's
// address; nothing else on the page is read. A click on a magnet: link is
// handed to DynIs; if DynIs isn't running, the browser handles it as usual.

(function () {
	"use strict";
	var api = globalThis.browser || globalThis.chrome;
	if (!api || !api.runtime || !api.runtime.sendMessage) return;
	function onClick(e) {
		var a = e.target && e.target.closest ? e.target.closest("a[href]") : null;
		// A magnet link goes to DynIs (Alt keeps the browser's own handling).
		// A left click or a middle click (open in new tab) both count.
		var opens = (e.type === "click" && e.button === 0) || (e.type === "auxclick" && e.button === 1);
		if (!e.altKey && opens && a && /^magnet:\?/i.test(a.href)) {
			var url = a.href;
			e.preventDefault();
			e.stopPropagation();
			try {
				api.runtime
					.sendMessage({ kind: "magnet", url: url })
					.then(function (r) {
						if (!r || !r.ok) location.href = url;
					})
					.catch(function () {
						location.href = url;
					});
			} catch (err) {
				location.href = url;
			}
			return;
		}
		if (!e.altKey) return;
		try {
			api.runtime.sendMessage({ kind: "alt-click", url: a ? a.href : null }).catch(function () {});
		} catch (err) {
			/* the extension was reloaded */
		}
	}
	document.addEventListener("click", onClick, true);
	document.addEventListener("auxclick", onClick, true);
})();
