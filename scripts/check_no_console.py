#!/usr/bin/env python3
"""Every program the app starts on Windows must be started without a console window.

A start passes when it goes through helper_output (which sets the flag), sets creation_flags
itself, or names a program that only exists on macOS or Linux. The browser is a window of its own.
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FOLDERS = ("app/src", "crates/lifeboat-core/src", "crates/onshape-export/src")
START = re.compile(r"\bCommand::new\(\s*([^)]*)")
NOT_WINDOWS = re.compile(r'"(?:/|systemd-inhibit"|ps")')


def tests_start(text):
    """Where the file's own test modules begin (they are last in every file)."""
    found = re.search(r"^#\[cfg\(test\)\]\s*(?:pub(?:\(crate\))? )?mod \w+ \{", text, re.M)
    return found.start() if found else len(text)


def problems(text):
    """Line numbers of starts that could flash a console window."""
    found = []
    for start in START.finditer(text, 0, tests_start(text)):
        before = text[max(0, start.start() - 120):start.start()]
        after = text[start.end():start.end() + 500]
        safe = (
            re.search(r"helper_output(?:_timeout)?\(\s*(?:&mut )?(?:std::process::)?$", before)
            or "creation_flags(" in after
            or NOT_WINDOWS.match(start[1])
            or start[1] == "exe"  # the browser
        )
        if not safe:
            found.append(text.count("\n", 0, start.start()) + 1)
    return found


def main():
    bad = 0
    for folder in FOLDERS:
        for path in sorted((ROOT / folder).rglob("*.rs")):
            if path.stem.endswith("tests"):
                continue
            for line in problems(path.read_text(encoding="utf-8")):
                bad += 1
                print(f"{path.relative_to(ROOT)}:{line}: may flash a console window on Windows")
    print(f"Console window check: {bad} hits")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
