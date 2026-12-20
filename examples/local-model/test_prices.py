import unittest
from prices import total

class TestTotal(unittest.TestCase):
    def test_includes_tax(self):
        self.assertEqual(total(100), 120)
        self.assertEqual(total(124), 148)

    def test_refuses_negative(self):
        with self.assertRaises(ValueError):
            total(-3)

    def test_no_floats(self):
        self.assertIs(type(total(4)), int)
        self.assertEqual(total(10**20), 12 * 10**19)
