"""The disk image's window must be complete, or the build fails."""

import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import bundle_dmg


class DiskImageTests(unittest.TestCase):
    def volume(self, top, leave_out=()):
        for name in (".DS_Store", ".VolumeIcon.icns", ".background.tiff"):
            if name not in leave_out:
                (top / name).write_bytes(b"x")
        (top / bundle_dmg.APP).mkdir()
        (top / "Applications").symlink_to("/Applications")

    def check(self, leave_out=(), archs=b"x86_64 arm64\n", refused=None, extra=None):
        ran = []

        def fake(command, **kwargs):
            ran.append(command[:2])
            if command[1] == "attach":
                top = pathlib.Path(command[command.index("-mountpoint") + 1])
                self.volume(top, leave_out)
                if extra:
                    (top / extra).mkdir()
            if refused and command[0] == refused:
                raise subprocess.CalledProcessError(1, command)
            return subprocess.CompletedProcess(command, 0, archs if command[0] == "lipo" else b"")

        with patch("bundle_dmg.subprocess.run", side_effect=fake):
            try:
                bundle_dmg.check(pathlib.Path("x.dmg"))
            finally:
                self.assertEqual(ran[-1], ("hdiutil", "detach"))

    def test_a_complete_image_passes(self):
        self.check()

    def test_a_missing_layout_picture_or_icon_fails(self):
        for name in (".DS_Store", ".VolumeIcon.icns", ".background.tiff"):
            with self.subTest(name), self.assertRaisesRegex(RuntimeError, name):
                self.check(leave_out=[name])

    def test_an_unsealed_app_one_kind_of_mac_or_a_second_thing_to_drag_fails(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.check(refused="codesign")
        with self.assertRaisesRegex(RuntimeError, "built for"):
            self.check(archs=b"arm64\n")
        with self.assertRaisesRegex(RuntimeError, "shows"):
            self.check(extra="Helper.app")

    def test_the_window_fits_its_picture_and_everything_it_names_exists(self):
        made = bundle_dmg.settings(pathlib.Path("CAD Lifeboat.app"))
        self.assertTrue(pathlib.Path(made["icon"]).is_file())
        for name, scale in (("dmg.png", 1), ("dmg@2x.png", 2)):
            header = (bundle_dmg.ART / name).read_bytes()[16:24]
            size = (int.from_bytes(header[:4]), int.from_bytes(header[4:]))
            self.assertEqual(size, tuple(n * scale for n in bundle_dmg.PICTURE))
        self.assertEqual(made["window_rect"][1][0], bundle_dmg.PICTURE[0])
        self.assertEqual(set(made["icon_locations"]), {"CAD Lifeboat.app", "Applications"})


if __name__ == "__main__":
    unittest.main()
