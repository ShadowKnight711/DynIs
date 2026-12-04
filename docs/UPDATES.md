# Updates

DynIs checks GitHub for a newer version: `https://api.github.com/repos/ShadowKnight711/DynIs/releases/latest` (no sign-in, user agent `DynIs-Updater`). Drafts and pre-releases are ignored; versions are compared as semver (`2.1.10` is newer than `2.1.9`).

- **When:** 30 seconds after DynIs starts, then every 6 hours, while **Settings → About → Check for Updates Automatically** is on (default). **Check Now** works either way. If GitHub's rate limit is hit (403), the check just says so and tries again later.
- **When there's a newer version** the island shows "DynIs x.y.z is available" with **Update**, **Later** (hides it for 6 hours) and **Skip** (no alert until an even newer version). The release notes are in Settings → About → Updates.

## Installing (Windows)

As soon as a newer version is found (and not skipped), DynIs downloads it in the background, so **Update** usually installs at once. It picks the release's `DynIs_<version>_x64-setup.exe`, downloads it with DynIs Downloads into `%TEMP%\DynIs-updates`, and checks its size and SHA-256 against what GitHub lists for the file. If either doesn't match, the file is deleted and nothing is installed. Then it runs the installer quietly (`/S /UPDATE /R`), DynIs closes, and the installer opens the new version when it's done.

The Tauri updater plugin isn't used, so no signing key is needed; the check relies on HTTPS from GitHub plus the size and digest.

## For developers

`src-tauri/src/updater.rs` (version comparison and asset choice are unit tested), `src/settings/UpdatesSection.tsx`, and the island notice in `src/components/DownloadsPanel.tsx`. The last check time and the Skip / Later choices are kept in `update.json` in the app data folder. To publish an update, make a GitHub release (not a draft or pre-release) tagged `vX.Y.Z` with the NSIS `DynIs_X.Y.Z_x64-setup.exe` attached.
