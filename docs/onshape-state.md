# The Onshape exporter's state file

For support, and for anyone moving an output folder. The exporter's state (progress) file is how a later run knows what is already saved. The format is internal and may change between versions (see [the CLI reference](cli.md)); this page describes what the code does today.

Placeholders in angle brackets stand for real values. No real names appear here.

## Where it lives

<!-- Code: `Options::state_file` (lib.rs); `output_folder` (lib.rs); `STATE_FILE` in app/src/onshape.rs; `--state` handling in bin/onshape-export.rs; `lock`, `journal` (resume.rs) -->

| Caller | State file |
| --- | --- |
| Lifeboat app | `<output folder>/.onshape-export-state.json` |
| `onshape-export` command | None unless you pass `--state FILE`. The command has no default path for links. With `--all` it uses `<output folder>/.onshape-export-state.json`, like the app. |

Beside the state file, at the same path plus a suffix:

| File | Purpose |
| --- | --- |
| `<state>.lock` | Empty file. A running export holds a lock on it, so a second export on the same state file waits about 2 seconds and then stops with "another export is using this progress file". The app window checks it first and refuses at once. The app's check of a saved backup holds a shared lock on it while it reads, and creates no file. The file stays after the run and is reused. |
| `<state>.rename` | The rename journal. It exists only while a rename is in progress or was interrupted. See below. |
| `<state>.pending` | What the file that is getting its name will be noted as: the list it belongs to, and each file's name, temporary name, and size, below the output folder. Written before the file has its name, and removed once the file is noted. When an export was cut off in between, the next one notes a file that is there with that size, without a request. An entry without its file is dropped, and a file with another size is left alone. Older versions ignore it. Safe to delete: a file that no list names is then saved again beside it under a new name. |
| `<state>.limits` | What was seen of Onshape's limits: for each kind of request the numbers left, the planned next look, and how long waits took. It holds no names. Written only once a kind falls below half. Safe to delete: the next run learns again. |
| `<state>.shapes` | Part Studios of which only the STEP file is saved so far, with its path, size, and checksum. Used by an export that saves all shapes before the first history. A tab in the state file itself is always complete. Safe to delete: those STEP files are then asked for again and saved under a new name. |
| `<state>.documents` | The [document files](document-file.md) that the export wrote: for each, its document, file name, and checksum. Safe to delete: those documents are then asked about again, and new files get new names. |
| `<state>.folders` | Whether new files are sorted into folders. It also lists the folder of each document and Onshape folder, relative to the output folder. Kept in the output folder, as `.onshape-export-state.json.folders`, when there is no state file. It holds names. Older versions ignore it and save new files straight into the output folder. Deleting it makes the next run treat the folder as flat, and documents in folders lose their place. |
| `<state>.definitions` | Which assemblies have their `.assembly.json` file, with its path and size, and which Onshape does not give one for. Safe to delete: a file still beside its STEP file is found again, and the others are asked for again. |
| `<state>.parts` | Part properties and parts lists: what was read for each tab, and which `.csv` files were written, with their checksums. Lines are only added to it. It holds names. Safe to delete: the lists are then read or asked for again. A `.csv` file that still says the same is kept, and one that differs stays beside a new one. |
| `<state>.drawings` | The DWG, DXF, or ZIP files of drawings. Each is listed by drawing, revision, and format, with its path and size. The drawing's record in the state file is its PDF alone, so versions without this list read the state file as before. Safe to delete: those formats are then asked for again and saved under a new name. |
| `<state>.configurations` | For an export with every configuration: the lists and checkboxes of each Part Studio and assembly, and for each configuration asked for, its STEP file with its path and size, or why there is none. A tab where only the default shape came back notes the version of the request instead, and is not asked about again until a newer version of the app asks in another way. Safe to delete: the choices are asked for again, and STEP files are exported again under new names. |
| `<state>.formats` | The Parasolid (or ZIP) files of Part Studios and assemblies. Each is listed by tab, revision, and format, with its path and size. The STEP file is the record of the shape as before, so versions without this list read the state file as before. Safe to delete: those files are then asked for again and saved under a new name. |
| `<state>.versions` | What is in each saved named version: document and tab names, and the file that holds each tab, with its size. A file of the current state is named when it has the same revision. Version files are only listed here, not in the state file, so they keep their names, and `--verify` checks them from this list. Safe to delete: version files are then asked for again and saved under new names. |
| `<state>.linked` | Written only with `--linked-documents` or its checkbox. The tabs of other documents that saved designs use: for each document and revision, its name, its tabs, and the named versions that are this revision. A revision never changes, so its tabs are asked for once. It holds names. Older versions ignore it. Safe to delete: those lists are asked for again, and no file is saved twice. |
| `<state>.recent` | The last 20 lines of "What happened", so that the window still shows them after a restart. It holds names of tabs. Safe to delete. |
| `<state>.names` | The names of documents and tabs, their kinds, why one failed, and how many configurations each saved Part Studio has, for the overview page (`index.html`). Written at the end of an export, and at most every 10 minutes during one. Safe to delete: the next export lists the names again. Files of documents it no longer lists show under their file names. |
| `<state>.tmp-<pid>-<n>` | A temporary copy used to replace the state file whole. Normally gone within a moment. |

Without a state file the exporter records no saved files and renames nothing. It still finds bundles already in the output folder and in the document folders (see "What is safe to delete").

## A folder that was moved or copied

<!-- Code: `follow`, `leave_outside` (moved.rs); `below`, `place` (verify.rs) -->

The lists name files with their full paths. When the state file is in the output folder itself, and a list names a
file outside of that folder, the next export first rewrites that path to the file of the same name in this folder,
in its document folder if it was in one. This covers the state file, the rename journal, `.shapes`, `.definitions`,
`.drawings`, `.formats`, `.configurations`, and `.versions`, also for paths written on another system. `.parts`, `.documents`,
`.pending`, and `.folders` name files below the output folder, so they need no change. The format does not change, so older
versions read the lists as before. A file that is not in this folder, or that a link puts outside of it, then
counts as missing. It is saved again. A state file kept outside of the output folder is not rewritten.

## What each record holds

<!-- Code: `Record`, `HostedRecord`, `State::serialize` (resume.rs); `store` (resume.rs); the save path in `export_with_free_space` (lib.rs) -->

The file is a JSON array, pretty printed, with one object per saved Part Studio, assembly, drawing, Feature Studio, Variable Studio, or uploaded file:

```json
[
  {
    "host": "<company>.onshape.com",
    "document": "<document id>",
    "element": "<tab id>",
    "microversion": "<version id>",
    "path": "<output folder>/<name>.onshape-bundle",
    "step_path": "<output folder>/<name>.step",
    "file_size": 12345
  },
  {
    "document": "<document id>",
    "element": "<tab id>",
    "microversion": "<version id>",
    "path": "<output folder>/<file name>",
    "step_path": null,
    "uploaded": true,
    "tab": { "revision": "<the tab's own version id>", "name": "<tab name in Onshape>" },
    "file_size": 12345
  }
]
```

- `document`, `element`, and `microversion` identify the tab at the version that was saved. A tab saved again after it changes gets a new record.
- `host` names the Onshape address. It is left out for `cad.onshape.com`, and a record without it is read as `cad.onshape.com`.
- `path` is the saved file. `step_path` is the STEP file beside a bundle and may be missing. A Part Studio record points `path` at its bundle. An assembly record points `path` at its STEP file, and a drawing record at its PDF.
- `uploaded` is `true` for a file tab saved as it is, and left out otherwise. Such a file may be empty. It is never read as a bundle, STEP file, or drawing PDF, and it keeps its name when the tab is renamed in Onshape. The `.fs` file of a Feature Studio and the `.variables.json` file of a Variable Studio have it too, so that every version of the app checks only that they are there with their size.
- `workspace` is the id of the workspace the file is named after, when that is not the default one of its document. It is left out for every other record. A record without it, also one of an older version, is read as one of the default workspace or of a link.
- `tab` is only there for an uploaded file or a Feature Studio: the revision of the tab itself, and its name in Onshape, when the file was saved. It is left out when Onshape names no such revision. See "Files that did not change" below. Older versions ignore it, and leave it out when they write the state file again.
- `file_size` is the size in bytes when the file was saved. It may be missing.
- Paths are stored as the run was given them. A relative `--out` gives relative paths, which then depend on the folder you run from.

Reading it back:

- A record is kept only if its file exists, is not empty (an uploaded file may be), and matches `file_size`. A bundle must also have a complete end-of-archive tail. A missing file prints one notice ("A saved file is missing; it will be exported again."). A size mismatch or empty file drops the record without a notice.
- An empty, cut-off, or damaged file keeps every complete record before the damage and prints one notice. Saved files are kept; some may be saved again under a new name.
- A file that cannot be read at all (not "missing") stops the run and is left untouched.
- Unknown fields are ignored.

The file is rewritten whole by writing a temporary file and renaming it over the old one, so a crash leaves either the old or the new file.

## Files that did not change

<!-- Code: `carry_over`, `carry_tab`, `learn`, `is_called`, `own_content` (unchanged.rs); `found_type` (files.rs); `short_history` (lib.rs); `State::of_tab` (resume.rs); `saved_before`, `holds_another` (named_versions.rs) -->

Each edit gives the whole document a new version id, but each tab also has a revision of its own. The export looks up the uploaded files and Feature Studios of a listed document by that revision. When it and the name are those in `tab`, and the file is there with its `file_size`, the tab gets one more record with the new `microversion` and the same `path`. Nothing is fetched, and the tab counts as unchanged. Several records can therefore name one file. It is checked, counted, and shown once. When it is missing or damaged at the end of an export, one download serves all of them.

The same lookup is made again when the turn of a tab comes, because another workspace can have saved the same content since then. When a document turns out to have been edited during the export, its tabs are listed again before the next uploaded file or Feature Studio is fetched.

- This is never done for a Part Studio, an assembly, or a drawing, since these can change through another tab. It is not done for a Variable Studio either: nothing shows that its variables cannot depend on another tab.
- A file named after a workspace beside the default one stands for that workspace only. A file with a plain name can stand for all workspaces.
- A named version uses a file of the current state in the same way, whatever the tab was called then. When a person removed that file and a later revision got its name, the version lets go of it and gets a file of its own.
- A record of an older version has no `tab`. It gets one, without a request, only while its document is still at `microversion` and the file has the name that the tab gives it today. Otherwise the file is saved once more, also when the size is the same.
- A tab whose name has no file type gives a PDF, STEP, or picture file the ending of its type. A file that version 0.2.0 or earlier saved without that ending is saved once more, with it, when its document changes.
- A history whose last snapshot is missing (`end_checked` in [Saved state](saved-state.md)) never counts as unchanged. It is completed also when nothing in its document changed.
- The rename journal, the rewrite of a moved folder, and the check of a folder treat all records of one file alike.

## Rename and move journals

<!-- Code: `rename_saved`, `finish_rename`, `Rename`, `journal`, `load` (resume.rs); the call in `export_with_free_space` (lib.rs) -->

When a tab is already saved but its document or tab was renamed in Onshape, the next run renames the saved files instead of downloading again. That run reports the item as renamed. Only a saved bundle is renamed, with its STEP file beside it. A name that differs only by a collision suffix such as ` (2)` is left alone. A file is renamed only for the workspace it is named after: another workspace at the same revision leaves its name alone. A clash with an existing file is an error for that item and is retried next run.

The steps:

1. Pick the new name without clobbering anything, and check that no destination exists.
2. Write `<state>.rename`. It holds the list of old and new paths and the complete state file as it will look afterwards.
3. Move each file. The exporter links the file to its new name and then removes the old name. On drives without hard links (FAT, exFAT, some network shares) it renames instead. The page to read the history (`<name>.history.html`) moves along without being on the list. If that fails, the next export makes a new page.
4. Write the new state file, then delete the journal.

After a crash, the next run reads the journal before the state file (`load`) and finishes the job:

- Old file present, new one absent: it moves it.
- Both present with identical bytes: it removes the old one.
- Both present with different bytes: it stops with "Could not rename saved files." and changes neither.
- Old file gone, new file present: counted as done.
- Neither present, or the journal cannot be parsed: the same error.

`onshape-export --verify` reads the journal but never changes it. While a valid one exists it looks for each affected file at its old or new path before counting it missing, and reports `rename_pending` (plain mode: one sentence on stderr) so a half-done rename does not look like data loss. Run the export again to finish the rename. A journal it cannot parse is ignored.

Then it writes the saved state and removes the journal. A pair is therefore finished either way, not left split. Every run, including a plain resume, does this first. If it fails, the run stops with an error instead of exporting.

## What is safe to delete

<!-- Code: `load`, `recover`, `valid_file`, `restore_step` (resume.rs); `cleanup_temps`, `PendingFile`, `atomic_write` (lib.rs) -->

Only while no export is running.

| Item | Safe? | What happens |
| --- | --- | --- |
| `<state>.lock` | Yes | It is created again. |
| `<state>.names` and `index.html` | Yes | The next export writes them again. |
| `<name>.history.html` | Yes | The page to read a history. No list names it. The next export makes it again from the `.onshape-bundle` beside it. |
| `<state>.tmp-*` and `*.tmp-*` in the output folder | Yes | Each run also removes temporary files whose process has ended or that are over a day old, in the output folder and in the state file's folder. |
| The state file | Yes, but costly | Bundles in the output folder, and in the document folders that `<state>.folders` lists, are found again from the manifest inside each (`recover`), so they are skipped. Assemblies, drawings, studios, and uploaded files have no such manifest and are exported again, under a numbered name while the earlier file is there. A missing STEP file next to a bundle is rebuilt from the bundle without a request. A recovered record has no `step_path`, so the STEP file is looked for under the bundle's name with `.step`. |
| `.lifeboat-running` in the output folder | Yes | A word of the export that runs, by which it knows its folder again after the disk was away. It is removed at the end. One that a cut-off export left is replaced by the next one. |
| `lifeboat-onshape.log` | Yes | See the [Onshape export README](../crates/onshape-export/README.md). |
| `<state>.pending` | Better not | It exists only after an export was cut off. Without it, a saved file that is not yet noted is saved again under a numbered name. |
| `<state>.rename` | No | It is the record of a half-done move. Let a run finish it. Delete it only if every run keeps failing on it, and expect some files to be exported again. |
| `parts.csv` and `.bom.csv` | Yes | The next run writes them again from `<state>.parts`, without a request. |
| `.assembly.json` | Yes | It is asked for again by the next run, without another STEP export. |
| `.onshape-bundle`, `.step`, `.pdf`, `.fs`, `.variables.json`, and uploaded files | No, unless you want them exported again | The record is dropped on the next run with a notice, and the item is downloaded again. |
| The output folder itself | No | See below. |

Do not edit the state file by hand. A changed `path` or `file_size` makes the record fail the checks above and be dropped.

## Moving an output folder, and `--out` on another disk

<!-- Code: `load`, `recover`, `lock`, `finish_rename` (resume.rs); `export_with_free_space`, `PendingFile::publish`, `cleanup_temps` (lib.rs); `prepare_output` (bin/onshape-export.rs); disk check in disk.rs -->

To move a folder with its history:

1. Stop any running export.
2. Move the whole output folder, including the state file if it sits inside it.
3. Next run, give the new location to `--out` (and `--state`).

When the state file is in the output folder, the run rewrites the paths in the lists to the new location first,
so nothing is fetched again: see "A folder that was moved or copied" above.

A state file kept outside of the output folder is not rewritten. Its paths still point at the old location, so every
record fails the file check and is dropped (with the "saved file is missing" notice). The paths in `<state>.folders`
are relative, so the document folders are found. The bundles are then recovered from their manifests, so they are not
downloaded again. Assembly STEP files, drawing PDFs, studios, and uploaded files are not recovered: they are exported
again. Moving back to the old location before the next run keeps every record.

When `--out` is on another disk than the state file:

- It works. Records hold full paths, and the lock, journal, and temporary state file live next to the state file. Each file is written as a temporary file beside its final name and renamed there, so no write crosses a disk.
- A rename moves files within the output folder only, so it never copies across disks.
- The disk check (low-space warning, and a stop when no space is left) looks at the output folder's disk, not the state file's.
- If the output disk is not mounted, the run creates the empty folder at that path and finds no saved files. The old records are dropped when the state file is read, and the next write of the state file leaves them out. Mount the disk first. The app refuses a missing folder for this reason.
- If the disk goes away while an export with `--wait-for-allowance` (or the app's) runs, the export waits. It goes on when the folder has its `.lifeboat-running` file and a state file that this run read or wrote, takes the lock again, and then writes the lists that it could not write.
- The small looks at the output folder run on one thread of their own (`helper.rs`), with 20 seconds for an answer. A folder that does not answer counts as gone. While a look hangs, no other one begins, and an answer that comes too late is dropped.
- Keep the state file with the folder it describes. A state file for one folder used with another `--out` drops its records the same way.
