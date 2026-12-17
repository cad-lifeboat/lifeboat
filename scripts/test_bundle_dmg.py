"""Regression checks for bounded DMG retries and scoped cleanup."""

import pathlib
import plistlib
import subprocess
import unittest
import tempfile
from unittest.mock import patch

from bundle_dmg import bundle, detach_leftovers


class DmgRetryTests(unittest.TestCase):
    def result(self, code, output=b""):
        return subprocess.CompletedProcess([], code, output)

    @patch("bundle_dmg.subprocess.run")
    def test_layout_failure_builds_headless_image(self, run):
        for failure in (b"AppleScript error -10810", b"Failed running AppleScript"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                root = pathlib.Path(temporary)
                dmg = root / "universal-apple-darwin/release/bundle/dmg"
                dmg.mkdir(parents=True)
                app = dmg.parent / "macos/CAD Lifeboat.app"
                (app / "Contents").mkdir(parents=True)
                (app / "Contents/Info.plist").write_bytes(plistlib.dumps({
                    "CFBundleShortVersionString": "1.2.3",
                }))
                leftover = dmg / "rw.CAD Lifeboat.dmg"
                leftover.touch()
                images = {"images": [{
                    "image-path": str(leftover),
                    "system-entities": [{"mount-point": "/Volumes/leftover"}],
                }]}

                def fake_run(command, **kwargs):
                    if command == ["bundle"]:
                        return self.result(1, failure)
                    if command == ["hdiutil", "info", "-plist"]:
                        return self.result(0, plistlib.dumps(images))
                    if command == ["hdiutil", "detach", "-force", "/Volumes/leftover"]:
                        self.assertTrue(leftover.exists())
                        return self.result(0)
                    self.assertEqual(command[:4], ["hdiutil", "create", "-volname", "CAD Lifeboat"])
                    stage = pathlib.Path(command[5])
                    self.assertTrue((stage / "CAD Lifeboat.app/Contents/Info.plist").is_file())
                    self.assertEqual((stage / "Applications").readlink(), pathlib.Path("/Applications"))
                    self.assertFalse(leftover.exists())
                    self.assertEqual(command[6:], ["-fs", "HFS+", "-format", "UDZO", "-ov",
                        str(dmg / "CAD Lifeboat_1.2.3_universal.dmg")])
                    return self.result(0)

                run.reset_mock()
                run.side_effect = fake_run
                self.assertEqual(bundle(["bundle"], dmg), 0)
                self.assertEqual(run.call_count, 4)

    @patch("bundle_dmg.headless_dmg", return_value=6)
    @patch("bundle_dmg.subprocess.run")
    def test_fallback_failure_is_returned(self, run, fallback):
        run.return_value = self.result(1, b"Failed running AppleScript")
        self.assertEqual(bundle(["bundle"], pathlib.Path("bundle/dmg")), 6)
        fallback.assert_called_once()

    @patch("bundle_dmg.detach_leftovers")
    @patch("bundle_dmg.subprocess.run")
    def test_busy_image_retries_without_rebuilding(self, run, detach):
        run.side_effect = [self.result(1, b"bundle_dmg.sh: Searching for mounted interstitial disk image"), self.result(0)]
        command = ["bundle", "--bundles", "dmg"]
        self.assertEqual(bundle(command, pathlib.Path("bundle/dmg")), 0)
        self.assertEqual(run.call_count, 2)
        self.assertEqual(run.call_args_list[0], run.call_args_list[1])
        detach.assert_called_once()

    @patch("bundle_dmg.detach_leftovers")
    @patch("bundle_dmg.subprocess.run")
    def test_real_failure_stops_immediately(self, run, detach):
        for output in (b"bundle_dmg.sh: signing failed", b"hdiutil: resource busy"):
            run.reset_mock()
            run.return_value = self.result(7, output)
            self.assertEqual(bundle(["bundle"], pathlib.Path("bundle/dmg")), 7)
            self.assertEqual(run.call_count, 1)
        detach.assert_not_called()

    @patch("bundle_dmg.detach_leftovers")
    @patch("bundle_dmg.subprocess.run")
    def test_busy_image_stops_after_three_attempts(self, run, detach):
        run.return_value = self.result(9, b"bundle_dmg.sh: hdiutil: Resource busy")
        self.assertEqual(bundle(["bundle"], pathlib.Path("bundle/dmg")), 9)
        self.assertEqual(run.call_count, 3)
        self.assertEqual(detach.call_count, 2)

    @patch("bundle_dmg.subprocess.run")
    def test_detach_only_our_image_by_mount_path(self, run):
        root = pathlib.Path("bundle/dmg").resolve()
        images = [
            {"image-path": str(root / "temporary.dmg"), "system-entities": [{"mount-point": "/Volumes/temporary"}]},
            {"image-path": str(root.parent / "other.dmg"), "system-entities": [{"mount-point": "/Volumes/other"}]},
        ]
        run.return_value = self.result(0, plistlib.dumps({"images": images}))
        detach_leftovers(root)
        self.assertEqual(run.call_count, 2)
        self.assertEqual(run.call_args.args[0], ["hdiutil", "detach", "-force", "/Volumes/temporary"])


if __name__ == "__main__":
    unittest.main()
