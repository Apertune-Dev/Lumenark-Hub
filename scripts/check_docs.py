#!/usr/bin/env python3
"""Docs consistency checks for Lumenark Hub.

Finds broken local links, spec domains missing from their indexes, ADRs
missing from the decisions index, and specs that violate the OpenSpec
Requirement/Scenario format.

Run: python3 scripts/check_docs.py
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

LINK_RE = re.compile(r"\[[^\]]*\]\(([^)\s#]+)(?:#[^)]*)?\)")
ADR_FILE_RE = re.compile(r"\d{3}-.*\.md$")

# One-way crate dependency direction (M1 design §1): a crate may only depend on
# crates later in this list. Update when the workspace changes; the M1 change's
# design.md is the authoritative list.
CRATE_ORDER = [
    "lumenark-hub-app",
    "lumenark-hub-cli",
    "lumenark-hub-api",
    "lumenark-hub-identity",
    "lumenark-hub-db",
    "lumenark-hub-storage",
    "lumenark-hub-core",
]


def _read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def iter_markdown(root):
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d != ".git"]
        if dirpath.endswith(os.path.join("openspec", "changes")):
            # Archived changes are historical records; their relative links
            # may rot, so they are excluded from link checking.
            dirnames[:] = [d for d in dirnames if d != "archive"]
        for name in sorted(filenames):
            if name.endswith(".md"):
                yield os.path.join(dirpath, name)


def check_links(root):
    """Every local markdown link must resolve to an existing file or directory."""
    errors = []
    for path in iter_markdown(root):
        for m in LINK_RE.finditer(_read(path)):
            target = m.group(1)
            if target.startswith(("http://", "https://", "mailto:")):
                continue
            full = os.path.normpath(os.path.join(os.path.dirname(path), target))
            if not os.path.exists(full):
                errors.append(
                    f"{os.path.relpath(path, root)}: broken link -> {target}"
                )
    return errors


def _listed_domains(project_md_text):
    """Domains listed in the '## Spec Domains' table of openspec/project.md."""
    section = project_md_text.split("## Spec Domains", 1)
    if len(section) < 2:
        return set()
    body = section[1].split("\n## ", 1)[0]
    return set(re.findall(r"`([a-z][a-z0-9-]*)`", body))


def check_spec_domains(root):
    """Specs on disk, domains in openspec/project.md, and the README table must agree."""
    errors = []
    specs_dir = os.path.join(root, "openspec", "specs")
    present = {
        d
        for d in os.listdir(specs_dir)
        if os.path.isdir(os.path.join(specs_dir, d))
    }
    listed = _listed_domains(_read(os.path.join(root, "openspec", "project.md")))
    for d in sorted(listed - present):
        errors.append(
            f"openspec/project.md lists domain '{d}' but openspec/specs/{d}/ is missing"
        )
    for d in sorted(present - listed):
        errors.append(
            f"openspec/specs/{d}/ exists but is not listed in openspec/project.md"
        )
    readme = _read(os.path.join(root, "README.md"))
    readme_domains = set(re.findall(r"openspec/specs/([a-z0-9-]+)/spec\.md", readme))
    for d in sorted(present - readme_domains):
        errors.append(f"README.md spec table is missing domain '{d}'")
    for d in sorted(readme_domains - present):
        errors.append(f"README.md links to openspec/specs/{d}/spec.md which does not exist")
    return errors


def check_adr_index(root):
    """Every numbered ADR must be listed in docs/decisions/README.md, and vice versa."""
    errors = []
    decisions = os.path.join(root, "docs", "decisions")
    index = _read(os.path.join(decisions, "README.md"))
    for f in sorted(os.listdir(decisions)):
        if ADR_FILE_RE.match(f) and f"]({f})" not in index:
            errors.append(f"docs/decisions/{f} is not listed in docs/decisions/README.md")
    for m in re.finditer(r"\]\((\d{3}-[^)#]+\.md)\)", index):
        if not os.path.exists(os.path.join(decisions, m.group(1))):
            errors.append(f"docs/decisions/README.md links to missing {m.group(1)}")
    return errors


def check_spec_format(root):
    """Every spec needs a Requirements section; every Requirement needs a Scenario."""
    errors = []
    specs_dir = os.path.join(root, "openspec", "specs")
    for domain in sorted(os.listdir(specs_dir)):
        path = os.path.join(specs_dir, domain, "spec.md")
        if not os.path.isdir(os.path.join(specs_dir, domain)):
            continue
        if not os.path.exists(path):
            errors.append(f"openspec/specs/{domain}/spec.md is missing")
            continue
        text = _read(path)
        if "## Requirements" not in text:
            errors.append(f"{domain}: missing '## Requirements' section")
        reqs = re.split(r"^### Requirement:", text, flags=re.M)[1:]
        if not reqs:
            errors.append(f"{domain}: no '### Requirement:' found")
        for i, req in enumerate(reqs, 1):
            if "#### Scenario:" not in req:
                errors.append(f"{domain}: requirement {i} has no '#### Scenario:'")
    return errors


def check_dependency_direction(root):
    """Hub crates may only depend on crates later in CRATE_ORDER (M1 design §1)."""
    errors = []
    workspace = os.path.join(root, "Cargo.toml")
    if not os.path.exists(workspace):
        return errors  # no Rust workspace yet
    text = _read(workspace)
    m = re.search(r"members\s*=\s*\[(.*?)\]", text, re.S)
    if not m:
        return errors
    order = {name: i for i, name in enumerate(CRATE_ORDER)}
    for member in re.findall(r'"([^"]+)"', m.group(1)):
        toml = os.path.join(root, member, "Cargo.toml")
        name = os.path.basename(member.rstrip("/"))
        if not os.path.exists(toml):
            errors.append(f"{member}: missing Cargo.toml")
            continue
        for line in _read(toml).splitlines():
            dm = re.match(r"\s*(lumenark-hub-[a-z-]+)\s*(\.workspace|=)", line)
            if not dm:
                continue
            dep = dm.group(1)
            if dep == name:
                continue
            if dep not in order or name not in order:
                errors.append(
                    f"{name}: unknown hub crate '{dep}' — update CRATE_ORDER in "
                    "scripts/check_docs.py"
                )
                continue
            if order[dep] <= order[name]:
                errors.append(
                    f"{name} depends on {dep}, violating the one-way direction "
                    "app → api → identity → db → storage → core (M1 design §1, extended in M2)"
                )
    return errors


def check_notice(root):
    """NOTICE must be generated and current (licensing.md: never edit by hand).

    Skipped when the root has no Cargo.lock (not a Rust workspace checkout,
    e.g. a temp test root).
    """
    if not os.path.exists(os.path.join(root, "Cargo.lock")):
        return []
    import generate_notice

    return generate_notice.check(root)


def run_checks(root):
    errors = []
    errors += check_links(root)
    errors += check_spec_domains(root)
    errors += check_adr_index(root)
    errors += check_spec_format(root)
    errors += check_dependency_direction(root)
    errors += check_notice(root)
    return errors


def main():
    errors = run_checks(ROOT)
    if errors:
        print("Docs check FAILED:")
        for e in errors:
            print(" -", e)
        return 1
    print(
        "Docs check passed: links, spec domains, ADR index, spec format, "
        "dependency direction, and NOTICE are consistent."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
