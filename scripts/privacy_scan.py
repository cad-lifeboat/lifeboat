#!/usr/bin/env python3
"""Check that no private name is in the tracked files or in a commit message.

Usage: privacy_scan.py [REPOSITORY]   (default: the current folder)
       privacy_scan.py --pre-push       (the pre-push hook: reads git's ref lines on stdin)
       privacy_scan.py --assets PATH...  (installers and other release files before upload; folders too)

Lists the tracked text files and the commits (by id) whose message has a banned word, and
exits 1 when there is any; 0 when the repository is clean; 2 when git itself fails or the word
list is missing. It never prints the words.

The words are not in this repository, and the scan runs only on the maintainer's computer, not in
CI. They come from the file ~/.secrets/privacy-scan-words (or the PRIVACY_SCAN_WORDS environment
variable): the first line is one
case-insensitive regular expression ('word|other word'); a line 'third-party: <text>' is the exact
lowercase surroundings of a match inside third-party text compiled into the installers (an ordinary
word there, not a name), and a line 'symbol: <text>' an exact-case form that is two identifiers run
together in a symbol table. Without a list the scan refuses to run (status 2), so a missing list can
never pass as a clean scan.
Every commit reachable from HEAD is checked, with one `git log`.

.githooks/pre-push runs it with --pre-push before every push (turn it on once with
`git config core.hooksPath .githooks`): for each commit being pushed it checks that commit's
tracked files and the messages of every commit reachable from it, and a hit refuses the push.

With --assets it checks the named files instead (each member of a zip too, by name and by
content), so that nothing built for a release can carry a banned word either: run it on the
downloaded installers before uploading them.
"""
import os
from pathlib import Path
import re
import subprocess
import sys
import zipfile

WORDS_ENV = 'PRIVACY_SCAN_WORDS'
WORDS_FILE = Path.home() / '.secrets' / 'privacy-scan-words'


class MissingWords(RuntimeError):
    pass


def load_words():
    """(pattern, third-party contexts, symbol forms) from PRIVACY_SCAN_WORDS or WORDS_FILE.
    Raises MissingWords when neither has a pattern."""
    text = os.environ.get(WORDS_ENV, '').strip()
    if not text and WORDS_FILE.is_file():
        text = WORDS_FILE.read_text(encoding='ascii').strip()
    pattern, third_party, symbols = None, [], []
    for line in (line.strip() for line in text.splitlines()):
        if line.startswith('third-party: '):
            third_party.append(line[len('third-party: '):].encode('ascii'))
        elif line.startswith('symbol: '):
            symbols.append(line[len('symbol: '):].encode('ascii'))
        elif line and pattern is None:
            pattern = line
    if not pattern:
        raise MissingWords('The privacy scan has no word list: create %s (or set %s).' % (WORDS_FILE, WORDS_ENV))
    re.compile(pattern)
    return pattern, third_party, symbols


def load_pattern():
    return load_words()[0]


class GitError(Exception):
    pass


def git(repository, *args, allowed=(0,)):
    result = subprocess.run(['git', '-C', str(repository)] + list(args), stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE)
    if result.returncode not in allowed:
        raise GitError('git %s failed (%d): %s' % (args[0], result.returncode,
                                                   result.stderr.decode('utf-8', 'replace').strip()))
    return result


def bad_files(repository, pattern=None, rev=None):
    """Tracked text files that contain the pattern (case-insensitive), as git names them: in the
    working tree, or in commit `rev`."""
    pattern = pattern or load_pattern()
    # git grep: 0 = matches, 1 = none, anything else = an error.
    result = git(repository, '-c', 'core.quotePath=false', 'grep', '-IilE', pattern,
                 *([rev, '--'] if rev else []), allowed=(0, 1))
    names = result.stdout.decode('utf-8', 'replace').splitlines()
    return [name[len(rev) + 1:] if rev and name.startswith(rev + ':') else name for name in names]


def bad_commits(repository, pattern=None, rev='HEAD'):
    """Ids of the commits reachable from `rev` whose message contains the pattern."""
    pattern = pattern or load_pattern()
    if git(repository, 'rev-parse', '--verify', '-q', rev, allowed=(0, 1)).returncode:
        return []  # no commits yet
    log = git(repository, 'log', '--format=%H%x00%B%x00', rev, '--').stdout.decode('utf-8', 'replace')
    fields = log.split('\0')
    words = re.compile(pattern, re.IGNORECASE)
    return [commit.strip() for commit, message in zip(fields[0::2], fields[1::2]) if words.search(message)]


def expand(paths):
    """Files, with each folder replaced by the files under it (sorted)."""
    for path in map(Path, paths):
        if path.is_dir():
            yield from sorted(p for p in path.rglob('*') if p.is_file() and not p.is_symlink())
        else:
            yield path


def real_matches(data, pattern=None):
    """Matches of the pattern in data, leaving out those inside a known third-party context."""
    words, third_party, symbols = load_words()
    pattern = pattern or words
    for match in re.compile(pattern.encode('ascii'), re.IGNORECASE).finditer(data):
        if match.group(0) in symbols:
            continue
        window = data[max(0, match.start() - 64):match.end() + 64].lower()
        if not any(known in window for known in third_party):
            yield match


def where(data, pattern=None, limit=10):
    """'word #k at byte n: <surroundings>' for each match in data (up to limit, '; '-joined),
    with the matched word masked, so a name can be told from third-party text without printing it."""
    pattern = pattern or load_pattern()
    alternatives = pattern.split('|')

    words = re.compile(pattern, re.IGNORECASE)

    def printable(chunk):
        return words.sub('[...]', ''.join(chr(c) if 32 <= c < 127 else '.' for c in chunk))

    found = []
    for match in real_matches(data, pattern):
        if len(found) == limit:
            found.append('...')
            break
        context = '%s[...]%s' % (printable(data[max(0, match.start() - 40):match.start()]),
                                 printable(data[match.end():match.end() + 40]))
        number = next((n for n, alt in enumerate(alternatives, 1)
                       if re.fullmatch(alt.encode('ascii'), match.group(0), re.IGNORECASE)), '?')
        found.append('word #%s at byte %d: %s' % (number, match.start(), context))
    return '; '.join(found) or None


def bad_assets(paths, pattern=None):
    """The files (and 'zip!member' for zip members) whose name or content has the pattern.
    A folder stands for every file under it. Raises OSError when a file cannot be read,
    MissingWords without a word list."""
    pattern = pattern or load_pattern()
    words = re.compile(pattern.encode('ascii'), re.IGNORECASE)
    found = []
    for path in expand(paths):
        data = path.read_bytes()
        if words.search(path.name.encode('utf-8')) or next(real_matches(data, pattern), None):
            found.append(str(path))
        if zipfile.is_zipfile(str(path)):
            try:
                with zipfile.ZipFile(str(path)) as archive:
                    for member in archive.namelist():
                        if words.search(member.encode('utf-8')) or next(real_matches(archive.read(member), pattern), None):
                            found.append('%s!%s' % (path, member))
            except zipfile.BadZipFile as error:
                raise OSError('%s is not a readable zip: %s' % (path, error))
    return found


def main_assets(paths):
    if not paths:
        print('error: --assets needs at least one file.')
        return 2
    try:
        found = bad_assets(paths)
    except OSError as error:
        print('error: The privacy scan could not run: %s' % error)
        return 2
    for name in found:
        path = Path(name.split('!')[0])
        detail = where(path.read_bytes()) if '!' not in name and path.is_file() else None
        print('%s%s' % (name, ' (%s)' % detail if detail else ''))
    if found:
        print('error: A banned word is in the release %s listed above. Do not upload %s.'
              % (('file', 'it') if len(found) == 1 else ('files', 'them')))
        return 1
    count = len(list(expand(paths)))
    print('Privacy scan: no banned word in the %s.'
          % ('release file' if count == 1 else '%d release files' % count))
    return 0


def report(files, commits, where=''):
    """Prints what was found; True when anything was."""
    for name in files:
        print(name)
    if files:
        print('error: The %s listed above%s %s a banned word. Remove it before pushing.'
              % ('file' if len(files) == 1 else '%d files' % len(files), where,
                 'contains' if len(files) == 1 else 'contain'))
    for commit in commits:
        print(commit)
    if commits:
        print('error: The %s listed above %s a banned word in %s message.'
              % ('commit' if len(commits) == 1 else '%d commits' % len(commits),
                 'has' if len(commits) == 1 else 'have', 'its' if len(commits) == 1 else 'their'))
    return bool(files or commits)


def main_pre_push(lines, repository='.'):
    """git's pre-push input: '<local ref> <local id> <remote ref> <remote id>' per line."""
    revs = []
    for line in lines:
        fields = line.split()
        if len(fields) == 4 and fields[1].strip('0') and fields[1] not in revs:
            revs.append(fields[1])  # an all-zero id deletes the remote ref: nothing to check
    found = False
    for rev in revs:
        found |= report(bad_files(repository, rev=rev), bad_commits(repository, rev=rev),
                        ' (in %s)' % rev[:12])
    if found:
        print('error: Push refused by the privacy scan.')
        return 1
    print('Privacy scan: no banned word in what is being pushed.')
    return 0


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    try:
        load_words()
    except (MissingWords, OSError, re.error) as error:
        print('error: %s' % error)
        return 2
    if argv[:1] == ['--assets']:
        return main_assets(argv[1:])
    try:
        if argv[:1] == ['--pre-push']:
            return main_pre_push(sys.stdin.read().splitlines())
        repository = argv[0] if argv else '.'
        files, commits = bad_files(repository), bad_commits(repository)
    except (GitError, OSError) as error:
        print('error: The privacy scan could not run: %s' % error)
        return 2
    if not report(files, commits):
        print('Privacy scan: no banned word in the tracked files or the commit messages.')
        return 0
    return 1


if __name__ == '__main__':
    sys.exit(main())
