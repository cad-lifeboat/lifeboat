"""Release regression checks, run by CI without building the app."""

import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import subprocess
import sys
from unittest.mock import patch

from release import add_mac, cask, fetch_draft, LATEST_URL, check, installer_names, prepare, verify, release_notes, update_data, MAC_UNAVAILABLE, new_notes
from check_serial_commas import findings


class CaskTests(unittest.TestCase):
    def test_takes_the_version_and_checksum_of_the_mac_installer(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / 'Casks').mkdir()
            path = root / 'Casks/cad-lifeboat.rb'
            before = (Path(__file__).resolve().parents[1] / 'Casks/cad-lifeboat.rb').read_text()
            path.write_text(before)
            sums = ''.join(f'{str(n) * 64}  {name}\n' for n, name in enumerate(installer_names('9.8.7')))
            cask(root, 'v9.8.7', lambda url: sums.encode())
            text = path.read_text()
            self.assertIn('  version "9.8.7"\n  sha256 "' + '0' * 64 + '"\n', text)
            self.assertEqual(text.splitlines()[3:], before.splitlines()[3:])
            with self.assertRaises(ValueError):
                cask(root, 'v9.8.6', lambda url: sums.encode())
            self.assertEqual(path.read_text(), text)


class NewNotesTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.notes = self.root / 'docs/release-notes'
        self.notes.mkdir(parents=True)
        self.template = (Path(__file__).resolve().parents[1] / 'docs/release-notes/v0.1.7.md').read_text()
        (self.notes / 'v0.1.9.md').write_text('Older notes\n')
        (self.notes / 'v0.1.10.md').write_text(self.template.replace('0.1.7', '0.1.10'))

    def test_scaffold_uses_newest_version_and_standard_sections(self):
        path = new_notes(self.root, '0.2.0', '0.7.0')
        text = path.read_text()
        self.assertEqual(path.name, 'v0.2.0.md')
        self.assertEqual(text.splitlines()[0], 'TODO: Summarize this release.')
        self.assertIn('## Fusion\n', text)
        self.assertIn('**Fusion Bulk Export 0.7.0** is the built-in add-in', text)
        self.assertIn('https://github.com/cad-lifeboat/fusion-bulk-export/releases/tag/v0.7.0', text)
        self.assertEqual(text[text.index('## Download'):],
                         self.template[self.template.index('## Download'):].replace('0.1.7', '0.2.0'))
        self.assertEqual(list(findings(text)), [])

    def test_collects_fragments_in_filename_order_and_removes_only_fragments(self):
        pending = self.notes / 'unreleased'
        pending.mkdir()
        (pending / 'z-last.md').write_text('- Last change.\n')
        (pending / 'a-first.md').write_text('- First change.\n')
        (pending / '.gitkeep').touch()
        original = (self.notes / 'v0.1.10.md').read_text()
        text = new_notes(self.root, '0.2.0').read_text()
        self.assertIn('## Changes\n\n- First change.\n- Last change.\n', text)
        self.assertEqual([p.name for p in pending.iterdir()], ['.gitkeep'])
        self.assertEqual((self.notes / 'v0.1.10.md').read_text(), original)

    def test_invalid_fragments_leave_all_inputs_untouched(self):
        pending = self.notes / 'unreleased'
        pending.mkdir()
        good = pending / 'a-good.md'
        good.write_text('- Keep this change.\n')
        bad = pending / 'z-bad.md'
        for invalid in ('', 'Plain text', '- ', '- First\n- Second', '- First\ncontinued'):
            with self.subTest(invalid=invalid):
                bad.write_text(invalid)
                with self.assertRaises(ValueError):
                    new_notes(self.root, '0.2.0')
                self.assertFalse((self.notes / 'v0.2.0.md').exists())
                self.assertEqual(good.read_text(), '- Keep this change.\n')
                self.assertEqual(bad.read_text(), invalid)

    def test_existing_notes_preserve_pending_fragments(self):
        pending = self.notes / 'unreleased'
        pending.mkdir()
        fragment = pending / 'keep.md'
        fragment.write_text('- Keep this change.\n')
        with self.assertRaises(FileExistsError):
            new_notes(self.root, '0.1.10')
        self.assertTrue(fragment.exists())

    def test_notes_cli_requires_stable_tag_and_collects_fragments(self):
        pending = self.notes / 'unreleased'
        pending.mkdir()
        fragment = pending / 'change.md'
        fragment.write_text('- A change.\n')
        script = Path(__file__).with_name('release.py').resolve()
        for args in ([], ['--tag', '../escape'], ['--tag', '1.2.3'],
                     ['--tag', 'v1.2.3-rc.1']):
            result = subprocess.run([sys.executable, str(script), 'notes', *args],
                                    cwd=self.root, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue(fragment.exists())
        result = subprocess.run([sys.executable, str(script), 'notes',
                                 '--tag', 'v0.2.0', '--fbe', '0.7.0'],
                                cwd=self.root, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('## Changes\n\n- A change.', (self.notes / 'v0.2.0.md').read_text())
        self.assertFalse(fragment.exists())

    def test_optional_fbe_has_placeholder_without_stale_version(self):
        text = new_notes(self.root, '0.2.0').read_text()
        self.assertIn('## Fusion\n\nTODO:', text)
        self.assertIn('## Changes\n\nTODO: Describe changes.', text)
        self.assertNotIn('0.6.1', text)
        self.assertEqual(list(findings(text)), [])

    def test_refuses_overwrite(self):
        path = new_notes(self.root, '0.2.0')
        path.write_text('Keep my edits\n')
        with self.assertRaises(FileExistsError):
            new_notes(self.root, '0.2.0', '0.7.0')
        self.assertEqual(path.read_text(), 'Keep my edits\n')

    def test_invalid_versions_leave_no_file(self):
        before = sorted(self.notes.iterdir())
        for invalid in ('v1.2.3', '1.2', '../escape', '1.2.3-rc.1'):
            with self.subTest(invalid=invalid):
                with self.assertRaises(ValueError):
                    new_notes(self.root, invalid)
                with self.assertRaises(ValueError):
                    new_notes(self.root, '0.2.0', invalid)
        self.assertEqual(sorted(self.notes.iterdir()), before)

    def test_missing_template_sections_leave_no_file(self):
        (self.notes / 'v0.1.10.md').write_text('Incomplete\n## Download\nTable\n')
        with self.assertRaises(ValueError):
            new_notes(self.root, '0.2.0')
        self.assertFalse((self.notes / 'v0.2.0.md').exists())

    def test_cli_does_not_require_matching_workspace_version(self):
        script = Path(__file__).with_name('release.py').resolve()
        result = subprocess.run([sys.executable, str(script), 'new-notes', '0.2.0',
                                 '--fbe', '0.7.0'], cwd=self.root, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.notes / 'v0.2.0.md').is_file())
        result = subprocess.run([sys.executable, str(script), 'new-notes', '0.2.0'],
                                cwd=self.root, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Refusing to overwrite', result.stderr)


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / 'app').mkdir()
        (self.root / 'crates/onshape-export').mkdir(parents=True)
        (self.root / 'Cargo.toml').write_text('[workspace.package]\nversion = "1.2.3"\n')
        (self.root / 'app/tauri.conf.json').write_text(json.dumps({'version': '1.2.3'}))
        (self.root / 'crates/onshape-export/Cargo.toml').write_text('[package]\nversion = "1.2.3"\n')
        notes = self.root / 'docs/release-notes'
        notes.mkdir(parents=True)
        (notes / 'v1.2.3.md').write_text('Release notes\n')

    def installers(self):
        source = self.root / 'installers'
        source.mkdir()
        for name in installer_names('1.2.3'):
            (source / name.replace('CAD.Lifeboat', 'CAD Lifeboat')).write_bytes(name.encode())
        return source

    def test_versions_and_tag_match(self):
        self.assertEqual(check(self.root, 'v1.2.3'), '1.2.3')
        for tag in ('v1.2.4', '1.2.3', 'v1.2.3-rc.1'):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                check(self.root, tag)

    def test_each_version_mismatch_is_rejected(self):
        for relative, content in (
            ('Cargo.toml', '[workspace.package]\nversion = "1.2.4"\n'),
            ('app/tauri.conf.json', '{"version": "1.2.4"}'),
            ('crates/onshape-export/Cargo.toml', '[package]\nversion = "1.2.4"\n'),
        ):
            path = self.root / relative
            original = path.read_text()
            path.write_text(content)
            with self.subTest(path=relative), self.assertRaises(ValueError):
                check(self.root)
            path.write_text(original)

    def test_notes_are_required(self):
        notes = self.root / 'docs/release-notes/v1.2.3.md'
        notes.write_text(' \n')
        with self.assertRaises(ValueError):
            check(self.root, 'v1.2.3')
        notes.unlink()
        with self.assertRaises(ValueError):
            check(self.root, 'v1.2.3')

    def test_notes_quality(self):
        source = self.root / 'crates/lifeboat-core/src/fusion.rs'
        source.parent.mkdir(parents=True)
        source.write_text('pub const BUILTIN_VERSION: &str = "0.7.3";\n')
        notes = self.root / 'docs/release-notes/v1.2.3.md'
        valid = ('Summary\n\n**Fusion Bulk Export 0.7.3** is built in.\n'
                 '## Download\n| Computer | File |\n|---|---|\n'
                 '| Windows | `CAD.Lifeboat_1.2.3_x64-setup.exe` |\n')
        earlier = valid + '\n[details](https://github.com/cad-lifeboat/fusion-bulk-export/releases/tag/v0.7.2)'
        for text in (valid, 'x' * 200 + '\n' + valid, valid + '\n## History\nVersion 0.1.0\n', earlier):
            notes.write_text(text)
            self.assertEqual(check(self.root, 'v1.2.3'), '1.2.3')
        for text, error in (
            (valid + '\nTODO: finish this', 'TODO'),
            (valid + '\ntodo: finish this', 'TODO'),
            ('x' * 201 + '\n' + valid, '200 characters'),
            (valid.replace('0.7.3', '0.7.2'), 'built-in Fusion Bulk Export version'),
            (valid.replace('CAD.Lifeboat_1.2.3_', 'CAD.Lifeboat_1.2.2_'), 'Download table'),
            (valid + '| Linux | [download](https://example.test/v1.2.2/file.deb) |\n', 'Download table'),
        ):
            with self.subTest(text=text):
                notes.write_text(text)
                with self.assertRaisesRegex(ValueError, error):
                    check(self.root, 'v1.2.3')
        # Without a tag, as on a pull request.
        notes.write_text('x' * 201 + '\n' + valid)
        with self.assertRaisesRegex(ValueError, '200 characters'):
            check(self.root)

    def test_five_dotted_installers_and_sha256sums(self):
        source = self.installers()
        output = self.root / 'release'
        prepare(source, output, '1.2.3')
        self.assertEqual(len(list(output.iterdir())), 6)
        lines = (output / 'SHA256SUMS').read_text().splitlines()
        self.assertEqual(len(lines), 5)
        for line in lines:
            digest, name = line.split('  ')
            self.assertTrue(name.startswith('CAD.Lifeboat_1.2.3_'))
            self.assertNotIn(' ', name)
            self.assertEqual(digest, hashlib.sha256((output / name).read_bytes()).hexdigest())

    def test_explicit_missing_mac(self):
        source = self.installers()
        next(source.glob('*.dmg')).unlink()
        prepare(source, self.root / 'release', '1.2.3', allow_missing_mac=True)
        self.assertEqual(len((self.root / 'release/SHA256SUMS').read_text().splitlines()), 4)
        for path in source.iterdir():
            with self.subTest(name=path.name):
                content = path.read_bytes()
                path.unlink()
                with self.assertRaises(ValueError):
                    prepare(source, self.root / 'invalid', '1.2.3', allow_missing_mac=True)
                path.write_bytes(content)

    def test_flag_also_accepts_complete_release(self):
        prepare(self.installers(), self.root / 'release', '1.2.3', allow_missing_mac=True)

    def test_missing_mac_notes(self):
        notes = 'Release notes\n| Mac (Apple silicon or Intel) | `installer.dmg` |\n'
        self.assertEqual(release_notes(notes), notes)
        self.assertIn(MAC_UNAVAILABLE, release_notes(notes, True))
        self.assertNotIn('`installer.dmg`', release_notes(notes, True))
        with self.assertRaises(ValueError):
            release_notes('No table', True)

    def test_named_mac_fallback(self):
        notes = '| Mac | installer.dmg |'
        result = release_notes(notes, True, 'v1.2.0', 'v1.2.3')
        self.assertIn("use v1.2.0's .dmg", result)
        self.assertEqual(list(findings(result)), [])
        for tag in ('v1.2.3', 'v1.2.4', '1.2.0', 'v1.2.0-rc.1'):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release_notes(notes, True, tag, 'v1.2.3')

    def test_missing_extra_or_wrong_version_installer_is_rejected(self):
        source = self.installers()
        extra = source / 'extra.dmg'
        extra.write_bytes(b'extra')
        with self.assertRaises(ValueError):
            prepare(source, self.root / 'release', '1.2.3')
        extra.unlink()
        with self.assertRaises(ValueError):
            prepare(source, self.root / 'release', '1.2.4')
        next(source.glob('*.dmg')).unlink()
        with self.assertRaises(ValueError):
            prepare(source, self.root / 'release', '1.2.3')


class VerifyTests(unittest.TestCase):
    setUp = ReleaseTests.setUp

    def canned(self, tag='v1.2.3', names=None, body='Release notes\nmore', sums=None, draft=False, updates=True):
        names = installer_names('1.2.3') if names is None else names
        files = {n: n.encode() for n in names}
        if sums is None:
            sums = ''.join(f'{hashlib.sha256(c).hexdigest()}  {n}\n' for n, c in files.items())
        if updates:
            files[update_data('1.2.3')] = b'update data'
        base = 'https://example.test/'
        assets = [{'name': n, 'browser_download_url': base + n,
                   'url': f'https://api.github.com/repos/test/repo/releases/assets/{i}'}
                  for i, n in enumerate(files)]
        assets.append({'name': 'SHA256SUMS', 'browser_download_url': base + 'SHA256SUMS',
                       'url': 'https://api.github.com/repos/test/repo/releases/assets/99'})
        files['SHA256SUMS'] = sums.encode()
        api = {'tag_name': tag, 'draft': draft, 'prerelease': False, 'body': body, 'assets': assets}
        table = {LATEST_URL: json.dumps(api).encode(),
                 # As on GitHub: a draft is only in the list; asking for it by tag is a 404 (KeyError here).
                 'https://api.github.com/repos/test/repo/releases?per_page=30':
                     json.dumps([dict(api, tag_name='v1.2.0', draft=False, assets=[{'name': 'older.dmg'}]), api]).encode()}
        table['https://api.github.com/repos/cad-lifeboat/lifeboat/releases?per_page=30'] = table['https://api.github.com/repos/test/repo/releases?per_page=30']
        table.update({a['url']: files[a['name']] for a in assets})
        table.update({base + n: c for n, c in files.items()})
        return table.__getitem__

    def failed(self, get, download=True):
        return [m for ok, m in verify(self.root, 'v1.2.3', download, get) if not ok]

    def test_good_release(self):
        results = verify(self.root, 'v1.2.3', True, self.canned())
        self.assertTrue(all(ok for ok, _ in results), results)
        self.assertEqual(len(results), 6 + 5)

    def test_explicit_missing_mac_verification(self):
        names = installer_names('1.2.3', allow_missing_mac=True)
        get = self.canned(names=names, body="Release notes\n| Mac | Not in this release yet; use v1.2.0's .dmg |")
        self.assertTrue(self.failed(get))
        results = verify(self.root, 'v1.2.3', True, get, allow_missing_mac=True)
        self.assertTrue(all(ok for ok, _ in results), results)
        for remaining in (names[:-1], names + ['unexpected.dmg']):
            results = verify(self.root, 'v1.2.3', True,
                             self.canned(names=remaining), allow_missing_mac=True)
            self.assertTrue(any(not ok for ok, _ in results))
        results = verify(self.root, 'v1.2.3', get=self.canned(names=names), allow_missing_mac=True)
        self.assertTrue(any(not ok for ok, _ in results))

    def test_named_fallback_verification(self):
        body = release_notes('Release notes\n| Mac | installer.dmg |',
                             True, 'v1.2.0', 'v1.2.3')
        get = self.canned(names=installer_names('1.2.3', True), body=body)
        for fallback in (None, 'v1.2.0', 'v1.2.1', 'bad'):
            results = verify(self.root, 'v1.2.3', get=get, allow_missing_mac=True,
                             mac_fallback_tag=fallback)
            self.assertEqual(all(ok for ok, _ in results),
                             fallback in (None, 'v1.2.0'), results)

    def test_mac_notes_match_assets(self):
        for draft in (False, True):
            for missing in (False, True):
                for fallback in (None, 'v1.2.0', 'v1.2.1'):
                    with self.subTest(draft=draft, missing=missing, fallback=fallback):
                        body = release_notes('Release notes\n| Mac | installer.dmg |',
                                             True, fallback, 'v1.2.3')
                        get = self.canned(names=installer_names('1.2.3', missing),
                                          body=body, draft=draft)
                        results = verify(self.root, 'v1.2.3', get=get,
                                         allow_missing_mac=True, draft=draft)
                        failures = [m for ok, m in results if not ok]
                        self.assertEqual(bool(failures), not (missing and fallback == 'v1.2.0'), results)
                        self.assertTrue(all(len(m.splitlines()) == 1 for m in failures))

    def test_wrong_latest_tag(self):
        self.assertTrue(self.failed(self.canned(tag='v1.2.2')))

    def test_draft_is_rejected(self):
        self.assertTrue(self.failed(self.canned(draft=True)))

    @patch.dict('os.environ', {'GH_REPO': 'test/repo'})
    def test_draft_downloads_api_assets_and_checks_hashes(self):
        get = self.canned(draft=True)
        with patch('release.fetch_draft', side_effect=get) as authenticated:
            results = verify(self.root, 'v1.2.3', download=True, draft=True)
        self.assertTrue(all(ok for ok, _ in results), results)
        self.assertEqual(authenticated.call_count, 7)
        self.assertTrue(all('/releases/assets/' in call.args[0]
                            for call in authenticated.call_args_list[1:]))
        results = verify(self.root, 'v1.2.3', True,
                         self.canned(draft=True, sums='bad  missing'), draft=True)
        self.assertTrue(any(not ok for ok, _ in results))

    @patch.dict('os.environ', {'GH_REPO': 'test/repo'})
    def test_draft_missing_mac_requires_flag_and_disclosure(self):
        get = self.canned(draft=True, names=installer_names('1.2.3', True),
                          body="Release notes\n| Mac | Not in this release yet; use v1.2.0's .dmg |")
        results = verify(self.root, 'v1.2.3', True, get, draft=True)
        self.assertTrue(any(not ok for ok, _ in results))
        results = verify(self.root, 'v1.2.3', True, get, allow_missing_mac=True, draft=True)
        self.assertTrue(all(ok for ok, _ in results), results)
        get = self.canned(draft=True, names=installer_names('1.2.3', True))
        results = verify(self.root, 'v1.2.3', True, get, allow_missing_mac=True, draft=True)
        self.assertTrue(any(not ok for ok, _ in results))

    @patch.dict('os.environ', {'GH_REPO': 'test/repo'})
    def test_draft_mode_rejects_published_release(self):
        results = verify(self.root, 'v1.2.3', True, self.canned(), draft=True)
        self.assertTrue(any(not ok for ok, _ in results))

    @patch('release.subprocess.run')
    def test_draft_fetch_requests_binary_assets(self, run):
        run.return_value.stdout = b'installer'
        url = 'https://api.github.com/repos/test/repo/releases/assets/1'
        self.assertEqual(fetch_draft(url), b'installer')
        run.assert_called_once_with(['gh', 'api', url, '-H', 'Accept: application/octet-stream'],
                                    check=True, capture_output=True)

    def test_missing_asset(self):
        self.assertTrue(self.failed(self.canned(names=installer_names('1.2.3')[:4])))

    def test_the_appimage_needs_its_update_data(self):
        failures = self.failed(self.canned(updates=False))
        self.assertEqual(len(failures), 1, failures)
        self.assertIn('.AppImage.zsync', failures[0])

    def test_undotted_name(self):
        names = installer_names('1.2.3')
        names[0] = names[0].replace('CAD.Lifeboat', 'CAD Lifeboat')
        self.assertTrue(self.failed(self.canned(names=names)))

    def test_bad_hash(self):
        sums = ''.join(f'{"0" * 64}  {n}\n' for n in installer_names('1.2.3'))
        self.assertEqual(len(self.failed(self.canned(sums=sums))), 5)
        self.assertEqual(self.failed(self.canned(sums=sums), download=False), [])

    def test_wrong_first_line(self):
        self.assertTrue(self.failed(self.canned(body='Other\nmore')))

    def test_fetch_error_fails(self):
        def boom(url):
            raise OSError('offline')
        self.assertTrue(self.failed(boom))


class ReleaseCheckTests(unittest.TestCase):
    setUp = ReleaseTests.setUp
    canned = VerifyTests.canned
    def listing(self, **kwargs):
        original = self.canned(**kwargs)
        release = json.loads(original(LATEST_URL))
        for asset in release['assets']:
            asset['size'] = len(original(asset['browser_download_url']))
        self.release = release
        self.releases = [release]
        self.requests = []

        def get(url):
            self.requests.append(url)
            if '/releases?per_page=30' in url:
                return json.dumps(self.releases).encode()
            return original(url)
        return get

    def check_listing(self, get):
        from release import release_check
        return release_check(self.root, 'v1.2.3', get)

    def platform_body(self):
        names = installer_names('1.2.3')
        return ('Release notes\n' + '\n'.join(
            f'| {platform} | `{names[index]}` |'
            for platform, index in (('Mac', 0), ('Windows', 1), ('Linux', 3))))

    def test_check_draft_and_published(self):
        for draft in (True, False):
            get = self.listing(body=self.platform_body(), draft=draft)
            results = self.check_listing(get)
            self.assertTrue(all(ok for ok, _ in results), results)
            self.assertNotIn(LATEST_URL, self.requests)

    def test_listing_pagination_and_duplicate_checksums(self):
        get = self.listing(body=self.platform_body())
        def paginated(url):
            if url.endswith('per_page=30'):
                return json.dumps([dict(self.release, tag_name='v9.0.0')] * 30).encode()
            if url.endswith('&page=2'):
                return json.dumps([self.release]).encode()
            return get(url)
        results = self.check_listing(paginated)
        self.assertTrue(all(ok for ok, _ in results), results)
        sums = ''.join(f'{hashlib.sha256(n.encode()).hexdigest()}  {n}\n'
                       for n in installer_names('1.2.3'))
        get = self.listing(body=self.platform_body(), sums=sums + sums.splitlines(True)[0])
        results = self.check_listing(get)
        self.assertIn((False, 'checksum entries are valid and unique'), results)

    def test_check_failures(self):
        for damage in ('size', 'duplicate', 'checksum', 'notes', 'missing', 'download'):
            with self.subTest(damage=damage):
                get = self.listing(body=self.platform_body())
                if damage == 'size':
                    self.release['assets'][0]['size'] += 1
                elif damage == 'duplicate':
                    self.release['assets'].append(self.release['assets'][0])
                elif damage == 'checksum':
                    get = self.listing(body=self.platform_body(), sums='bad manifest')
                elif damage == 'notes':
                    self.release['body'] = 'Release notes'
                elif damage == 'missing':
                    self.releases.clear()
                elif damage == 'download':
                    self.release['assets'][0]['browser_download_url'] = 'https://example.test/missing'
                self.assertTrue(any(not ok for ok, _ in self.check_listing(get)))

    def test_check_mac_fallback(self):
        names = installer_names('1.2.3', True)
        body = release_notes(self.platform_body(), True, 'v1.2.0', 'v1.2.3')
        get = self.listing(names=names, body=body)
        self.releases.append({'tag_name': 'v1.2.0', 'draft': False, 'prerelease': False,
                              'assets': [dict(self.release['assets'][0], name='older.dmg')]})
        results = self.check_listing(get)
        self.assertTrue(all(ok for ok, _ in results), results)
        self.releases[-1]['tag_name'] = 'v1.2.1'
        self.assertTrue(any(not ok for ok, _ in self.check_listing(get)))

    def test_review_rejects_stale_or_unnamed_mac_fallback(self):
        for missing in (False, True):
            body = release_notes(self.platform_body(), True)
            get = self.listing(names=installer_names('1.2.3', missing), body=body)
            self.releases.append({'tag_name': 'v1.2.0', 'draft': False, 'prerelease': False,
                                  'assets': [dict(self.release['assets'][0], name='older.dmg')]})
            failures = [m for ok, m in self.check_listing(get) if not ok]
            self.assertEqual(len(failures), 1, failures)
            self.assertTrue(all(len(m.splitlines()) == 1 for m in failures))

    def test_odd_assets(self):
        for damage in ('extra', 'renamed'):
            with self.subTest(damage=damage):
                names = installer_names('1.2.3')
                if damage == 'extra':
                    names.append('extra.zip')
                else:
                    names[0] = 'renamed.dmg'
                get = self.listing(names=names, body=self.platform_body())
                failures = [m for ok, m in self.check_listing(get) if not ok]
                self.assertTrue(any('assets are' in m for m in failures), failures)
                self.assertTrue(all(len(m.splitlines()) == 1 for m in failures))
                self.assertTrue(VerifyTests.failed(self, get, download=False))

    def test_checksum_crlf_and_two_space_separator(self):
        for ending in ('\n', '\r\n'):
            with self.subTest(ending=repr(ending)):
                sums = ''.join(f'{hashlib.sha256(n.encode()).hexdigest()}  {n}{ending}'
                               for n in installer_names('1.2.3'))
                get = self.listing(body=self.platform_body(), sums=sums)
                self.assertTrue(all(ok for ok, _ in self.check_listing(get)))
                self.assertEqual(VerifyTests.failed(self, get), [])

    def test_missing_mac_fallback(self):
        get = self.listing(names=installer_names('1.2.3', True),
                           body=release_notes(self.platform_body(), True))
        self.assertIn((False, 'Mac fallback is the newest earlier published release with a dmg'),
                      self.check_listing(get))

    def test_truncated_download(self):
        original = self.listing(body=self.platform_body())
        asset = self.release['assets'][0]
        def get(url):
            data = original(url)
            return data[:-1] if url == asset['browser_download_url'] else data
        results = self.check_listing(get)
        self.assertIn((False, f"sha256 of {asset['name']} matches SHA256SUMS"), results)
        self.assertTrue(any(not ok and 'download size' in m for ok, m in results))
        self.assertTrue(VerifyTests.failed(self, get))

    def test_check_cli_exit_and_read_only_requests(self):
        import contextlib
        import io
        import runpy
        script = Path(__file__).with_name('release.py')
        for valid in (True, False):
            get = self.listing(body=self.platform_body() if valid else 'Release notes')
            output = io.StringIO()
            with patch.object(sys, 'argv', [str(script), 'review', '--tag', 'v1.2.3']), \
                    patch('pathlib.Path.cwd', return_value=self.root), \
                    patch('subprocess.run') as run, \
                    patch('urllib.request.OpenerDirector.open') as opened, \
                    contextlib.redirect_stdout(output):
                def response(request, **kwargs):
                    stream = io.BytesIO(get(request.full_url))
                    return stream
                opened.side_effect = response
                run.side_effect = lambda args, **kwargs: subprocess.CompletedProcess(
                    args, 0, stdout=get(args[2]))
                with self.assertRaises(SystemExit) as exit_status:
                    runpy.run_path(str(script), run_name='__main__')
            self.assertEqual(exit_status.exception.code, 0 if valid else 1)
            self.assertTrue(all(line.startswith(('OK:', 'FAIL:'))
                                for line in output.getvalue().splitlines()))
            self.assertTrue(all(call.args[0][:2] == ['gh', 'api']
                                for call in run.call_args_list))


class AddMacTests(unittest.TestCase):
    setUp = ReleaseTests.setUp

    def fixture(self, **kwargs):
        mac = installer_names('1.2.3')[0]
        self.dmg = self.root / mac.replace('CAD.Lifeboat', 'CAD Lifeboat')
        # Minimal synthetic UDIF with no Finder window layout metadata.
        self.dmg.write_bytes(b'\0' * (1024 ** 2 - 512) + b'koly' + b'\0' * 508)
        self.output = self.root / 'late'
        normal = f'| Mac (Apple silicon or Intel) | `{mac}` |'
        (self.root / 'docs/release-notes/v1.2.3.md').write_text('Release notes\n' + normal + '\n')
        kwargs.setdefault('names', installer_names('1.2.3', True))
        kwargs.setdefault('body', 'Edited public notes\n' + release_notes(normal, True) + '\n')
        original = VerifyTests.canned(self, **kwargs)
        def get(url):
            if '/releases/tags/' in url:
                return original(LATEST_URL)
            return original(url)
        return get

    def test_prepares_five_checksums_and_preserves_public_notes(self):
        get = self.fixture()
        commands = add_mac(self.root, 'v1.2.3', self.dmg, self.output, get)
        sums = (self.output / 'SHA256SUMS').read_text()
        self.assertEqual(len(sums.splitlines()), 5)
        for name in installer_names('1.2.3', True):
            self.assertIn(f'{hashlib.sha256(name.encode()).hexdigest()}  {name}\n', sums)
        self.assertIn(hashlib.sha256(self.dmg.read_bytes()).hexdigest(), sums)
        notes = (self.output / 'release-notes.md').read_text()
        self.assertTrue(notes.startswith('Edited public notes\n'))
        self.assertNotIn(MAC_UNAVAILABLE, notes)
        self.assertIn(installer_names('1.2.3')[0], notes)
        self.assertIn('gh release upload v1.2.3', commands[0])
        self.assertIn('--clobber --repo', commands[0])
        self.assertIn('gh release edit v1.2.3 --notes-file', commands[1])

    def test_accepts_dotted_filename_without_window_layout(self):
        get = self.fixture()
        dotted = self.dmg.with_name(installer_names('1.2.3')[0])
        self.dmg.rename(dotted)
        add_mac(self.root, 'v1.2.3', dotted, self.output, get)
        self.assertEqual((self.output / dotted.name).read_bytes(), dotted.read_bytes())

    def test_refuses_invalid_image_before_fetch_or_output(self):
        for kind in ('empty', 'small', 'oversized', 'no trailer', 'misplaced trailer',
                     'wrong version', 'wrong name'):
            with self.subTest(kind=kind):
                self.fixture()
                if kind == 'empty':
                    self.dmg.write_bytes(b'')
                elif kind == 'small':
                    self.dmg.write_bytes(b'koly' + b'\0' * 508)
                elif kind == 'oversized':
                    with self.dmg.open('r+b') as image:
                        image.truncate(16 * 1024 ** 3 + 1)
                elif kind == 'no trailer':
                    self.dmg.write_bytes(b'\0' * 1024 ** 2)
                elif kind == 'misplaced trailer':
                    with self.dmg.open('ab') as image:
                        image.write(b'koly')
                else:
                    name = self.dmg.name.replace('1.2.3', '1.2.4') if kind == 'wrong version' else 'other.dmg'
                    self.dmg = self.dmg.rename(self.dmg.with_name(name))
                def unexpected_fetch(url):
                    self.fail('Invalid local image must be rejected before fetching')
                with self.assertRaises(ValueError):
                    add_mac(self.root, 'v1.2.3', self.dmg, self.output, unexpected_fetch)
                self.assertFalse(self.output.exists())

    def test_restores_named_fallback_row(self):
        body = "Edited public notes\n| Mac | Not in this release yet; use v1.2.0's .dmg |\n"
        get = self.fixture(body=body)
        add_mac(self.root, 'v1.2.3', self.dmg, self.output, get)
        notes = (self.output / 'release-notes.md').read_text()
        self.assertTrue(notes.startswith('Edited public notes\n'))
        self.assertNotIn('v1.2.0', notes)
        self.assertIn(installer_names('1.2.3')[0], notes)

    def test_restores_the_row_published_with_0_1_9(self):
        body = ('Public notes\n| Mac (Apple silicon or Intel) | ' + MAC_UNAVAILABLE +
                ' ([0.1.7](https://github.com/cad-lifeboat/lifeboat/releases/tag/v0.1.7)) |\n')
        get = self.fixture(body=body)
        add_mac(self.root, 'v1.2.3', self.dmg, self.output, get)
        notes = (self.output / 'release-notes.md').read_text()
        self.assertNotIn('0.1.7', notes)
        self.assertIn(installer_names('1.2.3')[0], notes)

    def test_refuses_existing_dmg_and_changed_or_malformed_checksums(self):
        for kwargs in (
            {'names': installer_names('1.2.3')},
            {'names': installer_names('1.2.3', True) + ['other.dmg']},
            {'sums': ''.join(f'{"0" * 64}  {n}\n' for n in installer_names('1.2.3', True))},
            {'sums': 'bad checksum'},
            {'draft': True},
            {'tag': 'v1.2.4'},
            {'names': installer_names('1.2.3', True)[:-1]},
            {'body': 'No Mac disclosure'},
        ):
            with self.subTest(kwargs=kwargs):
                get = self.fixture(**kwargs)
                with self.assertRaises(ValueError):
                    add_mac(self.root, 'v1.2.3', self.dmg, self.output, get)
                self.assertFalse(self.output.exists())

    def test_refuses_wrong_name_version_and_overwrite(self):
        get = self.fixture()
        for tag in ('1.2.3', 'v1.2.4', '../bad'):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                add_mac(self.root, tag, self.dmg, self.output, get)
        self.output.mkdir()
        with self.assertRaises(FileExistsError):
            add_mac(self.root, 'v1.2.3', self.dmg, self.output, get)
