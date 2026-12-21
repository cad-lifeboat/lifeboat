"""Check that tracked Rust files are rustfmt-formatted, without cargo.

Usage: check_rust_format.py [file.rs ...]   (default: every tracked .rs file)
Prints one line per unformatted file and exits 1 if there are any.
"""
import os
import pathlib
import re
import subprocess
import sys

DIFF_LINE = re.compile(r"^Diff in (.+?)(?::\d+)?:?$", re.M)


def unformatted(files, rustfmt="rustfmt"):
    """Return the sorted unformatted paths and an error text (empty if none)."""
    if not files:
        return [], ""
    proc = subprocess.run(
        [rustfmt, "--edition", "2021", "--check", *files],
        capture_output=True, text=True,
    )
    if proc.returncode == 0:
        return [], ""
    found = sorted({m.group(1) for m in DIFF_LINE.finditer(proc.stdout)})
    if found:
        return found, ""
    return [], (proc.stderr or proc.stdout).strip() or f"{rustfmt} exited {proc.returncode}"


def tracked_rust_files(root):
    out = subprocess.check_output(["git", "ls-files", "*.rs"], cwd=root, text=True)
    return [name for name in out.splitlines() if (root / name).is_file()]


def main(argv):
    root = pathlib.Path(__file__).resolve().parents[1]
    files = argv or tracked_rust_files(root)
    try:
        bad, error = unformatted(files, os.environ.get("RUSTFMT", "rustfmt"))
    except FileNotFoundError:
        print("rustfmt not found on PATH", file=sys.stderr)
        return 2
    for name in bad:
        print(f"{name}: not formatted")
    if error:
        print(f"rustfmt failed: {error}", file=sys.stderr)
        return 1
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
