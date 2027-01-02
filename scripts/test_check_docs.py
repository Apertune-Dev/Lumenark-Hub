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


DEPS_MD_WITH_ASSETS = """# Dependencies and License Review

## Approved

| Crate | Version verified | License (SPDX) | Obligations / notes |
|---|---|---|---|
| axum | 0.8.9 | MIT | Permissive. |

## Bundled assets

| Asset | Version/digest pin | License (SPDX) | Obligations / notes |
|---|---|---|---|
| `docker.io/library/postgres` | `16` | PostgreSQL | db image. |
| `docker.io/library/rust` | `1-bookworm` | MIT OR Apache-2.0 | builder. |
| `docker.io/library/fedora` | `42` | MIT | runtime. |

## Removed

| Crate | Version | License | Reason |
|---|---|---|---|
| oldcrate | 1.0.0 | MIT | Removed in a past milestone. |
"""

COMPOSE_YAML = """services:
  db:
    image: docker.io/library/postgres:16
  hub:
    build: .
    # image: localhost/lumenark-hub:latest  # commented out: does not count
"""

CONTAINERFILE = """FROM docker.io/library/rust:1-bookworm AS builder
FROM docker.io/library/fedora:42
COPY --from=builder /build/out /usr/local/bin/app
"""

QUADLET_DB = """[Container]
Image=docker.io/library/postgres:16
"""


class SplitImageRefTests(unittest.TestCase):
    """Image-reference normalization (CodeQL fix: segment equality, not
    substring stripping — these cases pin the exact expected behavior)."""

    def test_normalization_cases(self):
        cases = [
            ("docker.io/library/postgres:16", ("postgres", "16")),
            ("docker.io/postgres:16", ("postgres", "16")),
            ("library/postgres:16", ("postgres", "16")),
            ("postgres:16", ("postgres", "16")),
            ("postgres", ("postgres", "")),
            # A bare registry/namespace name without a path is not stripped.
            ("docker.io", ("docker.io", "")),
            ("library", ("library", "")),
            # Lookalike prefixes must NOT be stripped (segment equality).
            ("docker.io.evil.example/postgres:16", ("docker.io.evil.example/postgres", "16")),
            ("librarything/postgres:16", ("librarything/postgres", "16")),
            # First-party and port-qualified registries are preserved.
            ("localhost/lumenark-hub:latest", ("localhost/lumenark-hub", "latest")),
            ("localhost:5000/foo:1", ("localhost:5000/foo", "1")),
            # Digests.
            ("caddy:2.10@sha256:abc", ("caddy", "2.10@sha256:abc")),
            ("caddy@sha256:abc", ("caddy", "sha256:abc")),
            ("docker.io/library/caddy:2.10@sha256:abc", ("caddy", "2.10@sha256:abc")),
        ]
        for ref, expected in cases:
            with self.subTest(ref=ref):
                self.assertEqual(check_docs.split_image_ref(ref), expected)


class QuadletInstallDocsTests(unittest.TestCase):
    """The deployment.md Quadlet install cp must cover every unit file
    (slice-3 review finding: 'lumenark-hub.*' misses hyphenated units)."""

    UNITS = [
        "lumenark-hub.container",
        "lumenark-hub-db.container",
        "lumenark-hub-proxy.container",
        "lumenark-hub.network",
    ]

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        for f in self.UNITS:
            write(self.root, f"packaging/quadlet/{f}", "[Container]\n")
        write(self.root, "packaging/Caddyfile", "# caddy\n")

    def tearDown(self):
        self.tmp.cleanup()

    def _deploy(self, cp_line):
        write(
            self.root,
            "docs/deployment.md",
            "# Deployment\n\n```bash\n" + cp_line + "\n```\n",
        )

    def test_star_glob_covers_all_units(self):
        self._deploy(
            "cp packaging/quadlet/* packaging/Caddyfile ~/.config/containers/systemd/"
        )
        self.assertEqual(check_docs.check_quadlet_install_docs(self.root), [])

    def test_dot_glob_missing_hyphenated_units_fails(self):
        self._deploy(
            "cp packaging/quadlet/lumenark-hub.* packaging/Caddyfile ~/.config/containers/systemd/"
        )
        errors = check_docs.check_quadlet_install_docs(self.root)
        self.assertEqual(len(errors), 2, errors)
        self.assertTrue(
            any("lumenark-hub-db.container" in e for e in errors), errors
        )
        self.assertTrue(
            any("lumenark-hub-proxy.container" in e for e in errors), errors
        )

    def test_explicit_file_list_passes(self):
        self._deploy(
            "cp "
            + " ".join(f"packaging/quadlet/{f}" for f in self.UNITS)
            + " ~/.config/containers/systemd/"
        )
        self.assertEqual(check_docs.check_quadlet_install_docs(self.root), [])

    def test_skipped_without_deployment_md(self):
        self.assertEqual(check_docs.check_quadlet_install_docs(self.root), [])

    def test_skipped_without_quadlet_dir(self):
        self._deploy("cp packaging/quadlet/* ~/.config/containers/systemd/")
        import shutil

        shutil.rmtree(os.path.join(self.root, "packaging", "quadlet"))
        self.assertEqual(check_docs.check_quadlet_install_docs(self.root), [])


class BundledAssetsTests(unittest.TestCase):
    """The Bundled assets record vs. actively referenced stack images."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        write(self.root, "docs/dependencies.md", DEPS_MD_WITH_ASSETS)
        write(self.root, "compose.yaml", COMPOSE_YAML)
        write(self.root, "Containerfile", CONTAINERFILE)
        write(self.root, "packaging/quadlet/lumenark-hub-db.container", QUADLET_DB)

    def tearDown(self):
        self.tmp.cleanup()

    def test_valid_stack_passes(self):
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])

    def test_unrecorded_reference_fails(self):
        write(
            self.root,
            "compose.yaml",
            COMPOSE_YAML + "  proxy:\n    image: docker.io/library/caddy:2\n",
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(
            any("caddy" in e and "compose.yaml" in e for e in errors), errors
        )

    def test_unreferenced_row_fails(self):
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "\n## Removed",
                "\n| `docker.io/library/caddy` | `2` | Apache-2.0 | bogus. |\n\n## Removed",
            ),
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("not actively referenced" in e for e in errors), errors)

    def test_commented_out_reference_does_not_count(self):
        # A commented-out image with no rows at all: no error.
        write(
            self.root,
            "compose.yaml",
            "services:\n  db:\n    # image: docker.io/library/caddy:2\n",
        )
        write(self.root, "Containerfile", "")
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.split("## Bundled assets", 1)[0]
            + "## Bundled assets\n\n## Removed\n",
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])
        # The same commented-out image WITH a row: the row is unreferenced.
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.split("## Bundled assets", 1)[0]
            + "## Bundled assets\n\n| Asset | Version/digest pin | License (SPDX) | Obligations / notes |\n"
            + "|---|---|---|---|\n"
            + "| `docker.io/library/caddy` | `2` | Apache-2.0 | bogus. |\n\n## Removed\n",
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("not actively referenced" in e for e in errors), errors)

    def test_first_party_image_exempt(self):
        write(
            self.root,
            "compose.yaml",
            COMPOSE_YAML + "  hub:\n    image: localhost/lumenark-hub:latest\n",
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])

    def test_pin_mismatch_fails(self):
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/postgres` | `16` |", "| `docker.io/library/postgres` | `15` |"
            ),
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(
            any("postgres" in e and "15" in e and "16" in e for e in errors), errors
        )

    def test_short_and_full_names_normalize_equal(self):
        write(self.root, "compose.yaml", "services:\n  db:\n    image: postgres:16\n")
        write(self.root, "Containerfile", "")
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/rust` | `1-bookworm` | MIT OR Apache-2.0 | builder. |\n", ""
            ).replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |\n", ""
            ),
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])

    def test_containerfile_stage_alias_and_scratch_are_not_images(self):
        write(
            self.root,
            "Containerfile",
            "FROM docker.io/library/rust:1-bookworm AS builder\n"
            "FROM builder\n"
            "FROM scratch\n"
            "COPY --from=builder /x /y\n",
        )
        write(self.root, "compose.yaml", "")
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/postgres` | `16` | PostgreSQL | db image. |\n", ""
            ).replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |\n", ""
            ),
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])

    def test_quadlet_image_is_scanned(self):
        # postgres referenced only from the Quadlet unit still counts.
        write(self.root, "compose.yaml", "")
        write(self.root, "Containerfile", "")
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/rust` | `1-bookworm` | MIT OR Apache-2.0 | builder. |\n", ""
            ).replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |\n", ""
            ),
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("not actively referenced" in e for e in errors), errors)

    def test_missing_section_fails_when_images_are_referenced(self):
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.split("## Bundled assets", 1)[0] + "\n## Removed\n",
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("not in the Bundled assets" in e for e in errors), errors)

    def test_parse_bundled_assets_missing_section_is_empty(self):
        self.assertEqual(
            check_docs.parse_bundled_assets("# Deps\n\n## Approved\n"), ([], [])
        )

    def test_malformed_row_fails_loudly(self):
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |",
                "| `docker.io/library/fedora` | `42` | MIT |",
            ),
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("malformed Bundled assets row" in e for e in errors), errors)
        # The malformed fedora row must not hide the unrecorded reference.
        self.assertTrue(
            any("fedora" in e and "not in the Bundled assets" in e for e in errors),
            errors,
        )

    def test_duplicate_row_fails_loudly(self):
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "\n## Removed",
                "\n| `docker.io/library/postgres` | `16` | PostgreSQL | duplicate. |\n\n## Removed",
            ),
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(
            any("duplicate Bundled assets row" in e for e in errors), errors
        )

    def test_copy_from_external_image_is_scanned(self):
        write(
            self.root,
            "Containerfile",
            CONTAINERFILE + "COPY --from=docker.io/library/busybox:1 /bin/sh /bin/sh\n",
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(
            any("busybox" in e and "Containerfile" in e for e in errors), errors
        )
        # ...but a COPY --from of a stage alias defined above is not an image.
        self.assertEqual(
            check_docs.referenced_stack_images(self.root),
            [
                ("compose.yaml", "postgres", "16"),
                ("Containerfile", "rust", "1-bookworm"),
                ("Containerfile", "fedora", "42"),
                ("Containerfile", "busybox", "1"),
                ("packaging/quadlet/lumenark-hub-db.container", "postgres", "16"),
            ],
        )

    def test_quoted_image_value_is_unquoted(self):
        write(
            self.root,
            "compose.yaml",
            'services:\n  db:\n    image: "docker.io/library/postgres:16"\n',
        )
        write(self.root, "Containerfile", "")
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/rust` | `1-bookworm` | MIT OR Apache-2.0 | builder. |\n", ""
            ).replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |\n", ""
            ),
        )
        self.assertEqual(check_docs.check_bundled_assets(self.root), [])

    def test_pin_match_is_strict(self):
        # A recorded pin must match exactly as referenced; a leading "@"
        # in the cell does not match a digest-only reference's pin.
        write(self.root, "compose.yaml", "services:\n  db:\n    image: postgres@sha256:abc\n")
        write(self.root, "Containerfile", "")
        os.remove(os.path.join(self.root, "packaging/quadlet/lumenark-hub-db.container"))
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.replace(
                "| `docker.io/library/postgres` | `16` | PostgreSQL | db image. |",
                "| `docker.io/library/postgres` | `@sha256:abc` | PostgreSQL | db image. |",
            ).replace(
                "| `docker.io/library/rust` | `1-bookworm` | MIT OR Apache-2.0 | builder. |\n", ""
            ).replace(
                "| `docker.io/library/fedora` | `42` | MIT | runtime. |\n", ""
            ),
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(any("pin" in e and "postgres" in e for e in errors), errors)

    def test_compose_variant_files_are_scanned(self):
        write(
            self.root,
            "compose.bridge.yaml",
            "services:\n  proxy:\n    image: docker.io/library/caddy:2\n",
        )
        errors = check_docs.check_bundled_assets(self.root)
        self.assertTrue(
            any("caddy" in e and "compose.bridge.yaml" in e for e in errors), errors
        )

    def test_run_checks_includes_bundled_assets(self):
        # run_checks needs the rest of a minimal valid repo around the root.
        write(self.root, "openspec/project.md", VALID_PROJECT_MD)
        write(self.root, "openspec/specs/platform/spec.md", VALID_SPEC_MD)
        write(self.root, "README.md", VALID_README_MD)
        write(self.root, "docs/roadmap.md", "# Roadmap\n")
        write(self.root, "docs/decisions/README.md", VALID_ADR_INDEX_MD)
        write(self.root, "docs/decisions/001-first-decision.md", "# ADR-001\n")
        write(self.root, "docs/feature-map.md", VALID_FEATURE_MAP_MD)
        write(
            self.root,
            "docs/dependencies.md",
            DEPS_MD_WITH_ASSETS.split("## Bundled assets", 1)[0] + "\n## Removed\n",
        )
        errors = check_docs.run_checks(self.root)
        self.assertTrue(any("not in the Bundled assets" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
