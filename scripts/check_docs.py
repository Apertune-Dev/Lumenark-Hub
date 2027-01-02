#!/usr/bin/env python3
"""Docs consistency checks for Lumenark Hub.

Finds broken local links, spec domains missing from their indexes, ADRs
missing from the decisions index, specs that violate the OpenSpec
Requirement/Scenario format, crate dependencies that violate the
one-way direction, feature-map rows that name requirements or domains
that do not exist, container images referenced by the deployment stack
(the compose files, packaging/quadlet/, Containerfile) that are missing
from the Bundled assets record (docs/dependencies.md), Quadlet install
commands in docs/deployment.md that miss unit files, and — with
--release-tag TAG — release tags that do not match the workspace
version in Cargo.toml (docs/versioning.md).

Run: python3 scripts/check_docs.py [--release-tag vX.Y.Z[-id]]
"""

import argparse
import fnmatch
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


# --- Bundled assets: non-crate third-party images referenced by the stack ---

BUNDLED_ASSETS_SECTION = "## Bundled assets"

# First-party images built from this repo's own Containerfile are exempt:
# their attributions come from the generated NOTICE inside the image
# (default-pq-tls-proxy design §4).
FIRST_PARTY_IMAGE_PREFIX = "localhost/lumenark-hub"


def parse_bundled_assets(dependencies_md_text):
    """Parse the '## Bundled assets' table of docs/dependencies.md.

    Returns (rows, errors): rows is [ {asset, pin, license, notes} ], errors
    lists malformed rows (fewer than four cells or an empty asset) and
    duplicate assets — a malformed row must not silently hide an unrecorded
    image. A missing section means ([], []).
    """
    section = dependencies_md_text.split(BUNDLED_ASSETS_SECTION, 1)
    if len(section) < 2:
        return [], []
    body = section[1].split("\n## ", 1)[0]
    rows = []
    errors = []
    seen = set()
    for line in body.splitlines():
        line = line.strip()
        if not line.startswith("|"):
            continue
        fields = [f.strip() for f in line.split("|")[1:-1]]
        asset = fields[0].strip("`") if fields else ""
        if asset == "Asset" or (asset and set(asset) <= {"-"}):
            continue  # header or separator row
        if len(fields) < 4 or not asset:
            errors.append(f"malformed Bundled assets row: {line!r}")
            continue
        name, _pin = split_image_ref(asset)
        if name in seen:
            errors.append(f"duplicate Bundled assets row for '{name}'")
            continue
        seen.add(name)
        rows.append(
            {
                "asset": asset,
                "pin": fields[1].strip("`"),
                "license": fields[2],
                "notes": fields[3],
            }
        )
    return rows, errors


def split_image_ref(ref):
    """Split an image reference into (name, pin).

    'docker.io/library/postgres:16' -> ('postgres', '16');
    'caddy:2.10@sha256:abc' -> ('caddy', '2.10@sha256:abc');
    'caddy@sha256:abc' -> ('caddy', 'sha256:abc');
    'localhost/lumenark-hub:latest' -> ('localhost/lumenark-hub', 'latest').
    The default registry (docker.io) and the official-images library
    namespace are dropped so equivalent spellings compare equal.
    """
    ref = ref.strip()
    name_tag, _, digest = ref.partition("@")
    colon = name_tag.rfind(":")
    if colon > name_tag.rfind("/"):
        name, tag = name_tag[:colon], name_tag[colon + 1 :]
    else:
        name, tag = name_tag, ""
    # Drop the default registry / official-images namespace by comparing
    # whole path segments, not by stripping a URL substring: image
    # references are not URLs, and segment equality cannot be bypassed by
    # a lookalike prefix (CodeQL py/incomplete-url-substring-sanitization
    # flags startswith-and-slice sanitization).
    segments = name.split("/")
    if len(segments) > 1 and segments[0] == "docker.io":
        segments = segments[1:]
    if len(segments) > 1 and segments[0] == "library":
        segments = segments[1:]
    name = "/".join(segments)
    pin = tag + ("@" + digest if tag and digest else digest)
    return name, pin


def _is_first_party_image(name):
    return name.startswith(FIRST_PARTY_IMAGE_PREFIX)


def _active_lines(text):
    """Non-empty, non-comment lines (commented-out references do not count)."""
    for line in text.splitlines():
        stripped = line.strip()
        if stripped and not stripped.startswith("#"):
            yield line


def referenced_stack_images(root):
    """Images actively referenced in the compose files, Containerfile, quadlet.

    Returns a list of (source, name, pin) with normalized names. First-party
    images (localhost/lumenark-hub*, built from this repo's own Containerfile)
    and 'scratch' are excluded. All root files named compose*.yaml/.yml are
    scanned, so every stack variant (e.g. compose.bridge.yaml) is covered.
    """
    refs = []

    def add(source, raw):
        name, pin = split_image_ref(raw.strip().strip("\"'"))
        if name == "scratch" or _is_first_party_image(name):
            return
        refs.append((source, name, pin))

    for fname in sorted(os.listdir(root)):
        if not fname.startswith("compose") or not fname.endswith((".yaml", ".yml")):
            continue
        path = os.path.join(root, fname)
        if not os.path.isfile(path):
            continue
        for line in _active_lines(_read(path)):
            m = re.match(r"\s*image:\s*([^\s#]+)", line)
            if m:
                add(fname, m.group(1))

    containerfile = os.path.join(root, "Containerfile")
    if os.path.exists(containerfile):
        aliases = set()
        for line in _active_lines(_read(containerfile)):
            m = re.match(
                r"\s*FROM\s+(?:--platform=\S+\s+)?(\S+)(?:\s+AS\s+(\S+))?",
                line,
                re.IGNORECASE,
            )
            if m:
                ref, alias = m.group(1), m.group(2)
                if ref not in aliases:
                    add("Containerfile", ref)
                if alias:
                    aliases.add(alias)
                continue
            # COPY --from=<ref>: a stage alias defined above is not an image;
            # anything else is an external image reference and must be recorded.
            if re.match(r"\s*COPY\b", line, re.IGNORECASE):
                m = re.search(r"--from=(\S+)", line)
                if m and m.group(1) not in aliases:
                    add("Containerfile", m.group(1))

    quadlet = os.path.join(root, "packaging", "quadlet")
    if os.path.isdir(quadlet):
        for fname in sorted(os.listdir(quadlet)):
            if not fname.endswith(".container"):
                continue
            source = f"packaging/quadlet/{fname}"
            for line in _active_lines(_read(os.path.join(quadlet, fname))):
                m = re.match(r"\s*Image=(\S+)", line)
                if m:
                    add(source, m.group(1))
    return refs


def check_bundled_assets(root):
    """Bundled assets record vs. actively referenced stack images, both ways.

    Every image actively referenced in the compose files (compose*.yaml),
    packaging/quadlet/, or Containerfile (including external images pulled
    via COPY --from) must appear in the '## Bundled assets' table of
    docs/dependencies.md with a matching version/digest pin, and every table
    row must be actively referenced (commented-out references do not count).
    Malformed or duplicate table rows are errors. Skipped when the root has
    no docs/dependencies.md (temp test roots).
    """
    deps_path = os.path.join(root, "docs", "dependencies.md")
    if not os.path.exists(deps_path):
        return []
    rows, errors = parse_bundled_assets(_read(deps_path))
    recorded = {}
    for row in rows:
        name, _pin = split_image_ref(row["asset"])
        recorded[name] = row["pin"]
    referenced = referenced_stack_images(root)
    referenced_names = {name for _source, name, _pin in referenced}
    for source, name, pin in referenced:
        if name not in recorded:
            errors.append(
                f"image '{name}' referenced in {source} is not in the Bundled "
                "assets table of docs/dependencies.md — review and record it "
                "(licensing.md: never add an asset silently)"
            )
        elif recorded[name] != pin:
            errors.append(
                f"Bundled assets records '{name}' pin '{recorded[name]}' but "
                f"{source} references pin '{pin}' — re-verify the license and "
                "update docs/dependencies.md"
            )
    for name in sorted(set(recorded) - referenced_names):
        if _is_first_party_image(name):
            continue
        errors.append(
            f"Bundled assets row '{name}' is not actively referenced by "
            "compose.yaml, packaging/quadlet/, or Containerfile — remove the "
            "row or restore the reference"
        )
    return errors


def workspace_version(root):
    """Version from the [workspace.package] table of the root Cargo.toml.

    Returns None when there is no Rust workspace version to compare against
    (e.g. a temp test root), like check_dependency_direction does.
    """
    path = os.path.join(root, "Cargo.toml")
    if not os.path.exists(path):
        return None
    m = re.search(r"^\[workspace\.package\](.*?)(?=^\[|\Z)", _read(path), re.S | re.M)
    if not m:
        return None
    vm = re.search(r'^version\s*=\s*"([^"]+)"', m.group(1), re.M)
    return vm.group(1) if vm else None


def check_release_tag(root, tag):
    """A release tag must match the workspace version (docs/versioning.md).

    The tag is 'v' + the workspace version, pre-release identifier included
    (e.g. version 0.1.2-alpha <-> tag v0.1.2-alpha). Package versions and
    hub_version derive from the Cargo.toml version, so a tag cut before the
    version bump publishes packages labeled with the previous version.
    """
    version = workspace_version(root)
    if version is None:
        return []
    expected = "v" + version
    if tag != expected:
        return [
            f"release tag '{tag}' does not match the workspace version "
            f"'{version}' in Cargo.toml (expected '{expected}'); bump the "
            "workspace version and re-tag (docs/versioning.md)"
        ]
    return []


def _spec_requirements(root):
    """Requirement names per domain, from openspec/specs/<domain>/spec.md."""
    specs = {}
    specs_dir = os.path.join(root, "openspec", "specs")
    if not os.path.isdir(specs_dir):
        return specs
    for domain in sorted(os.listdir(specs_dir)):
        path = os.path.join(specs_dir, domain, "spec.md")
        if not os.path.isdir(os.path.join(specs_dir, domain)):
            continue
        if not os.path.exists(path):
            continue
        specs[domain] = re.findall(r"^### Requirement:\s*(.+?)\s*$", _read(path), re.M)
    return specs


def check_feature_map(root):
    """docs/feature-map.md names existing requirements and uses every domain.

    Each table row needs four columns; the requirements cell lists
    `domain`: Name pairs separated by ';', names separated by ','.
    Requirement names must not contain commas.
    """
    place = "docs/feature-map.md"
    path = os.path.join(root, place)
    if not os.path.exists(path):
        return [f"{place} is missing"]
    specs = _spec_requirements(root)
    errors = []
    named = set()
    for line in _read(path).splitlines():
        line = line.strip()
        if not line.startswith("|"):
            continue
        row = [cell.strip() for cell in line.strip("|").split("|")]
        if all(set(cell) <= {"-", ":", " "} for cell in row):
            continue  # separator row
        if row[0] == "The user wants to":
            continue  # header row
        where = f'{place}: row "{row[0]}"'
        if len(row) != 4:
            errors.append(f"{where} needs four columns")
            continue
        for part in row[3].split(";"):
            part = part.strip()
            if not part:
                continue
            m = re.fullmatch(r"`([^`]+)`:\s*(.+)", part)
            if not m:
                errors.append(
                    f"{where} needs requirements like `sharing`: Share Management"
                )
                continue
            domain, names = m.group(1), m.group(2)
            if domain not in specs:
                errors.append(
                    f'{where} names domain "{domain}", which openspec/specs does not have'
                )
                continue
            named.add(domain)
            for name in (n.strip() for n in names.split(",")):
                if name and name not in specs[domain]:
                    errors.append(
                        f'{where} names "{name}", which openspec/specs/{domain} does not have'
                    )
    for domain in sorted(set(specs) - named):
        errors.append(f"{place}: nothing uses the domain {domain}")
    return errors


def check_quadlet_install_docs(root):
    """The Quadlet install command in docs/deployment.md must copy every
    file in packaging/quadlet/ — a glob that misses units (e.g.
    'lumenark-hub.*' misses the hyphenated 'lumenark-hub-db.container')
    leaves the operator with a broken stack (slice-3 review finding).
    Skipped when either side is missing (temp test roots).
    """
    quadlet_dir = os.path.join(root, "packaging", "quadlet")
    deploy = os.path.join(root, "docs", "deployment.md")
    if not os.path.isdir(quadlet_dir) or not os.path.exists(deploy):
        return []
    units = sorted(
        f
        for f in os.listdir(quadlet_dir)
        if os.path.isfile(os.path.join(quadlet_dir, f))
    )
    if not units:
        return []
    covered = set()
    for line in _read(deploy).splitlines():
        if "cp " not in line or "packaging/quadlet" not in line:
            continue
        for token in line.split():
            token = token.strip("`")
            if token.rstrip("/") == "packaging/quadlet":
                covered.update(units)
                continue
            if not token.startswith("packaging/quadlet/"):
                continue
            pattern = token[len("packaging/quadlet/") :].rstrip("/")
            for f in units:
                if fnmatch.fnmatch(f, pattern):
                    covered.add(f)
    return [
        f"docs/deployment.md Quadlet install command does not copy "
        f"packaging/quadlet/{f} — fix the cp glob (every unit must be "
        "installed or the stack is broken)"
        for f in units
        if f not in covered
    ]


def run_checks(root, release_tag=None):
    errors = []
    errors += check_links(root)
    errors += check_spec_domains(root)
    errors += check_adr_index(root)
    errors += check_spec_format(root)
    errors += check_dependency_direction(root)
    errors += check_feature_map(root)
    errors += check_bundled_assets(root)
    errors += check_quadlet_install_docs(root)
    errors += check_notice(root)
    if release_tag is not None:
        errors += check_release_tag(root, release_tag)
    return errors


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Docs consistency checks for Lumenark Hub."
    )
    parser.add_argument(
        "--release-tag",
        metavar="TAG",
        help="release tag being published; must equal 'v' + the workspace "
        "version in Cargo.toml (docs/versioning.md). Passed by the release "
        "workflow gate; omitted for ordinary branch CI.",
    )
    args = parser.parse_args(argv)
    errors = run_checks(ROOT, release_tag=args.release_tag)
    if errors:
        print("Docs check FAILED:")
        for e in errors:
            print(" -", e)
        return 1
    print(
        "Docs check passed: links, spec domains, ADR index, spec format, "
        "dependency direction, feature map, bundled assets, and NOTICE are "
        "consistent."
        + (
            f" Release tag {args.release_tag} matches the workspace version."
            if args.release_tag
            else ""
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
