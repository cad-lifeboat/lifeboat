"""Check documented commands and local links without executing release actions."""
import argparse
import contextlib
import importlib.util
import io
from pathlib import Path
import re
import shlex
import tomllib
import unittest
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]


def documents(root):
    notes = list((root / 'docs/release-notes').glob('v*.md'))
    newest = max(notes, key=lambda p: tuple(map(int, p.stem[1:].split('.'))))
    return [root / 'README.md', *sorted((root / 'docs').glob('*.md')), newest]


def commands(text):
    # Both inline code and fenced shell examples; keep wrapped commands together.
    for match in re.finditer(r'(`+)(.*?)\1', text, re.S):
        code = match.group(2).replace('\\\n', ' ')
        examples = code.splitlines() if len(match.group(1)) >= 3 else [code]
        for example in examples:
            command = re.search(r'\b(python3\s+scripts/|cargo\s+)', example)
            if command:
                value = example[command.start():].split(';', 1)[0]
                # Brackets mark optional arguments, not shell syntax.
                yield shlex.split(value.replace('[', '').replace(']', ''))


def python_command(root, words):
    path = root / words[1]
    if not path.is_file():
        raise ValueError(f'missing script: {words[1]}')
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    if not hasattr(module, 'build_parser'):
        if words[2:]:
            raise ValueError(f'{words[1]} needs a build_parser() for argument validation')
        return
    parser = module.build_parser()
    # Disable argparse abbreviations so a removed flag cannot pass as a prefix.
    def exact(p):
        p.allow_abbrev = False
        for action in p._actions:
            if isinstance(action, argparse._SubParsersAction):
                for child in action.choices.values():
                    exact(child)
    exact(parser)
    with contextlib.redirect_stderr(io.StringIO()) as errors:
        try:
            parser.parse_args(words[2:])
        except SystemExit as error:
            raise ValueError(errors.getvalue().strip()) from error


def cargo_command(root, words):
    # Cargo's built-in commands are stable. Project commands come from aliases.
    builtins = set('build check clean doc fetch fix generate-lockfile help init install locate-project login logout metadata new owner package publish read-manifest remove report run rustc rustdoc search test tree uninstall update vendor verify-project version yank add bench'.split())
    aliases = {}
    for name in ('.cargo/config', '.cargo/config.toml'):
        path = root / name
        if path.exists():
            aliases.update(tomllib.loads(path.read_text()).get('alias', {}))
    if len(words) < 2 or words[1] not in builtins | aliases.keys():
        raise ValueError(f'unknown Cargo command: {words[1:2]}')
    workspace = tomllib.loads((root / 'Cargo.toml').read_text())
    packages = {tomllib.loads((root / member / 'Cargo.toml').read_text())['package']['name']
                for member in workspace['workspace']['members']}
    # Validate the public flags used by documented build and test commands.
    flags = set('--package -p --manifest-path --workspace --exclude --lib --bin --bins --example --examples --test --tests --bench --benches --all-targets --all-features --no-default-features --features -F --target --target-dir --release --profile --jobs -j --locked --offline --frozen --verbose -v --quiet -q --color --config --help -h --version -V --no-fail-fast --no-run --doc --message-format --timings'.split())
    for i, word in enumerate(words):
        if word == '--':
            break  # Remaining flags belong to the test binary or rustc.
        if word.startswith('-') and word.split('=', 1)[0] not in flags:
            raise ValueError(f'unknown Cargo flag: {word}')
        if word in ('-p', '--package'):
            if i + 1 == len(words) or words[i + 1] not in packages:
                raise ValueError(f'unknown Cargo package after {word}')
        if word.startswith('--package=') and word.split('=', 1)[1] not in packages:
            raise ValueError(f'unknown Cargo package: {word}')
        if word == '--manifest-path':
            if i + 1 == len(words) or not (root / words[i + 1]).is_file():
                raise ValueError('missing Cargo manifest')


def anchors(text):
    result, counts = set(), {}
    text = re.sub(r'^```.*?^```[^\n]*', '', text, flags=re.M | re.S)
    for heading in re.findall(r'^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$', text, re.M):
        heading = re.sub(r'\[([^]]+)\]\([^)]*\)', r'\1', heading)
        slug = re.sub(r'[^\w\- ]', '', heading.lower()).replace(' ', '-')
        count = counts.get(slug, 0)
        counts[slug] = count + 1
        result.add(f'{slug}-{count}' if count else slug)
    result.update(re.findall(r'(?:id|name)=["\']([^"\']+)["\']', text))
    return result


def links(text):
    text = re.sub(r'(`+).*?\1', '', text, flags=re.S)
    definitions = dict((label.lower(), url) for label, url in
                       re.findall(r'^\s*\[([^]]+)\]:\s*<?([^\s>]+)>?', text, re.M))
    yield from re.findall(r'!?\[[^]]*\]\(<?([^\s)>]+)>?(?:\s+["\'][^\n]*?["\'])?\)', text)
    for label, ref in re.findall(r'!?\[([^]]+)\]\[([^]]*)\]', text):
        key = (ref or label).lower()
        if key not in definitions:
            raise ValueError(f'undefined link reference: {key}')
        yield definitions[key]
    yield from definitions.values()
    yield from re.findall(r'(?:href|src)=["\']([^"\']+)["\']', text)
    shortcut_text = re.sub(r'!?\[[^]]*\]\[[^]]*\]', '', text)
    for label in re.findall(r'(?<!!)\[([^]\n]+)\](?![(:\[])', shortcut_text):
        if label.lower() in definitions:
            yield definitions[label.lower()]


def check_link(doc, url):
    parsed = urlsplit(url)
    if parsed.scheme or parsed.netloc:
        return
    target = doc.parent / unquote(parsed.path) if parsed.path else doc
    if not target.is_file():
        raise ValueError(f'missing link target: {url}')
    if parsed.fragment and unquote(parsed.fragment) not in anchors(target.read_text()):
        raise ValueError(f'missing link anchor: {url}')


class DocsDriftTests(unittest.TestCase):
    def test_documented_commands_and_links(self):
        for doc in documents(ROOT):
            text = doc.read_text()
            for words in commands(text):
                with self.subTest(doc=str(doc.relative_to(ROOT)), command=words):
                    (python_command if words[0] == 'python3' else cargo_command)(ROOT, words)
            for url in links(text):
                with self.subTest(doc=str(doc.relative_to(ROOT)), link=url):
                    check_link(doc, url)

    def test_rejects_stale_commands(self):
        for command in ('python3 scripts/missing.py',
                        'python3 scripts/release.py missing',
                        'python3 scripts/release.py check --missing',
                        'cargo missing', 'cargo test -p missing', 'cargo test --missing'):
            words = shlex.split(command)
            with self.subTest(command=command), self.assertRaises(ValueError):
                (python_command if words[0] == 'python3' else cargo_command)(ROOT, words)

    def test_wrapped_and_fenced_commands(self):
        text = '`python3 scripts/release.py prepare --tag vX.Y.Z\n--source installers --output release`\n```sh\ncargo test -p lifeboat-core\n```'
        self.assertEqual(len(list(commands(text))), 2)
        self.assertIn('--source', list(commands(text))[0])
        self.assertEqual(list(commands('```sh\ncargo test -p lifeboat-core\ncargo check\n```')),
                         [['cargo', 'test', '-p', 'lifeboat-core'], ['cargo', 'check']])

    def test_links_and_duplicate_anchors(self):
        self.assertEqual(anchors('# Hello!\n## Hello!\n'), {'hello', 'hello-1'})
        self.assertEqual(list(links('[x][ref]\n[ref]: README.md#using-it')), ['README.md#using-it'] * 2)
        for url in ('missing.md', 'README.md#missing-anchor'):
            with self.subTest(url=url), self.assertRaises(ValueError):
                check_link(ROOT / 'README.md', url)


if __name__ == '__main__':
    unittest.main()
