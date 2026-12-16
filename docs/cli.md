# The onshape-export command

`onshape-export --out DIR LINK...` or `onshape-export --out DIR --links-file FILE` (one link per line)
exports Onshape documents from a terminal. Each link stands alone, without other text around it. The
command has its own browser profile, so sign in once here too, even if you already did in the app.

| Option | What it does |
|---|---|
| `--out DIR` | The folder to save into. |
| `--links-file FILE` | Reads the links from a file, one per line. |
| `--state FILE` | Remembers what is saved, so the next run skips it. Without it, bundles already in the folder are still recognized, but assemblies are exported again. |
| `--profile DIR` | Uses a separate browser profile. |
| `--no-step` | Leaves out the separate STEP copies and assemblies. |
| `--json` | Prints one JSON object per line instead of plain progress. |
| `--version`, `-V` | Prints the version. |
| `--help`, `-h` | Prints the options, and what each exit code means. |

The state file is for `onshape-export` itself; its contents may change between versions.

## JSON output

Each line has a `type`. Ignore types and fields you do not know.

| Type | Fields |
|---|---|
| `step` | `text` (string) |
| `progress` | `n`, `total` (integers) |
| `request` | `count` (integer: requests sent, retries included) |
| `sign_in_needed` | none |
| `paused` | `until` (UTC timestamp) |
| `saved` | `path` (string) |
| `no_step` | `part_studio` (string) |
| `error` | `plain` (string) |
| `finished` | `saved`, `failed` (integers), `stopped` (boolean) |

Texts, paths, and names can hold document names: keep them on the computer.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. |
| 1 | Some exports failed. |
| 2 | Wrong options or links, or the output folder cannot be used. |
| 3 | Sign-in did not complete. |
| 4 | No Chrome or Edge found. |
| 5 | Another error. |
| 130 | Stopped: Ctrl-C, or the program reading the output closed it. |

Finished files are kept in every case. Run the same command again to carry on.
