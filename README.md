# CAD Lifeboat

Get your designs out of your cloud CAD, onto your own disk.

CAD Lifeboat is a small desktop app for macOS, Windows and Linux. It has two buttons:

- **Fusion**: puts the [Fusion Bulk Export](https://github.com/cad-lifeboat/fusion-bulk-export)
  add-in into Fusion (or updates it), checked against its published checksum. Then it shows the
  one step you do in Fusion yourself, and tells you when the add-in is on. The export itself runs
  inside Fusion.
- **Onshape**: saves your Onshape Part Studios through your own Chrome or Edge, with no API key.
  You sign in to Onshape in a browser window CAD Lifeboat opens; your password goes only to Onshape.
  If you close its Onshape tab, it opens a new one and carries on; closing the whole window stops the export.
  Each Part Studio becomes one `.onshape-bundle` file, and a `.step` beside it (you can switch
  that off).

CAD Lifeboat only reads from your accounts. It never changes or deletes anything in them.

## Install

Download the installer for your computer from the [latest release](https://github.com/cad-lifeboat/lifeboat/releases/latest):

| Computer | File |
|---|---|
| Mac (Apple silicon or Intel) | `CAD.Lifeboat_<version>_universal.dmg` |
| Windows | `CAD.Lifeboat_<version>_x64-setup.exe` (or the `.msi`) |
| Linux | `CAD.Lifeboat_<version>_amd64.AppImage` (or the `.deb`) |

The builds are not signed yet, so the first time your computer asks whether to trust it. The
steps for each system are in [docs/first-run.md](docs/first-run.md).

## Using it

**Fusion.** Click **Fusion**, then **Install** (or **Update**). Then, in Fusion: press
**Shift+S**, find **FusionBulkExport**, check **Run on Startup**, and switch **Run** on.
CAD Lifeboat shows "The add-in is on in Fusion" when it sees it. To export, open the **Utilities** tab
in Fusion and click **Fusion Bulk Export**.

- CAD Lifeboat installs the newest release of the add-in that it knows how to work with. Without an
  internet connection it installs the copy built into it.
- It never replaces the add-in while it is exporting, and never puts an older version over a
  newer one. The version that was there before is kept in CAD Lifeboat's own folder.

Behind a company proxy, CAD Lifeboat uses the usual `HTTPS_PROXY` and `NO_PROXY` settings for its downloads from GitHub.

**Onshape.** Click **Onshape**, choose a folder, paste the links of the documents you want (one
per line: open the document in Onshape and copy the address bar), and click **Start export**.

- CAD Lifeboat opens Chrome or Edge in a window of its own, with its own profile. Sign in to Onshape
  there the first time. **Forget my Onshape sign-in** deletes that profile.
- Links from a company's Onshape (`https://<company>.onshape.com/documents/…`) work too: the window
  opens that company's sign-in, including a single sign-on page, and CAD Lifeboat waits until you
  are signed in.
- A short break in the connection does not end the export: CAD Lifeboat says it is waiting and tries again.
- If Onshape asks it to slow down, CAD Lifeboat pauses and says until when, then carries on by
  itself. **Stop** stops; **Resume** carries on where it stopped.
- An assembly's STEP is waited for up to ten minutes. If one fails, check that you can open every document it uses.
- When it is done, **Open the folder** shows the files.

## Privacy

- Everything stays on your computer. CAD Lifeboat has no account, no server and no analytics.
- It connects only to GitHub (to download the Fusion add-in and its checksum) and, for Onshape,
  to Onshape itself through the browser window it opens.
- Your Onshape sign-in lives in CAD Lifeboat's own browser profile on your computer, never in
  CAD Lifeboat. **Forget my Onshape sign-in** deletes it.
- The exported files go only to the folder you choose.

## For other programs

Other programs on the same computer can ask CAD Lifeboat for an Onshape export with a job file, and
follow its progress: see [docs/job-protocol.md](docs/job-protocol.md).

For scripts, the `onshape-export` command does the same from a terminal: `onshape-export --out DIR LINK...`
or `--links-file FILE` (one link per line). `onshape-export --help` lists its options and exit codes.

## Building

- Rust (stable) and Node.js 22 (for the Tauri command-line tool only; the window itself has no
  build step).
- Linux also needs `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev` and `patchelf`.
- `cargo test -p lifeboat-core -p onshape-export` runs the tests.
- `cd app && npx @tauri-apps/cli@2.12.5 build` builds the installers into `target/release/bundle/`.

## Not affiliated

CAD Lifeboat is an independent project. It is not made, endorsed or supported by Autodesk or PTC.
Autodesk and Fusion are trademarks of Autodesk, Inc.; Onshape is a trademark of PTC Inc. They are
named here only to say what CAD Lifeboat works with.

## License

MIT. See [LICENSE](LICENSE).
