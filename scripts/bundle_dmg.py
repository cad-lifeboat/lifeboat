"""Retry busy disk images and package without Finder on headless Macs."""

import pathlib
import plistlib
import subprocess
import shutil
import tempfile
import sys


def detach_leftovers(bundle_dir):
    result = subprocess.run(
        ["hdiutil", "info", "-plist"], capture_output=True, check=True
    )
    for image in plistlib.loads(result.stdout).get("images", []):
        image_path = image.get("image-path")
        if not image_path:
            continue
        try:
            pathlib.Path(image_path).resolve().relative_to(bundle_dir.resolve())
        except ValueError:
            continue
        for entity in image.get("system-entities", []):
            mount = entity.get("mount-point")
            if mount:
                print(f"Detaching leftover disk image at {mount}", flush=True)
                subprocess.run(["hdiutil", "detach", "-force", mount], check=True)


def headless_dmg(bundle_dir):
    app = bundle_dir.parent / "macos" / "CAD Lifeboat.app"
    with (app / "Contents" / "Info.plist").open("rb") as source:
        version = plistlib.load(source)["CFBundleShortVersionString"]
    target = bundle_dir.parent.parent.parent.name
    arch = target.split("-")[0]
    arch = {"x86_64": "x64"}.get(arch, arch)
    if arch not in {"universal", "aarch64", "x64"}:
        raise ValueError(f"Unsupported macOS bundle target: {target}")
    destination = bundle_dir / f"CAD Lifeboat_{version}_{arch}.dmg"
    detach_leftovers(bundle_dir)
    # Tauri leaves its read-write images beside the app as well as in the dmg folder.
    for folder in (bundle_dir, bundle_dir.parent / "macos"):
        for leftover in folder.glob("rw.*.dmg"):
            leftover.unlink()
    print("DMG window layout was skipped because AppleScript failed.", flush=True)
    with tempfile.TemporaryDirectory(prefix="lifeboat-dmg-") as temporary:
        stage = pathlib.Path(temporary)
        shutil.copytree(app, stage / app.name, symlinks=True)
        (stage / "Applications").symlink_to("/Applications")
        result = subprocess.run([
            "hdiutil", "create", "-volname", "CAD Lifeboat",
            "-srcfolder", str(stage), "-fs", "HFS+", "-format", "UDZO",
            "-ov", str(destination),
        ])
        return result.returncode


def bundle(command, bundle_dir):
    for attempt in range(1, 4):
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        output = result.stdout.decode(errors="replace")
        print(output, end="", flush=True)
        if result.returncode == 0:
            return 0
        if "-10810" in output or "Failed running AppleScript" in output:
            return headless_dmg(bundle_dir)
        # Require both the DMG bundler and its specific disk-image failure.
        retryable = "bundle_dmg.sh" in output and (
            "Searching for mounted interstitial disk image" in output
            or ("hdiutil" in output and "resource busy" in output.lower())
        )
        if not retryable or attempt == 3:
            return result.returncode
        print(f"DMG attempt {attempt} failed with a busy disk image; cleaning up and retrying.", flush=True)
        detach_leftovers(bundle_dir)
    return 1


if __name__ == "__main__":
    sys.exit(bundle(sys.argv[2:], pathlib.Path(sys.argv[1])))
