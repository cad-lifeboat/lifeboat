"""Release regression checks, run by CI without building the app."""

import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from release import check, prepare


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
        for suffix in ('dmg', 'exe', 'msi', 'AppImage', 'deb'):
            (source / f'CAD Lifeboat_1.2.3_test.{suffix}').write_bytes(suffix.encode())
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
