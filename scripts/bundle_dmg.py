"""Make the Mac disk image with its designed window, and check it: python3 scripts/bundle_dmg.py BUNDLE_DIR

dmgbuild writes the window's layout itself, so this works on a Mac without a screen. There is no plain
window to fall back to: an image without its layout is an error.
"""

import pathlib
import plistlib
import subprocess
import sys
import tempfile
import time

NAME = "CAD Lifeboat"
APP = NAME + ".app"
ROOT = pathlib.Path(__file__).resolve().parent.parent
ART = ROOT / "app" / "installer" / "art"
# The lowest 40 points stay empty: Finder's path bar covers them when it is on.
PICTURE = (660, 460)
TITLE_BAR = 28


def settings(app):
    """The window: one app, an arrow, and the Applications folder."""
    return {
        "format": "UDZO",
        "filesystem": "HFS+",
        "files": [str(app)],
        "symlinks": {"Applications": "/Applications"},
        # No hide_extensions: it writes Finder information onto the app, which breaks its seal.
        "icon": str(ROOT / "app" / "icons" / "icon.icns"),
        # dmgbuild puts dmg@2x.png beside it into the same picture, for sharp screens.
        "background": str(ART / "dmg.png"),
        "window_rect": ((200, 160), (PICTURE[0], PICTURE[1] + TITLE_BAR)),
        "icon_size": 128,
        "text_size": 15,
        "icon_locations": {APP: (165, 190), "Applications": (495, 190)},
    }


def run(*command):
    return subprocess.run(command, check=True, capture_output=True).stdout


def check(image):
    """Fail unless the image has its layout, one sealed app for both kinds of Mac, and its icon."""
    run("hdiutil", "verify", str(image))
    with tempfile.TemporaryDirectory(prefix="lifeboat-dmg-") as mount:
        run("hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, str(image))
        try:
            top = pathlib.Path(mount)
            missing = [name for name in (".DS_Store", ".VolumeIcon.icns", ".background.tiff") if not (top / name).is_file()]
            if missing:
                raise RuntimeError(f"The disk image has no {', '.join(missing)}")
            shown = sorted(entry.name for entry in top.iterdir() if not entry.name.startswith("."))
            if shown != ["Applications", APP]:
                raise RuntimeError(f"The disk image shows {shown}")
            if (top / "Applications").readlink() != pathlib.Path("/Applications"):
                raise RuntimeError("Applications does not lead to /Applications")
            run("codesign", "--verify", "--deep", "--strict", str(top / APP))
            kinds = run("lipo", "-archs", str(top / APP / "Contents" / "MacOS" / "lifeboat")).split()
            if sorted(kinds) != [b"arm64", b"x86_64"]:
                raise RuntimeError(f"The app is built for {kinds}")
        finally:
            run("hdiutil", "detach", "-force", mount)


def build(bundle_dir):
    import dmgbuild

    app = bundle_dir / "macos" / APP
    with (app / "Contents" / "Info.plist").open("rb") as source:
        version = plistlib.load(source)["CFBundleShortVersionString"]
    image = bundle_dir / "dmg" / f"{NAME}_{version}_universal.dmg"
    image.parent.mkdir(parents=True, exist_ok=True)
    for attempt in range(1, 4):
        try:
            dmgbuild.build_dmg(str(image), f"{NAME} {version}", settings=settings(app))
            break
        except dmgbuild.DMGError as error:
            # A busy Mac sometimes keeps the new disk open for a moment. Anything else fails again.
            if attempt == 3:
                raise
            print(f"Attempt {attempt} to make the disk image failed: {error}", flush=True)
            image.unlink(missing_ok=True)
            time.sleep(10)
    check(image)
    print(f"Made {image.name}, with its window layout, icon, and sealed app", flush=True)


if __name__ == "__main__":
    try:
        build(pathlib.Path(sys.argv[1]))
    except subprocess.CalledProcessError as error:
        sys.exit(f"{error.cmd[0]} failed: {(error.stderr or b'').decode(errors='replace')}")
