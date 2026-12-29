"""The update line goes into the section that the AppImage format has for it, and nowhere else."""

import pathlib
import struct
import tempfile
import unittest

from appimage_update import UPDATES, write


def image(section=b".upd_info"):
    """A 64-bit ELF start with three sections: none, the update data, and the names."""
    names = b"\0" + section + b"\0.names\0"
    header = bytearray(64)
    header[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", header, 40, 400)
    struct.pack_into("<3H", header, 58, 64, 3, 2)
    body = header + bytes(256) + names
    body = body.ljust(400, b"\x07")
    body += bytes(64)
    body += struct.pack("<2I4Q", 1, 1, 0, 0, 64, 256).ljust(64, b"\0")
    body += struct.pack("<2I4Q", len(section) + 2, 3, 0, 0, 320, len(names)).ljust(64, b"\0")
    return bytes(body) + b"payload"


class UpdateLineTests(unittest.TestCase):
    def put(self, data):
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "x.AppImage"
            path.write_bytes(data)
            write(path)
            return path.read_bytes()

    def test_only_the_section_changes(self):
        before = image()
        after = self.put(before)
        self.assertEqual(after[64:320], UPDATES.ljust(256, b"\0"))
        self.assertEqual(after[:64] + after[320:], before[:64] + before[320:])

    def test_no_room_or_no_appimage_is_an_error(self):
        for data in (image(b".upd_none"), b"MZ" + bytes(100)):
            with self.assertRaises(ValueError):
                self.put(data)


if __name__ == "__main__":
    unittest.main()
