# Saved state and unavailable folders

Inventory of persistence reached from `app/src` and `crates/lifeboat-core`:

| Location | Contents and recovery |
| --- | --- |
| WebView storage (platform managed app data) | `onshape-pace`, the sole saved UI preference. Missing means Normal; unknown values or read failures use Normal and show one notice. Write failures keep the session choice and show one notice. |
| App data `onshape-browser-profile/` | Chrome/Edge managed cookies, login, and browser state. The browser owns the internal filenames and format. Forget sign-in removes this profile. |
| Output `.onshape-export-state.json` | Onshape resume records, including saved paths and optional host, STEP path, and size fields. Missing starts fresh. Empty or interrupted JSON produces one notice and keeps complete usable records. Older records have defaults; unknown fields or a versioned object are refused with one error line and the file is preserved. Unreadable progress stops the export with an error and preserves the file. |
| Output `lifeboat-onshape.log` | Export diagnostic log, appended per run. Export artifacts and reports also live in this output folder. |
| `~/.cad-export/onshape-jobs/<id>.json`, `<id>.status.json`, `<id>.cancel` | Incoming job request, app-written status, and external cancellation request. Protocol versions are checked before dispatch. Invalid or unsupported requests fail explicitly. Atomic status writes use temporary sibling files. |
| `~/.cad-export/agents/lifeboat-onshape.json`, `.lifeboat-onshape.lock` | Heartbeat and process lock. Heartbeat is refreshed; the OS releases the lock on exit. |
| `~/.cad-export/agents/fusion-bulk-export.json` | Fusion-written heartbeat, read best effort by the app. |
| `~/.cad-export/jobs/` | Fusion-written requests, statuses, and results, read best effort. Missing or malformed results are skipped; job protocol and fields are validated. Selected output `progress.json` supplies optional live step information. |
| Fusion AddIns `FusionBulkExport/` | Installed add-in files, `FusionBulkExport.manifest` and `install-stamp.json`. Version reads are best effort. `.FusionBulkExport-installing/` stages installation; `.FusionBulkExport-previous/` permits recovery. App data `previous-add-ins/` retains replaced versions. |

There is no app settings JSON file, saved folder list, or persisted main-window geometry. The output field, last request, retained event history, and browser placement are session state. Tauri/WebView may maintain platform-owned cache files; these are not an app-defined settings schema.

Opening output and dispatching exports now require an existing directory. Use the folder dialog to select an existing directory or create the suggested default. A stale path is not recreated automatically, so an unplugged drive prompts reconnection or a new selection. The picker ignores an unavailable starting directory. Directory checks cannot eliminate a drive disconnect occurring during an active export; filesystem errors still stop that export.

Coverage: UI tests cover missing, valid, empty, damaged, unknown/future, and inaccessible pacing storage. Failed writes are also covered. Core tests cover existing directories, missing drive paths, relative paths, and files used as directories. Jobs from other programs still create a missing `output_dir`, as the job protocol says. Existing resume tests cover missing, empty, interrupted records, legacy fields, refusal of unknown fields, future versions, and read errors. A read error is intentionally not reset: preserving unreadable progress avoids overwriting it. Rust checks run in PR CI.

Release fixtures in `crates/onshape-export/tests/fixtures/resume-0.1.{7,8,9}.json` follow `Record`, `HostedRecord`, and the `State` serializer at the matching git tags. All three releases wrote the same unversioned array format. Tests substitute temporary absolute output paths and actual bundle sizes, then resume twice and check that finished files remain unchanged without fetching their elements.
