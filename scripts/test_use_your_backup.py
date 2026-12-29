"""Keep docs/use-your-backup.md in step with the files and words of the app."""
import pathlib
import re
import unittest
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(path):
    return (ROOT / path).read_text(encoding='utf-8')


def addin(name):
    """A source file of the add-in that CAD Lifeboat installs into Fusion."""
    archive, = (ROOT / 'crates/lifeboat-core/assets').glob('FusionBulkExport-*.zip')
    with zipfile.ZipFile(archive) as opened:
        path, = (n for n in opened.namelist() if n.endswith('/fusion_bulk_export/' + name))
        return opened.read(path).decode('utf-8')


class UseYourBackup(unittest.TestCase):
    def setUp(self):
        self.guide = read('docs/use-your-backup.md')

    def test_every_ending_of_the_overview_page_is_explained(self):
        page = read('crates/onshape-export/src/summary_page.rs')
        names = re.findall(r'<b>([^<]+)</b>', page.split('const BODY', 1)[1])
        endings = {ending for name in names for ending in re.findall(r'[a-z.-]*\.[a-z_-]+', name)}
        self.assertIn('.step', endings)
        for ending in sorted(endings):
            with self.subTest(ending=ending):
                self.assertIn(ending, self.guide)

    def test_words_of_the_overview_page_are_its_own(self):
        script = read('crates/onshape-export/src/summary_page.js')
        for words in ('Shape only', 'Changed since it was saved', 'This kind is not saved', 'Failed'):
            with self.subTest(words=words):
                self.assertIn('**' + words + '**', self.guide)
                self.assertIn("'" + words + "'", script)
        self.assertIn('(earlier version)', script)
        self.assertIn('**(earlier version)**', self.guide)

    def test_buttons_and_choices_are_in_the_window(self):
        window = read('ui/index.html')
        for words in ('Check a saved backup', 'Choose the backup to check…', 'Save into', 'All documents I own',
                      'Every configuration', 'Named versions', 'Keep this backup up to date'):
            with self.subTest(words=words):
                self.assertIn('**' + words + '**', self.guide)
                self.assertIn(words, window)

    def test_what_the_fusion_addin_writes_is_explained(self):
        fusion = self.guide.split('\n### Fusion\n', 1)[1].split('\n## ', 1)[0]
        core = addin('core.py')
        formats = core.split('EXTRA_SUFFIX_ROLE = {', 1)[1].split('}', 1)[0]
        endings = set(re.findall(r"'(\.[a-z0-9]+)'", formats))
        self.assertIn('.mtl', endings)
        electronics = core.split('ELECTRONICS_FORMATS = {', 1)[1].split('}', 1)[0]
        written = re.findall(r'\(([^)]*)\)', electronics)
        endings |= {'.' + name for group in written for name in re.findall(r"'([a-z]+)'", group)}
        self.assertIn('.brd', endings)
        for ending in sorted(endings | {'.f3d', '.f3z', '.dxf', '.dwg', '.png', '.json'}):
            with self.subTest(ending=ending):
                self.assertIn('`' + ending + '`', fusion)

    def test_words_of_the_fusion_addin_are_its_own(self):
        names, report = addin('names.py'), addin('report.py')
        for words, source in (('Older versions', names), ('Tool libraries', names),
                              ('Fusion Bulk Export report', report), ('Pictures', report),
                              ('Skipped', report), ('Not supported', report)):
            with self.subTest(words=words):
                self.assertIn('**' + words + '**', self.guide)
                self.assertIn(words, source)
        for name in ('manifest.json', 'manifest.journal'):
            with self.subTest(name=name):
                self.assertIn('`' + name + '`', self.guide)
                self.assertIn("'" + name + "'", names)

    def test_the_most_configurations_and_the_unit_are_those_of_the_code(self):
        configurations = read('crates/onshape-export/src/configurations.rs')
        most = re.search(r'const MOST: u64 = (\d+);', configurations).group(1)
        self.assertIn('more than ' + most + ' for each tab', self.guide)
        self.assertIn('use meters', self.guide)
        for source in ('bundle.rs', 'assembly.rs'):
            self.assertIn('"stepUnit": "METER"', read('crates/onshape-export/src/' + source))

    def test_it_is_short_and_linked(self):
        self.assertLessEqual(len(self.guide.splitlines()), 160)
        self.assertIn('(docs/use-your-backup.md)', read('README.md'))
        self.assertIn('(use-your-backup.md)', read('docs/first-run.md'))


if __name__ == '__main__':
    unittest.main()
