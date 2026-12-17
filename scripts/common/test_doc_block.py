import unittest

from doc_block import replace_block


class ReplaceBlockTest(unittest.TestCase):
    def test_only_the_named_block_changes(self):
        doc = ("# Title\n\nKept.\n\n<!-- a:begin -->\nold\n<!-- a:end -->\n\n"
               "<!-- b:begin -->\nother\n<!-- b:end -->\n")
        self.assertEqual(replace_block(doc, "a", "new\n"),
                         "# Title\n\nKept.\n\n<!-- a:begin -->\nnew\n<!-- a:end -->\n\n"
                         "<!-- b:begin -->\nother\n<!-- b:end -->\n")

    def test_missing_markers_are_an_error(self):
        with self.assertRaises(ValueError):
            replace_block("# No markers\n", "a", "new\n")


if __name__ == "__main__":
    unittest.main()
