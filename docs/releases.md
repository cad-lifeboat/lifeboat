# Change notes before release

For each change, add a fragment, never a CHANGELOG.md: create
`docs/release-notes/unreleased/<topic>.md` with one nonempty Markdown bullet
on a single line starting with `- `. Choose a descriptive topic filename.
Run `python3 scripts/release.py notes --tag vX.Y.Z [--fbe A.B.C]` to create
`docs/release-notes/vX.Y.Z.md`; it gathers fragments in filename order under
`## Changes` and deletes them after writing the notes. The existing
`new-notes X.Y.Z` command does the same. Existing release notes are never
overwritten. Review the collected changes and fill in the summary and Fusion
placeholders before tagging; with no fragments, fill in the Changes placeholder too.

# Requests on a real account

When a release changes what is asked of Onshape, run `onshape-export --check-account DIR` once on a
real account before tagging. [Checking a real account](account-check.md) describes it.

# Compiler version

The workflows build and check with one Rust version, 1.100.1, so that a new compiler does not fail
unchanged code. To raise it, change `dtolnay/rust-toolchain@…` in `ci.yml`, `installers.yml`, and
`shots.yml` in a pull request of its own.

# Tauri version

The Windows setup uses details of one version of the Tauri command-line tool: `app/installer/hooks.nsh`
skips a page of its installer, and `app/installer/English.nsh` is a copy of its texts. After a change
of the version, `scripts/test_windows_installer.py` fails and says what to compare.

# Release review in one command

After tagging, run `python3 scripts/release.py review --tag vX.Y.Z` from the
checkout containing that tag's notes. Authenticate `gh` first so drafts are
visible; `GH_REPO=owner/repo` selects another repository. The command only reads
release metadata and downloads assets. Each check prints `OK` or `FAIL`; any
failure exits 1. It accepts a draft or published stable release by tag, including
an older release, without requiring flags for downloads or a missing Mac.

It checks the exact installer set, positive sizes against downloaded bytes,
SHA256SUMS syntax and hashes, notes summary, and platform download rows. A missing
Mac requires a disclosure and an earlier published fallback with a working dmg
download; a named fallback must be the newest earlier stable release with a dmg.
Legacy “previous release” wording selects that newest available fallback.
The check before tagging stays `python3 scripts/release.py check --tag vX.Y.Z`
(versions and notes); without a tag it checks local versions for CI.

The maintainer's steps after tagging are:

1. Wait for the installer workflow and inspect its draft. If Mac has waited two
   hours without a runner, record the wait, cancel the run, wait for cancellation,
   and dispatch the same tag with the missing-Mac and fallback inputs below.
2. Review the draft's assets and notes. Edit the release notes if needed so every
   platform has the correct download row or Mac fallback disclosure.
3. Run `python3 scripts/release.py review --tag vX.Y.Z` to check the draft's assets,
   sizes, checksums, platform notes, and downloads together.
4. Publish the reviewed draft manually and mark it latest.
5. Run the same review command again to verify the published downloads. The
   existing `verify --download` command also checks that it is latest.
6. Run `python3 scripts/release.py cask --tag vX.Y.Z` and open a pull request with
   the changed `Casks/cad-lifeboat.rb`, so that Homebrew installs the new version.

The check never cancels or dispatches workflows, edits notes, publishes releases,
or changes the latest marker. Human review still decides whether to publish.

# Releasing without Mac

Normal releases follow the [Releasing section](../README.md#releasing) and require
five installers. If the GitHub-hosted macOS job has not acquired a runner within
2 hours, the release may go out without the Mac installer as an explicit exception:

1. Confirm the macOS job has waited 2 hours without starting. Record the run URL
   and elapsed wait in the release review.
2. Cancel the original **Draft release** workflow run and wait for cancellation
   to finish. This frees the release concurrency group and prevents competing drafts.
3. Dispatch the workflow on the **same release tag**, with the exception enabled:
   `gh workflow run release.yml --ref vX.Y.Z -f allow_missing_mac=true -f mac_fallback_tag=vA.B.C`.
   The tagged revision must contain this workflow support, and the workflow must
   also be available on the default branch. This is a new run, not “Re-run jobs”:
   it rebuilds Windows and Linux and never queues a Mac job.
4. Review the draft: exactly `.exe`, `.msi`, `.AppImage`, `.AppImage.zsync`, `.deb`, and `SHA256SUMS`
   must be present. The workflow generates notes from `docs/release-notes/vX.Y.Z.md`,
   replacing the Mac Download row with
   "Not in this release yet; use vA.B.C's .dmg". Choose vA.B.C as the
   newest earlier published release with a .dmg; check its assets rather than
   assuming the immediately preceding release has one.
   Keep the committed historical notes unchanged; confirm the generated draft
   table discloses the missing Mac installer before publishing.
5. Publish the reviewed draft and mark it latest, then run
   `python3 scripts/release.py verify --tag vX.Y.Z --allow-missing-mac --mac-fallback-tag vA.B.C --download`.

For manual preparation, use `python3 scripts/release.py prepare --tag vX.Y.Z
--source installers --output release --allow-missing-mac --mac-fallback-tag vA.B.C --notes-output release-notes.md`
(on one shell line). Use the generated notes file as the release body. The flag
permits only the missing `.dmg`: all four other installers and their checksums
remain mandatory; unexpected files and wrong versions fail validation. Without
this flag, all five installers are required to prepare and verify. With it,
a complete five-installer release is still accepted. Verification also requires
the missing-Mac disclosure when the `.dmg` is absent. The optional
`--mac-fallback-tag vA.B.C` must be a stable tag earlier than the current release.
Preparation writes that tag in the Mac row; verification checks that the row
names the supplied tag. Select the newest earlier release with a .dmg manually;
the scripts do not discover or fetch its assets. Without this option, the legacy
"use the previous release's .dmg" wording remains supported for published releases.
Verification and `add-mac` accept both forms.

## Mac installer later

Dispatch **Mac installer later** from a revision containing the workflow:
`gh workflow run mac-installer.yml -f tag=vX.Y.Z`. It checks out that tag
and builds only the universal Mac installer. Download the `Lifeboat-macOS`
workflow artifact and extract its .dmg. The tag must contain the installer
build scripts. This workflow uploads an artifact only; it does not edit releases.

From a checkout with the original `docs/release-notes/vX.Y.Z.md`, run:
`python3 scripts/release.py add-mac --tag vX.Y.Z --dmg "path/to/CAD Lifeboat_X.Y.Z_universal.dmg"`.
The dotted filename is also accepted. Set `GH_REPO=owner/repo` to override the
default repository. This reads the published release by tag, checks all four
existing installer downloads against SHA256SUMS and refuses any existing .dmg,
unexpected asset, missing checksum, or checksum mismatch. The local filename
must match the tag. The image must be between 1 MiB and 16 GiB with a UDIF
`koly` signature at the start of its final 512-byte trailer. These checks work
on Linux without mounting; they do not validate the contents or Finder layout.

Review `target/add-mac-vX.Y.Z/SHA256SUMS` and `release-notes.md` there.
The output contains all five checksums and restores the original Mac Download
row while keeping other published notes edits. Use `--output DIR` for another
new directory; existing directories are refused. The command uploads nothing.
It prints shell-quoted `gh release upload` and `gh release edit` commands.
After review, run those commands in order: upload the Mac installer and replace
SHA256SUMS, then update the notes. The other four installers are untouched.
Wait a couple of minutes for GitHub’s download cache after uploading. Finally
run `python3 scripts/release.py verify --tag vX.Y.Z --download` when this is
the latest release.

### Built on a Mac by hand

Build from a clean checkout of the published tag (`git checkout vX.Y.Z`), using
that tag's installer workflow dependencies and pinned Tauri CLI version. Install
both Rust targets (`aarch64-apple-darwin` and `x86_64-apple-darwin`). From `app/`,
build with `npx -y @tauri-apps/cli@2.12.5 build --target universal-apple-darwin --bundles app`
and bundle with
`python3 ../scripts/bundle_dmg.py ../target/universal-apple-darwin/release/bundle`
(it needs `python3 -m pip install -r ../scripts/dmg-requirements.txt`, and checks the finished image itself).
Use the CLI version in the tag's workflow if it differs.

The image is `bundle/dmg/CAD Lifeboat_X.Y.Z_universal.dmg`. Never upload one without
its window layout. On the Mac run `hdiutil verify` on the image. Follow the macOS smoke checks below to check the app itself. From the checkout
root, run `python3 scripts/release.py check --tag vX.Y.Z` and the Python tests:
`python3 -m unittest discover -s scripts -p "test_*.py"`.

Run `add-mac` as above (on Mac or Linux). Review its generated checksums and
notes. Run its printed upload and notes commands in order. Wait a couple
of minutes for GitHub's download cache before running
`python3 scripts/release.py verify --tag vX.Y.Z --download` for the latest release.

## Updating the built-in Fusion add-in

Run `python3 scripts/bump_fusion_addin.py VERSION --dry-run` from the checkout,
using the published add-in version without a leading `v`. The script downloads
`FusionBulkExport-release.json` from the project's `vVERSION` GitHub release and
the zip named by `zip_url`. It requires matching versions and checks the zip's
SHA256 before changing files. Dry runs also download and verify both assets.

Run the same command without `--dry-run` to replace
`crates/lifeboat-core/assets/FusionBulkExport-*.zip` and update `BUILTIN_VERSION`,
`BUILTIN_SHA256` and the `include_bytes!` path in
`crates/lifeboat-core/src/fusion.rs`. Review the diff and include the new archive,
the deleted old archive and the Rust changes in the release commit. A failed
download, invalid metadata, or checksum mismatch leaves the checkout unchanged.

Offline regression checks: `python3 -m unittest discover -s scripts -p 'test_bump_fusion_addin.py'`.

## In-place upgrade review

See [upgrading in place](upgrading.md) for user instructions and code references.
Before release, smoke-test each installer over the previous release with the
same user and installation scope. Confirm that pace and browser sign-in remain,
then reselect an existing Onshape output folder and verify resume skips valid
unchanged files. Confirm that Fusion offers the new add-in without replacing
it until Update is clicked. Check EXE and MSI separately, plus DEB, AppImage,
and the Mac app replacement. Record the old and new versions and results.

`scripts/bundle_dmg.py` makes the Mac disk image with dmgbuild, which writes the window layout without Finder. A missing layout, picture, icon, or app seal fails the build. To change the pictures, edit the `.svg` files in `app/installer/art` and run `scripts/installer_art.py`.
