"""Tests for scripts/triage.py. Run: python3 -m unittest discover scripts/tests"""

import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))

import triage  # noqa: E402

FIXTURES = os.path.join(HERE, "fixtures")
RULES = triage.load_rules()


def files(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as fh:
        return json.load(fh)


class LevelFixtureTests(unittest.TestCase):
    def check(self, name, expect):
        self.assertEqual(triage.triage(files(name), RULES)["level"], expect)

    def test_s0_docs(self):
        self.check("triage_s0.json", "S0")

    def test_s1_tooling(self):
        self.check("triage_s1.json", "S1")

    def test_s2_screen(self):
        self.check("triage_s2.json", "S2")

    def test_s3_data(self):
        self.check("triage_s3.json", "S3")

    def test_s4_exec(self):
        self.check("triage_s4.json", "S4")

    def test_unknown_path_falls_to_default(self):
        self.check("triage_unknown.json", "S2")


class RuleTests(unittest.TestCase):
    def test_highest_level_wins(self):
        self.assertEqual(triage.triage(["README.md", "src/actions.rs"], RULES)["level"], "S4")

    def test_release_base_is_top_level(self):
        self.assertEqual(triage.triage(["README.md"], RULES, base="release/v0.4")["level"], "S4")
        self.assertEqual(triage.triage(["README.md"], RULES, base="origin/release/v0.4")["level"], "S4")
        self.assertEqual(triage.triage(["README.md"], RULES, base="main")["level"], "S0")
        self.assertEqual(triage.triage(["README.md"], RULES, base="origin/main")["level"], "S0")
        self.assertEqual(triage.triage(["README.md"], RULES, base="dev")["level"], "S0")

    def test_empty_list_is_default(self):
        self.assertEqual(triage.triage([], RULES)["level"], "S2")

    def test_globs(self):
        self.assertTrue(triage.glob_re("**/*.md").fullmatch("docs/a/b.md"))
        self.assertTrue(triage.glob_re("**/*.md").fullmatch("README.md"))
        self.assertFalse(triage.glob_re("**/*.md").fullmatch("src/a.rs"))
        self.assertFalse(triage.glob_re("src/*.rs").fullmatch("src/a/b.rs"))
        self.assertTrue(triage.glob_re("docs/**").fullmatch("docs/x/y.png"))

    def test_rules_file_has_all_five_levels(self):
        self.assertEqual(sorted(RULES["levels"]), ["S0", "S1", "S2", "S3", "S4"])

    def test_render_starts_with_level(self):
        text = triage.render(triage.triage(["src/actions.rs"], RULES))
        self.assertTrue(text.startswith("S4 exec"))

    def test_trust_files_are_s4(self):
        for path in (".github/review-rules.toml", "scripts/triage.py", "scripts/pr_report.py"):
            self.assertEqual(triage.triage([path], RULES)["level"], "S4", path)

    def test_workflow_file_takes_higher_level_than_tooling(self):
        # .github/** is S1 and .github/workflows/** is S4; the higher level must win.
        self.assertEqual(triage.file_level(".github/workflows/x.yml", RULES), "S4")
        self.assertEqual(triage.triage([".github/workflows/x.yml"], RULES)["level"], "S4")

    def test_renamed_file_matches_previous_filename(self):
        items = [{"filename": "docs/moved.md", "previous_filename": "src/actions.rs"}]
        self.assertEqual(triage.triage(triage.changed_paths(items), RULES)["level"], "S4")

    def test_plain_file_has_no_previous_name(self):
        items = [{"filename": "README.md"}]
        self.assertEqual(triage.changed_paths(items), ["README.md"])

    def test_render_lists_role_model_pairs(self):
        text = triage.render(triage.triage(["src/actions.rs"], RULES))
        self.assertIn("  security: opus", text)
        self.assertIn("  AI dev: haiku", text)

    def test_every_level_has_one_model_per_role(self):
        for name, spec in RULES["levels"].items():
            self.assertEqual(set(spec["models"]), set(spec["reviewers"]), name)

    def test_models_must_match_reviewers(self):
        bad = {"default": "S0", "levels": {"S0": {
            "name": "docs", "paths": ["*.md"], "reviewers": ["security"],
            "qa": [], "models": {"alignment": "haiku"}}}}
        with self.assertRaises(ValueError):
            triage.validate_rules(bad)

    def test_json_carries_pr_and_base(self):
        result = triage.build_result(80, "main", ["src/actions.rs"], RULES)
        self.assertEqual(result["pr"], 80)
        self.assertEqual(result["base"], "main")
        self.assertEqual(result["models"]["security"], "opus")
        self.assertIsNone(triage.build_result(None, "dev", [], RULES)["pr"])


if __name__ == "__main__":
    unittest.main()
