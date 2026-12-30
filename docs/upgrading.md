# Upgrading CAD Lifeboat in place

Stop exports and quit CAD Lifeboat before replacing it. Download the newer
release from the [release page](https://github.com/cad-lifeboat/lifeboat/releases/latest).
When the app opens, it asks GitHub once whether a newer version is out. If so, the first
page says so, and **Get the new version** opens its download page. Nothing is installed by itself.
Checking for a Fusion add-in release does not update CAD Lifeboat itself.

Use the same computer account and installer type as before. Keep a backup of
your export folder, including hidden files, before upgrading.

| System / file | Replace the app |
|---|---|
| Windows setup `.exe` | Run the newer setup for the same user and keep the existing installation folder. It installs over the older version without starting the uninstaller. Your settings and shortcuts stay. If CAD Lifeboat is open, the setup asks before it closes it. This is a current-user installer. |
| Windows `.msi` | Run the newer MSI and follow Windows Installer's upgrade prompts. Keep the same installation scope. |
| Linux `.deb` | Install the newer package with your package manager, for example `sudo apt install ./CAD.Lifeboat_<version>_amd64.deb`. |
| Linux AppImage | Replace the old AppImage with the new one, make it executable, and launch it. Update any shortcut that names the old version's filename. |
| Mac `.dmg` | Open the disk image and drag CAD Lifeboat into the same Applications folder. Choose Replace when Finder asks. Eject the disk image and launch the installed app. |

These instructions assume the official packages with the same app identifier.
Switching between Windows EXE and MSI installations is not covered: use the same
format to avoid separate installations. A second AppImage or Mac app copy can
also leave you launching the old version. Check the version shown by the app.

## Settings and sign-in

Replacing the application does not intentionally clear its per-user data.
The Onshape pace (Normal or Slower) is saved in the app webview's local storage
and should survive an in-place upgrade. An unrecognized saved pace falls back
to Normal with a notice. If storage cannot be read or written, the app reports
that the choice applies only to the current session.

An Onshape export that was not finished is kept there too: its links, folder,
and options. The app then opens with a line that gives the time it last ran. Click
**Resume** to carry on, or **Dismiss** to forget it. If that
line is missing, choose the previous output folder. Then paste the links again.

The window opens at the size and place it had when you last quit the app.

The form itself starts fresh each time: the link box is empty, the folder is
`Documents/Lifeboat/Onshape` under your home folder, and STEP is enabled.

Onshape's sign-in is in `onshape-browser-profile` under Tauri's app data
directory. It is separate from the installation and your normal browser profile.
For the identifier `io.github.cad-lifeboat.lifeboat`, that data directory is:

| System | App data directory |
|---|---|
| Windows | `%APPDATA%\io.github.cad-lifeboat.lifeboat` |
| Linux | `$XDG_DATA_HOME/io.github.cad-lifeboat.lifeboat`, normally `~/.local/share/io.github.cad-lifeboat.lifeboat` |
| Mac | `~/Library/Application Support/io.github.cad-lifeboat.lifeboat` |

Webview storage is managed separately by the platform; copying only this
browser profile does not back up every UI preference. Keep the same user data
and do not select an uninstall option that deletes application data.
Because uninstalling can delete these folders, CAD Lifeboat saves no designs into them or into
the folder it is installed in. If an earlier version saved a backup there, **Check a saved backup**
still reads it. Copy it to another folder, and export into that one from then on.
An expired Onshape session may still require signing in again.

## Onshape progress and saved designs

The installer does not own your chosen export folder. Its designs,
`lifeboat-onshape.log`, and hidden `.onshape-export-state.json` stay there.
Keep the state file alongside the exports. Reuse that folder and the same
document links: the exporter checks the recorded revision and saved file before
skipping it. Changed revisions or missing or damaged files may be exported again.

Older records without a host default to `cad.onshape.com`; records without
file sizes are still read and validated. An unreadable state file produces a
notice and keeps saved designs, but some items may be saved again under new
names. A folder that was moved or copied together with its state file goes on
from where it was when you export into it at its new place. Upgrading does not resume an export automatically: click
**Resume** when the app opens.

## Fusion is a separate update

The new application includes its own built-in add-in archive, but replacing
CAD Lifeboat does **not** replace the add-in already installed in Fusion.
On Windows or Mac, open **Fusion** in CAD Lifeboat and click **Update to
<version>** (or **Install**). Checking status only offers an update.

The app offers a compatible published release, falling back to its built-in
copy when necessary. It verifies the archive before installing. It refuses to
downgrade a newer installed add-in or replace one during an export. A linked
development add-in is left alone. If Fusion is running with the add-in on,
restart Fusion when asked so it loads the new copy.

The installed add-in lives under Autodesk's per-user
`Autodesk/Autodesk Fusion 360/API/AddIns/FusionBulkExport` directory:
under `%APPDATA%` on Windows or `~/Library/Application Support` on Mac.
The previous copy is kept in `previous-add-ins` under CAD Lifeboat's app data
directory when an update succeeds. Linux has no supported Fusion installation;
its CAD Lifeboat upgrade does not install the Fusion add-in.
