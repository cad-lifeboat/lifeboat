"""Check documented commands and local links without executing release actions."""
import argparse
import contextlib
import importlib.util
import io
import json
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
    return [root / 'README.md', *sorted((root / 'docs').glob('*.md')),
            *sorted((root / 'crates').glob('*/README.md')), newest]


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

    def test_job_wire_fields(self):
        source = (ROOT / 'crates/lifeboat-core/src/jobs.rs').read_text()
        doc = (ROOT / 'docs/job-protocol.md').read_text()
        examples = [json.loads(block) for block in re.findall(r'```json\n(.*?)```', doc, re.S)]
        self.assertEqual(len(examples), 3)
        agent, job, status = examples
        heartbeat = source.split('let value = json!({', 1)[1].split('});', 1)[0]
        self.assertEqual(set(agent), set(re.findall(r'"(\w+)"\s*:', heartbeat)))
        initializer = source.split('impl Status {', 1)[1].split('pub fn value', 1)[0]
        self.assertEqual(set(status), set(re.findall(r'value.insert\("(\w+)"', initializer)))
        allowed = source.split('!key.starts_with("x-")', 1)[1].split('.contains', 1)[0]
        fields = set(re.findall(r'"(\w+)"', allowed))
        table = set(re.findall(r'^\| `(\w+)` \|', doc, re.M))
        self.assertEqual(fields, fields & table)
        self.assertLessEqual(set(job), fields)
        for field in agent['features']:
            features = source.split('pub const FEATURES', 1)[1].split('];', 1)[0]
            self.assertIn('"' + field + '"', features)
        self.assertEqual(set(agent['features']), set(re.findall(r'"(\w+)"', features)))

    def test_cli_flags_and_events(self):
        doc = (ROOT / 'docs/cli.md').read_text()
        cli = (ROOT / 'crates/onshape-export/src/bin/onshape-export.rs').read_text()
        parser = cli.split('fn parse_args', 1)[1].split('fn prepare_output', 1)[0]
        flags = set(re.findall(r'"(-{1,2}[a-zA-Z][a-z-]*)"', parser))
        documented = set(re.findall(r'(?<![\w-])(-{1,2}[a-zA-Z][a-z-]*)',
                                    doc))
        self.assertEqual(flags, documented)
        library = (ROOT / 'crates/onshape-export/src/lib.rs').read_text()
        events = library.split('pub enum Event {', 1)[1].split('/// Prepare', 1)[0]
        # Never printed, so not documented for readers of the command line's output.
        hidden = r'    ///[^\n]*(?:never sent to the caller|command line leaves it out)[^\n]*\n(?:    ///[^\n]*\n)*    (\w+)'
        not_printed = set(re.findall(hidden, events))
        self.assertEqual(not_printed, {'Waiting', 'LongBreak', 'Idle', 'Overview', 'Now', 'Held', 'BrowserOpened', 'Limits'})
        self.assertRegex(cli, r'if matches!\(&e, Event::Overview\(_\) \| Event::Now\(_\)\) \{\s+return;')
        rows = dict(re.findall(r'^\| `(\w+)` \| (.*?) \|$',
                               doc.split('## JSON output', 1)[1].split('Texts, paths', 1)[0], re.M))
        expected = set()
        for name, body in re.findall(r'^    (\w+)(?: \{(.*?)\n    \}|\([^\n]*\))?,', events, re.M | re.S):
            if name in not_printed:
                continue
            name = re.sub(r'(?<!^)(?=[A-Z])', '_', name).lower()
            expected.add(name)
            self.assertIn(name, rows)
            fields = set(re.findall(r'(\w+):(?!:)', body))
            if name == 'error':
                # The CLI adapts library errors without changing the app's Event schema.
                error_line = cli.split('fn json_event', 1)[1].split('struct CliError', 1)[0]
                fields = set(re.findall(r'"(\w+)":', error_line)) - {'type'}
            if name == 'finished':
                adapter = cli.split('fn finished_line', 1)[1].split('struct CliError', 1)[0]
                fields.update(re.findall(r'value\["(\w+)"\]', adapter))
            self.assertEqual(set(re.findall(r'`(\w+)`', rows[name])), fields)
        self.assertEqual(expected, set(rows))

    def test_cli_reason_codes_and_exit_codes(self):
        doc = (ROOT / 'docs/cli.md').read_text()
        cli = (ROOT / 'crates/onshape-export/src/bin/onshape-export.rs').read_text()
        production = cli.split('#[cfg(test)]', 1)[0]
        reasons = set(re.findall(r'CliError::new\(\s*"(\w+)"', production))
        reasons.update(re.findall(r'"(export_error|output_closed|output_error|internal_error)"',
                                  production))
        table = doc.split('## Error reasons', 1)[1]
        self.assertEqual(reasons, set(re.findall(r'^\| `(\w+)` \|', table, re.M)))
        help_text = cli.split('const HELP:', 1)[1].split('#[derive', 1)[0]
        codes = set(re.findall(r'(?<!\d)(0|1|2|3|4|5|130) (?=[a-z])', help_text))
        self.assertEqual(codes, set(re.findall(r'^\| (\d+) \|', doc, re.M)))

    def test_job_limits_and_retry_contract(self):
        source = (ROOT / 'crates/lifeboat-core/src/jobs.rs').read_text()
        doc = (ROOT / 'docs/job-protocol.md').read_text()
        maximum = re.search(r'const MAX_DOCUMENTS: usize = (\d+);', source)[1]
        self.assertIn(f'1 to {maximum} Onshape links', doc)
        self.assertIn('MAX_JOB_BYTES: usize = 1024 * 1024;', source)
        self.assertIn('at most 1 MiB', doc)
        retry = source.split('fn read_submission_with', 1)[1].split('fn parse_job_bytes', 1)[0]
        self.assertIn('for attempt in 0..=3', retry)
        self.assertIn('attempt < 3', retry)
        self.assertIn('up to three retries, 100 ms apart', doc)
        claim = source.split('let parsed = read_submission_with', 1)[1].split('let job =', 1)[0]
        self.assertIn('Duration::from_millis(100)', claim)

    def test_crate_readmes_are_checked(self):
        self.assertIn(ROOT / 'crates/onshape-export/README.md', documents(ROOT))

    def test_documented_app_labels_and_paths(self):
        readme = (ROOT / 'README.md').read_text()
        html = (ROOT / 'ui/index.html').read_text()
        js = (ROOT / 'ui/app.js').read_text()
        for label in ('Fusion', 'Onshape', 'Install', 'Save into', 'Choose where to save…',
                      'Start export', 'Stop', 'Resume', 'Open the folder',
                      'Forget my Onshape sign-in'):
            with self.subTest(label=label):
                self.assertIn('**' + label + '**', readme)
                self.assertIn(label, html + js)
        app = (ROOT / 'app/src/onshape.rs').read_text()
        library = (ROOT / 'crates/onshape-export/src/lib.rs').read_text()
        library += (ROOT / 'crates/onshape-export/src/run_log.rs').read_text()
        for filename, source in (('.onshape-export-state.json', app),
                                 ('lifeboat-onshape.log', library)):
            self.assertIn('"' + filename + '"', source)
            self.assertIn('`' + filename + '`', readme)
        config = json.loads((ROOT / 'app/tauri.conf.json').read_text())
        self.assertTrue(config['app']['windows'][0]['zoomHotkeysEnabled'])
        self.assertEqual(config['mainBinaryName'], 'lifeboat')
        self.assertEqual(config['bundle']['windows']['nsis']['installMode'], 'currentUser')
        for doc in ('README.md', 'docs/first-run.md'):
            self.assertIn('CAD.Lifeboat_<version>_universal.dmg', (ROOT / doc).read_text())
            self.assertIn('CAD.Lifeboat_<version>_x64-setup.exe', (ROOT / doc).read_text())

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
