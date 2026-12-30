# Onshape export jobs: asking CAD Lifeboat from another program

Another program on the same computer (a *requester*) can ask CAD Lifeboat to export Onshape
documents, follow the progress, and cancel. It uses the same file layout and rules as the
[Fusion Bulk Export job protocol](https://github.com/cad-lifeboat/fusion-bulk-export/blob/main/docs/job-protocol.md),
in CAD Lifeboat's own folder so the two never take each other's jobs.

CAD Lifeboat runs a job only while it is open, one export at a time (its window's own export and jobs
share one export slot), and shows the job in its window with a **Stop** button.

## Files

```
~/.cad-export/                       Windows: %USERPROFILE%\.cad-export\
  agents/
    lifeboat-onshape.json            CAD Lifeboat announces itself (written by CAD Lifeboat)
    .lifeboat-onshape.lock           ownership lock (kept after exit)
  onshape-jobs/
    <job id>.json                    a job (written by the requester, never changed by CAD Lifeboat)
    <job id>.status.json             its state and progress (written by CAD Lifeboat only)
    <job id>.cancel                  a request to cancel it (created by the requester)
```

- CAD Lifeboat creates the folders if missing, owner-only (mode 0700 on macOS and Linux).
- All JSON is UTF-8 without a byte-order mark (CAD Lifeboat accepts one in a job file). Times are ISO 8601 with a UTC offset.
- **Every JSON file is written atomically, by both sides**: write it to a temporary file in the
  same folder whose name starts with a dot and ends in `.tmp`, then rename it into place.
  Readers skip names starting with `.` and names ending in `.tmp`. The claim fallback described
  below uses exclusive creation instead; a reader may briefly see an incomplete claim and should retry.
- A job id is 1 to 64 characters from `A-Z a-z 0-9 . _ -`, starts with a letter or digit, does not
  end in `.status` or `.cancel`, and equals the job file's name without `.json`. A random UUID is
  the suggested form.

## The agent file

While CAD Lifeboat is open it keeps `~/.cad-export/agents/lifeboat-onshape.json` up to date (normally about
2 s apart while idle, and about 500 ms apart during a job; scheduling and disk delays can add time) and removes it when it quits.

```json
{
  "protocol": 1,
  "protocols": [1],
  "agent": "lifeboat-onshape",
  "exporter": "lifeboat-onshape",
  "version": "0.1.0",
  "pid": 41237,
  "started": "2026-11-29T09:12:40.512+00:00",
  "updated": "2026-11-29T09:30:11.004+00:00",
  "busy": null,
  "job": null,
  "jobs_dir": "/Users/someone/.cad-export/onshape-jobs",
  "features": ["export", "documents", "step", "cancel", "canceled", "paused_until", "saved", "pace", "limit", "drawings"]
}
```

- `job`: the active job id when `busy` is `"job"`; otherwise `null`.
- `version` is the running app version; the example value is illustrative.
- `busy`: `null`, `"window"` (an export started in CAD Lifeboat's window) or `"job"`. A job written
  while CAD Lifeboat is busy waits its turn.
- **Is CAD Lifeboat there?** No file: not open. `updated` under 60 s old: open. Older: open only while
  the process `pid` runs (else it crashed and left the file).
- **Starting CAD Lifeboat** when it is not open: on macOS `open -a "CAD Lifeboat"`; on Windows run
  `%LOCALAPPDATA%\CAD Lifeboat\lifeboat.exe` (the default per-user install); on Linux the AppImage or
  `lifeboat` from the `.deb`. A job can be written before CAD Lifeboat starts: it is taken when
  CAD Lifeboat opens.

## The job file

```json
{
  "protocol": 1,
  "id": "6f1c2a9e-3b4d-4e8f-9a21-0c5d7e3f1b2a",
  "requested": "2026-11-29T09:31:00+00:00",
  "requester": "Example importer 1.4",
  "action": "export",
  "output_dir": "/Users/someone/Onshape export",
  "documents": ["https://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef/e/fedcba9876543210fedcba98"],
  "step": true
}
```

| Field | Type | Default | Meaning |
|---|---|---|---|
| `protocol` | integer | required | `1`. |
| `id` | string | required | Equal to the file name without `.json`. |
| `requested` | string | required | When the job was written. Jobs sort by this text (then file time, then id); use the same UTC timestamp format for all requests. Any text is accepted. |
| `requester` | string | `""` | The requesting program, shown to the person in CAD Lifeboat's window ("Exporting for …"). At most 200 characters. |
| `action` | string | `"export"` | `"export"` only. |
| `output_dir` | string | required | Absolute path of the folder to save into; created if missing. |
| `documents` | array of strings | required | A job always names its documents, and each link names its workspace: a job cannot ask for all documents of the account or for their other workspaces. 1 to 500 Onshape links, one per entry, as the address bar shows them with a document open: `https://cad.onshape.com/documents/<id>/w/<id>` (or a company's `https://<name>.onshape.com/…`; `/v/<id>` for a version), optionally `/e/<id>` for one tab. Microversion (`/m/<id>`) and HTTP links are accepted, including wrapped links, angle brackets, query strings, and fragments. A selected drawing exports no other tabs, and needs `drawings: true`; a missing selected tab reports an error. Without a tab: every Part Studio, assembly, drawing, and uploaded file in the document is exported (assemblies need `step: true`, and drawings need `drawings: true`); with a Part Studio tab, that one; with an assembly tab, the assembly's STEP when `step` is true; with a file tab, that file. The final `message` counts the tabs that were not saved, per type. That includes drawings when `drawings` is not true. |
| `step` | boolean | `true` | Also write `<name>.step` beside each `<name>.onshape-bundle` (taken from the bundle, no extra request). False also skips assemblies. A Part Studio with no parts or only sketches has no STEP; the status `message` says so. |
| `drawings` | boolean | `false` | Also save each drawing as `<name>.pdf`. Drawings come last. Each one costs several requests to Onshape. Offered by agents that list `drawings` in `features`; check for it before sending the key. |
| `pace` | string | `"normal"` | `"normal"` or `"slow"`. Slow waits about 6 s between requests to Onshape instead of 2 s; it is gentler on Onshape's daily allowance. Anything else fails the job with `invalid_job` (`"pace" must be "normal" or "slow".`). Offered by agents that list `pace` in `features`; check for it before sending the key. |
| `x-*` | any | | The requester's own fields; ignored. |

Job files must be regular files (not links) of at most 1 MiB, in UTF-8 with or without a byte-order mark; duplicate JSON keys are rejected. `output_dir` must be an absolute path without `..` steps or NUL characters, and cannot be a filesystem root; network folders and folders reached through links are fine. A folder in which CAD Lifeboat keeps its own settings, or in which it is installed, ends the job as `failed`, because uninstalling can delete it.

Any other field, a wrong type, or a link that is not an Onshape document link fails the job at
once (`failed`, reason `invalid_job`, the message saying what is wrong). An integer `protocol` other than
`1` fails it with `unsupported_protocol`; a missing or wrongly typed value is `invalid_job`.

## Claiming and running

1. CAD Lifeboat scans `onshape-jobs/` about every 2 s while idle for `<id>.json` files without `<id>.status.json`.
2. It claims one by creating `<id>.status.json` exclusively (a temporary file hard-linked to the
   final name; an exclusive create where hard links are not available), so a job runs once.
3. It validates it, creates `output_dir`, and runs it while keeping the status file up to date, even during a quiet download.

Write a job under a temporary name and rename it when it is complete: an incomplete JSON value gets up to three retries, 100 ms apart, then fails with
`invalid_job` if it is still incomplete. Other invalid JSON fails at once. The job is read once, so changing or deleting its file later has no effect. An id that
has a status file never runs again; use a new id to try again.

## The status file

```json
{
  "protocol": 1,
  "id": "6f1c2a9e-3b4d-4e8f-9a21-0c5d7e3f1b2a",
  "agent": "lifeboat-onshape",
  "state": "paused",
  "reason": null,
  "message": "Onshape asked to slow down; carrying on by itself later.",
  "updated": "2026-11-29T09:33:02.118+00:00",
  "started": "2026-11-29T09:31:02.004+00:00",
  "finished": null,
  "progress": {"done": 3, "total": 7},
  "paused_until": "2026-11-29T09:38:00Z",
  "resume_at": null,
  "saved": ["/Users/someone/Onshape export/Bracket.onshape-bundle", "/Users/someone/Onshape export/Bracket.step"]
}
```

| Field | Meaning |
|---|---|
| `protocol` | Integer protocol version, currently `1`. |
| `id` | Job id matching the file stem. |
| `agent` | `lifeboat-onshape`. |
| `updated` | UTC timestamp of the latest status write. |
| `started` | UTC timestamp when execution starts; initially `null`. |
| `finished` | UTC timestamp of completion; initially `null`. |
| `state` | `queued`, `running`, `paused` (Onshape asked to slow down: see `paused_until`), then one final state: `done`, `failed`, or `canceled`. A requester must not wait for `queued`; it may never be seen. |
| `reason` | With `failed` or `canceled`: `invalid_job`, `unsupported_protocol`, `output_unwritable`, `error` (the export failed; `message` says why in plain words), `canceled`, `interrupted` (the owning app stopped), `limit` (see below). An unknown reason means `error`. |
| `message` | Plain words for the person: the current step, or why it ended. Names of documents may appear in it; keep it on the computer. |
| `progress` | `done` of `total` Part Studios, assemblies, drawings, and uploaded files (`total` is `null` until CAD Lifeboat knows it). |
| `paused_until` | While `paused`: when CAD Lifeboat carries on by itself. |
| `resume_at` | With reason `limit`: when Onshape's allowance is expected to be available again, if Onshape said (otherwise `null`). Always `null` for other states. |
| `saved` | Paths of the files written so far (bundles, STEP files, drawing PDFs, and uploaded files), in order. |

### Stopped by Onshape's allowance (`limit`)

Onshape limits how many requests an account can make. Limits that reset within minutes only make the export
pause. When the allowance stays nearly used up, or Onshape asks for a wait too long to sit out, CAD Lifeboat stops on purpose instead of
failing the rest one by one. The job ends `failed` with reason `limit` (agents that list `limit` in
`features`; older ones report `error`). `message` is the plain explanation; `resume_at` holds the time to carry on, when known. `saved` lists everything
written before the stop, and it is all kept.

To carry on, submit the same job again with a new id and the same `output_dir` after `resume_at`
(or the next day when it is `null`). Part Studios already saved are skipped. A requester that does
not know `limit` can treat it as `error`.

A job that is canceled or fails keeps the files saved so far. Running the same job again (a new
id, the same `output_dir`) carries on: unchanged items already saved are skipped (CAD Lifeboat
keeps its place in `output_dir/.onshape-export-state.json`).

In a new `output_dir`, the files are in one folder for each document (`output_dir/<document>/<tab>.<type>`). A folder
with files from an earlier export stays as it was. Use the paths in `saved`, not a listing of `output_dir`.

## Canceling

Create `<id>.cancel` (empty) in `onshape-jobs/`. CAD Lifeboat checks about every 500 ms and asks the exporter to stop. Scheduling, disk
delays, and an in-flight request can delay completion. It then writes `canceled` with reason `canceled`. The person's **Stop** button in CAD Lifeboat ends a job the
same way. A cancel present before claim prevents export. A cancel after a final status has no effect; ids must never be reused.

## Versioning

`protocol` is an integer; within protocol 1 changes are additive only (new optional job fields,
announced in the agent file's `features` first; new status fields; new `reason` codes). A
requester ignores status fields it does not know. Anything else is protocol 2.

One app holds an OS lock for the agent file and job queue; other open instances wait for ownership.
After a crash, the next owner finishes queued, running, or paused claims as `failed` with reason `interrupted`, keeping saved paths and never exporting those ids again.

## Reference requester

[request-export.py](examples/request-export.py) uses Python 3.9+ and only the standard library:
`python docs/examples/request-export.py --output /absolute/export/folder <Onshape-link>`.
It checks the agent, submits atomically, prints progress, and requests cancellation on Ctrl-C
while waiting for acknowledgment. Exit codes: `0` done, `1` failed, `130` canceled,
`2` discovery, input, or file error. Use `--no-step` for bundles only, `--pace slow` for slower requests, or `--root` for a different protocol folder.
