import unittest

import check_no_console as check


class NoConsole(unittest.TestCase):
    def test_finds_only_a_start_that_can_flash(self):
        self.assertEqual(check.problems('let a = 1;\nCommand::new("reg").spawn();'), [2])
        for fine in (
            'helper_output(Command::new("tasklist").args(["/NH"]))',
            'let mut c = Command::new("reg");\nc.creation_flags(0x0800_0000);',
            'Command::new("/usr/bin/open")',
            'Command::new("systemd-inhibit")',
            '#[cfg(test)]\nmod tests {\n    Command::new("cmd");\n}',
        ):
            self.assertEqual(check.problems(fine), [], fine)

    def test_the_app_itself_passes(self):
        self.assertEqual(check.main(), 0)


if __name__ == "__main__":
    unittest.main()
