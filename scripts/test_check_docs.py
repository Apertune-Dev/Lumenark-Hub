#!/usr/bin/env python3
"""Tests for scripts/check_docs.py. Run from the repo root:

    python3 -m unittest discover -s scripts -p 'test_*.py' -v
"""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import check_docs


def write(root, relpath, text):
    path = os.path.join(root, relpath)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


VALID_PROJECT_MD = """# OpenSpec Project Context

## Spec Domains

| Domain | Description |
|---|---|
| `platform` | Licensing and deployment |

## Workflow

Text.
"""

VALID_SPEC_MD = """# Platform Spec

## Purpose

Text.

## Requirements

### Requirement: Something

The system SHALL do something.

#### Scenario: It works
- **WHEN** something happens
- **THEN** it works
"""

VALID_README_MD = """# Repo

| Domain | Spec |
|---|---|
| Platform | [platform](openspec/specs/platform/spec.md) |

See [the docs](docs/roadmap.md).
"""

VALID_ADR_INDEX_MD = """# Architecture Decisions

| ADR | Rule |
|---|---|
| [001](001-first-decision.md) | First rule |
"""

VALID_FEATURE_MAP_MD = """# Feature Map

| The user wants to | Starts at | Must see in the end | Requirements |
|---|---|---|---|
| Do something | Somewhere | It works | `platform`: Something |
"""


class DocsCheckTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        write(self.root, "openspec/project.md", VALID_PROJECT_MD)
        write(self.root, "openspec/specs/platform/spec.md", VALID_SPEC_MD)
        write(self.root, "README.md", VALID_README_MD)
        write(self.root, "docs/roadmap.md", "# Roadmap\n")
        write(self.root, "docs/decisions/README.md", VALID_ADR_INDEX_MD)
        write(self.root, "docs/decisions/001-first-decision.md", "# ADR-001\n")
        write(self.root, "docs/feature-map.md", VALID_FEATURE_MAP_MD)

    def tearDown(self):
        self.tmp.cleanup()

    def test_valid_repo_passes(self):
        self.assertEqual(check_docs.run_checks(self.root), [])

    def test_broken_link_detected(self):
        write(self.root, "docs/bad.md", "[missing](does-not-exist.md)\n")
        errors = check_docs.run_checks(self.root)
        self.assertTrue(any("broken link" in e for e in errors), errors)

    def test_link_with_anchor_resolves(self):
        write(self.root, "docs/ok.md", "[roadmap](roadmap.md#section)\n")
        self.assertEqual(check_docs.check_links(self.root), [])

    def test_unlisted_spec_domain_detected(self):
        write(self.root, "openspec/specs/extra/spec.md", VALID_SPEC_MD)
        errors = check_docs.run_checks(self.root)
        self.assertTrue(any("extra" in e for e in errors), errors)

    def test_unindexed_adr_detected(self):
        write(self.root, "docs/decisions/002-second.md", "# ADR-002\n")
        errors = check_docs.run_checks(self.root)
        self.assertTrue(any("002-second.md" in e for e in errors), errors)

    def test_requirement_without_scenario_detected(self):
        write(
            self.root,
            "openspec/specs/platform/spec.md",
            "# Spec\n\n## Requirements\n\n### Requirement: Lonely\n\nText.\n",
        )
        errors = check_docs.run_checks(self.root)
        self.assertTrue(any("no '#### Scenario:'" in e for e in errors), errors)

    def _write_workspace(self, members):
        """members: dict of crate name -> list of hub-crate dependencies."""
        write(
            self.root,
            "Cargo.toml",
            "[workspace]\nmembers = [\n"
            + "".join(f'    "crates/{name}",\n' for name in members)
            + "]\n",
        )
        for name, deps in members.items():
            write(
                self.root,
                f"crates/{name}/Cargo.toml",
                f'[package]\nname = "{name}"\n\n[dependencies]\n'
                + "".join(f"{dep}.workspace = true\n" for dep in deps),
            )

    def test_dependency_direction_valid(self):
        self._write_workspace(
            {
                "lumenark-hub-app": ["lumenark-hub-api"],
                "lumenark-hub-api": ["lumenark-hub-identity"],
                "lumenark-hub-identity": ["lumenark-hub-db"],
                "lumenark-hub-db": ["lumenark-hub-core"],
                "lumenark-hub-core": [],
            }
        )
        self.assertEqual(check_docs.check_dependency_direction(self.root), [])

    def test_dependency_direction_reverse_detected(self):
        self._write_workspace(
            {
                "lumenark-hub-core": ["lumenark-hub-db"],
                "lumenark-hub-db": [],
            }
        )
        errors = check_docs.check_dependency_direction(self.root)
        self.assertTrue(any("one-way direction" in e for e in errors), errors)

    def _write_workspace_version(self, version):
        write(
            self.root,
            "Cargo.toml",
            '[workspace]\nmembers = []\n\n[workspace.package]\n'
            f'version = "{version}"\n',
        )

    def test_release_tag_matching_version_passes(self):
        self._write_workspace_version("0.1.2-alpha")
        self.assertEqual(
            check_docs.check_release_tag(self.root, "v0.1.2-alpha"), []
        )

    def test_release_tag_mismatch_detected(self):
        # The v0.1.2-alpha incident: tag cut before the version bump.
        self._write_workspace_version("0.1.1-alpha1")
        errors = check_docs.check_release_tag(self.root, "v0.1.2-alpha")
        self.assertTrue(any("v0.1.2-alpha" in e for e in errors), errors)
        self.assertTrue(any("0.1.1-alpha1" in e for e in errors), errors)

    def test_release_tag_plain_version(self):
        self._write_workspace_version("0.1.2")
        self.assertEqual(check_docs.check_release_tag(self.root, "v0.1.2"), [])
        errors = check_docs.check_release_tag(self.root, "v0.1.2-alpha")
        self.assertTrue(any("does not match" in e for e in errors), errors)

    def test_release_tag_skipped_without_workspace_version(self):
        # No root Cargo.toml (temp test root): nothing to compare against.
        self.assertEqual(
            check_docs.check_release_tag(self.root, "v0.1.2-alpha"), []
        )

    def test_run_checks_includes_release_tag_when_given(self):
        self._write_workspace_version("0.1.1-alpha1")
        errors = check_docs.run_checks(self.root, release_tag="v0.1.2-alpha")
        self.assertTrue(any("does not match" in e for e in errors), errors)
        self.assertEqual(check_docs.run_checks(self.root), [])

    def test_feature_map_missing_detected(self):
        os.remove(os.path.join(self.root, "docs/feature-map.md"))
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any("is missing" in e for e in errors), errors)

    def test_feature_map_with_an_old_requirement_name(self):
        write(
            self.root,
            "docs/feature-map.md",
            VALID_FEATURE_MAP_MD.replace("`platform`: Something", "`platform`: Stars"),
        )
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any('"Stars"' in e for e in errors), errors)

    def test_feature_map_with_an_unknown_domain(self):
        write(
            self.root,
            "docs/feature-map.md",
            VALID_FEATURE_MAP_MD.replace("`platform`: Something", "`bogus`: Something"),
        )
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any('"bogus"' in e for e in errors), errors)

    def test_feature_map_with_a_missing_column(self):
        write(
            self.root,
            "docs/feature-map.md",
            "# Feature Map\n\n| The user wants to | Starts at | Requirements |\n"
            "|---|---|---|\n| Do something | Somewhere | `platform`: Something |\n",
        )
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any("needs four columns" in e for e in errors), errors)

    def test_feature_map_with_an_unused_domain(self):
        write(self.root, "openspec/specs/extra/spec.md", VALID_SPEC_MD)
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any("nothing uses the domain extra" in e for e in errors), errors)

    def test_feature_map_with_a_malformed_requirements_cell(self):
        write(
            self.root,
            "docs/feature-map.md",
            VALID_FEATURE_MAP_MD.replace("`platform`: Something", "platform: Something"),
        )
        errors = check_docs.check_feature_map(self.root)
        self.assertTrue(any("needs requirements like" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
