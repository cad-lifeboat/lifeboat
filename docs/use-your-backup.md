# Use your backup

This page is for the day you need your saved designs. You do not need CAD Lifeboat to open the files, and no
Onshape account. Only Fusion's own files (`.f3d`, `.f3z`) need Fusion, and you must be signed in to it.

- [Start with index.html](#start-with-indexhtml)
- [What the files are](#what-the-files-are)
- [I want to…](#i-want-to)
- [Copy it to a second place](#copy-it-to-a-second-place)
- [What a backup does not have](#what-a-backup-does-not-have)

## Start with index.html

Open the backup folder and double-click `index.html`. It opens in your web browser and works without the internet.

**Onshape.** The page is called **Export overview**. It lists every document with its tabs, what is saved of each one, and
links to the files.

1. Type a part of the name into **Search**. It looks in the names of documents, tabs, and files. **Next** shows more rows.
2. Click a file in the **Files** column to open or save it.
3. Under **Show**, choose a state such as **Failed** to see only those rows.

- **Shape only** means the STEP file is there, and the history is not.
- **Changed since it was saved** means the files are of an earlier state.
- **(earlier version)** after a file means that it is from before the last change that an export saw.
- If the folder already had an `index.html` of your own, the page is called `lifeboat-overview.html`.

**Fusion.** The page is called **Fusion Bulk Export report**. It has links to every saved design, and says what was not saved.
Use your browser's own search to find a name. Click **Pictures** to look for a design by its picture.

Both pages show the names of your designs. Keep them as private as the designs.

## What the files are

### Onshape

| Ending | What it is | Opens in | What it does not have |
|---|---|---|---|
| `.step` | The shape of all parts of a Part Studio, or of a whole assembly | Most 3D design programs | The history: no features, no sketches, and no mates |
| `(…).step`, with names in parentheses | The shape of one configuration | Most 3D design programs | The history |
| `.x_t` | The same shape as Parasolid, if you chose it. It can come in a ZIP file | Many 3D design programs | The history |
| `.onshape-bundle` | The history of one Part Studio as data: features, sketches, and variables. The STEP file is in it too, when there is one | It is a ZIP file, not a CAD file. Rename a copy to `.zip` | No program builds the model again from it by itself |
| `.history.html` | The history of one Part Studio as a page to read: each feature with the values as they were typed | A web browser | Any shape. It is no CAD file |
| `.pdf` | A drawing | A web browser or a PDF reader | A link to the model |
| `.dwg`, `.dxf` | A drawing to work on further, if you chose it. Some come in a ZIP file | Most 2D design programs | A link to the model |
| `.assembly.json` | The parts of an assembly, where they are, and how they are joined | A text editor | Any shape |
| `.bom.csv` | The parts list of an assembly | A spreadsheet program | Any shape |
| `parts.csv` | Part numbers, materials, and other properties of all parts of a document | A spreadsheet program | Any shape |
| `.fs` | The code of a Feature Studio | A text editor | The parts made with it |
| `.variables.json` | The variables of a Variable Studio | A text editor | The parts that use them |
| `document.json` | What the document is: description, dates, versions, and tabs | A text editor | The designs themselves |
| Any ending | A file that you uploaded, unchanged | The program you made it for | |

`lifeboat-onshape-failed.txt` lists what the last export could not save. It is there only when something failed.

### Fusion

| Ending | What it is | Opens in | What it does not have |
|---|---|---|---|
| `.f3d` | The Fusion file of one design | Only Fusion | The designs inserted from other files. It has only links to them |
| `.step` | The shape of the design, with the inserted designs. Also the shape of a board | Most 3D design programs | The history. It can lack hidden bodies, and the report then says so |
| `.f3z` | An assembly together with the designs inserted into it, if you chose it | Only Fusion | It is not made by Fusion itself, so try it first |
| `.stl`, `.3mf`, `.obj` | The surface of a design as a mesh, if you chose it. Keep an `.mtl` file beside its `.obj` file | 3D printing programs | The history, and exact curves |
| `.igs`, `.sat`, `.smt`, `.usdz` | More formats of the shape, if you chose them | Programs that name the format | The history |
| `.dxf`, `.dwg`, `.pdf` | A drawing, if you chose drawings. A board or schematic also gets a `.pdf` | 2D design programs, or a PDF reader | A link to the model |
| `.brd`, `.sch`, `.lbr` | A board, schematic, or library, if you chose electronics | Electronics design programs that name the format | |
| `.json` in **Tool libraries** | One of your tool libraries | Fusion | |
| `.png` | The picture of a design | Any picture viewer | |
| Any ending | A file that you uploaded | The program you made it for | |

## I want to…

**Open a part in another CAD program.** Find the Part Studio on the overview page. Its `.step` file goes into
your program with **Open** or **Import**. One file has all parts of the tab. If your program cannot read it, try the `.x_t` file. If
there is no `.step` file, look into a copy of the `.onshape-bundle` file as below: `export.step` in it is the same shape. A tab without parts has neither.

**Open an assembly.** Open the `.step` file of the assembly in the same way. To see how the parts were joined, open the
`.assembly.json` file in a text editor. Use its mates as a guide to make them again. The file also names the saved file of each part, when there is one.

**Print a part in 3D.** Open the `.step` file in your 3D printing program, if it takes STEP. If not, open it in a CAD program
and save it as STL or 3MF. Check the size before you print. STEP files from Onshape use meters.

**Read which values a feature had.** On the overview page, click **Read the history** beside the `.onshape-bundle` file. If there is no such page:

1. Copy the `.onshape-bundle` file, change the ending of the copy to `.zip`, and open it.
2. Open the folder **partstudios**, and then the one folder in it.
3. Open `features.json` in a text editor. Search for the kind of the feature, such as `extrude`. Its values are under `parameters`.
4. `variables.json` has the variables, and `sketches.json` has the sketches.

**Get back a file you uploaded.** Search for its name on the overview page. The **Kind** is **File**. Some characters in the name became `_`,
a long name was cut, and a second file of the same name got a number. What is in the file was not changed.

**Use an older version.** For Onshape, search for the version's name. A row called **Version …** lists the saved files of that
version, if you chose **Named versions** for the export. It has shapes, drawings, studios, and uploaded files, but no history.
Files marked **(earlier version)** are from earlier exports. A higher number, such as `(2)`, is often the newer file, but
two tabs with the same name also get numbers. Go by the overview page. For Fusion, the number after the name is the version,
such as `v3`. Older ones that an earlier export saved are in the folder **Older versions**, unless you chose something else.

**Use a configuration.** Look for the tab's `.step` file with the names of the choices in parentheses, such as `Bracket (Large).step`. These
files are there if you chose **Every configuration**. The file without parentheses is the default one. A configuration with the same shape as
another has no file of its own. A number in parentheses, such as `(2)`, is not a configuration.

**Open a Fusion design again.** Open its `.f3d` file in Fusion. For an assembly, use the `.f3z` file if you have one. Without one, the
`.step` file has the whole shape, and the report lists the `.f3d` files of the inserted designs. For a tool library, open
**Manufacture > Tool Library** in Fusion, right-click a library folder, and choose **Import**.

## Copy it to a second place

The whole backup folder can be moved or copied. The new place can be on another disk or another computer.

1. Wait until no export uses the folder.
2. Copy the folder itself, not the files in it one by one. Some names begin with a dot, and your computer may hide those files.
3. Open `index.html` in the copy, and click a file. The links lead to the files in the copy.
4. For an Onshape backup, click **Check a saved backup** on the first page of CAD Lifeboat. Pick the copy with **Choose the backup to check…**.
   If something is missing or damaged, copy the folder again.

**What belongs together.** `.onshape-export-state.json` and the files whose names begin like that are the list of what is saved. A later
export needs them in the same folder. In a Fusion backup, that list is `manifest.json`, with `manifest.journal` when it is there.
A single `.step`, `.pdf`, `.x_t`, or uploaded file also works alone.

**What the check proves.** When it says that all files are right, every file on the list is there. An `.onshape-bundle` file opens, and its contents are what was saved.
STEP and PDF files have their beginning and their end. An `.x_t` file has its beginning. Sizes are compared where the list has them.

**What the check does not prove.** It does not see damage in the middle of a STEP, PDF, or `.x_t` file. A wrong size gives such damage
away, but the list has no size for a STEP file beside an `.onshape-bundle` file. Of a `.dwg`, `.dxf`, `.json`, `.fs`, `.csv`, or uploaded file,
it never reads what is inside. It does not compare anything with Onshape, or tell you what was never saved. Without the list, it
cannot see that a file is missing. In a Fusion backup it looks only at the STEP and PDF files, and not at the `.f3d` files.

**Go on in the moved folder.** Choose the new place under **Save into**, and export the same documents again. CAD Lifeboat sees that the
folder was moved or copied, and goes on with the files in it. Only what is new, changed, or missing is saved. The first folder is left alone.
A damaged `.onshape-bundle` file can be kept as it is, so move it out of the folder first. **Keep this backup up to date** still uses the
old place. Export **All documents I own** into the new folder, and then choose it there again. For Fusion, choose the new folder too. The first export there reads the saved files once to compare them.

## What a backup does not have

**Onshape**

- A model that you can go on editing with its features. The history is there only as data.
- A history that was not saved before the export ended. The overview page then says **Shape only**.
- The steps after the end mark in a STEP file, when the end mark in Onshape is not at the end. The overview page then says
  **STEP file only up to the end mark**. The history has the finished shape as data.
- The steps between versions. Older versions are there only if you chose **Named versions**, and they have no history.
- Other workspaces (branches), if you did not choose them.
- Tabs of other kinds, such as a bill of materials tab. The overview page says **This kind is not saved**. It says the same of
  assemblies and drawings, if you turned them off.
- Documents that others own, and documents in the trash, when you exported **All documents I own**. Company documents are there if you chose them.
- Other documents that your designs use, if you did not choose **Also save documents my designs use**. The overview page lists them.
- Other configurations than the default one, if you did not choose **Every configuration**. The overview page and the end of an
  export say how many tabs have more, and how many configurations those have in all. For assemblies this is not known.
- With **Every configuration**: those with other numbers or texts than the default, and more than 50 for each tab.
- Comments, and the list of people a document is shared with.

**Fusion**

- Versions that were not the newest one when you exported. Each export saves only the newest version of a design.
- Drawings and electronics, when you started the export in CAD Lifeboat. The report lists them as **Skipped** or **Not supported**.
  Choose them in Fusion, under **Fusion Bulk Export**. A few of Fusion's own file types are never saved.
- Formats that your Fusion license does not include, such as `.igs` and `.sat` with a personal one. The report says so.

In both, look for what failed: the overview page and the report give the reason. Another export into the same folder tries it again.
