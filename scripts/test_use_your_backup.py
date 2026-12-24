"""Keep docs/use-your-backup.md in step with the files and words of the app."""
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(path):
    return (ROOT / path).read_text(encoding='utf-8')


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
        for words in ('Check a saved backup', 'Choose a folder…', 'Save into', 'All documents I own',
                      'Every configuration', 'Named versions', 'Keep this backup up to date'):
            with self.subTest(words=words):
                self.assertIn('**' + words + '**', self.guide)
                self.assertIn(words, window)

    def test_it_is_short_and_linked(self):
        self.assertLessEqual(len(self.guide.splitlines()), 150)
        self.assertIn('(docs/use-your-backup.md)', read('README.md'))
        self.assertIn('(use-your-backup.md)', read('docs/first-run.md'))


if __name__ == '__main__':
    unittest.main()
