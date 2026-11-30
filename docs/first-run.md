# Opening Lifeboat the first time

Lifeboat's builds are not signed yet, so each system asks once whether to trust it. After the
first time it opens like any other app.

## macOS

1. Open `Lifeboat_<version>_universal.dmg` and drag **Lifeboat** into **Applications**.
2. Open **Lifeboat** from Applications. macOS says "Lifeboat" Not Opened. Click **Done** (not
   **Move to Trash**).

   ![macOS: "Lifeboat" Not Opened, with Done](first-run/macos-not-opened.png)

3. Open **System Settings → Privacy & Security**, scroll down to the message about Lifeboat, and
   click **Open Anyway**. Enter your Mac's password if it asks.

   ![macOS: Open Anyway in Privacy & Security](first-run/macos-open-anyway.png)

4. Open Lifeboat again and click **Open**.

## Windows

1. Double-click `Lifeboat_<version>_x64-setup.exe`.
2. If a blue **Windows protected your PC** box appears, click **More info**, then **Run anyway**.
3. The installer puts Lifeboat in your Start menu. No administrator rights are needed.

## Linux

- **AppImage**: right-click the file, **Properties → Permissions**, check **Allow executing file as
  program** (or run `chmod +x Lifeboat_*.AppImage`), then double-click it.
- **.deb** (Ubuntu, Debian): double-click it to open it in your software installer, or
  `sudo apt install ./Lifeboat_*.deb`.

Fusion runs only on macOS and Windows, so on Linux the **Fusion** button only says so.
