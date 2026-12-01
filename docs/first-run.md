# Opening CAD Lifeboat the first time

CAD Lifeboat's builds are not signed yet, so each system asks once whether to trust it. After the
first time it opens like any other app.

## macOS

1. Open `CAD Lifeboat_<version>_universal.dmg` and drag **CAD Lifeboat** into **Applications**.
2. Open **CAD Lifeboat** from Applications. macOS says "CAD Lifeboat" Not Opened. Click **Done** (not
   **Move to Trash**).

   ![macOS: "CAD Lifeboat" Not Opened, with Done](first-run/macos-not-opened.png)

3. Open **System Settings → Privacy & Security**, scroll down to the message about CAD Lifeboat, and
   click **Open Anyway**. Enter your Mac's password if it asks.

   ![macOS: Open Anyway in Privacy & Security](first-run/macos-open-anyway.png)

4. Open CAD Lifeboat again and click **Open**.

## Windows

1. Double-click `CAD Lifeboat_<version>_x64-setup.exe`.
2. If a blue **Windows protected your PC** box appears, click **More info**, then **Run anyway**.
3. The installer puts CAD Lifeboat in your Start menu. No administrator rights are needed.

## Linux

- **AppImage**: right-click the file, **Properties → Permissions**, check **Allow executing file as
  program** (or run `chmod +x "CAD Lifeboat"_*.AppImage`), then double-click it.
- **.deb** (Ubuntu, Debian): double-click it to open it in your software installer, or
  `sudo apt install ./"CAD Lifeboat"_*.deb`.

Fusion runs only on macOS and Windows, so on Linux the **Fusion** button only says so.
