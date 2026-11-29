import unittest

from extract_release_notes import extract_release_notes


class ExtractReleaseNotesTests(unittest.TestCase):
    def test_returns_only_requested_section_not_unreleased_or_prior_notes(self):
        changelog = """# Changelog
## Unreleased
- unreleased secret
## 1.2.3
- this release
### Detail
- still this release
## 1.2.2
- prior release secret
"""
        notes = extract_release_notes(changelog, "1.2.3")
        self.assertEqual(notes, "- this release\n### Detail\n- still this release\n")
        self.assertNotIn("Unreleased", notes)
        self.assertNotIn("unreleased secret", notes)
        self.assertNotIn("prior release", notes)

    def test_missing_heading_fails(self):
        with self.assertRaisesRegex(ValueError, "found 0"):
            extract_release_notes("## Unreleased\n- text\n", "1.0.0")

    def test_duplicate_heading_fails(self):
        with self.assertRaisesRegex(ValueError, "found 2"):
            extract_release_notes("## 1.0.0\n- one\n## 1.0.0\n- two\n", "1.0.0")

    def test_empty_section_fails(self):
        with self.assertRaisesRegex(ValueError, "empty"):
            extract_release_notes("## 1.0.0\n \n## 0.9.0\n- old\n", "1.0.0")

    def test_heading_must_match_exactly(self):
        with self.assertRaisesRegex(ValueError, "found 0"):
            extract_release_notes("## 1.0.0 notes\n- text\n", "1.0.0")


if __name__ == "__main__":
    unittest.main()
