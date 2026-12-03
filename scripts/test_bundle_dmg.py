"""Regression checks for bounded DMG retries and scoped cleanup."""

import pathlib
import plistlib
import subprocess
import unittest
from unittest.mock import patch

from bundle_dmg import bundle, detach_leftovers


class DmgRetryTests(unittest.TestCase):
    def result(self, code, output=b""):
        return subprocess.CompletedProcess([], code, output)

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
