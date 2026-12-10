import unittest
from check_serial_commas import findings


class SerialCommaTests(unittest.TestCase):
    def test_lists(self):
        for text in ('a, b and c', 'a, b or c', 'red paint, blue paint and green paint', 'a, b\nand c'):
            self.assertTrue(list(findings(text)), text)

    def test_valid_prose(self):
        for text in ('a and b', 'a, b, and c', 'a, b, or c', 'After a wait, it stops and saves.'):
            self.assertFalse(list(findings(text)), text)

    def test_wrapped_line_number(self):
        self.assertEqual(list(findings('Wrapped\nprose.\na, b and c'))[0][0], 3)
