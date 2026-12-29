"""Tell an AppImage where its updates are: python3 scripts/appimage_update.py FILE.AppImage

Update tools such as AppImageUpdate read this line and load only what changed.
"""

import pathlib
import struct
import sys

UPDATES = b"gh-releases-zsync|cad-lifeboat|lifeboat|latest|CAD.Lifeboat_*_amd64.AppImage.zsync"


def room(data):
    """Where the AppImage format keeps the line: the .upd_info section of its 64-bit ELF start."""
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("Not a 64-bit AppImage")
    table, = struct.unpack_from("<Q", data, 40)
    size, count, names = struct.unpack_from("<3H", data, 58)

    def section(index):
        return struct.unpack_from("<2I4Q", data, table + index * size)

    text = section(names)[4]
    for index in range(count):
        name, _, _, _, offset, length = section(index)
        start = text + name
        if data[start:data.index(b"\0", start)] == b".upd_info":
            return offset, length
    raise ValueError("The AppImage has no room for update data")


def write(path):
    data = bytearray(path.read_bytes())
    offset, length = room(data)
    if len(UPDATES) >= length:
        raise ValueError("The update data is too long")
    data[offset:offset + length] = UPDATES.ljust(length, b"\0")
    path.write_bytes(data)


if __name__ == "__main__":
    write(pathlib.Path(sys.argv[1]))
