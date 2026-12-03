"""Retry the disk-image runner flake without rebuilding the app."""

import pathlib
import plistlib
import subprocess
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


def bundle(command, bundle_dir):
    for attempt in range(1, 4):
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        output = result.stdout.decode(errors="replace")
        print(output, end="", flush=True)
        if result.returncode == 0:
            return 0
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
