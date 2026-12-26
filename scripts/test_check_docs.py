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


if __name__ == "__main__":
    unittest.main()
