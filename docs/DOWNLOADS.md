# DynIs Downloads

DynIs has its own download manager, built to replace Internet Download Manager (IDM) for everyday use. It runs inside the DynIs app; there's no separate program. DynIs is Windows-only (10 and 11).

- **Fast:** 8 connections per file by default (1–16 in Settings). When a connection finishes its part, the biggest remaining part is split in two so every connection keeps working until the end. Servers that don't allow parts get one connection.
- **Resumes:** pause and resume at any time, even after closing DynIs or restarting the PC. If the server doesn't allow resuming, the download starts over.
- **Retries** dropped connections on its own (1, 2, 4, 8, 16, then 30 s apart).
- **Names:** from the server (`Content-Disposition`), otherwise from the link. An existing file is never overwritten: the new one becomes `name (1).ext`.
- **Folders:** saved to Downloads (or the folder you pick), sorted into `Videos`, `Music`, `Compressed`, `Programs` and `Documents`. Turn sorting off in Settings → Downloads.
- **Queue:** 3 downloads at once by default; the rest wait. Move waiting downloads up and down in Settings → Downloads.
- **Speed limit:** one for everything, and one per download. Each download has its own limit button in the island's Downloads view: click it to turn that download's cap on or off, and type the KB/s next to it. It works mid-download.
- **Scheduler:** start the queue at one time and pause it at another, every day. When the queue finishes: do nothing, sleep, or shut down. Sleep and shut down show a 60-second countdown in the island that you can cancel, and only happen once.
- **Copied links:** copy a link to a file (zip, iso, exe, mp4…), a magnet link or a video page (YouTube, Vimeo, reels, X posts…) and the island asks "Download …?" with **Download** and **Keep Copied** for 5 seconds. Turn it off in Settings → Downloads.
- **Torrents:** magnet links and .torrent files, in the same queue (see below).
- **Videos and music** from YouTube and most video sites, with a choice of quality (see below).

While a download runs, the closed island shows a ring with the percent, and a number when several are running. **Hover** that bubble for a card like the goal card, or click it for the island's Downloads view. Both show each download's name, size, speed and time left, with Pause, Resume and Cancel. When one finishes, the island offers **Open** and **Show in Folder**. The **+** button adds links by hand.

Settings → **Downloads** has the full list (All, Active, Done, Failed, and search), Open, Show in Folder, Download Again, Remove (and, if you want, delete the file), and all the settings above.

The list is kept in `%APPDATA%\com.kevin.dynis\downloads.json` (unfinished files are `<name>.dynis-part` next to where they'll end up). Cookies sent by the browser are stored there for resuming and are never shown in the app's windows.

## New download sheet

When a download arrives (from the browser, a copied link, a magnet link or a .torrent file), the island opens a **New Download** sheet first, like IDM's Download File Info:

- **URL** (read-only, with a copy button), **Category** (Compressed, Documents, Music, Programs, Videos, Torrents, General, or your own with +), **Save As** (the full path, editable, with … to pick a folder; changing the category moves it to that category's folder), **Remember this path for <category> category**, and a **Description** that is kept with the download and shown in the list. The file's icon and size (once the server answers, within 10 seconds) are on the right.
- **Start Download** starts it ahead of the queue, **Download Later** keeps it paused in the list, **Cancel** drops it. **Enter** is Start Download and **Esc** is Cancel.
- Several at once stack in one sheet, each with Now, Later and ×, and **Download All**, **Later** and **Cancel All** at the bottom.

Waiting downloads stay out of the list, the island's ring and the scheduler until you answer. DynIs's own updates never ask. Turn the sheet off with **Settings → Downloads → Ask Before Downloading**; downloads then start straight away, as before.

## Duplicate links

A link that is already in the list, or a file whose name is already in that folder, first shows a **Duplicate Download** sheet, as in IDM: add it with a numbered file name (the default), add it and overwrite the existing file, or (when the old one is in the list) show it if it finished, otherwise resume it. **Remember my choice** stops the question; change it later in **Settings → Downloads → Duplicate Links**. Enter is OK, Esc is Cancel, the arrow keys move between the choices.

## Torrents

DynIs downloads torrents with [librqbit](https://github.com/ikatson/rqbit) (Apache-2.0), an open-source BitTorrent engine: DHT, peer exchange and magnet links.

- **Add one:** paste a magnet link in the island's **+** box, drop a .torrent file or a magnet link on the island, or click a magnet link in the browser (extension 1.2.1 hands it to DynIs; hold Alt to leave it to the browser).
- A torrent is a download like any other: same queue, Pause and Resume, scheduler, global and per-download speed limits, and category folders. Its size shows once it has connected to peers.
- **Share After Downloading** (on by default) keeps uploading until you've shared 1.0× what you downloaded; change the ratio, or turn it off to stop as soon as the files are done. **Upload Limit** caps torrent uploads in KB/s (0 = none).
- **Firewall:** the first time a torrent starts, Windows may ask to let DynIs through the firewall. Allow it so other peers can connect; downloads still work if you don't, often more slowly.
- **After a restart** a torrent checks the pieces already on disk before carrying on, so nothing is downloaded twice and a damaged piece is fetched again.
- **Open Torrents with DynIs** (off by default) makes DynIs open .torrent files and magnet links from anywhere in Windows. It writes only to your own user's registry (no admin) and turning it off removes exactly what it wrote. Windows may still ask which app to use the first time.
- The BitTorrent session only starts when a torrent runs, so DynIs uses nothing extra if you never download torrents.

## Videos and music

DynIs can save the video or song that's playing, like IDM's "Download this video" button, with [yt-dlp](https://github.com/yt-dlp/yt-dlp) (Unlicense) and [ffmpeg](https://ffmpeg.org) (GPL build from yt-dlp/FFmpeg-Builds).

- **From the island:** while a page plays a video, the media view shows a download arrow. **Settings → Downloads → Show a Bubble When a Video Plays** also lifts a small "Download this video?" bubble once per page (off by default).
- **From the browser:** click the extension's toolbar button, or right-click a page, video or audio → **Download Video with DynIs**.
- **By hand:** paste a video page's link in the island's **+** box.

A sheet lists the qualities the site offers, from 2160p down to 360p, plus **Audio (best)** and **MP3**. The **Default Quality** setting (Best, 1080p, 720p or Audio) is highlighted, so Enter picks it; arrow keys move, Esc closes. The video then downloads in the queue like any other file, with progress, Pause and Resume (Resume carries on from what yt-dlp already saved, where the site allows) and Cancel.

yt-dlp, ffmpeg and ffprobe ship with DynIs (in the install folder's `tools`, with ffmpeg's licence), so video downloads work straight away with nothing to fetch. On first start they're put in `%APPDATA%\com.kevin.dynis	ools` (a hard link, so no extra space where possible), where yt-dlp updates itself once a week. If that folder is ever emptied, DynIs puts them back; only if the bundled copy is missing does it offer to fetch them from their official GitHub releases, checked against the published SHA-256 sums.

Sites that protect their media with DRM (Netflix, Spotify, Disney+, Prime Video, Apple Music and similar) show **Protected, can't download**; DynIs does not try to get round DRM. Turn the whole feature off with **Offer Video Downloads**.

The extension 1.2.1 also notices plain video files and HLS/DASH streams on other sites and passes them along with your cookies, so videos behind a sign-in work too.

## Taking over browser downloads

DynIs takes over downloads from Brave, Chrome, Edge and Firefox through the **DynIs Downloads & Media** extension, version **1.2.0** or newer (**1.2.1** for magnet links and videos) (the same extension that shows browser downloads and media in the island).

How it works:

1. When a download starts, the extension checks it: the file type is on its list, it's at least the minimum size (none by default, like IDM; an unknown size always counts), and the site isn't excluded.
2. It sends DynIs the link, the final link after redirects, the file name, type and size, the page it came from, the site's cookies and the browser's user agent, so downloads that need you to be signed in still work. This goes only to the DynIs app on your PC (browser native messaging), never over the internet.
3. **Only after DynIs answers that it took the download** does the extension cancel the browser's copy. If DynIs isn't running, is too slow (5 seconds) or says no, the browser keeps downloading as usual. Nothing is lost.

Other ways:

- **Hold Alt** while clicking a link to keep that download in the browser.
- **Right-click a link → Download with DynIs** sends any link, whatever its type or size.
- **Extension options** (right-click the extension's icon → Options): turn takeover off, change the file types and minimum size, and list sites to leave alone.
- **Settings → Downloads → Take Over Browser Downloads** turns it off on the DynIs side.

Incognito / private windows are never taken over.

### Install or update the extension to 1.2.1

The extension isn't in a browser store, so it's loaded in Developer mode. The folder is `extension\dynis-downloads` in the DynIs install folder (Firefox: `extension-firefox`, or `dynis-downloads-firefox.xpi`).

**Brave, Chrome, Edge**

1. Open `brave://extensions`, `chrome://extensions` or `edge://extensions`.
2. Turn on **Developer mode**.
3. If DynIs Downloads & Media is already there, click its **reload** arrow. Otherwise click **Load unpacked** and choose the `dynis-downloads` folder.
4. Check the card says **1.2.1**. Accept the new permissions it asks for: **cookies** (to pass your sign-in to DynIs), **context menus** (for "Download with DynIs"), **web requests** (to notice video streams) and **all sites** (to read the download's cookies and notice Alt-clicks).

**Firefox**

Open `about:debugging` → This Firefox → **Load Temporary Add-on…** and choose `manifest.json` in `extension-firefox` (or the `.xpi`). Release Firefox removes unsigned add-ons when it restarts; see [EXTENSION.md](EXTENSION.md) for signing.

### Replacing IDM

DynIs Downloads is meant to replace IDM, not work alongside it. It doesn't need IDM for anything.

| IDM | DynIs |
| --- | --- |
| IDM Integration Module (browser extension) catches downloads | The DynIs extension 1.2 catches them and hands them to DynIs |
| Advanced browser integration (hooks inside the browser) | Not copied: the extension does the same job without hooking other programs |
| Clipboard monitoring | Copied links, magnets and video pages: the island asks "Download …?" (Download / Keep Copied) |
| Alt-click to skip, "Download with IDM" menu | Alt-click to skip, "Download with DynIs" menu |
| Up to 32 connections, dynamic segmentation | 1–16 connections (8 default), dynamic splitting |
| Resume, retries, queues, scheduler, speed limiter, categories | All of these |
| Download progress window | The island: ring and count while downloading, a hover card, the Downloads view, and Settings → Downloads |
| Download File Info dialog (Download Now / Later / Cancel) | The New Download sheet in the island |
| Video grabber ("Download this video") | The island's download arrow, the extension button, and the quality sheet (yt-dlp + ffmpeg) |
| BitTorrent | Not in IDM; DynIs downloads torrents and magnet links |
| Site grabber, batch links, virus scan, proxy, login manager | Not (yet) in DynIs |

To switch:

1. Install DynIs 2.5 and load the extension 1.2.1 (above).
2. Turn off or remove **IDM Integration Module** in every browser, so only DynIs catches downloads.
3. Finish or move any IDM downloads you still want (IDM's unfinished downloads can't be continued by DynIs; start them again from the page).
4. Uninstall IDM from Windows Settings → Apps. DynIs's "Downloads from IDM" activity then simply shows nothing; you can turn it off in Settings → Activities.

## Troubleshooting

- **The browser keeps downloading:** check the extension is 1.2.1 and DynIs is running. The file may be smaller than the minimum, of a type not on the list, from an excluded site, or you held Alt.
- **A download fails with 403:** the link may have expired or need a sign-in. Start it again from the page.
- **"restarts" next to a paused download:** that server doesn't allow resuming, so resuming starts from zero.
- **A torrent stays at 0 %:** it may have no peers yet, or the firewall blocked DynIs. Allow DynIs in Windows Security → Firewall → Allow an app.
- **A video says "Can't download this":** the page may need a sign-in (use the extension's button so your cookies go along), or the site changed; yt-dlp updates itself weekly, so try again later.

## For developers

| Part | Where |
| --- | --- |
| Engine (queue, state, island activity, commands) | `src-tauri/src/dl/mod.rs` |
| Network (probe, connections, splitting, limiter) | `src-tauri/src/dl/worker.rs` |
| Parts, resume, backoff, token bucket | `src-tauri/src/dl/segments.rs` |
| Names, categories, file types | `src-tauri/src/dl/names.rs` |
| Scheduler and sleep/shut down | `src-tauri/src/dl/schedule.rs` |
| Torrents (librqbit session, throttled storage, seeding) | `src-tauri/src/dl/torrent.rs` |
| Opening .torrent / magnet: from Windows (HKCU) | `src-tauri/src/dl/handler.rs` |
| Videos (yt-dlp/ffmpeg install, qualities, progress) | `src-tauri/src/dl/video.rs` |
| Browser hand-off (native host ↔ app) | `src-tauri/src/dl/inbox.rs`, `src-tauri/src/native_host.rs` |
| Extension takeover rules | `extension/dynis-downloads/takeover-core.js` (tested in `src/takeoverCore.test.ts`) |
| Island view / Settings page | `src/components/DownloadsPanel.tsx`, `src/settings/DownloadsSettings.tsx` |
| New download sheet, video quality sheet | `src/components/NewDownloadSheet.tsx`, `src/components/VideoSheet.tsx` |

The native host is a separate DynIs process started by the browser. It hands a download to the app by writing `dl-inbox\<id>.json` in `%LOCALAPPDATA%\com.kevin.dynis` and waits for `<id>.ack`; the app writes `dl-engine.json` every 2 seconds so the host knows it's running. After changing extension files, run `bun scripts/build-extension.mjs` to update the Firefox copy and `.xpi`.

Settings keys are in [SETTINGS.md](../SETTINGS.md) (`bloom-dl-*`).
