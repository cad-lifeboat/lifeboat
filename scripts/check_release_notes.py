"""Lint release-note fragments in docs/release-notes/unreleased.

Each fragment is exactly one nonempty bullet line that passes the serial-comma
rule and holds no local path, no email address, and no Onshape document URL.
Prints one line per bad file (the file name only, never its text).
"""
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from check_serial_commas import findings  # noqa: E402

DEFAULT_DIR = pathlib.Path(__file__).resolve().parents[1] / 'docs' / 'release-notes' / 'unreleased'
FORBIDDEN = re.compile(
    r"[\w.+-]+@[\w-]+\.[\w.-]+"                      # email address
    r"|https?://[^\s)]*onshape\.com/documents"       # Onshape document URL
    r"|(?<![\w.])/(?:home|Users|var|tmp|private|root|mnt|opt|etc)/"  # POSIX local path
    r"|~/"                                           # home-relative path
    r"|\b[A-Za-z]:[\\/]"                             # Windows drive path
    r"|\\\\[\w.-]+\\",                               # UNC path
    re.IGNORECASE,
)


def problem(path):
    """Return a short reason code for a bad fragment, or None."""
    try:
        text = path.read_text(encoding='utf-8')
    except (OSError, UnicodeDecodeError):
        return 'unreadable'
    lines = text.splitlines()
    if len(lines) != 1 or not lines[0].startswith('- ') or not lines[0][2:].strip():
        return 'shape'
    if FORBIDDEN.search(text):
        return 'private'
    if any(True for _ in findings(text)):
        return 'serial-comma'
    return None


def check(directory):
    bad = []
    for path in sorted(pathlib.Path(directory).glob('*.md')):
        reason = problem(path)
        if reason:
            bad.append((path.name, reason))
    return bad


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    directory = argv[0] if argv else DEFAULT_DIR
    bad = check(directory)
    for name, reason in bad:
        print('%s: %s' % (name, reason))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
