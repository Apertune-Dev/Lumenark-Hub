#!/bin/bash
# Build .deb and .rpm packages for Lumenark Hub (M6 slice 5, OQ-16; design §6).
#
# Produces, in ./out/:
#   lumenark-hub_<version>_amd64.deb     (dpkg-deb --build)
#   lumenark-hub-<version>-1.*.x86_64.rpm (rpmbuild -bb)
#
# Both packages lay out the same filesystem (design §6):
#   /usr/lib/lumenark-hub/hub                  release binary
#   /usr/lib/systemd/system/lumenark-hub.service
#   /usr/share/doc/lumenark-hub/{NOTICE,LICENSE}
#   /etc/lumenark-hub/hub.env                  example config (conffile)
#   /var/lib/lumenark-hub/                     state dir (hub:hub, 0750)
#
# Requires: cargo, dpkg-deb, rpmbuild, rpm, tar. Run from anywhere:
#   scripts/build-packages.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

for tool in cargo dpkg-deb rpmbuild rpm tar; do
  command -v "$tool" >/dev/null || { echo "missing required tool: $tool" >&2; exit 1; }
done

# Workspace version (the [workspace.package] table in the root Cargo.toml).
VERSION="$(sed -n '/^\[workspace\.package\]/,/^\[/{/^version/ s/.*"\(.*\)".*/\1/p}' Cargo.toml | head -1)"
if [ -z "$VERSION" ]; then
  echo "could not determine workspace version from Cargo.toml" >&2
  exit 1
fi
echo "== lumenark-hub $VERSION =="

# Package Version strings map pre-release identifiers to '~': RPM forbids '-'
# outright (Name-Version-Release separator), and in Debian a hyphen splits off
# a *revision* that sorts after an absent one, so 0.1.1-alpha1 would sort
# AFTER the final 0.1.1 and apt would not upgrade. 0.1.1~alpha1 sorts before
# 0.1.1 in both dpkg and rpm, so upgrades from a pre-release to the final
# release work. Plain versions are unchanged (no '-' to map).
# (sed, not ${VERSION//-/~}: bash tilde-expands an unquoted replacement.)
PKG_VERSION="$(printf '%s' "$VERSION" | sed 's/-/~/g')"

echo "== building release binary (--locked) =="
cargo build --release --locked -p lumenark-hub-app

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
PAYLOAD="$STAGE/payload"
mkdir -p "$PAYLOAD/usr/lib/lumenark-hub" \
         "$PAYLOAD/usr/lib/systemd/system" \
         "$PAYLOAD/usr/share/doc/lumenark-hub" \
         "$PAYLOAD/etc/lumenark-hub" \
         "$PAYLOAD/var/lib/lumenark-hub"

install -m 0755 target/release/lumenark-hub-app "$PAYLOAD/usr/lib/lumenark-hub/hub"
install -m 0644 packaging/lumenark-hub.service "$PAYLOAD/usr/lib/systemd/system/lumenark-hub.service"
install -m 0644 NOTICE LICENSE "$PAYLOAD/usr/share/doc/lumenark-hub/"
install -m 0644 packaging/hub.env "$PAYLOAD/etc/lumenark-hub/hub.env"
chmod 0750 "$PAYLOAD/var/lib/lumenark-hub"

OUT="$ROOT/out"
mkdir -p "$OUT"

echo "== building .deb =="
# Version string: PKG_VERSION (see the note at the top).
DEB="$STAGE/deb"
mkdir -p "$DEB/DEBIAN"
cp -a "$PAYLOAD/." "$DEB/"
sed "s/^Version:.*/Version: $PKG_VERSION/" packaging/debian/control > "$DEB/DEBIAN/control"
install -m 0755 packaging/debian/postinst "$DEB/DEBIAN/postinst"
dpkg-deb --build --root-owner-group "$DEB" "$OUT/lumenark-hub_${PKG_VERSION}_amd64.deb"

echo "== building .rpm =="
RPMTREE="$STAGE/rpmbuild"
mkdir -p "$RPMTREE"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
tar -C "$PAYLOAD" -czf "$RPMTREE/SOURCES/lumenark-hub-${PKG_VERSION}-payload.tar.gz" .
sed "s/^Version:.*/Version:        $PKG_VERSION/" packaging/rpm/lumenark-hub.spec \
  > "$RPMTREE/SPECS/lumenark-hub.spec"
rpmbuild -bb --define "_topdir $RPMTREE" "$RPMTREE/SPECS/lumenark-hub.spec"
cp "$RPMTREE"/RPMS/x86_64/lumenark-hub-*.rpm "$OUT/"

echo
echo "== built packages =="
ls -l "$OUT"
echo
echo "== .deb contents =="
dpkg-deb -c "$OUT/lumenark-hub_${PKG_VERSION}_amd64.deb"
echo
echo "== .rpm contents =="
rpm -qpl "$OUT"/lumenark-hub-*.rpm
