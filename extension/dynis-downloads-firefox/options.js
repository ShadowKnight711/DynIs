// Options: the DynIs Downloads takeover (file types, smallest size, sites
// to leave alone), and a note on media from other sites.
const api = globalThis.browser || chrome;
const T = globalThis.DynIsTakeover;
const $ = (id) => document.getElementById(id);

function show(s) {
	$("enabled").checked = s.enabled;
	$("types").value = s.types;
	$("minsize").value = String(s.minSizeKB);
	$("exclusions").value = s.exclusions;
}

async function load() {
	const v = await api.storage.local.get("takeover").catch(() => ({}));
	show(T.normalize(v && v.takeover));
}

async function store(settings) {
	const s = T.normalize(settings);
	await api.storage.local.set({ takeover: s });
	show(s);
	$("saved").textContent = "Saved.";
	setTimeout(() => ($("saved").textContent = ""), 2000);
}

$("save").addEventListener("click", () =>
	store({
		enabled: $("enabled").checked,
		types: $("types").value,
		minSizeKB: Number($("minsize").value),
		exclusions: $("exclusions").value
	})
);
$("enabled").addEventListener("change", () => $("save").click());
$("reset").addEventListener("click", () => store(T.DEFAULTS));

// "Other sites" media needs access to all sites, which 1.2 has for downloads.
api.permissions
	?.contains({ origins: ["<all_urls>"] })
	.then((granted) => {
		$("status").textContent = granted ? "" : "Allow this extension on all sites in the browser's extension settings.";
	})
	.catch(() => {});

load();
