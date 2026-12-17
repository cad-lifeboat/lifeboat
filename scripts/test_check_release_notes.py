import pathlib
import tempfile
import unittest

import check_release_notes as crn


class ReleaseNotesLint(unittest.TestCase):
    def run_with(self, files):
        with tempfile.TemporaryDirectory() as tmp:
            for name, text in files.items():
                pathlib.Path(tmp, name).write_text(text, encoding='utf-8')
            return [name for name, _ in crn.check(tmp)]

    def test_good_fragment(self):
        self.assertEqual(self.run_with({'a.md': '- Fixed the log.\n'}), [])

    def test_shape_errors(self):
        for text in ['', '\n', '- \n', 'No bullet\n', '* star\n', '- a\n- b\n', '- a\n\n- b\n']:
            self.assertEqual(self.run_with({'a.md': text}), ['a.md'], repr(text))

    def test_serial_comma(self):
        self.assertEqual(self.run_with({'a.md': '- Adds red, green and blue.\n'}), ['a.md'])

    def test_private_content(self):
        for text in ['- See /home/ray/x.\n', '- Mail me@example.com now.\n',
                     '- At C:\\Users\\a done.\n', '- Open ~/notes here.\n',
                     '- See https://cad.onshape.com/documents/abc/w/1 here.\n']:
            self.assertEqual(self.run_with({'a.md': text}), ['a.md'], text)

    def test_only_bad_files_listed(self):
        bad = self.run_with({'ok.md': '- Fine.\n', 'bad.md': 'nope\n'})
        self.assertEqual(bad, ['bad.md'])

    def test_main_output_is_file_name_only(self):
        import contextlib
        import io
        with tempfile.TemporaryDirectory() as tmp:
            pathlib.Path(tmp, 'bad.md').write_text('secret me@example.com\n')
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = crn.main([tmp])
        self.assertEqual(code, 1)
        self.assertEqual(out.getvalue(), 'bad.md: shape\n')

    def test_repo_fragments_pass(self):
        self.assertEqual(crn.check(crn.DEFAULT_DIR), [])


if __name__ == '__main__':
    unittest.main()
