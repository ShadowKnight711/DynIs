# Changelog

## 2.5.7 (2026-12-23)
- **Refresh Download Link** (like IDM's "Refresh download address"): right-click a failed or paused download in the Downloads page → Refresh Download Link…. Paste a new link (a link on the clipboard fills in by itself), or press Open Page and start the download again in the browser: DynIs catches that download instead of starting a new one. It checks the new link is the same file first (the same size goes on; a different size is refused and says why; an unknown size asks Use Anyway or Cancel), then carries on from where it stopped, keeping every finished part.
- A download whose link expired or was refused says so and points to Right-click → Refresh Download Link.
- Downloads from sites whose links only work for a short time (for example links that expire after 60 seconds) no longer fail again and again. Like IDM, a connection now carries straight on into the next part when that part has no connection, so the file finishes without asking the server again. Once a link has expired, DynIs stops opening new connections and lets the open ones finish the file.
- An expired link now says "The download link expired" and points to Refresh Download Link, instead of showing "Retrying" for ever. Other refusals (403) are retried 3 times, then show the same hint. Busy servers (429, 5xx) and network drops are still retried with no limit.
- The downloads card (hover the downloads pill) takes clicks: Pause, Resume, Retry, the speed limit and Show All work on the first click. They used to fall through to whatever was behind the island.
- The downloads card (hover the downloads pill) stays open while the pointer is on it and closes 1 second after the pointer leaves it. The Downloads page stays 3 seconds after the pointer leaves (it was 5).
- Clicking the island while the downloads pill is showing opens it every time. The island used to slide sideways on hover and move out from under the pointer.
- Scrolling through the views no longer skips Downloads. A scroll over the Downloads list used to switch straight on to the next view, and a trackpad flick could step past it; now one flick moves one view, the Downloads list scrolls like the other pages, and its toolbar has the ‹ › arrows to move on. The ← / → keys step through the same views in the same order (Home, Calendar, Controls, Downloads) while the island is open, except while you type or use a list.
- Lighter at rest: Live Glass no longer redraws (and re-blurs) the island when the screen behind it hasn't changed, browser hand-offs to the download engine are picked up the instant they arrive instead of on a 300 ms poll, and the paused media player stops its 4-times-a-second timer.

## 2.5.5 (2026-12-17)
- Huge downloads (80 GB and up) no longer freeze DynIs or slow the rest of the PC. The file on disk is now sparse, so Windows no longer writes zeros over the whole file before a connection can write far into it. A download that was stuck this way starts again cleanly.
- Pausing a big download no longer freezes the app: a slow disk write can't hold up Pause or the progress shown any more.
- More connections for bigger files: Connections per Download is now Auto by default (4 under 1 GB, 8 up to 10 GB, 10 over 10 GB, 20 over 50 GB, 25 over 100 GB). You can still pick a number, now up to 32. If a server limits connections, DynIs carries on with fewer instead of failing the download.
- Downloads retry on their own: when a server is busy or rate-limits (HTTP 429), the network drops or the PC wakes from sleep, DynIs tries again after 2 s, 5 s, 15 s, 30 s, then every minute, and each part carries on where it stopped. It only stops for good on errors retrying can't fix (the file gone, the disk full). Pausing a download yourself stops the retries.
- The downloads pill beside the island now shows a small ring and the percent with the time left ("42% · 12 min") all the time, without hovering. Settings → Downloads → Show in Pill: % and Time Left, % and Speed, or Ring Only. Paused shows "Paused", a wait to retry "Retrying 5 s" in amber, a failure a red "!". With several downloads the ring shows them all together, with a "+2" badge.
- A download that won't fit on the drive says so before it starts ("Not enough space: this file needs … GB").
- The downloads card that opens when you hover the downloads bubble now stays for 5 seconds after the pointer leaves, like the Downloads page, so its buttons are easy to reach.

## 2.5.1 (2026-12-05)
- Copy a link and the island asks right away: **Download** or **Keep Copied** (the link stays on your clipboard to paste). It works for links to files, magnet links (the torrent's file list opens) and video pages such as YouTube, Vimeo, Instagram reels and X posts (the quality list opens). The question stays in the island for 5 seconds (and on the Downloads page for 30).
- A browser download can no longer go missing: if DynIs doesn't confirm it has a download in time, the browser keeps and finishes it.
- DynIs notes each download the browser hands it (the site and file type, never the address) in its diagnostics log, to help find a download that wasn't caught.

## 2.5.0 (2026-12-04)
- DynIs Downloads, a built-in download manager in the style of IDM: the browser extension hands downloads to DynIs, which downloads them in parallel parts with pause, resume, a queue, a schedule, categories and folders.
- The New Download sheet: link, category, Save As, description, and the size and real file name looked up before you start ("Getting size…"). Start Download, Download Later or Cancel; several at once stack with Download All.
- Every download is caught, small files and Google Drive PDFs included (no minimum size), and a middle-click on a magnet link is caught too.
- Magnet links and .torrent files open in DynIs (Settings → Downloads → Open Torrents with DynIs, on by default).
- Torrents and magnet links: like uTorrent, the sheet shows the folder and every file with its size before anything downloads, fetched from peers for a magnet. Tick the files you want, with Select All and Select None.
- Video downloads with yt-dlp and ffmpeg, bundled with DynIs, so nothing has to be downloaded first. Grabbing a YouTube video from the browser lists every quality, like a pasted link (your browser sign-in is only used when a video needs it).
- Speed: every download runs Unlimited by default. Type a number in its speed box to cap it, clear it for Unlimited.
- The open Downloads page waits 5 seconds after the pointer leaves before it closes, so its buttons are easy to reach.
- Fixes: the island no longer stops responding while Snipping Tool is open (only a real screen capture pauses it), and the sheet's buttons take clicks instead of passing them to the page behind.
- Lighter: no logging on mouse movement, and a magnet's file-list search stops as soon as its sheet is answered.
- Licences: yt-dlp (Unlicense) and FFmpeg (GPLv3 build from yt-dlp/FFmpeg-Builds) are bundled; Settings → About links their source.

## 2.1.3 (2026-12-04)
- Goals: import your markdown study plans and the island keeps you on them, with timed study blocks, exams and quizzes, reminders, a live countdown, the Goals panel and a review of the day (Settings → Goals).
- The goal card opens when you rest the pointer on the goal bubble, and closes shortly after you leave it, so brushing past doesn't open it.

## 2.1.0 (2026-11-12)
- Spotify: connect your own Spotify app (setup or Settings → Notch → Spotify) to get Up Next with artwork (click a song to skip to it), like and unlike, shuffle and repeat, seeking, choosing the device that plays, search (play now or add to the queue) and your playlists. Reading works on Spotify Free; controlling playback needs Premium. DynIs talks to Spotify only while Spotify is playing and the island is open.
- A step-by-step Spotify guide in setup and Settings, with a Copy button for the Redirect URI and fixes for the usual errors. The Google Calendar guide lists its usual errors too.
- Web media: the browser extension (now "DynIs Downloads & Media" 1.1.0) shows what's playing on YouTube, YouTube Music, Spotify, Apple Music and SoundCloud, labelled like "YouTube · Brave", with the up next list. Play/pause, next, previous (restarts the song after 3 seconds), seeking and the up next rows control the tab. It replaces the browser's own media entry, which had no queue. Optional: any other site that publishes what's playing.
- Settings → Browser: install the extension, check it's connected, and turn each site on or off. Only media information is read, and nothing leaves your PC.
- Reload the extension after updating (and sign the Firefox one again).
- DynIs for Linux (beta, Zorin OS 18 / Ubuntu 24.04+): a .deb and an AppImage. The island floats at the top of the screen on every workspace and steps aside for maximized and full-screen apps (Smart and Overlay; Linux never reserves screen space). Now playing for every MPRIS player (Spotify, Firefox, Chromium, Brave, Chrome, VLC, Rhythmbox…), battery and headphones battery, volume, screen brightness on laptops, Keep Awake, Snap, lock, clipboard, notifications (opt-in), system stats, Spotify, Google Calendar and the browser extension. Not on Linux: Internet Download Manager, live blur, the DynIs dock, and the Wi-Fi and Bluetooth panels.

## 2.0.1 (2026-11-10)
- Maximized windows use the whole screen again. The island now defaults to Smart: it floats over windows and steps aside for maximized and full-screen apps, without reserving a strip at the top. If you were on Fixed without choosing it, you're moved to Smart once.
- Fixed is now "Reserve Space (Windows Stay Below the Island)", under Notch → Overlay, for anyone who wants windows kept below the island. Turning it off gives the space back right away.
- DynIs is now dark only. The Light, Custom and Adaptive themes are gone, so the theme can no longer come out reversed, and anyone on another theme is back on Dark. Ink, Glass and Glass (live blur) are still there for the island.
- Material and other Settings changes apply instantly to the island, dock and Settings, with no restart, and each slider changes only its own setting.
- Weather's °C/°F and city now update in the island right away, and the music layout setting is remembered after a restart.

## 2.0.0 (2026-11-06)
- First-run setup: Welcome, then the browser extension, Google Calendar, Live Activities, and choosing Classic or Capsule with a material. The island appears when you finish, with a small hello.
- Editable Widgets: add, remove, reorder (drag), small or large, and a world clock with a time zone. Widgets: weather by hour, month progress, system status, to-dos, next events, shelf, timer, world clock, batteries.
- Weather widget fix: it no longer stays on "Loading", and shows "Couldn't load weather" with Retry when offline.
- Changelog in Settings, About.
- Widget gallery: a cleaner default (Weather, System, Month), Reset to Default, and 31 widgets by category — clocks, world clock, calendar month, day and year progress, countdown, sunrise and sunset, weather now, 5-day forecast, air quality, moon phase, quick note, Pomodoro, stopwatch, now playing, CPU and network graphs, storage, uptime, quick actions, app launcher, quote of the day and photo.
- Lighter and snappier: system stats, the clock and battery saver only update while you can see them, live blur stops while hidden, hidden Settings and dock windows use less memory, and setup loads on demand.
- Reorder widgets and controls with the keyboard: Space to pick up, arrows to move, Space to drop, Esc to cancel.
- Firefox support for browser downloads: a Firefox build of the DynIs Downloads extension, and setup shows the right steps for the browsers on your PC.
- Design pass (Apple guidelines): no text smaller than 11px, labels on every icon button, title-case buttons, Windows wording, clearer error messages, stronger edges with increased contrast, and a tray menu that only offers Open Setup and Quit during setup.

## 1.9.6 (2026-11-05)
- Headphones battery inside the pill, next to the PC battery.
- Internet Download Manager (IDM) downloads with exact progress.
- Google Calendar sign-in (read-only): dots on days with events, your next events, and a heads-up 10 minutes before.
- The top row no longer covers the time's arrows; thin scrollbars that appear on hover.
- "Open Apple Music" button removed; Home layout overlap fixed.
- You can type in the to-do field; scrolling lists no longer switches views; the island collapses again when you move away.
- Darker open Glass.

## 1.9.52 (2026-11-05)
- Bubbles in the order things started, centred with the pill, with a liquid split and merge.
- Glass (live blur).
- DynIs Downloads extension for Brave, Chrome and Edge with exact progress.
- Copy, then Keep, and Recent copies (images too).
- Command search (Ctrl+Alt+Space), Snap Window, Keep Awake, Widgets tab, Get Started page.
- Fixes: phantom downloads, stray browser media (plus "Ignore Browser Media"), stadium-shaped panels, bubble alignment, hover jitter, long video times. Lighter on CPU.

## 1.9.51 (2026-11-05)
- Island engine: live activities, a split bubble and short alerts.
- Classic Mac-notch look with soft shoulders and a liquid edge for music.
- Activities: charging, headphones, timer, downloads, clipboard to shelf, notifications.
- macOS-style Control Center and a wide Home view. Works with Apple Music.

## 1.9.5 (2026-11-05)
- Editable Command Center: add, remove, reorder, small or large tiles, and app, file or folder shortcuts.
- Glass material and lift-and-placeholder dragging.
- Darker panels, inset header, a more visible glass pill.

## 1.9.2
- Volume and brightness show inside the island.

## 1.9.1
- Capsule and Classic styles, corner fixes, and a restyled music view, Command Center and calendar.

## 1.9.0
- Redesign foundation: the black Ink capsule, Apple-style type and spacing, spring motion, accessibility fallbacks.

## 1.2.x
- Top or Bottom placement (Left and Right were removed).

## 1.0.0 (2026-11-04)
- DynIs is born, based on Bloom 3.10.1 (GPLv3): renamed, its own app ID, the updater and announcements removed, and the Overlay notch mode (always visible, doesn't shrink your windows).

---
Made by Kevin. Based on Bloom by Sehajveer Singh, licensed under GPLv3.
