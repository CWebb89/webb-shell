# Packaging and deployment tooling

This directory keeps the reusable operating-system packaging and deployment
helpers that were exercised during the Software Manager release. Generated
packages, archives, manifests, logs, screenshots and machine-specific root
activation scripts are intentionally not committed.

## Native Arch package

`packaging/arch/` contains:

- `PKGBUILD` — builds `webb-backend` and `webb-admin` from this checkout's
  `backend/` directory with `cargo build --release --locked` and installs the
  binaries, D-Bus policy, PolicyKit action, systemd units and license.
- `webb-packages-admin.service` — root system unit (`Type=dbus`,
  `StateDirectory=webb-shell-admin` mode `0700`).
- `webb-backend.service` — user session unit (`Type=dbus`,
  `NoNewPrivileges=true`).
- `webb-shell-backend.install` — pacman install/remove notices.
- `install-package.sh` — backup-first local `pacman -U` install helper with
  optional admin service enable; never runs `-Sy`/`-Syu`.
- `uninstall-package.sh` — reversible removal helper that preserves
  `/var/lib/webb-shell-admin` state and restores backed-up prior paths.
- `acceptance-readonly.sh` — read-only package, service, PolicyKit and D-Bus
  acceptance check, including `pacman -Qqe` selected-package parity.

Build the package from a clean checkout:

```sh
(cd packaging/arch && makepkg --cleanbuild --force)
```

Install with an explicit expected package digest:

```sh
WEBB_BACKEND_PKG_SHA256=<sha256-of-pkg.tar.zst> \
  sudo bash packaging/arch/install-package.sh --apply --enable-services \
  packaging/arch/webb-shell-backend-0.1.0-1-x86_64.pkg.tar.zst
systemctl --user daemon-reload
systemctl --user enable --now webb-backend.service
```

The expected digest may instead be supplied in a `<package>.sha256` sidecar
file. Installation refuses to overwrite a differing existing D-Bus/PolicyKit
policy file and records a root-only backup under
`/var/backups/webb-shell-arch-install-<stamp>` before changing the system.

Remove the package and restore any backed-up prior paths with:

```sh
sudo bash packaging/arch/uninstall-package.sh --apply \
  --backup /var/backups/webb-shell-arch-install-<stamp>
```

Run read-only acceptance as the desktop user; optional exact installed-file
digests can be passed through `WEBB_ADMIN_SHA256`, `WEBB_BACKEND_SHA256`,
`WEBB_DBUS_CONF_SHA256` and `WEBB_POLKIT_SHA256`:

```sh
bash packaging/arch/acceptance-readonly.sh
```

## Portable worktree deployment

`tools/deploy-worktree.sh` and `tools/restore-worktree.sh` apply or restore an
exact committed tracked tree over an existing checkout while preserving unowned
untracked files. They expect a clean exported source tree and a full-tree
manifest generated from Git:

```sh
git ls-files | while IFS= read -r f; do
  mode="$(git ls-files -s -- "$f" | awk '{print $1}')"
  hash="$(sha256sum -- "$f" | awk '{print $1}')"
  printf '%s  %s  %s\n' "$mode" "$hash" "$f"
done > /tmp/webb-tree-manifest.txt
```

Dry-run first; `--apply` is required to modify the target and creates a
verified tar backup plus a list of newly introduced files outside the target:

```sh
bash tools/deploy-worktree.sh <exported-tree> /tmp/webb-tree-manifest.txt \
  <target-worktree> <backup.tar.gz>
bash tools/deploy-worktree.sh <exported-tree> /tmp/webb-tree-manifest.txt \
  <target-worktree> <backup.tar.gz> --apply
bash tools/restore-worktree.sh <backup.tar.gz> <target-worktree> \
  <backup.tar.gz.new-files.txt> --apply
```

Both scripts verify every manifest hash and file mode before and after applying
and never modify `.git` or unrelated untracked files.

## NixOS boundary

NixOS activation is distribution-specific: store paths, generation identity,
`/etc/nixos` package copies and root worker acceptance are tied to a particular
machine and release. Those operator-local scripts are intentionally not kept
here; the repository carries `backend/default.nix` and the deployment notes in
`docs/SOFTWARE-MANAGER.md`.
