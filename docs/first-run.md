# Opening CAD Lifeboat the first time

CAD Lifeboat is not registered with Apple or Microsoft, so your system may ask before it opens the first time.
You do this once.
The warning and button names can vary by system version and security settings.

## macOS

1. Open `CAD.Lifeboat_<version>_universal.dmg` and drag **CAD Lifeboat** into **Applications**.
2. Open **CAD Lifeboat** from Applications. macOS says "CAD Lifeboat" Not Opened. Click **Done** (not
   **Move to Trash**).

   ![macOS: "CAD Lifeboat" Not Opened, with Done](first-run/macos-not-opened.png)

3. Open **System Settings → Privacy & Security**, scroll down to **Security**, and
   click **Open Anyway** beside the message about CAD Lifeboat. The button is there for about an hour after step 2.

   ![macOS: Open Anyway in Privacy & Security](first-run/macos-open-anyway.png)

4. Click **Open Anyway** (or **Open**) in the box that appears, and enter your Mac's password if it asks.

   On older macOS versions, use **System Preferences → Security & Privacy → General** to find
   **Open Anyway**. If your computer’s policy blocks this, ask its administrator.

## Windows

1. Double-click `CAD.Lifeboat_<version>_x64-setup.exe`.
2. If a blue **Windows protected your PC** box appears, click **More info**, then **Run anyway**.
3. Follow the installer. On its last page, **Open CAD Lifeboat now** starts the app.
   The `.exe` installer installs for your user and adds CAD Lifeboat to the Start menu.
   A desktop shortcut is optional and starts unchecked. Apps lists the publisher as CAD Lifeboat contributors.
   It normally needs no administrator rights. If **Run anyway** is unavailable, your computer’s
   policy may require an administrator’s help.

## Linux

- **.deb** (Ubuntu, Debian): in the download folder, run `sudo apt install ./<file>.deb`,
  replacing `<file>` with the downloaded filename. This installs the required WebKit and GTK
  libraries. Open **CAD Lifeboat** from your applications menu, or run `lifeboat`.
- **AppImage**: in the download folder, run `chmod +x <file>.AppImage`, then
  `./<file>.AppImage`, replacing `<file>` with the downloaded filename.
  If FUSE is unavailable, run `./<file>.AppImage --appimage-extract`, then
  `./squashfs-root/AppRun` from that folder. Extraction does not install a menu entry.

Fusion runs only on macOS and Windows, so on Linux the **Fusion** button only says so.

The app opens with **Fusion** and **Onshape** buttons. Nothing exports until you start it.
For Onshape, install Google Chrome or Microsoft Edge (on Linux also Chromium, including Snap and Flatpak) and follow [Using it](../README.md#using-it).

To make the window's text bigger or smaller, press Ctrl+= or Ctrl+- (Cmd+= or Cmd+- on a Mac); Ctrl+0 or Cmd+0 resets it.

To open and use what an export saved, see [Use your backup](use-your-backup.md).

## During a Fusion export

Start it on the Fusion page (**Start export**), or in Fusion with **Fusion Bulk Export**. You cannot
use Fusion until it ends, and Fusion must stay signed in.

For an export started with the button in Fusion, the page shows the items done, the step, and the
time left if the add-in reports them. Older versions of the add-in report only that an export runs.
Such an export can be stopped only in Fusion. How it ended is shown in Fusion, not here.

Fusion may show **Not Responding** for a few seconds while exporting one design. This is normal.
The summary after the export shows the time per design and how long Fusion paused.

If a pause lasts over a minute or the export seems stuck, wait a little longer first.
Then check **FusionBulkExport** in Fusion's **Shift+S** add-in window to see whether it is running.
If the export still does not move on, restart Fusion. Run the export again. It carries on
from where it stopped.
