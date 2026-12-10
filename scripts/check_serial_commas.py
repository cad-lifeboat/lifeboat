"""Conservative serial-comma lint for shipped prose and source literals.

A comma followed by a short item and an unpunctuated conjunction is ambiguous.
Rewrite clauses that trigger this rule as short sentences. Released notes are frozen.
"""
import pathlib
import re
import subprocess
import sys

# Quoted third-party exceptions only: (path, exact text): one-line reason.
ALLOWLIST = {}
# Notes for versions already released stay as published. New release notes are checked.
RELEASED_NOTES = {'docs/release-notes/v0.1.4.md', 'docs/release-notes/v0.1.5.md', 'docs/release-notes/v0.1.6.md'}
PATTERN = re.compile(r",[ \t]+([^,.;:!?\n(){}=<>\"']{1,65}?)\s+(and|or)\s+([^\s,.;:!?]+)")


def findings(text):
    # Join wrapped prose, but preserve source line numbers and paragraph boundaries.
    wrapped = re.sub(r"(?<=\S)\n(?=[a-z])", " ", text)
    for match in PATTERN.finditer(wrapped):
        item = match.group(1)
        # Clause openings and verbs distinguish common non-list commas.
        clause = re.match(r"(?:it|its|the |then |so |with |without |including |from |used |or |changing |in |starts |keeping |a bad |Chrome |CAD |open |quit |install |2 invalid |rejecting )", item)
        if len(item.split()) <= 6 and not clause:
            yield text.count("\n", 0, match.start()) + 1, match.group(0)


def main():
    root = pathlib.Path(__file__).resolve().parents[1]
    paths = subprocess.check_output(['git', 'ls-files', '--cached', '--others', '--exclude-standard'], cwd=root, text=True).splitlines()
    count = 0
    for name in sorted(set(paths)):
        path = pathlib.Path(name)
        if (path.suffix not in {'.md', '.rs', '.js', '.html', '.py', '.cjs'}
                or name in RELEASED_NOTES or name.startswith('.lane/')
                or name in {'COMMIT_MSG.txt', 'scripts/check_serial_commas.py'} or 'test' in path.stem):
            continue
        text = (root / path).read_text(encoding='utf-8')
        for line, phrase in findings(text):
            if (name, phrase) in ALLOWLIST:
                continue
            count += 1
            print(f'{name}:{line}: possible missing serial comma: {phrase}')
    print(f'Serial comma check: {count} hits')
    return bool(count)


if __name__ == '__main__':
    sys.exit(main())
