"""Draw the installer pictures again from app/installer/art/*.svg: python3 scripts/installer_art.py CHROME

Needs Pillow, the Open Sans font, and Chrome. The pictures are in the repository, so a build needs none of them.
"""

import pathlib
import subprocess
import sys
import tempfile

from PIL import Image

ART = pathlib.Path(__file__).resolve().parent.parent / "app" / "installer" / "art"
# Name, size, scale, file.
PICTURES = [
    ("dmg", (660, 440), 1, "dmg.png"),
    ("dmg", (660, 440), 2, "dmg@2x.png"),
    ("sidebar", (164, 314), 1, "sidebar.bmp"),
    ("header", (150, 57), 1, "header.bmp"),
]


def main(chrome):
    with tempfile.TemporaryDirectory() as temporary:
        for name, (width, height), scale, file in PICTURES:
            page = pathlib.Path(temporary) / "page.html"
            page.write_text(
                "<!doctype html><meta charset=utf-8><style>*{margin:0}svg{display:block}</style>"
                + (ART / f"{name}.svg").read_text()
            )
            shot = pathlib.Path(temporary) / "shot.png"
            # A window of a browser has a smallest width, so take a large one and cut it.
            subprocess.run(
                [chrome, "--headless", "--no-sandbox", "--hide-scrollbars", f"--force-device-scale-factor={scale}",
                 "--window-size=1000,800", f"--screenshot={shot}", page.as_uri()],
                check=True, capture_output=True,
            )
            picture = Image.open(shot).convert("RGB").crop((0, 0, width * scale, height * scale))
            picture.save(ART / file, dpi=(72 * scale, 72 * scale))


if __name__ == "__main__":
    main(sys.argv[1])
