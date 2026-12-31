"""Tests for scripts/changelog.py."""
from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parent.parent / "changelog.py"
spec = importlib.util.spec_from_file_location("changelog", SCRIPT)
changelog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(changelog)

SHA = "a" * 40
TAG = "raikiri-v0.0.23"


class ParseTests(unittest.TestCase):
    def test_log_takes_merges_and_squashes_but_not_release_prs(self) -> None:
        log = (
            "Merge pull request #1 from fulgur-rs/release-plz-2026-12-27T17-29-46Z\n"
            "Merge pull request #2 from fulgur-rs/fix/a\n"
            "fix: b (#3)\n"
            "chore: release v0.0.24 (#4)\n"
            "Merge pull request #2 from fulgur-rs/fix/a\n"
        )
        self.assertEqual(changelog.parse_log(log), [2, 3])


class EntryTests(unittest.TestCase):
    def entry(self, title: str, branch: str = "topic") -> tuple[str, str] | None:
        return changelog.entry({"number": 7, "title": title, "headRefName": branch})

    def test_title_type_decides_the_category(self) -> None:
        self.assertEqual(
            self.entry("fix(style): keep rules", "perf/x"), ("Fixed", "- **style**: keep rules (#7)")
        )
        self.assertEqual(self.entry("refactor!: drop it"), ("Breaking changes", "- drop it (#7)"))
        self.assertIsNone(self.entry("chore(deps): bump a"))

    def test_branch_decides_without_a_type(self) -> None:
        self.assertEqual(self.entry("Reuse it", "perf/a"), ("Performance", "- Reuse it (#7)"))
        self.assertIsNone(self.entry("Tidy", "docs/a"))
        self.assertEqual(self.entry("Do: it", "claude/a"), ("Other", "- Do: it (#7)"))

    def test_check_accepts_only_known_types(self) -> None:
        for title in ("fix: a", "feat(img)!: b", "chore: release v0.0.24", "revert: c"):
            self.assertIsNotNone(changelog.parse_title(title), title)
        for title in ("Bump taffy", "spike: a", "fix a", "fix:", "Fix: a", "fix(): a"):
            self.assertIsNone(changelog.parse_title(title), title)

    def test_issue_keys_are_removed(self) -> None:
        self.assertEqual(changelog.clean_text("Choose srcset (RAIKIRI-1745, part)"), "Choose srcset")

    def test_at_words_are_quoted_once(self) -> None:
        self.assertEqual(
            changelog.clean_text("Keep @font-face and `@page :left`"),
            "Keep `@font-face` and `@page :left`",
        )


class SectionTests(unittest.TestCase):
    def test_append_keeps_reviewed_text_and_category_order(self) -> None:
        existing = "Reviewer's intro.\n\n### Fixed\n\n- Reworded by hand. (#1)"
        result = changelog.append_entries(
            existing, {"Fixed": ["- New. (#2)"], "Added": ["- API. (#3)"]}
        )
        self.assertEqual(
            result,
            "Reviewer's intro.\n\n### Added\n\n- API. (#3)\n\n"
            "### Fixed\n\n- Reworded by hand. (#1)\n- New. (#2)",
        )

    def test_placeholder_is_replaced_by_the_first_entry(self) -> None:
        empty = changelog.append_entries("", {})
        self.assertEqual(empty, changelog.NO_CHANGES)
        self.assertEqual(
            changelog.append_entries(empty, {"Fixed": ["- A. (#1)"]}), "### Fixed\n\n- A. (#1)"
        )

    def test_section_round_trips_through_the_changelog(self) -> None:
        section = f"{changelog.marker(TAG, SHA)}\n\n### Fixed\n\n- A. (#1)\n"
        text = changelog.insert_section("", "0.0.24", section)
        body, through = changelog.section_since(text, TAG)
        self.assertEqual(through, SHA)
        self.assertEqual(changelog.visible(body), "### Fixed\n\n- A. (#1)")
        self.assertIsNone(changelog.section_since(text, "raikiri-v0.0.24"))
        self.assertEqual(changelog.insert_section(text, "0.0.24", section), text)
        newer = changelog.insert_section(text, "0.0.25", "B.")
        self.assertLess(newer.index("## 0.0.25"), newer.index("## 0.0.24"))
        self.assertTrue(newer.startswith("# Changelog"))


class ReleaseBodyTests(unittest.TestCase):
    TEXT = changelog.insert_section(
        "", "0.0.24", f"{changelog.marker(TAG, SHA)}\n\n### Fixed\n\n- A. (#1)\n"
    )

    LINK = (
        "### Crates\n\n- [a](https://crates.io/crates/a/0.0.24)"
        " ([docs](https://docs.rs/a/0.0.24))\n"
    )

    def test_notes_come_before_the_crate_links(self) -> None:
        self.assertEqual(
            changelog.release_body(self.TEXT, "0.0.24", ["a"]),
            f"### Fixed\n\n- A. (#1)\n\n{self.LINK}",
        )

    def test_missing_section_leaves_the_links(self) -> None:
        self.assertEqual(changelog.release_body("", "0.0.24", ["a"]), self.LINK)


if __name__ == "__main__":
    unittest.main()
