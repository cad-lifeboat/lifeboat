# Onshape export

Saves Part Studios as .onshape-bundle files and matching STEP files, assemblies as one STEP file containing the placed parts, and uploaded files unchanged. Uses installed Chrome or Edge.

Construct `Options::new(profile_dir, out_dir)` and call `export` on a worker thread. Set `state_file` to retain progress. The synchronous callback receives serializable `Event` values. Set the shared atomic cancellation flag to stop. Request spacing defaults to two seconds. Pass a dedicated application data profile folder. Sign in directly in the browser; the password never passes through the library. `delete_profile` refuses while the browser is open.

`parse_link` accepts workspace, version, or microversion links with an optional element. A Part Studio, assembly, or uploaded file tab selects that element; a document link selects all of them. For a picker, use `list_part_studios` with a `Fetcher`, parsed link, and microversion. `Transport`, `Clock`, `Fetcher::new`, and `export_with_transport` provide injectable interfaces for testing. Transport calls receive a `binary` flag: use `*/*` for binary downloads. Implement `download_origin` to stream bytes into its `Sink`; the default copies the successful response text into it. Sign-in is checked at startup and after HTTP 401/403; session checks poll every five seconds and support cancellation. After sign-in, a refused request is retried once. Optional configuration, variables, and parts are omitted on HTTP 404.

Allowance limits: Onshape gives each account a daily request allowance. `Response::remaining` carries the `X-Rate-Limit-Remaining` value from the transport. Before each request, `Fetcher` stops if the last value for that host and endpoint group is 0 or below the smaller of 100 and a tenth of the highest value seen. This leaves a reserve for the person's own work in Onshape. A 429, or a 4xx whose text says "too many", "rate limit", or "limit exceeded", with a `Retry-After` over 15 minutes also stops, and the message gives the time. A shorter `Retry-After` still pauses (`Paused`) and retries. These stops return an error starting with the public constant `LIMIT_REACHED` ("LIMIT_REACHED: "). `export` strips the prefix, keeps what was saved, leaves the item out of `failed`, and puts the plain message in `Summary::halted` and in an `Error` event. The message says when to run again, and the next run carries on from the resume state. Five identical refusals in a row (same reason; counted per document listing or exported item; item-specific failures do not count) also halt the run: `halted` is set, the remaining items are not attempted, and the five count as failed. A successful document listing or item clears the count. Disk-full errors or a missing output folder also set `halted`. Otherwise it is `None`. `export` appends one tab-separated line per item (UTC time, short item id, fixed outcome, saved bytes, or `-`, elapsed seconds) and a final summary line to `lifeboat-onshape.log` in the output folder. The log is capped at 1 MiB and keeps recent complete lines. Raw error reasons are replaced with fixed statuses. Logging failures produce one notice and do not stop export; a competing run skips logging while the log is locked. Fixed spacing between requests is `Options::min_interval`; the app offers 2 seconds (Normal) or 6 seconds (Slower).

## Users

Run `onshape-export --out DIR [--profile DIR] [--state FILE] [--json] [--no-step] LINK...`. Sign in in the browser when prompted. Ctrl-C stops the run. The output folder receives one bundle per Part Studio. STEP output defaults to on (`Options::save_step = true`); pass `--no-step` or set `save_step = false` to disable it. STEP bytes come from the same downloaded temporary file as the bundle member, with no additional requests. Bundle and STEP filenames share a stem, including numbered collision suffixes; either existing filename reserves the pair. Both files use temporary files followed by rename. Resume state records both paths and restores a missing STEP from the existing bundle without additional requests (normal session and document discovery still run). Sketch-only Part Studios save a bundle without a STEP and emit `NoStep` plus the Step line "<tab name> has only sketches, so there is no STEP file for it.". `Saved` fires for each file; summary counts are per selected Part Studio, assembly, or uploaded file. The `finished` JSON event includes integer counts `saved`, `failed`, `skipped`, and `renamed`, plus boolean `stopped`. `renamed` counts saved items whose filenames changed without another download and is included even when zero. JSON mode writes one event per stdout line, tagged by `type` with snake_case variant names (`step`, `progress`, `request`, `sign_in_needed`, `paused`, `saved`, `no_step`, `error`, `finished`). `NoStep` serializes as `{"type":"no_step","part_studio":"<tab name>"}`. For example: `{"type":"paused","until":"2026-11-29T12:00:00Z"}`. `paused.until` is an ISO-8601 UTC string in `YYYY-MM-DDTHH:MM:SSZ` format. CLI errors in JSON mode include stable `reason` and actionable `message` fields; see [the CLI error reference](../../docs/cli.md#error-reasons) for codes and streams. The default profile is under your operating system's user data directory.

Run offline tests with `cargo test -p onshape-export`.

Assemblies produce only `<document name> - <assembly tab name>.step`, with the same safe filenames and numbered collision suffixes. They are skipped when STEP output is off, with one "Skipping assemblies: STEP files are turned off." Step event. Failed assembly translations emit Error and allow other tabs to finish. Resume records assembly files by document, element, and microversion; an existing file needs no export requests (normal session and document discovery still run).

Uploaded files (`BLOB` tabs) are saved with their original bytes under the tab's own name, without the document name. Names are made safe, and a duplicate gets a number before its extension. When Onshape announces the size of an uncompressed answer, a download of any other size fails. An empty file is saved as an empty file, with a Step event that says so. They are saved with STEP output off too. Without a state file they are downloaded again on the next run.

`Summary::not_saved` and the `finished` event's `not_saved` count tabs of every other type, per type, once per document. A document with only such tabs finishes without failures. Assemblies left out because STEP output is off are counted there too.

Enterprise document links such as `https://acme.onshape.com/documents/…` are supported. Sign in on your company's Onshape address in the window that opens. Links from multiple hosts are processed in groups, with a separate sign-in check and resume identity for each host. Custom transports can implement `navigate` and `call_origin` to receive the selected origin; the existing `call` method remains the compatibility fallback.

When the remaining-allowance header is present, `Fetcher` emits an `Allowance` event. It carries the UTC day, the remaining requests, and two flags: low, and dropping fast. The window warns once per UTC day and suggests pace Slower. Missing headers produce no allowance event. The reserve tracking clears on a new UTC day; zero stops before the next request to that endpoint with guidance to try tomorrow. A known long retry delay includes its time.

## Support log format

Each new `lifeboat-onshape.log` line has five tab-separated fields:
`UTC timestamp<TAB>item id<TAB>outcome<TAB>bytes<TAB>seconds`.
The id is the first eight lowercase hex characters of SHA-256 over UTF-8
`host`, a zero byte, `document id`, a zero byte, and `element id`.
It stays stable across revisions and renames; short hashes can collide.
Names, raw ids, hosts, paths, and error replies are omitted.
Outcomes are `saved`, `skipped` (already saved), `renamed`, and `failed`.
Bytes is the saved bundle size (or standalone assembly STEP or uploaded file size), excluding
any STEP sidecar, and is `-` for other outcomes. Seconds has three decimal
places and measures the item attempt including retries; document listing
failures measure discovery and use the selected element id or an empty element.
The final line uses the hash of three empty strings, `-` bytes, total run seconds,
and a `summary saved=N;failed=N;skipped=N;renamed=N;STATE` outcome (with `not_saved=TYPE:N,TYPE:N;` before STATE when tabs of types that are not saved were left out), where STATE
is `finished`, `halted=<code>`, or `stopped`. Codes are `limit` (request
allowance or long rate-limit hold), `disk_full` (no space), `signed_out`
(repeated access refusal after sign-in), `network` (repeated connection or
server unavailability), and `other` (missing output folder or any other repeated
refusal). Only fixed codes are logged, never the halt message.
Existing lines from older versions are retained until normal log rotation.

The state (progress) file guide covers the file, its rename journal, safe deletions, and moving a folder: [docs/onshape-state.md](../../docs/onshape-state.md).

Waiting for Onshape's request allowance: set `Options::wait_for_allowance` (off by default; `--wait-for-allowance` in the command, a checkbox in the app that is on at first). When the allowance runs out, or only the person's own reserve is left, the export waits and then carries on. It uses the time Onshape gives in Retry-After. Stopping at the reserve comes with no time, so then it waits until 24 hours after the first request since the last wait, and tries again every hour if nothing could be saved. Three waits in a row without a saved item stop the run. Each wait is a `step` event and a line in the run log, with the number saved, when it carries on, and around when it will be done (from the items saved in the last window). Waiting reads the wall clock, so sleep and clock changes are fine; it does not keep the computer awake.
