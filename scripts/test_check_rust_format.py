import os
import stat
import tempfile
import unittest

from check_rust_format import unformatted


class FakeRustfmt:
    def __init__(self, body):
        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "rustfmt")
        with open(self.path, "w") as f:
            f.write("#!/bin/sh\n" + body)
        os.chmod(self.path, os.stat(self.path).st_mode | stat.S_IXUSR)

    def close(self):
        self.dir.cleanup()


class RustFormatTests(unittest.TestCase):
    def run_fake(self, body, files):
        fake = FakeRustfmt(body)
        self.addCleanup(fake.close)
        return unformatted(files, fake.path)

    def test_clean(self):
        self.assertEqual(self.run_fake("exit 0\n", ["a.rs"]), ([], ""))

    def test_reports_each_file_once(self):
        body = 'echo "Diff in b.rs:3:"\necho "Diff in a.rs:1:"\necho "Diff in b.rs:9:"\nexit 1\n'
        self.assertEqual(self.run_fake(body, ["a.rs", "b.rs"]), (["a.rs", "b.rs"], ""))

    def test_passes_edition_and_check(self):
        body = '[ "$1 $2" = "--edition 2021" ] && [ "$3" = "--check" ] && exit 0\nexit 3\n'
        self.assertEqual(self.run_fake(body, ["a.rs"]), ([], ""))

    def test_error_without_diff(self):
        bad, err = self.run_fake('echo "parse error" >&2\nexit 1\n', ["a.rs"])
        self.assertEqual(bad, [])
        self.assertIn("parse error", err)

    def test_no_files(self):
        self.assertEqual(unformatted([], "/nonexistent"), ([], ""))


if __name__ == "__main__":
    unittest.main()
