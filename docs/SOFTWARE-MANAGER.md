# Software Manager — Rust backend and QML integration

This document is the architecture, contract and handoff record for the
Quickshell software-management path. It describes what the code implements; the
source is authoritative when this document and the tree disagree.

## Architecture

```
Quickshell QML (SoftwarePopup / PackageService / ConfirmDialog / PolkitPopup)
        | session D-Bus org.webbshell.Packages1
Unprivileged Rust session service (webb-backend, per-user systemd unit)
        | restricted typed system D-Bus org.webbshell.PackagesAdmin1
Administrative Rust service (webb-admin, root systemd unit)
        | PolicyKit action org.webbshell.Packages.admin + PolkitPopup agent
PackageBackend trait -> NixBackend (NixOS) or ArchBackend (pacman)
        | shared /run/webb-package.lock, durable state and transaction journals
Session service -> QML operation history, preview and live feedback
```

* `backend/` is the Rust crate. `webb-backend` is the session service;
  `webb-admin` is the privileged system service. Both binaries are built from
  the same crate and pinned by `backend/Cargo.lock`.
* The vetted packaging copy lives at `/etc/nixos/packages/webb-backend` on the
  deployed NixOS machine. **When `backend/` changes, sync it to that package
  directory before rebuilding the system generation** (the NixOS module builds
  that copy). See "Deployment, backup and restore" below.
* `modules/software/webb-packages.nix` adds the root service and links the
  package's D-Bus policy and PolicyKit action. `modules/software/package-helper.nix`
  remains the root-checked `webb-package add|remove` script for the terminal
  fallback and shares `/run/webb-package.lock`.
* `bin/packages.sh` dispatches read-only/operation/preview calls to
  `bin/packages-dbus.sh` (session D-Bus over `busctl --user`) and keeps the
  shell fallbacks for environments without the Rust session service. The QML
  `PackageService` only invokes `bin/packages.sh`.

## D-Bus contracts

### Session service (user bus)

Name `org.webbshell.Packages`, object `/org/webbshell/Packages`, interface
`org.webbshell.Packages1`.

| Method | Signature | Result | Notes |
| --- | --- | --- | --- |
| `GetVersion` | `-` | `s` | Crate version. |
| `GetOs` | `-` | `s` | `/etc/os-release` ID. |
| `GetBackend` | `-` | `s` | `nix`, `pacman`, or `unsupported`. |
| `GetSelectedPackages` | `-` | `as` | NixOS declarative selection / Arch explicit `pacman -Qqe` list. |
| `Search` | `s` | `s` | JSON array; bounded read-only search. |
| `GetGenerations` | `-` | `s` | JSON array; NixOS only. |
| `GetCapabilities` | `-` | `s` | JSON capability view including `selectedPackagesScope`. |
| `PreviewOperation` | `ss` (kind, target) | `s` | Read-only transaction preview for the confirmation dialog. Never mutates. |
| `RequestOperation` | `sss` (kind, target, token) | `s` | JSON operation snapshot; returns after durable acceptance, before authorization/execution. |
| `GetOperation` | `s` (id) | `s` | JSON operation snapshot; queryable after popup close/reconnect. |
| `GetActiveOperation` | `-` | `s` | JSON snapshot or literal `null`. |
| `GetRecentOperations` | `u` (limit) | `s` | JSON array, newest first, bounded. |
| `CancelOperation` | `s` (id) | `s` | Cancels queued/awaiting-authorization work; rejects running. |

Mutation/preview/cancel methods verify the session-bus caller's Unix uid against
the service uid (fail closed) before forwarding. The session broker never
accepts a UID or username from QML.

`GetCapabilities` reports `selectedPackages: bool` and
`selectedPackagesScope: "declarative_selection" | "explicit_installed" | "unsupported"`.
NixOS's selected list is the declarative `packages.json` selection, not the
currently applied system profile; Arch's selected list is the explicit
`pacman -Qqe` set, not the full `pacman -Qq` installed set (dependencies are
excluded).

### Administrative service (system bus)

Name `org.webbshell.PackagesAdmin`, object
`/org/webbshell/PackagesAdmin`, interface
`org.webbshell.PackagesAdmin1`.

| Method | Signature | Result | Notes |
| --- | --- | --- | --- |
| `GetVersion` | `-` | `s` | Crate version. |
| `GetCapabilities` | `-` | `s` | JSON distribution capability record. |
| `RequestOperation` | `sss` | `s` | Validates, checks caller-scoped idempotency, acquires the shared lock, durably persists acceptance, returns immediately; authorization/execution runs asynchronously. |
| `GetOperation` | `s` | `s` | Caller-scoped snapshot. |
| `GetActiveOperation` | `-` | `s` | Caller-scoped snapshot or `null`. |
| `GetRecentOperations` | `u` | `s` | Newest-first caller-scoped JSON array, bounded to 25 entries. |
| `CancelOperation` | `s` | `s` | Caller-scoped cancel before execution; running transactions are rejected as `operation_running`. |

All methods that return operation data resolve the D-Bus sender's identity
(`DBusIdentityResolver`: uid, pid, username). Each operation records
`callerUid` and `actor`. Non-root callers can only read, list, cancel or
reuse tokens for their own operations; uid 0 (root) can inspect and administer
all operations. Legacy records without `callerUid` are visible only to root.
A repeated token for a different caller, kind or target is rejected as
`token_conflict`; a repeated token with matching parameters returns the
existing operation without rerunning it. Internal Rust methods used by unit
tests have an unscoped form, but the D-Bus boundary always resolves and applies
the caller identity.

Explicitly supported operation kinds are `install`, `remove`, `rebuild`,
`update` and `rollback`. Unknown kinds, malformed package attributes, oversized
targets/tokens, control characters and non-empty targets on targetless
operations are rejected. There is no arbitrary-command, executable-path,
environment-override or file-write method. Validators accept Nix nested
attributes (`python3Packages.numpy`) and Arch names containing `+` or `@`;
the backend validates the final target authoritatively.

Errors are returned as D-Bus method failures with a stable code prefix:
`busy`, `unknown_operation`, `invalid_target`, `invalid_token`,
`token_conflict`, `access_denied`, `unsupported_operation`,
`caller_identity_unavailable`, `lock_unavailable`, `operation_running`,
`state_write_failed`, `recovery_failed`, `preview_failed`,
`admin_unavailable`, `admin_error`.

## Authorization and operation ownership

The privilege model is unchanged from the previous implementation:

1. QML `PackageService` only calls the unprivileged session service. No QML
   path constructs a privileged command.
2. The session service forwards typed requests over the system bus as the
   desktop user. System D-Bus policy (`org.webbshell.PackagesAdmin.conf`)
   allows owning the name as root and sending to it only from `wheel` (root
   included); other users are denied before dispatch.
3. `webb-admin` resolves the actual system-bus caller's uid/pid/name, builds a
   PolicyKit `system-bus-name` subject for that connection, and calls
   `CheckAuthorization` for action `org.webbshell.Packages.admin` with user
   interaction enabled. PolicyKit's existing root/wheel admin rule
   (`auth_admin` / `auth_admin_keep`) is retained; there are no new grants,
   no passwordless path and no policy edits in this change.
4. The existing Quickshell `PolkitPopup` / `PolkitAgent` handles the prompt and
   cancellation. No competing agent is registered and no password is passed
   through `PackageService` or stored.
5. Authorization results are distinct: `Authorized`; `Denied`
   (`authorization_denied`, state `failed`); `Cancelled`
   (`authorization_cancelled` or `cancelled_by_request`, state `cancelled`);
   `MissingAgent` (`authorization_missing_agent`); or `Unavailable`
   (`authorization_unavailable`). Any non-authorized result leaves system
   state untouched.
6. Caller-scoped reads/cancel/tokens enforce operation ownership as described
   above. The session service keeps its system-bus connection alive so the
   privileged service can resolve the original caller's identity; if the
   caller connection vanishes, authorization fails closed.

The existing `webb-package` script and `bin/nixos/*.sh` interactive fallbacks
remain available. `webb-package` and the mutation scripts use the same
`/run/webb-package.lock`; `webb-admin` acquires it non-blocking and returns
`busy` on contention. A running transaction is never cancelled by the API.

## Operation lifecycle, persistence and recovery

States: `queued`, `awaiting_authorization`, `running`, `succeeded`,
`failed`, `cancelled`, `interrupted`. Legal transitions are enforced:
`queued -> awaiting_authorization | cancelled | interrupted`,
`awaiting_authorization -> running | failed | cancelled | interrupted`,
`running -> succeeded | failed | interrupted`, and terminal states never
transition again. Running cancellation is disabled (`operation_running`).
Queued/awaiting cancels atomically become terminal `cancelled` before the
worker or authorization prompt can run, and notify PolicyKit cancellation.

The record carries the operation id (collision-resistant nanoseconds + pid +
monotonic sequence, checked against existing ids), request token, kind,
sanitized target, timestamps, `callerUid`, actor, authorization result, exit
status, stable error code, bounded output, `outputTruncated`,
`outputIncomplete`, and durable outcome evidence (`outcomeRecorded`,
`outcomeSuccess`, `outcomeUncertain`).

### Durable state

* State is persisted at `/var/lib/webb-shell-admin/operations.json`
  (directory `0700`, file `0600`, retained to 25 operations; idempotency
  tokens are pruned with their records).
* Snapshot writes are serialized behind a write gate so an older snapshot
  cannot overwrite a newer one. Writes use collision-resistant temporary names,
  fsync the file and directory, and propagate failures.
* Operation acceptance is durable: if the acceptance persist fails, the
  in-memory operation is rolled back and the caller receives
  `state_write_failed`; no worker or lock is left behind. Pre-authorization
  and pre-execution state is persisted before execution can start.
* Progress output is persisted at a bounded interval (at most once per
  `MAX_PROGRESS_PERSIST_INTERVAL_MS` = 500 ms) while running.
* Malformed or unreadable startup state is preserved by renaming it to a
  collision-resistant `.operations.json.corrupt-<nonce>` /
  `.unreadable-<nonce>` file before a fresh state is written. If preservation
  itself fails, persistence is blocked and acceptance fails closed rather than
  overwriting the unreadable file.
* Journal logging is bounded and sanitized:
  `journalctl -u webb-packages-admin`, `journalctl --user -u webb-backend`,
  and `journalctl --user -u webb-shell`. Credentials/tokens/passwords are never
  logged.

### Durable transaction worker and exclusive execution

Authorized operations do not execute inside the administrative D-Bus process.
`webb-admin` writes a durable transaction journal under
`/var/lib/webb-shell-admin/transactions/` (mode `0700` directory, `0600`
files, atomic fsync writes), launches an independent root transient systemd
service via `systemd-run --collect --unit=webb-transaction-<id>` running
`webb-admin --worker <journal_path>`, and monitors the journal. While the
admin service holds the shared package lock, it binds a private
per-transaction Unix socket (`0600`, in the transaction directory) and hands
the open shared-lock descriptor to the worker using `SCM_RIGHTS`. A two-way
handshake confirms the worker received the descriptor before the admin closes
its own handle, so the shared lock remains continuously held across the
launcher-to-worker handoff (the same open file description owns the lock). The
socket is removed after handoff or failure. The worker process is in its own
systemd unit/cgroup: restarting or terminating `webb-packages-admin.service`
(including the restart performed by NixOS `switch-to-configuration`, which
itself waits on the separate `nixos-rebuild-switch-to-configuration.service`
transient unit) does not terminate the worker or release transaction ownership.

The worker holds the same shared package lock as the fallback scripts
(`/run/webb-package.lock` on NixOS, `/run/webb-shell-packages.lock` on Arch)
continuously through the handoff, re-checks that the journal has not been
aborted before executing, runs backend configuration recovery under that lock,
writes journal state `running` with its pid/start time before calling the
backend, persists bounded progress at the same 500 ms interval, and writes a
final `completed` journal containing the outcome evidence (`success`,
`uncertain`, exit code, bounded output, error code/message) before releasing
the lock. Direct worker invocations without a handoff socket retain the
bounded shared-lock retry path. If the most recent operation is already terminal
and its worker is still closing the lock descriptor, a new request retries
shared-lock acquisition briefly (up to 2 s) before reporting `busy`; an active
operation or unrelated lock holder is still rejected as `busy`. If the worker
exits without writing `completed`, the journal remains `running` and the
operation is marked `interrupted`/`outcome_uncertain`; it is never retried
automatically. Worker launch or lock-handoff failure aborts/removes the journal
and socket while the admin still holds the lock, so even a racing worker cannot
execute.

Administrative startup and maintenance never acquire the shared lock
blockingly. `AdminService` construction reads durable state/journals and
defers reconciliation when the transaction lock is busy; `webb-admin` starts a
background maintenance loop that reconciles completed journals and runs
configuration recovery only when a non-blocking lock attempt succeeds. This
prevents deadlocks between a restarted admin service and a still-running
transaction worker while still preventing concurrent operations. Overlapping
requests are rejected as `busy` while the persisted operation is active, even
after an admin restart.

### Restart reconciliation

Startup and maintenance never mark success merely because the service restarted
or a generation changed, and never rerun an uncertain operation:

* Active `queued` or `awaiting_authorization` records become `interrupted`
  with `service_restarted` (no mutation had started).
* A `running` record whose transaction journal is `completed` is reconciled
  to `succeeded`, `failed` or `interrupted` (uncertain) from the journal
  outcome evidence and bounded output. A legacy record with recorded outcome
  fields but no journal follows the same evidence-based reconciliation.
* A `running` record whose journal is still `launching` or `running` while
  the shared lock is held stays active and is reconciled after the worker
  completes. If the lock is free and the worker left no completion evidence,
  the operation becomes `interrupted` with `outcome_uncertain` and is not
  retried. A `launching` journal receives a bounded start-grace window so a
  just-launched worker cannot be mistaken for a dead one.
* A `running` record with no journal/outcome evidence becomes `interrupted`
  with `outcome_uncertain`.
* When execution finishes, the worker persists the completed journal while
  still holding the lock. If persisting the administrative state fails, the
  service marks the in-memory result `interrupted`/`outcome_uncertain` and
  keeps the journal; it never reports success without durable evidence.

### NixOS configuration transactions

`NixBackend` treats each declarative configuration edit as a durable
transaction in `<config_dir>/.webb-backend-tx/` (mode `0700`, journal files
`0600`):

* Before writing a candidate `modules/software/packages.json`, the backend
  durably records the original bytes, candidate bytes and original metadata
  (mode, uid, gid) in `package-edit.json`, then atomically replaces the file
  with original ownership/mode preserved (`fchown`/`fchmod` + rename + fsync).
* It re-reads the file before writing and after `nix eval` to detect concurrent
  external modifications. External changes are never overwritten; the journal
  is archived as `conflict-*.json` for evidence and the operation fails with
  `concurrent_modification`. Candidate validation runs
  `nixosConfigurations.<host>.config.system.build.toplevel.drvPath`.
* Validation failure/timeout restores the original configuration if the file
  still matches the candidate. If restoration fails, the journal is kept and
  the operation reports `restore_failed` as an uncertain outcome. Pending
  journals are recovered only by the privileged `webb-admin` service at startup
  while it holds the shared `/run/webb-package.lock`; the session service never
  runs configuration recovery. Recovery restores candidate state to the
  original with metadata; original state clears the journal; external
  modifications are refused and archived; an I/O restoration failure leaves
  the journal retryable and surfaces `recovery_failed` until resolved.
* `flake update` writes a retained backup named
  `flake.lock.backup-<epoch>[-suffix]` with original metadata, journals the
  original lock in `flake-update.json`, and validates the updated lock is JSON
  before finalizing. Failure, timeout or invalid JSON restores the original
  lock and keeps the backup. Interrupted update recovery restores the original lock
  from the journal and retains the backup.
* Package selection edits and `rebuild` stay separate operations: editing
  `packages.json` validates the candidate but does not switch the running
  system; `rebuild` is an explicit separate operation.

### Arch Linux semantics

* Search uses `pacman -Ss` with bounded streaming collection (16 MiB query
  limit, no silent truncation): overflow is an error, output collection
  incomplete is an error, exit 1 with empty output is no matches (`[]`), and
  other nonzero exits or `error:` lines are reported as errors. Parsed
  results preserve repository identity (`repository`), version, description
  and installed marker.
* The selected list is `pacman -Qqe` (explicitly installed only) and is
  labelled as such; the full installed set is intentionally not listed.
* Every install/remove first runs a read-only preview and requires explicit
  confirmation of the shown effects:
  * install preview: `pacman -S --print --needed --print-format '%r/%n %v'`
  * remove preview: `pacman -Rs --print --print-format '%r/%n %v'` because
    pacman rejects `--print` with `--nosave`; the preview states that the
    actual `-Rns` transaction removes recursively and does not keep
    `.pacsave` files.
* Actual mutations are `pacman -S --needed --noconfirm <pkg>` and
  `pacman -Rns --noconfirm <pkg>`. No `-Sy`, `-Syu`, partial upgrade, full
  system upgrade or AUR helper is used or offered. Stale/corrupt database
  errors are surfaced verbatim (`database_error`, `package_not_found`,
  `dependency_conflict`, `busy` for database lock) and never trigger an
  automatic database refresh. Live Arch install/remove mutation remains
  untested pending explicit owner approval; isolated/mock pacman fixtures cover
  the plans, preview, argument construction, search and error mapping.

### Process execution

* Structured `CommandPlan` arguments are passed directly to the executable; no
  shell interpolation is used.
* Query commands (`run_command`, `run_query_plan`) enforce output limits while
  collecting (not after `Command::output()`), drain pipes to avoid child
  blocking, kill the process group on timeout, join readers within a bounded
  window and report overflow as an error.
* Operation commands bound output to 32 KiB, sanitize control characters/ANSI
  with a streaming state machine that survives UTF-8/ANSI/CRLF chunk boundaries,
  invoke the progress callback with sanitized chunks, and set
  `output_truncated` / `output_incomplete` distinctly.
* Read-only/eval/update commands have timeouts that terminate the process group
  with a grace period. Live mutation commands (NixOS `switch`/`rollback` and
  Arch install/remove) deliberately run without an interrupting timeout so a
  live package transaction is not killed mid-flight; timeout/uncertain outcomes
  are reported as `interrupted`/`outcome_uncertain`, never as success or a safe
  retry.

## Capability matrix

| Action | NixOS | Arch Linux |
| --- | --- | --- |
| `info` / capabilities | yes (selected scope `declarative_selection`) | yes (selected scope `explicit_installed`) |
| `search` | `nix search` against pinned flake nixpkgs (ranked; all results retained) | `pacman -Ss` (bounded, repo identity preserved) |
| `installed` / selected | `/etc/nixos/modules/software/packages.json` (declarative selection, not applied profile) | `pacman -Qqe` (explicitly installed, not all installed) |
| `preview` | declarative/edit or operation summary | pacman `--print` transaction preview |
| `generations` | `nixos-rebuild list-generations --json` | unavailable (capability false) |
| `install` / `remove` | journaled packages.json edit + `nix eval` validation | preview + confirmation then `pacman -S --needed --noconfirm` / `pacman -Rns --noconfirm` via admin service when deployed; live mutation pending owner approval |
| `rebuild` / `update` / `rollback` | `nixos-rebuild switch` / `nix flake update` / `nixos-rebuild switch --rollback` | unsupported, rejected with `unsupported_operation` |
| Fallback scripts | `bin/nixos/*.sh` + Kitty interactive | existing `pkg-*.sh` + Kitty interactive; menu unchanged |

Arch does not assume `yay` or any AUR helper, never runs partial or full
system upgrades, and does not substitute a different operation for an
unsupported one. Arch admin service packaging is not installed by `install.sh`;
the session backend reports capabilities honestly and falls back to read-only
shell paths when no service is present.

## QML integration

`PackageService` stays the UI-facing singleton. It parses the capability record
(including `selectedPackagesScope`), calls the session service for reads,
preview and operations, validates only unsafe characters client-side (backend
validation is authoritative; Arch `+`/`@` and nested Nix attributes are
accepted), and polls `GetOperation` with bounded exponential backoff
(750 ms rising to 3 s, capped attempts/reset on new active operation). On
service loss it retains the last known history and last result instead of
clearing them.

Request tokens are retained across lost or malformed request responses, and a
retry of the same action/target reuses the same token; definite rejections
(`busy`, `invalid_*`, `token_conflict`, etc.) clear the pending request. The
UI distinguishes an unconfirmed pending request from the previous terminal
result. Successful terminal responses refresh operation history, selected
packages and generations immediately (including immediate terminal responses),
and malformed responses, missing admin service and polling failures are
reported separately from terminal operation errors. Search distinguishes no
matches (`[]`) from errors and truncation errors.

`SoftwarePopup` keeps the existing confirmation cards and tabs (Browse,
Selected, System, Activity). Before opening confirmation it requests a
read-only `PreviewOperation` and displays the returned preview (scrollable in
`ConfirmDialog`), and on preview error shows the error and does not offer the
confirmation. System-only and NixOS-only actions are hidden or disabled from
capability flags. An active/last operation panel displays state, actor, error
code/message, bounded plain-text output, pending/unconfirmed request status and
an authorization cancel button. Closing the popup does not cancel or discard
operation state. The Selected tab labels NixOS declarative selections and Arch
explicitly installed packages distinctly rather than implying the full system
package set.

## Deployment, backup and restore

No deployment step below is performed automatically by the stabilization work;
activating configuration, restarting privileged services or changing policies
requires owner approval. Preserve SSH access and the graphical session when
activating.

### Common pre-deployment backup and verification

1. Record the source revision and tree state:
   `git rev-parse HEAD; git status --short; git diff > /tmp/webb-worktree.diff`.
2. Back up the configuration, service units, D-Bus/PolicyKit policy files and
   admin state outside the working tree with metadata preserved (root-only
   directory, e.g. `/var/backups/webb-shell-<timestamp>/`) and record SHA-256
   checksums + owner/mode manifest. Verify in the root administrative context,
   not by changing permissions:
   `sudo bash -c 'cd <backup> && sha256sum -c manifest.sha256'`.
3. Record binary/source identity after build via D-Bus `GetVersion`
   (the binaries have no `--version` CLI flag), binary checksum
   (`sha256sum <installed>/bin/webb-backend <installed>/bin/webb-admin`) and
   compare `Cargo.toml/Cargo.lock` plus `src/` checksums against the intended
   source copy.

### NixOS

Affected live configuration is `/etc/nixos` (including
`/etc/nixos/packages/webb-backend`) and admin state at
`/var/lib/webb-shell-admin/operations.json`. Service units:
`webb-packages-admin.service` (system, root, `StateDirectory=webb-shell-admin`,
`ExecStart=<pkg>/bin/webb-admin`) and `webb-backend.service` (user,
`ExecStart=<pkg>/bin/webb-backend`).

After owner approval and backup verification:

```bash
# 1. Stage and validate without activating or overwriting the live checkouts.
#    Stage the complete manifest implementation and new backend source, then:
nixos-rebuild build --flake <staged-nixos-path>#nixos-desktop
# 2. Record build identity (toplevel, backend store path, unit ExecStart,
#    Cargo.lock and binary checksums). Only then activate with approval.
# 3. Install the complete implementation:
#    - backend source into /etc/nixos/packages/webb-backend (exclude target/result)
#    - all stabilized shell/QML/script files from the source manifest into
#      ~/dev/webb-shell, preserving backup artifacts and recording any
#      newly introduced files.
sudo nixos-rebuild switch --flake /etc/nixos
# 4. Ensure the session backend runs the new binary before loading new QML:
systemctl --user restart webb-backend
bin/packages.sh info   # confirm new capabilities/version
systemctl --user restart webb-shell
# 5. Check service lifecycle and identities.
systemctl status webb-packages-admin polkit
systemctl --user status webb-backend webb-shell
busctl --user call org.webbshell.Packages /org/webbshell/Packages \
  org.webbshell.Packages1 GetVersion
```

The existing backup/original `/var/backups/webb-shell-*` directories and
`flake.lock` backups must not be deleted. Restore if needed while keeping SSH,
using the root administrative context for root-only backup directories and
accounting for files newly introduced by deployment:

```bash
BACKUP=/var/backups/webb-shell-<timestamp>
sudo ls -la "$BACKUP"
sudo bash -c "cd '$BACKUP' && sha256sum -c etc-nixos-backup.sha256"
# Restore tracked configuration and remove newly added files under
# /etc/nixos/packages/webb-backend, preserving the live result symlink:
sudo rsync -a --delete --exclude=result "$BACKUP/etc-nixos/" /etc/nixos/
# Restore the pre-deployment worktree snapshot (including removing newly added
# manifest files such as backend/tests/arch_dbus_readonly.rs and new shell
# docs/scripts) from the pre-deployment worktree backup/archive.
sudo nixos-rebuild switch --flake /etc/nixos
# or activate the previous generation directly:
sudo nixos-rebuild switch --rollback
```

Newly introduced files must be accounted for on rollback: compare the
deployment manifest against the pre-deployment worktree/backup and remove or
restore files that did not exist before deployment (for example
`backend/tests/arch_dbus_readonly.rs`, `bin/packages.sh`,
`bin/packages-dbus.sh`, `docs/SOFTWARE-MANAGER.md`, `ConfirmDialog.qml`,
`SoftwarePopup.qml`, `PackageService.qml`, and any `.webb-backend-tx/`
transaction directory). Root-only backup commands must run via `sudo bash -c`
or an authorized root shell, never by relaxing directory permissions.

`/etc/nixos` and `modules/software` remain `root:root 0755`; `packages.json`
and `flake.lock` remain `root:root 0644`; `/var/lib/webb-shell-admin` remains
`0700 root` with `operations.json` `0600 root`. Configuration writes preserve
ownership/mode. If a `.webb-backend-tx/` journal remains after an interrupted
change, do not delete it: fix the reported filesystem issue and let the backend
recover, or restore from the verified backup after inspecting the journal.

A rollback or rebuild that restarts `webb-packages-admin.service` does not
terminate an active transaction worker and does not release transaction
ownership: the worker keeps the shared lock and durable journal across the
service restart while NixOS `switch-to-configuration` runs in its own transient
unit. The restarted admin service binds D-Bus immediately (startup recovery is
non-blocking) and reconciles the completed journal when the worker finishes; it
marks unknown or terminated worker outcomes `interrupted`/`outcome_uncertain`
without retrying. Deploying this lifecycle requires the updated
`webb-admin`/`webb-backend` binaries and a `systemd-run` executable available
to the root admin service (standard NixOS and Arch systemd); no new D-Bus
policy, PolicyKit action, persistent unit file or filesystem permission change
is required. Install/remove selection edits and rebuilds are separate
operations.

### Arch Linux

The repo does not install the admin service on Arch. Build and stage in an
isolated checkout (never overwrite the independent `main` checkout at
`~/dev/webb-shell`):

```bash
cargo --version; rustc --version
cd <isolated-checkout>/backend
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
sha256sum target/release/webb-backend target/release/webb-admin
```

Staged root installation (explicit owner approval required; keep backups of any
existing files):
1. Install `webb-backend` and `webb-admin` (e.g. under
   `/usr/local/lib/webb-shell/` or distro package paths) and record checksums.
2. Install `backend/policies/org.webbshell.PackagesAdmin.conf` into
   `/etc/dbus-1/system.d/` (root/wheel send policy unchanged) and
   `backend/policies/org.webbshell.Packages.policy` into
   `/usr/share/polkit-1/actions/` (existing root/wheel
   `auth_admin`/`auth_admin_keep` unchanged).
3. Create a root `webb-packages-admin.service` (Type=dbus, BusName
   `org.webbshell.PackagesAdmin`, StateDirectory `webb-shell-admin` mode 0700,
   Restart=on-failure) and a user `webb-backend.service` (Type=dbus, BusName
   `org.webbshell.Packages`), run `systemctl daemon-reload`, and start them
   only with approval.
4. Verify read-only first:
   `busctl --user get-property org.webbshell.Packages /org/webbshell/Packages org.webbshell.Packages1 GetBackend`
   (or `bin/packages.sh info`), `pacman -Qqe`, `pacman -Ss`, and
   `bin/packages.sh preview-operation install <pkg>` (read-only `--print`).
5. Back up `/usr/local/lib/webb-shell`, policy/unit files, the Arch checkout
   status/diff, and `/var/lib/webb-shell-admin/operations.json` (if present)
   before any replacement. Restore by putting back the backed-up binaries,
   policies/units and state, then `systemctl daemon-reload` and restarting only
   after approval.
6. Live Arch `install`/`remove` mutations require explicit owner approval;
   until then exercise them only with mock pacman fixtures and never run
   `-Sy`/`-Syu` or AUR operations.

## Verification notes

* Rust unit/integration coverage lives in `backend/src/*` and
  `backend/tests/admin_dbus.rs` (D-Bus lifecycle, cancellation, reconnect and
  mock-identity isolation tests skip cleanly when no session bus is present and
  run against private service names when one is available).
  `backend/tests/arch_dbus_readonly.rs` serves the session service on a
  private bus name on an Arch host and verifies read-only capabilities, selected
  packages, search, no-match/error distinction and preview over D-Bus.
  `backend/tests/arch_live.rs` is `#[ignore]` and runs read-only pacman checks
  (capabilities, `-Qqe`, `-Ss`, `--print` preview) on an Arch host.
* `./tools/verify.sh` is the QML/shell/Node gate: it discovers Qt6 `qmllint`
  and `qs` portably (no hardcoded `/usr/bin/qs`), checks shell syntax, systemd
  unit rendering, portable paths and all `test/*.js` files. Test stubs use
  portable `#!/bin/sh` shebangs.
* Read-only D-Bus inspection on NixOS should use the actual Wayland display
  (previously `wayland-1`); fish aliases `cat`/`grep`, so scripts use
  `command cat` / `command grep`. Never restart the shell or privileged
  services to verify merely because it is convenient.
* Pending checks requiring owner approval: live Arch mutations, activation of
  new NixOS/Arch units, and visual captures of the updated QML popup/preview/
  confirm states (qmllint and logic tests are recorded, but no live UI capture
  was taken during stabilization).
