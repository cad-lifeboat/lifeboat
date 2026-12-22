# The onshape-export command

`onshape-export --out DIR LINK...` or `onshape-export --out DIR --links-file FILE` (one link per line; blank lines are ignored)
exports Onshape documents from a terminal. Each link stands alone, without other text around it. The
command has its own browser profile, so sign in once here too, even if you already did in the app.

| Option | What it does |
|---|---|
| `--out DIR` | The folder to save into. |
| `--links-file FILE` | Reads the links from a file, one per line. |
| `--state FILE` | Remembers what is saved, so the next run skips it. Without it, bundles already in the folder are still recognized, but assemblies are exported again. |
| `--profile DIR` | Uses a separate browser profile. |
| `--wait-for-allowance` | Waits when Onshape's request limit is reached, then carries on by itself. Uses the time Onshape gives, or 24 hours after the first request when it gives none. Also tries again every minute for up to 24 hours when there is no connection or Onshape is not available, and opens the browser window again when it is closed. Off by default; Ctrl-C still stops it. |
| `--no-step` | Leaves out the separate STEP copies and assemblies. |
| `--json` | Prints one JSON object per line instead of plain progress. |
| `--verify DIR` | Checks a finished folder instead of exporting: see below. Use it only with `--state` and `--json`. |
| `--version`, `-V` | Prints the version. |
| `--help`, `-h` | Prints the options, and what each exit code means. |
| `--` | Ends options; all following arguments are links. |

Pass each export option at most once. Path options require a value. Help and version
succeed anywhere before `--`, even when other options are invalid. If both are
present, the first one wins. Links files must be readable text files containing
at least one link. `--out` must name a folder, not a file.

The state file is for `onshape-export` itself; its contents may change between versions. See [the state file guide](onshape-state.md) for where it lives, what is safe to delete, and moving an output folder.

## Checking a folder

`onshape-export --verify DIR [--state FILE] [--json]` reads the state file (by default the app's
`.onshape-export-state.json` inside `DIR`) and checks every file it records, without changing anything
or opening a browser:

- each `.onshape-bundle` has an intact end record and zip directory;
- each recorded STEP file starts with `ISO-10303-21;` and ends with `END-ISO-10303-21;`;
- no recorded file is missing;
- each bundle and each assembly STEP file has the same size as when it was saved.

This finds cut-off STEP files. No size is recorded for a STEP file beside a bundle, so damage in the middle of one is not found.

It prints counts only, never names: `Verified: N checked, M missing, C changed, B bad bundles, S bad STEP`.
With `--json` it prints one `finished` object with `checked`, `missing`, `changed`, `bad_bundles`,
`bad_step`, `rename_pending`, and `exit_code`. Exit 0 means no problems; 1 means at least one; 2 means the state file
could not be read (reason `state_unreadable`) or the options were wrong.

If an export was interrupted while renaming a saved pair, a `.rename` plan sits beside the state file.
`--verify` reads it (never changes it), looks for each affected file at its old or new path before
calling it missing, and sets `rename_pending` to `true` (in plain mode it prints one sentence on
stderr). Run the export again to finish the rename. A damaged plan is ignored.

## JSON output

Each stdout line is one JSON object with a `type`. Ignore types and fields you do
not know. The last event is always `finished`, including after preflight errors;
its `exit_code` matches the process status. A closed or failing
stdout cannot receive this final event. Help and version are plain output exceptions.
Unicode text and names are preserved; embedded newlines are JSON escapes.

A JSON Schema for these events is in [cli-events.schema.json](cli-events.schema.json). It does not cover
the `finished` object of `--verify`, described above.

Plain progress and errors go to stderr. Without `--json`, stdout contains only the
finished summary (or the requested help or version).

| Type | Fields |
|---|---|
| `step` | `text` (string) |
| `progress` | `n`, `total` (integers) |
| `allowance` | `day` (UTC date), `remaining` (integer, for this kind of request), `low`, `dropping_fast` (booleans, only true when three short pauses did not bring more); only when the header is present |
| `request` | `count` (integer: requests sent, retries included) |
| `sign_in_needed` | none |
| `paused` | `until` (UTC timestamp) |
| `saved` | `path` (string) |
| `no_step` | `part_studio` (string) |
| `error` | `reason`, `message`, `plain` (strings; `plain` appears on export errors) |
| `finished` | `saved`, `failed`, `skipped`, `renamed` (integers), `stopped` (boolean), `exit_code` (integer), `halted` (string; only when the run halted) |

`halted` is a fixed code for why a run ended early, never the message: `limit` (Onshape's request allowance), `disk_full`, `browser_closed` (the browser window was closed, or could not be opened again), `network`, or `other`. It is absent when the run was not halted or was stopped by the person.

`renamed` counts existing saved items whose filenames were updated without downloading again. It is included even when zero.


Texts, paths, and names can hold document names: keep them on the computer.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. |
| 1 | Some exports failed, or the export stopped early (Onshape's daily allowance, repeated refusals, a closed browser window, no connection, or a disk problem). |
| 2 | Wrong options or links, the output folder cannot be created, or the default profile path is unavailable. |
| 3 | Sign-in did not complete. |
| 4 | No Chrome or Edge found. |
| 5 | Another error. |
| 130 | Stopped: Ctrl-C, or the program reading the output closed it. |

Finished files are kept in every case. Run the same command again to carry on.
Use `--state FILE` to skip unchanged assemblies too.

## Error reasons

In JSON mode every error is one object with `type: "error"`, a stable snake_case
`reason`, and a plain `message` that suggests the first step. Messages can change;
branch on the reason instead. Argument errors honor `--json` anywhere in the arguments,
even after a rejected option. Export errors appear on stdout among the events.
Preflight errors and failures writing stdout appear on stderr.
A closed pipe cannot receive an error object; read stderr for that error.
Help and version remain successful plain output.

| Reason | First step |
|---|---|
| `invalid_arguments` | Check options and links with `--help`, including links-file readability and Unicode arguments. |
| `output_unwritable` | Choose a writable folder with `--out DIR`. |
| `profile_unavailable` | Supply `--profile DIR` when the default user data directory is unavailable. |
| `state_unreadable` | `--verify` could not read the saved progress file. |
| `export_error` | The message says what to do. Covers browser startup, sign-in, network, allowance, export, state, and disk failures. |
| `output_closed` | Keep the output reader open, then run again (exit 130). |
| `output_error` | Check the destination receiving command output (exit 5). |
| `internal_error` | Retry and report the problem if it repeats. Panic details are suppressed in JSON mode. |

Export errors also keep their `plain` field, with the same text as `message`.
Errors before export starts use zero summary counts.
