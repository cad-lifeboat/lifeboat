# CAD Lifeboat

Get your designs out of your cloud CAD, onto your own disk.

CAD Lifeboat is a small desktop app for macOS, Windows, and Linux. It has two buttons:

- **Fusion**: puts the [Fusion Bulk Export](https://github.com/cad-lifeboat/fusion-bulk-export)
  add-in into Fusion (or updates it), checked against its published checksum. Then it shows the
  one step you do in Fusion yourself, and tells you when the add-in is on. You can start an export
  from the page and stop it after the current design. The export itself runs inside Fusion. While it
  runs, the page shows in one view what Fusion reports about it.
- **Onshape**: saves your Onshape Part Studios, assemblies, drawings, Feature Studios, Variable Studios, and uploaded files. It uses Chrome or Edge, with no API key.
  Sign in in the browser window CAD Lifeboat opens, including through your company’s single sign-on
  if needed.
  If you close its Onshape tab, it opens a new one and carries on; if you close the whole window, it opens the window again, or stops when **Carry on by itself** is off.
  Each Part Studio becomes one `.onshape-bundle` file, with a `.step` beside it unless it has no
  parts (only sketches, or nothing). Assemblies save as `.step`, with a `.assembly.json` file that lists their parts and mates. Part numbers, materials, and other part properties, and the parts list of each assembly, are saved as `.csv` files. You can turn off separate STEP
  files; this skips assemblies. You can also save each shape as Parasolid (`.x_t`). Drawings save as `.pdf`, unless you turn that off, and also as
  DWG or DXF if you choose so.

CAD Lifeboat only reads from your accounts. It never changes or deletes anything in them.

## Install

Download the installer for your computer from the [latest release](https://github.com/cad-lifeboat/lifeboat/releases/latest):

| Computer | File |
|---|---|
| Mac (Apple silicon or Intel) | `CAD.Lifeboat_<version>_universal.dmg` |
| Windows | `CAD.Lifeboat_<version>_x64-setup.exe` (or the `.msi`) |
| Linux | `CAD.Lifeboat_<version>_amd64.AppImage` (or the `.deb`) |

On a Mac you can also install it with [Homebrew](https://brew.sh):

```
brew tap cad-lifeboat/lifeboat https://github.com/cad-lifeboat/lifeboat
brew install --cask cad-lifeboat/lifeboat/cad-lifeboat
```

Your computer may ask before it opens CAD Lifeboat the first time:

- **Mac:** click **Done**, then open **System Settings → Privacy & Security** and click **Open Anyway**.
- **Windows:** click **More info**, then **Run anyway**.

The steps with pictures are in [docs/first-run.md](docs/first-run.md).

## Upgrading

Install the newer release over the existing app; no uninstall is needed.
See [upgrading in place](docs/upgrading.md) for each installer, what is kept,
and how to update the Fusion add-in separately.

## Using it

You have a backup and need the designs in it? See [Use your backup](docs/use-your-backup.md).

**Fusion.** Click **Fusion**, then **Install** (or **Update to <version>**). Then, in Fusion: press
**Shift+S**, find **FusionBulkExport**, check **Run on Startup**, and switch **Run** on.
After an update, quit Fusion and open it again if asked.
CAD Lifeboat confirms when the add-in is on. Choose a folder under **Export from here** and click
**Start export**. You cannot use Fusion while it exports, and Fusion must stay signed in. Click
**Stop after this design** to stop. Start again with the same folder to carry on. You can close
CAD Lifeboat: the export goes on in Fusion, and the Fusion page finds it again. Only an export
started here has the Stop button. You can still export from Fusion itself: open the **Utilities**
tab and click **Fusion Bulk Export**.

- CAD Lifeboat installs the newest release of the add-in that it knows how to work with. Without an
  internet connection it installs the copy built into it. The Fusion page explains that GitHub
  could not be reached.
- It never replaces the add-in while it is exporting, and never puts an older version over a
  newer one. The version that was there before is kept in CAD Lifeboat's own folder.

Behind a company proxy, CAD Lifeboat uses the usual `HTTPS_PROXY` and `NO_PROXY` settings for its downloads from GitHub.

**Onshape.** Install Chrome or Edge first (Chromium also works on Linux, including Snap and Flatpak). Click **Onshape**. **Save into** defaults to
`Documents/Lifeboat/Onshape` under your home folder; click **Choose where to save…** to choose another folder.
Paste one or more document links, or text that contains them, and click **Start export**. Each link saves its whole document with
all supported tabs, also those in folders of tabs. The address bar of Onshape names the open tab in the link (`/e/…`): check **Save only the tab that each link opens** to save just that one.
The other choices named below are under **More options**: more documents in the first card. The cards **Which files** and **Folders and pace** open beside it.
When it is closed, it names the choices that differ from the default. A choice that
does not apply is hidden and keeps its value. **Every configuration** follows the lists and checkboxes of a
configuration; number and text inputs stay at their defaults. If you add Parasolid, DWG, or DXF later, only the
missing files are made for what is already saved.
Or check **All documents I own** to export every document your account owns on `cad.onshape.com`, folders included. The
workspace Onshape opens by default is saved of each document. Check **Also save the other workspaces (branches)** to
save its other workspaces (branches) too. That costs one more request for each document, two for each other workspace, and
what all tabs of a workspace with changes of its own need. Without it they are neither saved nor counted.
Each document also gets a small file that says [what it is](docs/document-file.md), with its versions and tabs. The app
starts as soon as it has counted your documents. A large account can take several days of
Onshape's daily allowance. In that time Onshape ends your sign-in, usually about a day after you signed in. If you let
the browser window save your password at the first sign-in, CAD Lifeboat signs in again with it by itself: it clicks the
fields and takes the browser's own suggestion. The password stays in that browser, and CAD Lifeboat never reads it. It
tries once per sign-out, only on Onshape's own sign-in page, and stops at an error, a request code, or a captcha. Then, and for
accounts that sign in through Google, Apple, or a company page, the app waits, sends a notification, and goes on by itself
when you have signed in. To always sign in yourself, uncheck **Sign in again by itself** under **More options**.
The shapes are saved first, so they are safe long before the histories.
To save only some documents, or some of them first, click **Choose documents** beside **All documents I own**. After the
sign-in the app lists your documents and saves nothing yet. All are checked. Uncheck the ones to leave out, or search by
name and use **Uncheck all** or **Check shown**. **Most recently changed first** is there when the list says when
documents changed. Then click **Export N documents**. **Resume** keeps your choice, also after a restart, and documents
made later count as checked. The app reads the list once to show it and once more when the export starts.

Check **Also documents my company or school owns** under **More options** to save those too; ask your company first if you
are not sure you may keep copies. If your company or school signs in at its own address, type it in **Onshape address**
(like `name.onshape.com`).

Assemblies and Part Studios can use parts from other documents. After an export, CAD Lifeboat says how many of your designs
use documents that are not in the backup, and the overview page lists those documents. Check **Also save documents my designs
use** under **More options** to save the parts too.

- CAD Lifeboat opens Chrome or Edge in a window of its own, with its own profile. Sign in to Onshape
  there the first time. The profile is separate from your usual browser profile.
  It opens beside the CAD Lifeboat window when there is room. On a small screen it covers as little of
  that window as it can. It is always fully on the screen.
- Links from a company's Onshape (`https://<company>.onshape.com/documents/…`) work too: the window
  opens that company's sign-in, including a single sign-on page, and CAD Lifeboat waits until you
  are signed in.
- When there is no connection, or Onshape is not available, CAD Lifeboat says so and tries again every minute for an
  hour, then every 20 minutes, without an end. If only one item fails, the export goes on with the rest.
  The list of **All documents I own** is tried again the same way. A folder that still does not open is counted, and the
  rest is exported.
- Choose **Slower** for very large exports to space requests six seconds apart instead of two. You can change this while an export runs.
  A notice says so when more than 200 items on one Onshape host are left after CAD Lifeboat looked at every document.
- Onshape limits how often each kind of request may be sent, shared with your own work. Some of these limits
  reset within a minute. Before one runs out, CAD Lifeboat pauses for about a minute and carries on. When that
  does not help for about 7 minutes, it takes the allowance as used up: it waits, says when it carries on, and then carries on by itself.
  When Onshape gives a time itself, it waits until then and 10 minutes more. STEP files and histories have a limit
  for each day: while one of them waits, the other goes on. Leave the computer on and the app open. A limit never ends the export.
- Closing the app or restarting the computer is safe. An export that was running then goes on by itself when CAD
  Lifeboat opens again, and CAD Lifeboat opens when you log in while such an export is left. It keeps its links, folder,
  and options, and saved items are skipped. For an export that you stopped or that failed, a line says that it was not
  finished and when it last ran: click **Resume** to carry on, or **Dismiss** to forget it. Only the last export you
  started is remembered.
  The list of **All documents I own** is read again each time.
- With **Carry on by itself when Onshape allows it again** switched off, the export stops instead of waiting
  for the allowance, an item fails after a few tries without a connection, and five identical refusals in a row
  stop the export.
- After five identical refusals in a row, CAD Lifeboat waits an hour before it tries the next one again.
- The export ends early only when you press Stop, when the browser window cannot be opened for an hour, or when your
  folders are too many or too deep to list.
- For a shorter wait, CAD Lifeboat pauses and says until when, then carries on by itself. **Stop**
  stops the export. **Resume** starts the same export again and skips unchanged items already saved.
- When the disk is full, or the output folder disappears (a disconnected drive, for example), does not answer for 20
  seconds, or cannot be written, the export waits and sends a notification. Finished files are kept. Connect the disk
  again, or free some space: about 512 MB, and more for very large files. The export looks again at least once a minute,
  saves what was interrupted once more, and goes on by itself. It goes on only in the same folder with its saved
  progress, and never makes that folder again. An empty folder in its place stays empty. A backup that is due waits for
  its folder in the same way.
- With **Carry on by itself when Onshape allows it again** switched off, the
  export stops when the disk is full or the folder is missing. A new export does not begin when its folder is missing or takes no file at all.
- `lifeboat-onshape.log` in the output folder has one line for every Part Studio, assembly, drawing, studio, and uploaded file, with a
  short code instead of its name, and with its result. It has no names and no reasons, so you can share it.
- Items that failed stay listed in the window with their document, tab, and reason. The same list, with links, is in
  `lifeboat-onshape-failed.txt` in the output folder. It contains the names of your documents and tabs. The next export into
  that folder replaces it once it starts to save: until you confirm the number of documents, the last list stays.
- **Sort the files into folders** gives each document a folder of its own. With **All documents I own**, these are inside
  folders named like yours in Onshape. It is on for a new folder. A folder with saved files stays as it is unless you turn it
  on, and then only new files go into folders. Saved files never move.
- When a folder of **All documents I own** could not be opened, the export ends as not finished and says how many folders.
  What was saved is kept and counted, and **Resume** tries the folders again.
- When you edit a document while one of its tabs is being saved, that tab is saved once more. If it changed again, it is
  listed as failed.
- When a document changed, the next export saves its Part Studios, assemblies, drawings, and Variable Studios again, also when
  only one tab was edited: they can change through other tabs. An uploaded file or a Feature Studio is saved again only when it
  was itself edited or renamed. The earlier files are kept, and the new ones get a number.
- The first export after an update from an older version may save the uploaded files and Feature Studios of a changed document
  once more, because the older version did not note which of them changed.
- Each document's Part Studios, assemblies, and uploaded files are saved before the next document is looked at.
  Until all documents were looked at, the number of items is not known, and CAD Lifeboat shows only how many are done.
- Drawings are exported last. Each one costs several requests of the daily allowance.
- Uploaded files (PDFs, images, spreadsheets, and CAD files) are saved unchanged under their own names.
- A Feature Studio is saved as `<document> - <tab>.fs`, with its code exactly as Onshape has it. A Variable Studio is
  saved as `<document> - <tab>.variables.json`, with its variables. Both come after all shapes, drawings, and files, and
  before the histories. An empty Feature Studio gives an empty file. If 5 of one kind in a row cannot be saved, the
  others of that kind are listed as failed without being asked for, and the export goes on.
- Tabs of other types (a bill of materials tab, for example) are not saved: the end message and the log count them per type.
  Assemblies and drawings you turned off are counted there too.
- An assembly's STEP or a drawing's PDF is waited for up to ten minutes. If one fails, check that you can open every document it uses.
- The chosen folder also holds `.onshape-export-state.json` for resuming exports. Keep it to
  avoid exporting saved items again. **Open the folder** shows the files after a run ends.

**Check a saved backup.** Click **Check a saved backup** on the first page, then **Choose the backup to check…**. CAD Lifeboat
reads the folder on your computer only: no sign-in, no browser, and nothing is changed, so a read-only drive works too.

- With the folder's `.onshape-export-state.json`, it checks every file on that list. The file must be there and have its
  saved size, except that no size is compared for a STEP file beside an `.onshape-bundle`, a `.csv` file, or a
  `document.json` file. An `.onshape-bundle` must open, and its contents must match their checksums. A STEP file must
  begin and end properly. A PDF must have its header and ending. An `.x_t` file must have its header. Your own uploaded
  files are checked for presence and size only.
  Files in folders are looked up in their folders, and the `document.json` files must be there too.
- Without that list, it looks at how every `.onshape-bundle`, `.step`, `.pdf`, and `.x_t` file in the folder is built. It cannot
  tell whether a file is missing.
- The result names what is missing or damaged. When you last exported into that folder from this computer, **Export again
  into this folder** repeats that export, which saves the missing files. Nothing is deleted. A bundle whose contents no
  longer match their checksums is kept by an export: move it out of the folder first.
- A folder that an export is using is not checked.

**Read a saved history.** Beside each `.onshape-bundle` there is a page with the same name that ends in `.history.html`. Open
it in a web browser: it lists every feature with its values and units as you typed them, the sketches, the variables, and the
configuration options. You can print it. The overview, `index.html`, links to it with **Read the history**.

- It is no CAD file, so it cannot be opened as a model. The STEP file beside it has the shape.
- It works without a network and without Onshape.
- It has names and values from your design, so keep it on your computer.
- You can delete it. The next export makes it again, and also when it completes a history that an earlier version saved too
  short. A page that you changed is never replaced.
- For a backup from an earlier version, the next export into its folder makes the pages. Without an export: choose the
  folder under **Check a saved backup**, then click **Make pages to read the histories**. It needs no sign-in. The command
  `onshape-export --history-pages DIR` does the same.

### Keep a backup up to date

After an export of **All documents I own**, CAD Lifeboat offers **Keep this backup up to date**: every day, every week,
or every month, into the same folder with the same options. That includes the documents you chose, the choice of folders,
company documents, and the Onshape address. When a backup is due and the app is running, it starts by itself. It fetches
only what is new or changed.

- The app must be running. While the backup is switched on, CAD Lifeboat opens when you log in.
- A date that passed while the computer was off is made up once, at the next start.
- A backup that starts by itself uses the same browser window as any export. The window can stay in the background, and
  keeping it open keeps your Onshape sign-in. If the sign-in has ended and CAD Lifeboat cannot sign in again with the password saved in that window, the backup ends, and you get a notification
  **Please sign in to Onshape**. Click **Back up now** to sign in. Otherwise CAD Lifeboat looks again at the next date.
- A backup never starts while another export runs, while a job from another program waits, or while an earlier export
  is unfinished.
- The page shows the next date and how the last backup ended. **Back up now** starts one at once.
  **Switch off** ends it. Saved files stay.

**The same for Fusion.** After a Fusion export that you started here, the Fusion page offers **Keep this backup up to
date** too: every day, every week, or every month, into the same folder. It has its own dates, its own result, and its
own **Back up now**. The Onshape and the Fusion backup don't wait for each other.

- You cannot use Fusion while it exports. So when a backup is due, you get a notification. A message in the window comes
  first, with **Start now**, **In an hour**, and **Skip this time**.
- Without an answer, the backup waits for **Start now**. If **Start by itself** is checked, it starts
  10 minutes after the message. When the app or the computer was off or asleep in between, the 10 minutes
  begin again. While CAD Lifeboat cannot save its settings, nothing starts by itself.
- CAD Lifeboat never opens Fusion. While Fusion is closed, or the add-in is off, the backup stays due, and you get one
  notification a day. When Fusion is open again, the message comes. If the folder's drive is not connected, or the
  folder is empty or does not answer, the backup waits and you are told in the same way. If that happens before CAD
  Lifeboat could read how a backup ended, the window shows the result once the folder is back.
- A backup never starts while Fusion exports something else.
- The window shows how the last backup ended. When Fusion was closed, crashed, or stopped because of its memory, the
  backup does not count as finished. The files saved so far stay, and the next backup carries on. The window also says
  when some items could not be saved, or when Fusion could not read every folder or tool library.
- There is one Fusion backup. If you keep an export into another folder up to date, it replaces the first one.
- An export that you start here into the same folder counts as the backup. One started with the button in Fusion does
  not, because the add-in does not report how it ended.

### During a Fusion export

For an export started with the button in Fusion, the page shows the items done, the step, and the
time left if the add-in reports them. Older versions of the add-in report only that an export runs.
Such an export can be stopped only in Fusion. How it ended is shown in Fusion, not here.

Fusion may show **Not Responding** for a few seconds while exporting one design. This is normal.
The summary after the export shows the time per design and how long Fusion paused.

If a pause lasts over a minute or the export seems stuck, wait a little longer first.
Then check **FusionBulkExport** in Fusion's **Shift+S** add-in window to see whether it is running.
If the export still does not move on, restart Fusion. Run the export again. It carries on
from where it stopped.

## Privacy

- Saved designs stay on your computer. CAD Lifeboat has no account, no server, and no analytics.
- It connects to GitHub (to look for a newer CAD Lifeboat when it opens, and to download the Fusion add-in with its checksum) and, for Onshape,
  to Onshape through the browser window it opens. Company sign-in can visit other sites,
  and the browser may make its own background connections.
- Your Onshape sign-in lives in CAD Lifeboat's own browser profile on your computer. Stop any export and close the browser window it opened, then click
  **Forget my Onshape sign-in**. This deletes the whole app browser profile, including its cookies, a password you saved there,
  and company sign-in data. It keeps your exports, resume file, and usual browser profile.
- To resume an unfinished export, CAD Lifeboat keeps its document links, folder, and options on this computer. It removes them
  when the export is done or you dismiss it. No password, cookie, or token is among them.
- For **Export again into this folder** after a check, CAD Lifeboat also keeps the last export of up to 20 folders
  (the same links, folder, and options) on this computer.
- For a backup that is kept up to date, from Onshape or Fusion, CAD Lifeboat keeps its folder, options, and dates on this
  computer until you switch it off.
- The exported files go only to the folder you choose.

## For other programs

Other programs on the same computer can ask CAD Lifeboat for an Onshape export with a job file, and
follow its progress: see [docs/job-protocol.md](docs/job-protocol.md).

For scripts, the `onshape-export` command does the same from a terminal: `onshape-export --out DIR LINK...`
or `--links-file FILE` (one link per line). `onshape-export --all --out DIR` exports the default workspace of every document you own; add `--all-workspaces` for the others. Add `--versions 3` or `--versions all` to save the versions you named too. `onshape-export --history-pages DIR` makes the pages to read the histories of a backup you already have. `onshape-export --help` lists its options and exit codes.
[docs/cli.md](docs/cli.md) describes the options and the JSON output.

## Building

- Rust (CI uses 1.100.1) and Node.js 22 (for the Tauri command-line tool only; the window itself has no
  build step).
- Linux also needs `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, and `patchelf`.
- CI checks Rust formatting with rustfmt.
- `cargo test -p lifeboat-core -p onshape-export` runs the tests.
- `cd app && npx @tauri-apps/cli@2.12.5 build` builds the installers into `target/release/bundle/`.

## Not affiliated

CAD Lifeboat is an independent project. It is not made, endorsed, or supported by Autodesk or PTC.
Autodesk and Fusion are trademarks of Autodesk, Inc.; Onshape is a trademark of PTC Inc. They are
named here only to say what CAD Lifeboat works with.

## Releasing

Put the same version in `Cargo.toml`, `app/tauri.conf.json` and `crates/onshape-export/Cargo.toml`,
commit the notes as `docs/release-notes/v<x.y.z>.md`, and push the tag `v<x.y.z>`. GitHub builds the five
installers and `SHA256SUMS` into a draft release; check it, then publish it and mark it latest.

To update the built-in Fusion add-in before releasing, run
`python3 scripts/bump_fusion_addin.py VERSION` (for example, `0.6.2`). It downloads the
release metadata and zip, verifies SHA256, replaces the embedded archive, and updates
`fusion.rs`. Add `--dry-run` to verify the download and print the plan without changing
files. See [Updating the built-in Fusion add-in](docs/releases.md#updating-the-built-in-fusion-add-in).

`python3 scripts/release.py new-notes <x.y.z> [--fbe <a.b.c>]` creates release notes
with summary and Fusion placeholders plus the latest download and first-run instructions.
It collects [pending change fragments](docs/releases.md#change-notes-before-release)
under Changes and deletes the collected files.
Use `--fbe` to name the built-in Fusion Bulk Export version and link its release.
Existing notes are never overwritten. Fill in the placeholders before tagging.

`python3 scripts/release.py check --tag v<x.y.z>` checks the versions and notes before you tag.
It rejects TODO placeholders, a first line over 200 characters, notes that name Fusion Bulk
Export without naming the built-in version (`BUILTIN_VERSION` in `fusion.rs`), and download
table versions that differ from the release version.
After the draft exists, `python3 scripts/release.py review --tag v<x.y.z>` checks its
assets and downloads in one command; see [release review](docs/releases.md#release-review-in-one-command).
`prepare --tag v<x.y.z> --source <dir> --output <dir>` names the five installers and writes `SHA256SUMS`.
After publishing, `python3 scripts/release.py verify --tag v<x.y.z> [--download]` checks the public
release without a token. It prints one OK or FAIL line per check and exits non-zero on any FAIL. It checks
that the tag is the latest release (not a draft or prerelease), that the assets are exactly the five dotted
installer names plus `SHA256SUMS`, that `SHA256SUMS` lists those five, and that the release body's first line
matches the first line of the notes file. With `--download` it also checks each installer's hash.

If the GitHub-hosted macOS job has not acquired a runner within **2 hours**, follow
[Releasing without Mac](docs/releases.md). This requires an explicit
`allow_missing_mac=true` dispatch on the release tag; ordinary tag releases still require all five installers.

## License

MIT. See [LICENSE](LICENSE).

English lists use a serial comma. Run `python3 scripts/check_serial_commas.py`
before submitting text changes. The CI check flags short comma-separated items
followed by an unpunctuated conjunction. Rewrite ambiguous clauses as short
sentences. Use `onshape_export::join_list` for generated English lists.
Released notes stay unchanged. The check's allowlist is empty; any future entry
must quote third-party text exactly and give a one-line reason.

CI checks Rust formatting with rustfmt. To check
locally without cargo, run `python3 scripts/check_rust_format.py` (all tracked
`.rs` files, or pass paths). It needs only `rustfmt`, prints one line per
unformatted file, and exits 1 if any are found.
