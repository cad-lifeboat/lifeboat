# The onshape-export command

`onshape-export --out DIR LINK...` or `onshape-export --out DIR --links-file FILE` (one link per line; blank lines are ignored)
exports Onshape documents from a terminal. Each link stands alone, without other text around it. The
command has its own browser profile, so sign in once here too, even if you already did in the app.
`onshape-export --all --out DIR` exports every document you own instead: see [All documents you own](#all-documents-you-own).

| Option | What it does |
|---|---|
| `--out DIR` | The folder to save into. |
| `--links-file FILE` | Reads the links from a file, one per line. |
| `--all` | Exports every document the signed-in account owns, instead of links. |
| `--all-workspaces` | With `--all`: also saves the other workspaces (branches) of each document. See [Other workspaces](#other-workspaces). Off by default. |
| `--only-documents FILE` | With `--all`: exports only the documents the file names. Each line holds a document id or link. See [Only some documents](#only-some-documents). |
| `--folders` | Sorts the files into folders. See [Folders](#folders). |
| `--flat` | Puts new files straight into `DIR`. |
| `--company-documents` | With `--all`: also saves the documents in your list that a company or school owns and you can open. Ask your company first if you are not sure you may keep copies. Off by default. |
| `--host NAME.onshape.com` | With `--all`: reads the list at your company's or school's own Onshape address instead of `cad.onshape.com`. No other site is accepted. |
| `--versions N\|all` | Also saves the named versions of each document: the newest `N` of them, or all. See [Named versions](#named-versions). Off by default. |
| `--linked-documents` | Also saves the tabs of other documents that your assemblies and Part Studios use. See [Parts from other documents](#parts-from-other-documents). Off by default. |
| `--state FILE` | Remembers what is saved, so the next run skips it. Without it, bundles already in the folder are still recognized. Assemblies, drawings, studios, and uploaded files are exported again. An assembly with nothing in it gets no file; the command notes it in a second file beside this one, with `.empty` added to its name. See `empty_tabs` below. A third file, with `.definitions` added to its name, notes which assemblies have their list of parts and mates. |
| `--profile DIR` | Uses a separate browser profile. |
| `--keep-browser` | Leaves the browser window open at the end, and uses the one that is already open for this profile. Closing the window can end the sign-in, so without this option the next export may ask you to sign in again. Use it for one export at a time. |
| `--sign-in-again` | When Onshape asks to sign in, tries once with the password that this browser window has saved for Onshape's own sign-in page. The password is never read. Without a saved one, or when Onshape asks for something more, it waits for you as usual. |
| `--wait-for-allowance` | Waits when Onshape's request limit is reached, then carries on by itself. Uses the time Onshape gives plus 10 minutes, or 24 hours after the first request when it gives none. From the second day on, it stops asking at nine tenths of what Onshape gave out in a day. Also keeps trying without an end when there is no connection or Onshape is not available, and opens the browser window again when it is closed. Waits for an output disk that is full or not connected too. With `--all`, the shapes (STEP) of all Part Studios, the files, and the drawings are saved first, and the histories after them, or while the shapes wait: Onshape allows only so many STEP files and histories a day, so a large account takes days. Among the histories, the documents that changed since a history of theirs was saved come first, then those that need the fewest requests to be complete; when the app's **Most recently changed first** is chosen, the order stays as it is. See [What ends an export that waits](#what-ends-an-export-that-waits). Off by default; Ctrl-C still stops it. |
| `--no-step` | Leaves out the separate STEP copies and assemblies. Without it, each assembly gets its STEP file and, beside it, `<name>.assembly.json` with its parts, positions, and mates, at one more request each. |
| `--no-drawings` | Leaves out drawings. Without it, each drawing is saved as a PDF, which costs several requests per drawing. |
| `--configurations` | Also saves one STEP file for each configuration of a Part Studio or assembly, named `<document> - <tab> (<option names>).step`. The choices come from the lists and checkboxes of the configuration. A number or text input has no list, so its default value is used, and the export says so. At most 50 configurations per tab count, the default one included; the rest are counted and named in a message. Each file is one more translation. They come after all current shapes, drawings, and files. The histories go first, and these use the time while the histories wait. Without `--wait-for-allowance`, these go first. They are listed in `<state>.configurations`. A file is kept only when its points, radii, colors, or numbers of faces differ from the default STEP file and from the other configurations saved for that tab; otherwise the export says that Onshape gave the same shape. A configuration Onshape cannot build is named in a message and is not a failed item. Configurations are saved as STEP only, also with `--shape-formats step,parasolid`. When every configuration of a tab comes back with the default shape, Onshape may not have taken the choice: the export says so once, counts the tab in `same_shape_tabs`, and asks again only with a version of the program that asks in another way. After 3 such tabs in a row it asks for no more configurations in that run. Not with `--no-step`. |
| `--shape-formats LIST` | Also saves each Part Studio and assembly as Parasolid (`.x_t`): `step,parasolid`. The list always includes `step`, so it cannot be used with `--no-step`. Each file is one more translation. They are asked for after all STEP files, drawings, and uploaded files. The histories go first, and these use the time while the histories wait. Without `--wait-for-allowance`, these go first. A shape already saved as STEP gets only the Parasolid file. A file Onshape refuses is listed as a failed item, and the STEP file stays; after 5 refusals in a row for the same reason the format is left for the next run. A file is saved only if it begins like Parasolid text or a ZIP; a ZIP is kept whole, as `<name> Parasolid.zip`. Named versions are saved as STEP only. |
| `--drawing-formats LIST` | Also saves each drawing as DWG, DXF, or both: `pdf,dwg`, `pdf,dxf`, or `pdf,dwg,dxf`. The list always includes `pdf`. Each extra format is one more translation per drawing. They are asked for after all PDFs, models, and files. The histories go first, and these use the time while the histories wait. Without `--wait-for-allowance`, these go first. A drawing already saved as PDF gets only the missing formats. A format Onshape refuses is listed as a failed item, and the PDF stays; after 5 refusals in a row for the same reason that format is left for the next run. A failed translation counts toward the 5 like a refused request. A file is saved only if it begins like a DWG, a DXF, or a ZIP, and its extension follows that. A ZIP from Onshape is kept whole, as `<name> DWG.zip` or `<name> DXF.zip`. |
| `--json` | Prints one JSON object per line instead of plain progress. |
| `--verify DIR` | Checks a finished folder instead of exporting: see below. Use it only with `--state` and `--json`. |
| `--history-pages DIR` | Makes the pages to read the histories already saved in a folder, instead of exporting: see [Pages to read a history](#pages-to-read-a-history). Use it only with `--state` and `--json`. |
| `--version`, `-V` | Prints the version. |
| `--help`, `-h` | Prints the options, and what each exit code means. |
| `--` | Ends options; all following arguments are links. |

Pass each export option at most once. Path options require a value. Help and version
succeed anywhere before `--`, even when other options are invalid. If both are
present, the first one wins. Links files must be readable text files containing
at least one link. `--out` must name a folder, not a file.

The state file is for `onshape-export` itself; its contents may change between versions. See [the state file guide](onshape-state.md) for where it lives, what is safe to delete, and moving an output folder.

### Part properties and parts lists

Each document gets `<document> - parts.csv`, one row for each part: tab, part name, part
number, description, revision, material, other properties by their names, and the saved
file. Each assembly gets `<assembly>.bom.csv`, its parts list (bill of materials) as
Onshape gives it. A spreadsheet program opens them. A text that begins with `=`, `+`, `-`,
or `@` gets a leading apostrophe, so that no spreadsheet runs it as a formula.

Each Part Studio with parts needs one more request for its part properties, unless
Onshape's list of parts shows that there are none of your own. Each assembly needs one for
its parts list. Onshape is not asked to make a parts list: where it has none, none is
saved. These come after your shapes, drawings, and files, and before the histories. When
properties could not be read, `parts.csv` has a `Note` column that says so. A refusal is no failure of the
export, and after 5 in a row no more are asked for in that run. A file you changed is kept.

## All documents you own

`onshape-export --all --out DIR` reads your account's document list, prints the number of documents, and
exports them. It cannot be combined with links or `--links-file`.

- It covers your own documents on `cad.onshape.com`. Documents in the trash are left out. So are
  documents owned by another account or by a company: paste their links to export them. All are counted.
- `--company-documents` also saves the documents in that same list that are marked as owned by a company (a
  school's account counts as one). The number is given apart from your own. Documents that other people share
  from their own accounts stay left out. Ask your company first if you are not sure you may keep copies.
- `--host NAME.onshape.com` reads the list at that address, and saves from there. You sign in there. A document
  already saved into the same folder from another address is saved once more, beside the first file.
- The workspace Onshape opens by default is saved of each document. Its other workspaces (branches) are neither saved
  nor counted without `--all-workspaces`. Tabs of types this command does not save are counted in `not_saved`.
- In a new output folder, the files are sorted into your Onshape folders, with one folder for each document: see
  [Folders](#folders).
- Documents inside folders are included, and so are folders inside folders. Each document is exported once. Reading a
  folder costs one request, and one more for each further page (Onshape sends at most 20 entries a page).
  An account without folders costs no extra requests.
- If Onshape does not let your account open a folder (it answers 400, 403, or 404, or fails each time while it
  answers another request), the export goes on without that
  folder. If Onshape sends your whole list instead, the export goes on without that folder and the ones not read yet. The command and `lifeboat-onshape.log` say how many folders could not
  be opened, because documents in them may be missing. The exit code is then 1.
- With `--wait-for-allowance`, a page of the list that Onshape does not send, or that cannot be read, is asked for again
  without an end: every minute for the first hour, then every 20 minutes, and every hour after a refusal.
- If the export had to wait while it read the list, it reads the list once more, because a document deleted in the meantime
  moves the others and one could be missed. A document made or moved during the run is saved by the next one.
- The list ends with a message, and nothing is exported, when there are more than 2000 folders or more than 32 levels of
  them. Export with links then.
- Without `--wait-for-allowance`, if the list, or a folder that did open, cannot be read to its end, the command says so and exports nothing (`halted` is
  `list_incomplete`).
- One document that fails does not stop the rest. The usual stops still apply.
- Without `--state`, progress is kept in `DIR/.onshape-export-state.json`. Run the same command again to skip
  what is saved and pick up new documents.
- Each run reads the list and the folders first. Then it asks about one document, two requests, saves its Part Studios,
  assemblies, and uploaded files, and goes on with the next document. Drawings come after all documents, then Feature
  Studios (`<document> - <tab>.fs`, the code as Onshape has it) and Variable Studios (`<document> - <tab>.variables.json`),
  then the histories of an export that saves shapes first. What is saved stays saved when a
  run ends early. A large account can take several days of Onshape's daily allowance: use `--wait-for-allowance` for one.
  Without it, a run that uses up the allowance while it reads the list starts the list over next time.
- What can cost more than is known comes after all current shapes, drawings, and files, in this order: Feature
  Studios and Variable Studios, other drawing formats, Parasolid files, `.assembly.json` lists, part properties with
  parts lists, configurations, and named versions. With `--linked-documents`, the parts from other documents follow. Histories come last. When Onshape refuses one of these, the others are
  still asked for. Without `--wait-for-allowance`, a request limit on one of them ends only that one, with a message,
  and the export goes on. A later run gets the rest.
- When a document changed, the next run saves its Part Studios, assemblies, drawings, and Variable Studios again, also when only
  one tab was edited: they can change through other tabs. An uploaded file or a Feature Studio whose own revision and name are
  what they were counts as `skipped`, as long as its file is there with its size. The earlier files are kept, and the new ones
  get a number. A state file of an older version does not hold the revisions of tabs, so those files may be saved once more.

### Only some documents

`onshape-export --all --only-documents FILE --out DIR` exports only the documents named in `FILE`. Each line holds one
document id (24 characters) or one document link; blank lines are ignored. Of a link only the document counts and not its
workspace or tab: the default workspace is saved, and the others only with `--all-workspaces`. The list of your documents
is read as usual, so a document that is not in it (a shared or company document, or one in the trash) counts as failed
and is named in `lifeboat-onshape-failed.txt`. Export such a document with its link. `listed` and the printed count
still name all your documents.

### Named versions

`--versions 3` or `--versions all` also saves the versions you named. The automatic `Start` version is left out.

- Saved of each version: the STEP files of its Part Studios and assemblies, its drawings as PDF, its Feature Studios and Variable Studios, and its uploaded files.
  No feature histories and no `.onshape-bundle` files: histories use up Onshape's slow limits.
- They come after everything current of all documents. The histories go first, and these use the time while the histories wait. Without `--wait-for-allowance`, these go first. Newest version first.
- The file names say which version they are from: `<document> - <version name> - <tab>`. In sorted folders, they are in
  the folder of their document, as `<version name> - <tab>`.
- A tab that a version holds at a revision that is saved already is not downloaded again. So not every tab of a version
  has a file named after it. The document's `document.json` and the overview page (`index.html`) say which files belong
  to each version. `<state>.versions`, beside the state file, keeps that list.
- It costs one request for each document in each run, one for each version that is new, and what its tabs need. A version
  never changes, so a saved one is not asked about again.
- `--no-step` and `--no-drawings` apply to versions too. A link to a version saves that version only.
- Configurations, part properties, parts lists, `.assembly.json` files, and other drawing formats are saved for the
  current state only, not for versions.
- After five refusals in a row for the same reason, one kind of file of versions (such as their drawings) is left out
  of that run, and the other kinds go on. Refused lists of versions leave the other versions out.

### Parts from other documents

An assembly or a Part Studio can use parts from another Onshape document. At the end, the command reads the saved files
and says how many designs use documents that the backup lacks, for example
"3 designs use parts from 2 documents that aren't in this backup". The overview page has a list, **Parts from other
documents**, with links to Onshape and to your designs. This asks Onshape for nothing, and it is a note, not a failure:
the exit code stays the same.

- The STEP file of an assembly already has the shape of these parts. Only their own history is missing.
- The backup can also have a document only in part, or at another revision than the one that is used. That is counted apart.
  A Part Studio of which only a named version is saved is one of these: its shape is there, and its history is not.
- An assembly without its `.assembly.json` file, or a Part Studio whose history isn't saved yet, doesn't say what it uses.
  The overview page says how many of these there are. They aren't in the counts. The same goes for one whose file can't be read.

`--linked-documents` also saves them:

- It saves exactly the tabs that are used, in the state that is used, and nothing else of those documents.
- They come after your own documents, and their histories last. The parts in a history are known only once that history is
  saved, so some follow later.
- Documents that those documents use are saved too, up to 5 steps away. One export saves at most 200 such documents. The
  command says when it reaches a limit. Each document is saved once, also when they use each other.
- A document that your account can't open or save is named on the overview page. It is not a failure, and it doesn't count
  toward the five refusals in a row that end other kinds. The same goes for its Parasolid files and other
  configurations: a message says that one is missing, and the STEP file is saved.
- It costs up to three requests for each document, and what its tabs need. `<state>.linked`, beside the state file, keeps
  the lists of tabs, so that a later run asks only about documents it couldn't open.
- It works with links and with `--all`. With `--no-step`, there are no assemblies, so only Part Studios are looked at.
- Tabs that an earlier run saved stay in the folder when you leave out the option.

### Other workspaces

`onshape-export --all --all-workspaces --out DIR` also saves the other workspaces (branches) of each document.

- The default workspace of every document comes first. Then the command asks about the other workspaces of one document
  after the other, and saves their Part Studios, assemblies, and uploaded files. The drawings of the default workspaces
  follow, and the drawings of the other workspaces come last.
- It costs one more request for each document, two for each other workspace, and what its tabs need. A workspace at a revision
  that is already saved is not downloaded again and costs only those two. A workspace with changes of its own is at another
  revision, so its tabs are saved, also when only one was edited. Its uploaded files and Feature Studios are saved only when they
  differ from those of the default workspace. Otherwise the file of the default workspace stands for both.
- The file names say which workspace they are from (in a document's own folder without `<document> - `): `<document> - workspace <workspace> - <tab>`, and
  `<file> - workspace <workspace>.<type>` for an uploaded file. In a name that is too long, the longest parts are
  shortened. Files with the same name get a number. The files of default workspaces keep the names they have without the option.
- A file that several workspaces share is saved once, under the name of the first one that was saved. It keeps that name when
  only another workspace is still at that revision.
- When the other workspaces of a document cannot be listed, that counts as one failure, and `lifeboat-onshape-failed.txt` names
  the document. Its default workspace is still saved. After five such failures in a row for the same reason, the command does
  not ask about the rest. Each of those counts as a failure too.
- The option can be switched on or off between runs into the same folder.

## Folders

With folders, a file is saved as `DIR/<Onshape folder>/<subfolder>/<document>/<tab>.<type>`. With links, and for
documents outside any Onshape folder, it is `DIR/<document>/<tab>.<type>`. The workspaces of a document share its
folder.

- A new output folder gets folders. An output folder with a progress file, a log, or bundles from an earlier export
  stays flat: every file straight in `DIR`, named `<document> - <tab>.<type>`. `--folders` and `--flat` change that,
  and the choice is kept for the next runs.
- Saved files never move. After a switch, only new files go to the new place.
- A renamed or moved document keeps its folder. A renamed tab renames its saved files inside it.
- Two documents or folders with the same name get a number: `Bracket`, `Bracket (2)`. So does a name that something
  else in `DIR` already has.
- Characters that a disk does not take become `_`. Long names are cut, and folders nested very deeply share the last
  level that fits, so that paths stay short enough for most programs.
- The names of your Onshape folders come from the list of documents. They cost no extra request.

## What ends an export that waits

With `--wait-for-allowance` (the app has it on unless you switch it off), a limit, a lost connection, a fault in the
document list, and refusals do not end the export:

- A limit of more than five minutes on studios, other drawing formats, Parasolid files, `.assembly.json` lists, part
  properties, configurations, or named versions (each kind of tab by itself): the rest of that one is put aside, everything else goes on, and the
  export comes back to it when its wait is over. The histories are put aside the same way while one of these waits for
  less time. When nothing else is left, the export waits. When Onshape also refuses to say who is signed in, everything
  waits.
- A limit that Onshape reports only in the answer about a file it was to make: this counts as a refusal too. When it is
  the account's, nothing of that kind is asked for until 24 hours and 10 minutes later, also after a restart. STEP files
  of Part Studios and assemblies share one day. When the answer names a shorter time, such as an hour, the export looks
  again every 20 minutes, and after 6 hours every hour. A limit on one item, such as its size, fails only that item.
  When the answer does not say which it is, the first item fails, and a second one in a row counts as the account's
  limit. A history that needs a STEP file on such a day waits alone, and the other histories go on.
- No connection, or Onshape not available: tried again every minute for an hour, then every 20 minutes.
- The disk is full, the output folder is gone, or nothing can be written into it: the export says so and waits. It asks
  nothing of Onshape meanwhile, and looks after 10 seconds, then less often, and at last once a minute. Free about 512 MB
  (more when a very large file did not fit), or connect the disk again. The interrupted item is then saved once more, and
  the export goes on. The folder must be the same one, with the progress of this run in it: an empty folder at that place,
  such as a mount point without its disk, stays empty, and the folder is never made again. When the disk fails again
  before one more file is saved, the next wait is longer: at least 1, 10, and then 30 minutes.
- A network folder that does not answer a look within 20 seconds counts as gone, and the export waits for it in the same
  way. Stopping works meanwhile. When the folder stops answering in the middle of a file, the export notices it only when
  the system gives that call back, and a stop waits for that too.
- Five identical refusals in a row (not a limit, not a sign-in): those items stay failed. Before the next one that is
  refused the same way is left, the export waits an hour and tries it again, for up to 24 hours in a row. After that,
  each further one gets one more try after an hour.

Without `--wait-for-allowance`, a wait that an earlier run saved still counts: the command ends with the message about the
limit and sends nothing of that kind.

These still end it:

- You stop it (Ctrl-C, or Stop in the app).
- The folder takes no file at all when a new export starts, before anything is saved.
- The browser window cannot be opened, or opened again, for an hour. Check that Chrome, Edge, or Chromium starts.
- No Chrome, Edge, or Chromium is found.
- `--all` finds more than 2000 folders or more than 32 levels of them. Export with links then.
- The export cannot start: another export uses the folder, or the folder or the saved progress cannot be read.

## The overview page

An export that saved at least one file writes `index.html` into the output folder. Open it in a web browser. It lists every
document with its tabs: the kind, the state (complete, shape only, failed with the reason, or not saved yet), the size, the
date saved, and links to the files. It has totals, search, and sorting. It needs no network.
When your designs use documents that the backup lacks, it lists them under **Parts from other documents**. Only the links
to those documents lead to Onshape.

It is written at the end of an export, and at most every 10 minutes during one. A page that cannot be written does not fail
the export. An `index.html` that the export did not write is never replaced: the page is then `lifeboat-overview.html`.

**The page contains the names of your documents and tabs**: keep it on the computer.

## Pages to read a history

Beside each saved history, `NAME.onshape-bundle`, an export writes `NAME.history.html`. Open it in a web browser. It
lists every feature with its type, whether it is suppressed, and its values with their units as they were typed. Sketches
also list what is in them by kind. Then come the variables and the configuration options. The page needs no network, and it
can be printed.

**It is no CAD file.** No program rebuilds the model from it. The STEP file with the same name has the shape.

- The page is made from the saved history on your computer, right after the history is saved. It costs no requests.
- The overview page links to it beside each history: **Read the history**.
- A page that is missing, or older than its history, is made again by the next export. So is the page of a history that an
  export completes (`short_histories`, see [Checking a folder](#checking-a-folder)). A page that you changed or put there
  yourself is never replaced.
- A page that cannot be made does not fail the export. `lifeboat-onshape.log` then has one line for it. When the disk did
  not give the history, that says nothing about the history itself: the next export tries again.
- Types and fields that CAD Lifeboat does not know are shown under the names Onshape gives them.
- A length or an angle that was typed without a unit is marked. Onshape uses the unit set in the document for it, which the
  page cannot tell.
- A list of features that Onshape marked as not complete is named as such at its top.
- A very large history gives a page that says how much is left out. All of it stays in the `.onshape-bundle`.

`onshape-export --history-pages DIR [--state FILE] [--json]` makes the missing and old pages of a backup that is already
there, also one from an earlier version. It opens no browser, needs no sign-in, and works without the state file too.
If the folder has an overview page with its state file, new pages are linked there at once. In a folder that was moved or
copied, or whose state file names a file that is gone, the next export adds the links, and a line on stderr says so.
Nothing else is changed.
A folder that an export is using is refused.

It prints counts: `History pages: N made, A already there, K of your own kept, F not made`. Each history without a
page is one line on stderr, with its file name and the reason. With `--json` it prints one `finished` object with
`histories`, `made`, `already_there`, `kept`, `not_made` (a list of objects with `file` and `reason`), `folders_not_opened`,
`overview_waits` (true when only the next export links the new pages in the overview), and `exit_code`. Exit 0 means that every history has its page; 1 means that some pages were not made, or a folder inside
`DIR` could not be opened; 2 means that `DIR` could not be read or is in use (reason `folder_unreadable`), or the options were wrong.

**The pages contain names and values from your designs**: keep them on the computer.

## Items that failed

`lifeboat-onshape-failed.txt` in the output folder lists each document and tab that could not be saved, with the reason and
a link, separated by tabs. It exists only when something failed. The next run replaces it once it starts to save: after its
saved progress was read and, with `--all`, after the list of your documents was read. **It contains the names of your
documents and tabs**, as its first line says: keep it on the computer. `lifeboat-onshape.log` has no names and no reasons.

## The check at the end

When every document is through, and you have not stopped the export, it checks the files of the tabs it saved
or found already saved, with the rules of `--verify` below (but without the checksums inside bundles). It reads only files on your computer. A tab with a
missing or damaged file is taken out of the saved progress and exported once more, with the usual waits and
limits. If its file is still not right, the tab is listed as a failure. No file is deleted: a damaged one stays,
and the new copy gets a number added to its name. A missing STEP file beside a good `.onshape-bundle` is written
again from the bundle, without asking Onshape.

## Checking a folder

`onshape-export --verify DIR [--state FILE] [--json]` reads the state file (by default the app's
`.onshape-export-state.json` inside `DIR`) and the lists beside it, and checks every file they name, without
changing anything or opening a browser. It is the same check as the app's **Check a saved backup**, so both say the
same about the same folder:
- each `.onshape-bundle` has an intact end record and zip directory, and its contents match their checksums;
- each recorded STEP file starts with `ISO-10303-21;` and ends with `END-ISO-10303-21;`;
- each drawing PDF starts with `%PDF-` and ends with `%%EOF` (whitespace may follow);
- no listed file is missing;
- each bundle, assembly STEP file, drawing PDF, and uploaded file has the same size as when it was saved. So does each
  DWG, DXF, or ZIP file of a drawing; its size is the only check.
  This is the only check for uploaded files (PDFs, images, and so on), whatever their name says, and for the `.fs` and
  `.variables.json` files of studios.
- each Parasolid (`.x_t`) file begins with the header of a Parasolid text file.

This finds cut-off STEP files. No size is recorded for a STEP file beside a bundle, so damage in the middle of one is not found.

It prints counts only, never names: `Verified: N checked, M missing, C changed, B bad bundles, S bad STEP, P bad PDF, X bad Parasolid`.
With `--json` it prints one `finished` object with `checked`, `missing`, `changed`, `bad_bundles`,
`bad_step`, `bad_pdf`, `bad_parasolid`, `rename_pending`, `lists_unreadable`, `short_histories`, `short_older_histories`, and `exit_code`. Exit 0 means no problems; 1 means at least one; 2 means the state file
could not be read (reason `state_unreadable`) or the options were wrong.

If an export was interrupted while renaming a saved pair, a `.rename` plan sits beside the state file.
`--verify` reads it (never changes it), looks for each affected file at its old or new path before
calling it missing, and sets `rename_pending` to `true` (in plain mode it prints one sentence on
stderr). Run the export again to finish the rename. A damaged plan is ignored.

The files are looked up in `DIR` and in the folders that `<state>.folders` lists. This works for a folder that was
moved or copied to another drive or computer too. A file outside of `DIR` is never taken for one of the backup: not a path
that leads out of it, and not a link to a file elsewhere, which counts as missing. The contents of each bundle are
compared with their checksums (a mismatch counts as a bad bundle), and the document files must be there.

`short_histories` counts the histories saved by version 0.2.2 or earlier that lack the picture of the design after its last
step, because its end mark was further up. In plain mode one sentence on stderr says so. The files are not damaged, so
the exit code stays the same. An export into the folder completes those of designs that did not change since.
`short_older_histories` counts the same for earlier revisions, where the folder has a later history of the same tab.

The pages to read a history (`NAME.history.html`) are not on the lists, so they are neither checked nor missed.

The app's check also works without a state file. The command does not.

An export into a moved or copied folder goes on from where it was, when the state file is in that folder. It first
makes the lists beside the state file name the files in this folder. Files that are there are not fetched again, a
file that did not come along is, and nothing in the first folder is changed.

## JSON output

Each stdout line is one JSON object with a `type`. Ignore types and fields you do
not know. The last event is always `finished`, including after preflight errors;
its `exit_code` matches the process status. A closed or failing
stdout cannot receive this final event. Help and version are plain output exceptions.
Unicode text and names are preserved; embedded newlines are JSON escapes.

A JSON Schema for these events is in [cli-events.schema.json](cli-events.schema.json). It does not cover
the `finished` objects of `--verify` and `--history-pages`, described above.

Plain progress and errors go to stderr. Without `--json`, stdout contains only the
finished summary (or the requested help or version).

| Type | Fields |
|---|---|
| `step` | `text` (string) |
| `progress` | `n`, `total` (integers); the total is 0 until every document was looked at, because the number of items is unknown |
| `allowance` | `day` (UTC date), `remaining` (integer, for this kind of request), `low`, `dropping_fast` (booleans, only true when three short pauses did not bring more); only when the header is present |
| `request` | `count` (integer: requests sent, retries included) |
| `sign_in_needed` | none |
| `listed` | `documents`, `not_owned`, `trashed`, `folders`, `folders_not_opened` (integers); `company` appears only with `--company-documents` (integer: how many of `documents` are owned by a company or school), `host` (string; only with another `--host`); once, only with `--all`, before the export starts |
| `paused` | `until` (UTC timestamp) |
| `saved` | `path` (string) |
| `no_step` | `part_studio` (string) |
| `end_mark` | `document`, `tab`, `link` (strings), `step`, `steps` (integers): the end mark of this history stands after `step` of `steps` steps, so the STEP file holds only those; the saved history has the finished shape too |
| `error` | `reason`, `message`, `plain` (strings; `plain` appears on export errors) |
| `failed_item` | `document`, `tab`, `reason`, `link` (strings; the tab is empty when the whole document failed); an error event follows |
| `checked` | `checked` (saved files looked at), `not_right` (files that were missing or damaged, and were saved once more), `not_repaired` (tabs whose files are still not right; each is also a failure) (integers); once, when every document is through |
| `finished` | `saved`, `failed`, `skipped`, `renamed`, `folders_not_opened` (integers), `stopped` (boolean), `exit_code` (integer), `halted` (string; only when the run halted), `not_saved` (object; only when tabs were left out), `empty_tabs` appears only when tabs had nothing in them (integer), `same_shape_tabs` appears only with `--configurations`, when every configuration of a tab came back with the default shape (integer), `linked_documents` appears only when saved designs use documents that the backup lacks (object; see below), `configurations` appears only when Onshape has configurations that are not in the output folder, or when that is not known (object; its fields are in [the schema](cli-events.schema.json)) |

`halted` is a fixed code for why a run ended early, never the message: `limit` (Onshape's request allowance), `disk_full` (not with `--wait-for-allowance`, which waits for space), `browser_closed` (the browser window was closed, or could not be opened again), `network`, `list_incomplete` (the document list of `--all` could not be read to its end), or `other`. It is absent when the run was not halted or was stopped by the person.

`empty_tabs` counts the tabs with nothing in them. They are not failures, and no file is missing for them. A STEP file that comes back without any shape is not kept. An assembly with nothing in it is not counted in `saved` or `skipped`. A Part Studio with no parts and no features is counted here in the run that saves its history, and in `skipped` in later runs. When unsure, the command saves what it got.

`linked_documents` has three integers: `designs` (saved assemblies and Part Studios that use such documents), `documents` (documents that are not in the backup at all), and `other_revision` (documents that the backup has only in part or at another revision than the one that is used). It is a note, never a failure. See [Parts from other documents](#parts-from-other-documents).

`not_saved` counts, per type, the tabs left out because the exporter does not save their type. For example:
`{"feature_studio": 1, "variable_studio": 2}`. Assemblies are counted here too with `--no-step`. So are drawings with `--no-drawings`. They are not failures.
Plain mode adds them to the last line.

`renamed` counts existing saved items whose filenames were updated without downloading again. It is included even when zero.

`folders_not_opened` counts the folders of `--all` that could not be opened, so documents in them may be missing. It is
included even when zero.

Texts, paths, and names can hold document names: keep them on the computer.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. For `--history-pages`: every history has its page. |
| 1 | Some exports failed, some folders of `--all` could not be opened, or the export stopped early (Onshape's daily allowance, repeated refusals, a closed browser window, no connection, or a disk problem). |
| 2 | Wrong options or links, the output folder cannot be created, or the default profile path is unavailable. |
| 3 | Sign-in did not complete. |
| 4 | No Chrome or Edge found. |
| 5 | Another error. |
| 130 | Stopped: Ctrl-C, or the program reading the output closed it. |

Finished files are kept in every case. Run the same command again to carry on.
Use `--state FILE` to skip unchanged assemblies, drawings, studios, and uploaded files too.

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
| `folder_unreadable` | `--history-pages` could not read the folder, or an export is using it. |
| `export_error` | The message says what to do. Covers browser startup, sign-in, network, allowance, export, state, and disk failures. |
| `output_closed` | Keep the output reader open, then run again (exit 130). |
| `output_error` | Check the destination receiving command output (exit 5). |
| `internal_error` | Retry and report the problem if it repeats. Panic details are suppressed in JSON mode. |

Export errors also keep their `plain` field, with the same text as `message`.
Errors before export starts use zero summary counts.
