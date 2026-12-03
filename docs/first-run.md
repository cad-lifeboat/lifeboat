# Opening CAD Lifeboat the first time

CAD Lifeboat’s builds are not signed yet. Your system may block them when you first open them.
The warning and button names can vary by system version and security settings.

## macOS

1. Open `CAD.Lifeboat_<version>_universal.dmg` and drag **CAD Lifeboat** into **Applications**.
2. Open **CAD Lifeboat** from Applications. macOS says "CAD Lifeboat" Not Opened. Click **Done** (not
   **Move to Trash**).

   ![macOS: "CAD Lifeboat" Not Opened, with Done](first-run/macos-not-opened.png)

3. Open **System Settings → Privacy & Security**, scroll down to the message about CAD Lifeboat, and
   click **Open Anyway**. Enter your Mac's password if it asks.

   ![macOS: Open Anyway in Privacy & Security](first-run/macos-open-anyway.png)

4. Open CAD Lifeboat again and click **Open**.

   On older macOS versions, use **System Preferences → Security & Privacy → General** to find
   **Open Anyway**. If your computer’s policy blocks this, ask its administrator.

## Windows

1. Double-click `CAD.Lifeboat_<version>_x64-setup.exe`.
2. If a blue **Windows protected your PC** box appears, click **More info**, then **Run anyway**.
3. The `.exe` installer installs for your user and adds CAD Lifeboat to the Start menu.
   A desktop shortcut is optional and starts unchecked. Apps lists the publisher as CAD Lifeboat contributors.
   It normally needs no administrator rights. If **Run anyway** is unavailable, your computer’s
   policy may require an administrator’s help.

## Linux

- **AppImage**: allow the file to run as a program in its properties (the menu names vary),
  or run `chmod +x CAD.Lifeboat_*.AppImage`, then double-click it.
- **.deb** (Ubuntu, Debian): double-click it to open it in your software installer, or
  `sudo apt install ./CAD.Lifeboat_*.deb`.

Fusion runs only on macOS and Windows, so on Linux the **Fusion** button only says so.

The app opens with **Fusion** and **Onshape** buttons. Nothing exports until you start it.
For Onshape, install Google Chrome or Microsoft Edge (on Linux also Chromium, including Snap and Flatpak) and follow [Using it](../README.md#using-it).
