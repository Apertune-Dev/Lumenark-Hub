# lumenark-hub RPM spec (M6 slice 5, OQ-16; design §6).
# Built by scripts/build-packages.sh, which stages the payload tarball
# (Source0) and substitutes the Version line from the workspace Cargo.toml.
Name:           lumenark-hub
Version:        0.1.0
Release:        1%{?dist}
Summary:        Lumenark Hub — self-hosted photo collaboration server
License:        Apache-2.0
URL:            https://github.com/Apertune-Dev/Lumenark-Hub
Source0:        lumenark-hub-%{version}-payload.tar.gz
Requires:       postgresql >= 16
Requires:       systemd
BuildArch:      x86_64

%description
Web gallery, share links with permission tiers, guest contributions, and
collaborative project sync for Lumenark clients. Apache-2.0.

After install: edit /etc/lumenark-hub/hub.env, then run
  sudo systemctl enable --now lumenark-hub
See docs/deployment.md in the source repository for TLS termination
(Caddy/nginx) and backup/restore procedures.

%prep
# Nothing to prep: Source0 is the staged filesystem payload.

%build
# Nothing to build: the payload contains the prebuilt release binary.

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}
tar -xzf %{SOURCE0} -C %{buildroot}

%pre
# Dedicated non-root service user (platform spec hardening). Runs before
# files are installed, so %attr below can reference the hub user.
getent passwd hub >/dev/null || \
  useradd --system --home-dir /var/lib/lumenark-hub --shell /sbin/nologin hub || true

%post
mkdir -p /var/lib/lumenark-hub
chown hub:hub /var/lib/lumenark-hub || true
chmod 0750 /var/lib/lumenark-hub || true
systemctl daemon-reload >/dev/null 2>&1 || true
systemctl preset lumenark-hub.service >/dev/null 2>&1 || true
echo "lumenark-hub: edit /etc/lumenark-hub/hub.env, then run:"
echo "  sudo systemctl enable --now lumenark-hub"

%preun
# On removal (not upgrade): stop and disable the service.
if [ "$1" -eq 0 ]; then
  systemctl disable --now lumenark-hub.service >/dev/null 2>&1 || true
fi

%postun
systemctl daemon-reload >/dev/null 2>&1 || true

%files
/usr/lib/lumenark-hub/hub
/usr/lib/systemd/system/lumenark-hub.service
/usr/share/doc/lumenark-hub/NOTICE
/usr/share/doc/lumenark-hub/LICENSE
%config(noreplace) /etc/lumenark-hub/hub.env
%attr(0750, hub, hub) %dir /var/lib/lumenark-hub

%changelog
* Sun Dec 27 2026 exlin <249854+exlin@users.noreply.github.com> - 0.1.0-1
- Initial package (M6 slice 5): release binary, systemd unit with
  hardening, hub.env example, NOTICE + LICENSE.
