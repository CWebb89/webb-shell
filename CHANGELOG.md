# Changelog

All notable changes to webb-shell, oldest release last. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- **Sticker Studio and Collection.** Freeze one screen, select an object or
  trace a cutout, then copy, save or pin it. Desktop pins persist; window
  stickers and live mirrors last for the session. The collection opens
  without a screen capture. Optional local MobileSAM and BiRefNet models
  supplement manual selection.
- **Sticker Backing** in Settings → Theme defaults to **Stay Peeled**.
  Moving a wallpaper cutout leaves its original shape behind. **Fill Back In**
  restores the view without moving the sticker or editing the image.
- **Wallpaper transitions.** Choose 3D Print (default), Outline, Contagion
  or Automatic. Press **1–4** in the carousel to override the saved style
  for one selection. Automatic prefers a subject outline; Contagion always
  spreads from scattered seeds.
- **Software Manager now uses a native Rust administrative backend instead of
  Kitty for package operations.** The unprivileged user service
  (`webb-backend`) exposes typed operations over the existing session D-Bus
  interface and forwards them to a restricted root service
  (`webb-admin`) on the system bus. Install/remove reuse the declarative
  `packages.json` validation and `/run/webb-package.lock` semantics; rebuild,
  update and rollback use structured arguments, bounded output and timeouts.
  Operations have stable ids, states, idempotency tokens and persistent bounded
  history, so closing the popup or reconnecting the session service recovers
  status without duplicate mutations.
- **Administrative authorization stays on the system side.** The system D-Bus
  policy allows only root ownership and `wheel` callers, and `webb-admin`
  checks `org.webbshell.Packages.admin` through PolicyKit using the actual
  D-Bus caller's `system-bus-name` subject. The existing `PolkitPopup` agent
  handles prompts/cancellation; denied, cancelled, missing-agent and unavailable
  results are distinct and never mutate state.
- **Capability reporting covers Arch Linux.** The Arch adapter implements
  read-only pacman search/installed queries through the same distribution
  contract and reports NixOS-only generations/rebuild/update/rollback as
  unavailable; install/remove use pacman without partial upgrades when an admin
  service is deployed. Arch menu fallbacks remain unchanged. Capabilities now
  include `selectedPackagesScope` to distinguish declarative selections from
  explicitly installed packages.
- **Read-only transaction previews.** The session D-Bus interface adds
  `PreviewOperation` and `bin/packages.sh preview-operation`; SoftwarePopup
  shows the preview in a scrollable ConfirmDialog before requesting an
  operation.
- **Portable verification gate and tests.** `tools/verify.sh` uses portable
  `#!/usr/bin/env bash`, discovers `qmllint`/`qs` on NixOS and Arch instead of
  assuming `/usr/bin/qs`, and Node test fixtures use `#!/bin/sh` stubs with
  distribution-aware package-guard expectations.
- **Software Manager operation panel and Activity tab.** The popup shows
  authorization/running state, bounded plain-text output, terminal errors,
  recent operation history and a cancel button while awaiting authorization.

### Changed

- **Wallpaper picker.** Super+W opens the original carousel; Tab switches
  layouts for that visit. Still previews and video posters use a bounded
  thumbnail cache. Outline preparation follows the highlighted image and
  does not block selection.
- **System telemetry:** one unprivileged Rust worker reads CPU load, package
  temperature and fan speeds instead of starting three Bash readers every five
  seconds. It reads RAM and disk usage while System Monitor is open, and
  GPU metrics for that panel and the lock screen. The worker checks for
  an active NVIDIA device before loading NVML, even without Intel clocks.
  Run `./tools/build-telemetry.sh` when upgrading an existing checkout.
- **Bluetooth status is event-driven.** The bar and open panel follow
  `Quickshell.Bluetooth` adapter, device and battery updates instead of
  starting five polling commands on each timer. Explicit scans and actions
  still use the bounded `bluetoothctl` commands.

### Removed

- **Agent Usage:** removed the bar button, popup, `usage` IPC target, session
  log scans and provider account requests. The installer no longer creates
  provider key files. Existing files and the coding-agent launcher are unchanged.
- **KDE Connect integration:** retired the Phone module, panel, IPC target,
  menu actions, background polling and notification bridge. Existing layouts
  skip the retired module without requiring a config rewrite.

### Fixed

- **Sticker Studio** waits for the menu or wallpaper picker to close before
  freezing the screen, so the outgoing panel no longer appears in the grab.
- **Transaction ownership now survives administrative service restarts.** An
  authorized mutation runs in an independent root `systemd-run` transient
  worker with a durable fsynced journal under
  `/var/lib/webb-shell-admin/transactions/`, holding the existing shared
  package lock for the full execution and recovery window. The admin service
  hands the open shared-lock descriptor to the worker over a private
  per-transaction Unix socket before closing its own handle, so the lock stays
  continuously held across the launcher-to-worker handoff, and requests arriving
  as the completed worker closes its descriptor briefly retry lock acquisition
  after a terminal operation instead of reporting a spurious busy state. The worker records
  bounded progress and durable success/failure/uncertain outcome evidence
  independently of `webb-packages-admin.service`; if the service is restarted
  or terminated by a NixOS switch, the worker continues and the restarted
  service reconciles the journal. Startup/maintenance recovery uses only
  non-blocking lock probes so a still-running worker cannot deadlock a restarted
  admin service, while overlapping requests remain rejected as `busy`.
  Workers that terminate without completion evidence become
  `interrupted`/`outcome_uncertain` and are never retried automatically.
  PolicyKit authorization, caller scoping, token idempotency, shared-lock
  compatibility and Arch/fallback behavior are unchanged.
- **Package operations can no longer get stuck queued or vanish across service
  restarts.** A cancellation before the worker starts now reaches a terminal
  `cancelled` state; accepted operations are durably persisted (serialized
  snapshot writes, unique temp names, fsync, propagated failures, malformed
  state quarantined instead of overwritten) before execution. Restart
  reconciliation uses recorded outcome evidence (`succeeded`/`failed`), marks
  unknown running work `interrupted`/`outcome_uncertain` and never retries a
  mutation; post-execution persistence failure is reported as uncertain.
  Running transaction cancellation stays disabled.
- **NixOS configuration edits recover safely after interruption.** Package
  selection changes and flake updates now write durable `.webb-backend-tx/`
  journals before mutation, preserve file ownership/mode, detect concurrent
  external changes instead of overwriting them, restore on validation/runtime
  failure with the journal retained if restore fails, validate the updated
  `flake.lock` as JSON and retain timestamped lock backups. Interrupted
  transactions are recovered only by the privileged admin service at startup
  while holding the shared package lock; the session service does not perform
  recovery. Selected declarative packages are now explicitly distinguished
  from applied system packages.
- **Operation ownership and idempotency are caller-scoped.** Operation records
  store `callerUid`; reads, active/recent history and cancellation are filtered
  to the caller (root may see all), and a reused token with a different caller,
  kind or target fails with `token_conflict` instead of returning another
  caller's operation. Unique operation IDs use nanoseconds, pid and a
  collision-checked sequence. PolicyKit and D-Bus policy permissions are
  unchanged.
- **Command output handling is bounded and split-safe.** Query collection is
  bounded while reading instead of after `Command::output()`; operation output
  is 32 KiB bounded, streamed through a stateful UTF-8/ANSI/CRLF sanitizer for
  progress callbacks, distinguishes truncated from incomplete output, joins
  readers with a bounded window and kills timed-out process groups. Live
  mutation commands (NixOS rebuild/rollback, pacman install/remove) are not
  interrupted by a timeout kill and report uncertain outcomes accurately.
- **Arch transactions are previewed and confirmed accurately.** Install preview
  uses `pacman -S --print --needed`; remove preview uses `-Rs --print` because
  pacman rejects `--print` with `--nosave`, and explains the actual `-Rns`
  recursive/no-`.pacsave` effect. No `-Sy`/`-Syu`, partial upgrade or AUR
  support is added; stale database errors are surfaced without auto-refresh.
  Search distinguishes no matches from errors, preserves repository identity
  and fails on truncated output rather than silently dropping results.
  Explicitly installed packages (`pacman -Qqe`) are labelled separately from
  the full installed set.
- **PackageService survives lost responses and service interruptions.** Request
  tokens are retained across lost/malformed responses so retries reuse the
  same idempotency token; definite rejections clear pending state. Polling uses
  bounded exponential backoff (750 ms–3 s), terminal immediate responses
  refresh history/selections, history and the last result are retained while
  the admin service is unavailable, and the UI distinguishes an unconfirmed
  pending request from the previous result and search errors from empty
  results.
- **QML package validation accepts Arch and NixOS names.** Client-side checks
  allow Arch names with `+`/`@` and nested Nix attributes; backend validation
  stays authoritative.
- **The Wi-Fi panel disconnects and reconnects to another network reliably.**
  Scanning now commits one complete list per poll instead of mutating the old
  rows in place, so a disconnected network stops reporting itself as `inUse`
  when its signal does not improve, and vanished networks drop out. Disconnect
  targets the connected Wi-Fi device (`nmcli device disconnect`) instead of
  looking up a connection profile by SSID — the profile name need not match the
  SSID — and clears the stale link state before the rescan. The password bar's
  Connect button and Enter key were calling `submitPass()` unqualified from
  outside `passBar`, throwing `ReferenceError`; both now call
  `passBar.submitPass()`, and a successful connect no longer leaves the
  password bar open.
- **An image in the clipboard history pastes as an image again.**
  `bin/clipboard.sh` handed `cliphist decode` output straight to `wl-copy` with
  no type, so the image entries in a 750-entry history came back as binary text.
  The script now reads the entry's own bytes with `file --mime-type` and passes
  `--type <mime>` for anything that is not text. `test/clipboard-script.js`
  stubs `file` and asserts both paths — text copies with no `--type`, an image
  copies with its MIME — alongside the existing 750-entry SIGPIPE regression.
- **The Wi-Fi panel reported `127.0.0.1` as the interface address.**
  `NmcliService.interfaceName` starts empty, so the first fetch ran
  `nmcli device show` with no device — which prints every device including
  loopback — and the line parser keeps the last match, so it cached `lo` for the
  rest of the session. The fetch now resolves the connected wifi/ethernet device
  in the same call (`nmcli -t -f DEVICE,TYPE,STATE device status`) and clears the
  fields when nothing is connected.
- **Two Bluetooth devices with the same name were indistinguishable.** The panel
  now appends the MAC tail (`BTH661 · BB6D`) only when a name occurs more than
  once, so a single device is still just its name.
- **The workspace pill no longer steals a slot from the digits.** It was a child
  of the digits' `Row`, and a positioner hands every visible child a slot: the
  digits sat one slot-width right and that phantom slot's width tracked the
  focused digit's glyph. It is now drawn behind the row instead of inside it.

### Added

- **Scrolling panels fade at their edges instead of being sliced.** `ScrollFade`
  is a gradient at a container's top and bottom edge, shown only while there is
  content past that edge, and a sibling of the `Flickable` rather than a child so
  it does not scroll with the content. It carries no input handlers, so wheel and
  drag events pass through it. Fifteen containers across thirteen panels.
- **Each panel has an accent instead of every label being blue.**
  `CardHighlight` takes a `wash` colour — the top wash is now the panel's accent
  at 6% alpha — and the panel's section labels use the same hue: audio and agent
  usage cyan, Wi-Fi/find/glance blue, Bluetooth/menu/bar settings purple, system
  monitor rose.
- **Both full-screen pickers dim the desktop at 45%.** The wallpaper picker had
  no scrim at all and the scheme picker's was a transparent click-catcher, so
  their cards competed with whatever wallpaper sat behind them; the carousels'
  outer bands now fade into that scrim, so the neighbour cards stop being sliced
  mid-glyph at the screen edge.
- **Repeater-built rows arrive in sequence.** Saved networks, USB drives and
  notes fade in 12 ms apart, capped at eight. `ListView` delegates deliberately
  do not: they are created during scrolling, so the entrance would replay on
  every drag.
- **"Nothing here yet" looks the same everywhere.** `EmptyState` is one glyph +
  line + hint shape, used by Wi-Fi's no-networks, USB's no-drives and Notes'
  no-notes states, which each had a different shape before.

- **The Bluetooth panel shows a connected device's battery.** `Battery1` arrives
  inside `bluetoothctl info` and only over an active connection, so
  `BtService.refreshBatteries()` samples the connected devices when the panel
  opens and again when a device action settles — never on the 3 s poll, which
  would fork `bluetoothctl` per device for a number that barely moves. The
  connected row's subtitle reads `connected · 87%`.
- **A capture in progress holds off the idle chain.** `Recorder.recording` was
  read by the bar's dot and nothing else, so a long recording dimmed and then
  locked mid-take. `IdleState.held` is now `stayAwake || Recorder.recording`, all
  three stages go through it, and a recorder starting while the screen is already
  dimmed wakes it. `idle state` reports `recording=yes|no` so the hold is visible
  from the CLI. The hold lags the recorder starting by up to `Recorder`'s 5 s
  poll, which is far inside the 15 min default dim.
- **Type is a scale with three axes, not a list of pixel sizes.** `Type` now
  names a weight and a tracking value beside every size, and `AppText` resolves a
  variant to all three at once, so a surface asks for a role instead of choosing
  a size. Uppercase section labels gain 1.2px of tracking and use
  `Type.weightBold`, which is the visible half; the rest is that a new panel can
  no longer invent a font size. Weight stays a per-site `font.bold` on purpose —
  `font.weight` and `font.bold` write the same property, and a base-component
  weight un-bolded every heading in the shell until it was caught in a capture.
- **The bar and the panels now answer questions they used to stay silent on.**
  The workspace indicator is one pill that slides between digits instead of a
  rectangle appearing under each, so a workspace switch shows which way you
  moved. Every `BarButton` grows a 2px accent underline on hover and, while its
  own panel is open, keeps an `accentDim` wash and an accent glyph — with 16
  exclusive panels, the bar now says which one is up after the pointer leaves
  the icon. `BarButton` also exposes `iconItem` and `hovered`, which let the
  system monitor's spinning fan become a `BarButton` instead of a hand-rolled
  copy of one.
- **Panels enter from their anchor and their rows cascade.** A card positioned by
  `BarModules.place()` now scales from the screen corner it opened toward
  (`BarModules.transformOrigin`), and menu rows fade in 12 ms apart, capped at
  eight so a row forty deep never waits longer than the card's own fade. Phone
  and Reminder pick up the fade and scale they were missing, which also makes
  their windows stay mapped for the exit animation.
- **The System Monitor graphs have area fills, media art crossfades, and the
  wallpaper crossfades.** The temperature trace is filled with its own heat ramp
  faded to transparent, so the graph reads as a shape rather than a hairline;
  album art keeps the outgoing cover under the incoming one until it decodes;
  and a still wallpaper change fades over 320 ms instead of cutting, including
  from the lock screen's blurred backdrop.
- **Popup cards sit on their own plane.** `Colors.cardSurface` is one step above
  `surface`, and every popup card carries `CardHighlight`, a 1px hairline at 6%
  white along its top edge. A drop shadow was tried first and abandoned: a
  `MultiEffect` used as `layer.effect` is sized to the layer, so the blur has
  nowhere to spread and the result is a hard-edged halo a few pixels wide, and a
  black shadow is invisible against this theme's near-black surfaces. A real one
  needs a native rectangular-shadow type or a nine-slice texture; see
  `AGENTS-REFERENCE.md`.
- **Motion is a token system, not 96 hand-written numbers.** `src/theme/Anim.qml`
  gives five intents — `instant`, `fast`, `standard`, `emphasized`,
  `decelerate` — with a duration and a bezier curve each, and `AnimColor` /
  `AnimNumber` are the two animation types every call site now uses instead of
  its own `ColorAnimation`/`NumberAnimation` with a literal duration. The old
  numbers spread over 60–600 ms in five easing families with no shared rhythm,
  so two panels opening together did not read as the same shell. Four literals
  survive on purpose and are documented in `AGENTS-REFERENCE.md`: the recording
  dot and Bluetooth scan loops, the Polkit shake sequence, and the print
  overlay's computed `totalMs`.
- **The scheme picker edits the whole palette, and saved palettes become
  cards.** Its fourth tab is Custom: the door card opens an editor over all 50
  tokens, with a side panel naming what each colour repaints in the shell, the
  terminal, the compositor and the other templates. Every edit is rendered back
  through matugen's own templates on a 140 ms debounce, so the bar and every
  themed app stay on one palette instead of the shell drawing colours no
  template ever produced. `s` saves the palette under a name and it returns as a
  card beside the editor, `a` applies a saved card without opening it, `d`
  deletes it. Palettes live in `~/.config/webb-shell/palettes.json` and the
  edited one in `palette.json`, both written only by `bin/palette.sh`.
- **A wallpaper-less desktop now has a colour it chose.** The Seed card stores
  its `#rrggbb` as `solidColor`, which is the exact flat colour
  `Background.qml` draws while no wallpaper record exists, and `matugenSource`
  records whether the palette came from the image, that colour or the editor, so
  a wallpaper change re-renders an edited palette instead of quietly deriving
  over it.
- **The Agent Usage panel asks the provider pi used last for its own account
  data.** `bin/provider-usage.sh` replaces the OpenRouter-only script:
  OpenRouter answers spend, credits and today/7-day/30-day usage, DeepSeek
  answers balance only — it publishes no usage endpoint, so that row hides
  rather than being filled from local logs — and any other provider says so and
  leaves the local token and cache breakdown showing. `install.sh` seeds one
  0600 key file per provider.
- **The Bluetooth panel lists every device bluez remembers,** not only the
  paired set, so a removed bond or a trusted device still has a row to act on.
  Adapter toggles and device actions run in separate queues, so a 30 s pair no
  longer blocks a power toggle, and every command carries a timeout — an
  unbounded `bluetoothctl pair` used to wedge the queue and make the panel look
  dead.
- **The lock screen says more, and only the password opens it.** It shows a
  telemetry card — CPU and GPU temperature, load and fan RPM, the same readings
  and the same heat colour as the System Monitor's cards, which `SysStats` now
  also polls while the lock is up — plus Caps Lock state (polled from
  `hyprctl -j devices`, because this Hyprland build publishes no caps-lock event
  on its socket), a `Checking…` state while PAM works instead of a silent field,
  a live countdown while the MaxTries cooldown blocks input, the next due
  reminder — whose toast is unmapped while locked, so it was otherwise silent
  until unlock — and a `Locked 6:05 · 12m` footer. The Caps Lock and status
  lines keep a reserved height, so the centred column no longer jumps as they
  appear and clear, and the password field retakes focus if anything steals it.
- **The lock screen blurs the desktop behind it.** The screenshot it used to
  take of the screen (`ScreencopyView` + `MultiEffect`, then a 60 % scrim over
  it) is gone, and so is the scrim: the panel draws no backdrop at all and the
  blur comes from the compositor — a `layer_rule` on the `webb-shell:lock`
  namespace in `~/.config/hypr/modules/decorations.lua`, with no
  `ignore_alpha`, so the whole fullscreen surface is blurred instead of only a
  card. Real-time GPU blur costs the shell nothing and needs no re-capture per
  frame, and it blurs whatever is behind — wallpaper or a window — instead of
  the last captured frame. The tradeoff is that the blur now lives on the
  machine: a second box needs the same rule (see `docs/OTHER-PC.md`) or the lock
  screen is simply transparent.
- **The lock screen's clock is a card, and its halo breathes.** Time and date
  sit in the same bordered card as the telemetry below them, and the two glyph
  rows glow: the time's halo pulses and the date's is steady and dimmer, both
  zero-offset `MultiEffect` shadows tinted `Colors.primary` (so `QtQuick.Effects`
  is imported again). The pulse is the System Monitor's own idiom — the
  0.85..1.0 sine its traces breathe on, written by a 100 ms timer rather than a
  60 fps animation, and only while the panel is mapped. The battery reading left
  the centred column for the top-right corner (24 px inset) and gained a bolt
  that shows only while `Battery.charging`; the corner chip and the telemetry
  card were both judged from throwaway-instance captures, never by locking the
  session.
- **The clock card and the month are one card, in the middle.** The calendar was
  what made the left column taller than the two beside it, and the grid needs a
  width only the centre column has, so the clock card now carries the month
  beneath its time and date. The left column lost a card and the two side columns
  now stand 337 px against 332 px.
- **The battery is a card, not a corner row.** The top-right glyph-and-percentage
  row is gone; the card on the left has room for the glyph ladder, the percentage
  and what the battery is doing, and hides itself on a machine with no battery the
  same way the row did. That needed `BatteryService.status` — the raw sysfs
  string — because `charging` collapses "Discharging", "Not charging" and "Full"
  into one false, which is what the glyph ladder wants and not enough to say what
  is happening.
- **The lock screen grew a left column.** Three cards mirroring the three on the
  right: what is playing (artwork, or the note glyph when a track carries none),
  the current weather, and the month. The player is chosen the way the Audio popup
  chooses when nothing is pinned, and a panel with nothing to show keeps its slot
  with a muted line rather than collapsing, so no column ever changes height.
- **Every card on that surface is now one width.** A single `cardWidth` (380)
  drives the clock, telemetry and password cards, both side columns and the right
  column's delegate, and the right cards' header and body became one vertically
  centred block instead of being pinned to the card's top and bottom edges — the
  sizing that made them read as three loose boxes rather than a column.
- **`CalendarGrid` takes a cell size and can be read-only.** `cellWidth` and
  `cellHeight` were readonly constants, which pinned the grid to 558 px, far wider
  than a lock screen card; they are writable now with the popup's own values as
  defaults, and a new `interactive` flag hides the month arrows and stops cell
  picking where clicking a day would be a lie.
- **The lock footer reads 12-hour and larger.** `Qt.formatTime(..., "h:mm")` is
  24-hour — the 12-hour hour only applies when the format carries an AM/PM field
  — so it formats as `"h:mm AP"` now, and the line moved from the small to the
  large token.
- **Notes, reminders and notifications on the lock screen.** A right-hand column
  of three 380 x 100 px cards — the newest note, the next reminder due and the newest
  notification — each with a count of what else is waiting, built as one
  `Repeater` over a model so the three cannot drift apart. Read-only, because a
  lock screen is no place to lose the password field's focus, and the cards are
  always present at a fixed height so the column never jumps. The notification
  count is what arrived *since this lock* rather than the size of the history (a
  badge reading 47 is not information), and the shell's own notifications — a
  reminder firing, the charge OSD, a DND acknowledgement — are filtered out of
  it because the card beside it already shows them. The read lives in
  `NotificationHistory.refreshRecent()`: the notification centre and the toast
  daemon each walk that directory for their own slice, and a third walker would
  have been one too many. The superseded single reminder row under the clock is
  gone.
- **Glowing text and icons are one property now.** `AppText` gained `glow`,
  `glowColor` and `glowStrength` — a zero-offset `MultiEffect` shadow, off by
  default so nothing else in the shell renders differently, and inherited by
  `AppIcon` because an icon is an `AppText`. The lock screen's card headers, the
  telemetry rows' glyphs and device labels and the clock card all use it and all
  breathe on the clock's shared 10 Hz pulse at lower strengths, which retired the
  hand-rolled effect blocks the clock card had. Empty text is not layered, so a
  card with no count to report does not create a zero-sized layer.
- **Notes** — a scratch-note popup as a bar module. `src/services/Notes.qml`
  keeps the list in `~/.local/state/webb-shell/notes.json` (debounced writes,
  the `Reminders` persistence shape), and `src/popups/NotesPopup.qml` is a
  right-anchored card with a pinned composer, per-row copy and delete. Enter
  adds, Esc closes, and a row's pencil loads that note into the composer to
  edit it. Reachable from the new **Notes** bar module, the
  `shell.notes` menu rows and a `notes` IPC target (`toggle` / `hide` /
  `add <text> [subtext]`). Written from scratch against webb-shell's own
  components: the notes drawer this was modelled on is GPL-3.0, and this tree
  is MIT, so nothing could be lifted from it.
- **The shell owns the session's idle behaviour.** `src/services/IdleState.qml`
  runs three `IdleMonitor`s — dim at 5 minutes, display off and lock at 10 — and
  `src/popups/DimOverlay.qml` is the dim stage. Hyprland is configured with no
  idle behaviour of its own and no `hypridle` runs here, so nothing previously
  dimmed, blanked or locked a desk-bound machine: the only automatic lock was on
  suspend, which a laptop sitting open never reaches. All three stages respect
  other applications' idle inhibitors, all three timeouts are `config.json` keys
  (`idleDimSeconds`, `idleDisplayOffSeconds`, `idleLockSeconds`; 0 disables a
  stage), and the new **Stay Awake** menu row plus an `idle` IPC target
  (`state` / `toggle` / `stay` / `awake`) hold them off, persisted in
  `~/.local/state/webb-shell/idle.json`.
- **Intel GPU telemetry.** `SysStats` reads i915's frequency files and derives
  load from the RC6 residency counter, because an Intel iGPU has no utilisation
  counter to read: the figure is the complement of the idle fraction across the
  poll interval, which is what `intel_gpu_top` shows as GPU idle time. Its
  temperature is the CPU package sensor (the iGPU is on that die, and i915
  exposes no sensor of its own) and its power reads 0, since Gen9 has no
  unprivileged energy counter. `install.sh` now labels vendor `0x8086` as Intel.
  The paths come from the i915 driver source and were verified against a
  synthetic sysfs tree — this machine has no Intel GPU to point them at.
- **`lock engage`** — an idempotent lock for scripts and binds. The lock target's
  `show()` is unreachable from `qs ipc` (the CLI swallows that name) and `toggle`
  *unlocks* an already-locked screen, so there was no safe way to lock from
  outside the shell. The `Lock` menu row and the new `Lock Now` row use it.
- **Screen recording got a toggle, and the recordings play anywhere.**
  `bin/screenrecord.sh toggle` stops a recording if one is running and starts one
  with system audio otherwise, which is what the new `SUPER + SHIFT + R` bind and
  the menu's keybind row call; the old `start`/`stop` pair remains. Its
  `start`/`stop` bodies were factored into `start_rec`/`stop_rec` so the three
  verbs share one definition of "is it recording" (`pgrep -f` on a bracket-escaped
  pattern, so the check does not match itself).
- **Two more gates in `tools/verify.sh`**: the systemd unit is rendered to a temp
  directory and checked with `systemd-analyze --user verify`, reading that
  command's output rather than its status because a directive systemd cannot
  parse is reported and then ignored with exit 0; and the tree is scanned for
  literal `/home/<user>` paths, since a path that names one machine is exactly
  what must not ship. `bash -n` also covers `bin/webb-shell`, which the
  `bin/*.sh` glob cannot see.
- **Idle-free session hardening** — the screen locks on suspend and again on
  resume. Neither obvious hook exists on this stack: a systemd user unit cannot
  order itself against `sleep.target` (that target is defined only in the system
  manager), and monitoring the system bus is refused to a normal user, so
  `src/services/SleepMonitor.qml` subscribes to logind's `PrepareForSleep` with
  `gdbus` instead. Both directions lock, so nothing is on screen as the machine
  sleeps and a resume cannot come back to an unlocked desktop.
- **The shell is supervised** — `systemd/webb-shell.service`, rendered and
  enabled by `install.sh`. It owns the process, so a transient runtime error
  restarts the bar instead of leaving it dead until someone notices, and the
  compositor's autostart, `bin/restart.sh` and `~/.local/bin/webb-shell` all
  drive that one unit rather than starting shells of their own.
- `tools/verify.sh` — the whole verification list as one command, with per-step
  `PASS`/`FAIL`, a non-zero exit on failure, and an advisory `qmllint` pass so
  warnings the `--silent` run hides cannot go unnoticed.
- **Screenshot gallery** — twelve panels captured at 1920x1080 into
  `docs/screenshots/`, embedded in the README with capture notes and a list of
  the panels still wanted.
- `assets/header.svg` — the README banner, drawn in the shell's own Tokyo Night
  palette rather than a generic accent.
- **Live pi activity, a completion toast, and Quick Ask.** A pi extension
  (`contrib/pi-extension/webb-shell-activity.ts`, installed by `install.sh`) writes
  the session's current tool, turns, tokens and cost to
  `~/.local/state/webb-shell/pi-activity.json`; the `pi` bar module renders it and
  a toast reports each settled run with its duration, turns, cost and model. Quick
  Ask (`SUPER+D` → Ask pi, or `qs ipc call ask toggle`) answers one question in a
  card with no terminal and no lasting session: the run gets a scratch session
  that the next question wipes, and `Ctrl+S` copies it out to
  `~/.local/state/webb-shell/ask-saved/` with `pi --session <path>` on the
  clipboard when a question is worth continuing in a terminal.
- **Text from Screen** — `bin/ocr.sh` OCRs a region onto the clipboard, with
  `--ask` handing the text straight to pi. Uses `shot` for the capture, and
  reports the missing `tesseract-data-eng` package instead of failing quietly.
- **KDE Connect** — a `phone` bar module and Phone panel: device battery, signal
  and reachability, plus ring, ping, clipboard-to-phone, mount-and-browse of the
  phone's storage, SMS and remote play/pause/next for whatever the phone is
  playing. `bin/kdeconnect-state.sh` reads the daemon over `busctl`
  (`bin/kdeconnect-do.sh` performs the verbs `kdeconnect-cli` lacks) and
  `bin/kdeconnect-notify.sh` mirrors phone notifications into the shell's own
  toasts, which `kdeconnectd` cannot do without a Plasma applet.
- **The Notification Center has a keybind.** `ALT + N` toggles the panel through
  a new `notify centerToggle` IPC function; the `open`-only `center` and
  `centerHide` stay for scripts and menu rows.

### Fixed

- **One phone notification could fill the screen with toasts.** Every copy of
  `bin/kdeconnect-notify.sh` subscribes to kdeconnectd and posts its own
  `Notify` for the same `notificationPosted`, and copies leaked: a hot reload or
  a killed `quickshell -p .` SIGKILLs the wrapper while the `busctl` reader
  behind it is orphaned and keeps posting forever (15 were alive, one burst
  measured 15 toasts in 120 ms). The script now takes a `flock` on
  `$XDG_RUNTIME_DIR/webb-shell-kdeconnect-notify.lock`, runs the reader as a
  `coproc` that `exec`s `busctl`, and a watchdog kills it within 2 s of either
  the wrapper or its shell disappearing.
- **The toast window held ~15 MB of driver buffers around the clock for nothing.**
  An empty stack still needs a mapped layer surface, and a mapped surface costs
  the same whether it draws a card or a single transparent pixel. The overlay is
  now mapped on arrival (before the first frame of the card) and unmapped 220 ms
  after the last one leaves, which measured 546 MB against 556 MB for a freshly
  started shell and released 4 MB of Wayland buffers. Locking still unmaps it
  first, so no notification content can sit above the lock.
- **The phone panel said "not connected" for a paired, reachable phone.**
  kdeconnectd 25.x has no `DeviceNames` property, and the reader that relied on
  it silently saw zero devices while `kdeconnect-cli -l` listed the phone.
  Device ids now come from the daemon's `devices()` method, which answers an
  `as` array of bare ids rather than object paths.
- **Ask pi was missing from the menu.** Its `when` guard probed `command -v pi`
  in the systemd unit's environment, which did not contain `~/.pi/agent/bin` —
  the guard was right and the PATH was wrong. The unit now sets one, so every
  menu row that probes a user-directory binary sees it.
- **The Ask pi bar button appeared and vanished with pi sessions.** Its
  `wantsVisible` was `PiActivity.present`, so ending a session removed the button
  and starting one brought it back — a launcher that is only sometimes there.
  It is now always in the bar, and Bar Settings (`SUPER+SHIFT+B`) is the only
  thing that takes it away. The live tool display stays; the question it opens
  was, and remains, its own scratch session rather than the one you are working
  in.

### Changed

- **The `SUPER+D` menu is grouped by function instead of by accretion.** Eight
  sections — Apps, Panels, System, Settings, Software, Services, Capture,
  Reference — with every shell surface under Panels, every configuration row
  under Settings, package management lifted out of System, and keybinds plus
  documentation merged into Reference. The Software catalogue also loses its
  54-row per-package Uninstall mirror: removal is now two fzf pickers over the
  installed packages (`bin/pkg-remove.sh`, `bin/pkg-aur-remove.sh`), which reach
  more packages than the mirror did. A duplicate `capture.ocr` row that silently
  shadowed the working one is gone; 434 rows became 385.
- **The IPC verb is `open`, and no panel opens over the lock.** Every target
exposed a `show` that `qs ipc` swallowed — it printed the function list and
exited 0 without calling anything — so the README, `AGENTS.md`,
`AGENTS-REFERENCE.md` and `docs/OTHER-PC.md` all documented a call that did
nothing, and every IpcHandler carried a dead function. `open` replaces it
everywhere (`find` keeps its argument-taking `open <query>` and loses the dead
one; `lock` keeps only `engage`). The same pass closes a hole recorded as open
for weeks: a deliberate `qs ipc call <target> open` could map a panel above a
locked screen. The guard lives in `BarModules.toggle/show/togglePlain/showPlain`
so every popup module inherits it, with explicit checks in the `dmenu`,
`keybinds`, `history`, `find`, `menu summon`, `reminder` and `print` handlers,
which set flags directly. Keybinds were already safe (the lock holds exclusive
keyboard focus). Runtime-checked on the live shell: `bar open` exits 0 and
`bar show` still prints the list.
- **Media directories are lower-case now** — `~/pictures/wallpapers`,
  `~/pictures/screenshots`, `~/pictures/videos/Recordings`. `install.sh`'s
  default, `ShellConfig`'s fallback, `bin/shot`, `bin/transcode.sh`,
  `bin/screenrecord.sh`, `bin/scheme-swatches.sh` and the menu row that copies
  the last screenshot all agree; an existing `wallpaperDir` in `config.json` is
  left alone, so only a fresh install or a hand edit moves.
- **`docs/OTHER-PC.md` is a runbook now, not a reference.** It was eleven
  generic sections plus a separate T480s section that repeated them, so using
  one meant reading the other. It is one ordered path instead: 22 numbered
  steps across seven parts, each labelled with the machine it runs on — the
  Legion, which pushes, or the new PC, which installs — and each carrying its
  commands, what success looks like, and what to do when it does not. The T480s
  hardware is Appendix A (microcode, the VA-API driver, the panel mode, the Qt
  scale factor, the four checks with their sysfs paths, the ThinkPad extras) and
  the older-copy checklist is Appendix B. The in-document `§ N` numbering those
  sections used is gone, so references to it from before this change are stale.
- **Recordings are MP4 with AAC audio, not MKV with Opus.** `gpu-screen-recorder`'s
  default audio codec for the `mp4` container is Opus, which most players and
  editors reject, so `-ac aac` is now passed explicitly alongside `-c mp4`. The
  encoder is part of the tool's own bundled libavcodec — nothing new to install
  (`-ac` takes `aac|opus|flac` per `gpu-screen-recorder --help`), and the
  container and codec choice is documented in the script's own header.
- **The lock target can only lock.** `lock toggle` and `lock hide` both cleared
  `Popups.lockOpen`, so either one was a way into a locked session that never
  asked for the password — and the `SUPER + SHIFT + L` bind called `toggle`, so
  pressing it twice locked and then unlocked. Both functions are gone, the bind
  now calls the idempotent `lock engage`, and `Popups.lockOpen` is cleared by
  PAM success in `LockScreen.qml` and nowhere else.

- **The two helpers outside the repo are in it now.** `shot` — the capture tool
  that the Print binds, `bin/screenshot.sh`, the Capture menu rows and the
  `screenshot` IPC target all depend on — existed only in `~/.local/bin` on one
  machine and in no repository, and the autostart wrapper had the same shape. Both
  are versioned under `bin/` and installed by `install.sh` step 4, which writes
  only when the content differs, so a re-run cannot churn them.
- **`install.sh` needs no root.** Its only sudo step installed
  `/etc/pam.d/webb-shell`, a file this machine does not have and never needed:
  `PamContext.configDirectory` points at `src/assets/pam.d/webb-shell` in the
  checkout, which is what PAM actually reads. Locking works from the repo copy
  alone, so the step is gone and a plain `./install.sh` no longer prints
  "skipped PAM install" on a non-interactive run. It also creates
  `~/.local/state/webb-shell/` so a first write cannot fail for want of a
  directory.
- `docs/OTHER-PC.md` gained **§ 12, the T480s runbook** — what differs from this
  machine, the order to do the generic steps in, the two Hyprland values that must
  be re-derived for a different panel, the packages `install.sh` deliberately
  leaves to the operator, four checks specific to an Intel ThinkPad, and the list
  of things that must not be carried over (starting with `config.json`, whose
  hardware labels survive a copy because `install.sh` only fills in missing
  keys).
- **Notification state has one owner.** The Do Not Disturb flag moved out of the
  toast daemon into `src/services/NotificationState.qml`, since a PanelWindow and
  the bar cannot share state any other way; the on-disk format is unchanged
  because the menu's guard still reads `notifications.json` with `jq`.
- **The notification bell is no longer one fixed glyph.** It shows a slashed bell
  while DND is on and the number of toasts on screen while any are — neither fact
  was visible before. `BarButton` gained an opt-in `badge` that deliberately does
  not change `implicitWidth`, so a badge cannot shove the modules to its right
  sideways each time one arrives.
- **The lock screen shows battery state**, red below 20% while discharging. A
  locked laptop could not previously say that it was about to die, because the
  bar is behind the lock. The glyph ladder moved to `Battery.levelGlyph` so the
  bar icon, the lock screen and the charge OSD share one set of thresholds.
- **Glance panel** rebuilt in the shape of the other panels: square card
  (`Colors.surface`, no corner radius, no drop shadow), `SectionLabel` headers
  for `CALENDAR` / the day / `HOURLY`, and the calendar and current conditions
  in square `Colors.surfaceContainer` cards. The calendar is a real month grid
  — Monday-first, a leading ISO week-number column, today filled in the accent
  and the selected day outlined, with click and keyboard date navigation
  (arrows, PageUp/PageDown for month, Home for today, Escape to close, plus a
  `Today` button that appears once you leave the current month). Alongside it
  the selected day's forecast — icon, temperature, condition, high/low,
  humidity, wind, rain and sunrise/sunset — and a 12-hour strip across the
  bottom whose current hour is tinted.
- Times are 12-hour throughout: the hourly strip (`11 AM` … `10 PM`) and
  sunrise/sunset (`7:22 AM`, `6:51 PM`).
- `Weather` now carries a 7-day and an hourly series, humidity, wind,
  precipitation probability, sunrise/sunset and IP-geolocated place name, and
  still fetches only while the panel is open. Failures keep the last good data
  instead of blanking the panel.

### Fixed

- **One click toggled a setting twice.** `ToggleSetting`'s row MouseArea covered
  the switch beneath it, so clicking the switch ran `toggled()` for the row and
  again for the switch, and the setting ended where it started.
- **The USB panel read a partition before it existed,** throwing on `part.used`
  while a drive showed no enumerated partition yet; the used/free row now prints
  a dash.
- **`tools/verify.sh` could run Qt5's `qmllint`** where qt5-declarative owns
  `/usr/bin/qmllint`. It cannot parse Qt6 QML at all and exits 255 with no
  output on every file, so the gate failed while reporting nothing; the script
  now prefers `/usr/lib/qt6/bin/qmllint` when it is installed.
- **`portabilize.sh` was not idempotent.** Its substitution was unanchored, so
  a second run matched the new home directory it had just written and appended
  the old path's tail to it. The pattern is now word-anchored with `$OLD`
  escaped, and the shell checkouts are no longer rewrite targets — `verify.sh` already fails on a literal `/home/<user>` there,
  so the only matches were docs and plan files naming it as an example.
- **Escape did nothing in nine of the modal popups.** Audio, Wi-Fi, Bluetooth,
  System Monitor, Notifications, the tray menu, USB storage, Agent Usage and Bar
  Settings all declared `Keys.onPressed` with `focusable: true` and nothing else,
  so the compositor never routed a key to the surface at all — and the panels that
  appeared to work only did so after a click handed them `OnDemand` focus. All
  nine now take `WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive` and pull
  focus to the key catcher as they become visible, which is the pattern the other
  popups already used. Navigation inside the two that implement it (the tray menu
  and the notification centre) arrives the same way.
- **Tray icons drew as a generic glyph.** `Quickshell.iconPath` resolves through
  Qt's icon theme, which is unset here, so it only ever reached hicolor — where a
  22px tray entry usually does not exist — and every item fell back to the
  `AppIcon` placeholder. `bin/icon-resolve.sh` looks the name up the way GTK apps
  do instead: the active theme from `gsettings`, its `index.theme`
  `Directories`, its `Inherits` chain, then hicolor, picking the size closest to
  the one the widget draws. The new `IconResolver` singleton batches every name a
  tray change asks for into one call and caches the misses, and
  `test/icon-resolve.js` drives the real script against a synthetic theme tree.
- **The System Monitor sampled faster than its own data.** The trend cards
  sampled every 2 s against a 5 s `SysStats` poll, so the trace covered 2.5 times
  the history it described and plotted the same reading two or three times, and
  its samples outlived a close, so a reopened panel resumed a trace from whenever
  it was last shut. Sampling now matches the poll, resets when the panel opens,
  and the glow pulse redraws the canvas at 10 Hz instead of 20.
- **A dbus restart killed the suspend lock for the rest of the session.**
  `SleepMonitor`'s `gdbus` subscriber is a one-shot process, so anything that
  restarted the system bus — a dbus package upgrade is enough — left it dead with
  nothing on screen to say so. It now restarts itself after an exit, but only if
  it had been alive for more than 5 s: a binary that is missing or refuses to
  start exits immediately and is not retried, so this cannot spin.
- **Notification toasts drew over the lock screen.** `NotificationToasts` bound
  `visible: true`, so its surface stayed mapped on the `WlrLayer.Overlay` layer
  that the lock screen occupies, and it is created immediately after the lock
  while never consulting `Popups.lockOpen` — notification contents could appear
  over a locked screen and their action buttons sat in the pointer path ahead of
  it. It now binds `visible: !Popups.lockOpen`; an unmapped window does not stop
  `NotificationServer` from recording into history.
- **Locking left other surfaces open.** Raising the lock now goes through
  `Popups.engageLock()`, which closes every other surface first. `lockOpen`
  deliberately stays out of `exclusiveKeys`: `closeAll()` runs on every popup
  open, so a member `lockOpen` would **unlock** the screen whenever any panel
  opened.
- **Three surfaces set no `WlrLayershell.namespace`** — the lock screen, the
  bar and the always-mapped volume edge strip. All three reported as the default
  `quickshell`, so no Hyprland layer rule could target them (this shell's own
  rules match `webb-shell:osd-clock` and `webb-shell:notifications`) and
  `hyprctl layers` could not tell them apart. They are now `webb-shell:lock`,
  `webb-shell:bar` and `webb-shell:volume`, so every mapped surface carries a
  `webb-shell:<name>` namespace. Behaviour-neutral: only two layer rules exist
  and both match specific namespaces, so nothing was matching `quickshell`.
- **A saved network asked for a password it would not use, and the two lists
  disagreed.** IN RANGE opened the password bar for *any* secured network, while
  clicking the same network in SAVED NETWORKS connected with no prompt at all.
  When a matching profile already holds a correct PSK, nmcli activates it with
  the stored secret and never asks its agent for one, so nothing read the typed
  value. The bar now appears only for a secured network with no saved profile,
  so both lists behave identically. Changing a stale stored PSK is Forget in
  SAVED NETWORKS, then reconnect from either list.
- **The Wi-Fi passphrase was readable in `/proc/<pid>/cmdline`.**
  `NmcliService.connectTo` passed it as an `nmcli device wifi connect …
  password <psk>` argument. It now goes to nmcli's stdin with `--ask`, so it
  never reaches the process table. (This nmcli has no `--passwd-file`; it
  answers `Option '--passwd-file' is unknown`.)
- **`keybinds` and `history` stacked over other panels.** Neither is a separate
  window — both are the menu popup — and `menuOpen` sat outside
  `Popups.closeAll()`, so opening one over a panel left both on screen. That
  exclusion exists only so a live dmenu session is not dropped before it calls
  `writeResult()`, which would hang the calling script, so `closeAll()` now
  closes the menu whenever no dmenu session is live, and every path that opens
  it (`keybinds open`, `dmenu select`, `menu summon`) closes the others first.
- **`qmllint` reported ten singletons as undeclared**, contradicting every
  `qmldir`. 6.12.0 resolves a file's own directory `qmldir` only when the path
  is absolute, so `Type`, `Metrics`, `ShellState`, `Weather`, `Delay`,
  `SysStats`, `Recorder`, `UsbStorage`, `AgentUsage` and `BatteryService` were
  flagged while `Colors` and `Popups` were not. `tools/verify.sh` now passes
  absolute paths and the advisory pass is clean.
- **Two `var` declarations hoisted out of their block**, in `ReminderPopup.qml`
  and `UsbStorage.qml`; both are now `const`.
- **Six `AuthFlow` and one `captureSource` warning** from the new advisory pass
  are upstream type-resolution defects — Quickshell's `.qmltypes` declares
  `AuthFlow` fully qualified while the `flow` property references it unqualified,
  and `captureSource` is `QObject*` receiving a `QuickshellScreenInfo` whose
  prototype *is* `QObject`. Both are suppressed at their sites with paired
  `qmllint disable`/`enable` directives rather than a category-wide switch, which
  would hide real type errors.

Audit sweep `reference/audit-2026-10-10.md`; each item below is verified there
with evidence and a reproduction.

- **Clipboard history copied nothing.** `bin/clipboard.sh` piped `cliphist list`
  into `head -200` under `set -o pipefail`, so once history exceeded 200 entries
  cliphist died of SIGPIPE, the command substitution failed, and the script
  exited before `wl-copy` ran: the picker opened, you chose an entry, and nothing
  was pasted. The list is now bounded with `mapfile` and the cap still holds.
  Covered by `test/clipboard-script.js`.
- **A toast could dismiss the wrong notification.** Dismissal and 5-second expiry
  addressed their row by index, which shifts whenever a newer toast lands above
  it — so the clicked card could stay in the stack, invisible and holding space,
  while a different notification was deleted. Both now resolve the row by its
  history stem.
- **Bluetooth devices named `Gear`, `Wearable`, `Linear` or `Clear` showed the
  headphone icon**, because headset detection matched the bare substring `ear`.
  It now matches `headphone`, `headset`, `earbud`, `earphone`, `airpods` and
  `buds`.
- **A rejected bar-settings edit reverted in silence.** `bin/bar-config.sh`
  reports every rejection on stderr and leaves the file untouched, but the popup
  discarded both. A failed write now raises a notification with the reason.
- **Rapid repeats of the same action were dropped.** A second Wi-Fi connect,
  mute, port switch or scheme apply arriving while the first was still running
  was silently ignored; the newer request now supersedes the older one.
- **`bar-config.sh set-anchor` accepted any string** and persisted it, although
  only nine positions are meaningful and an invalid one renders as centered. It
  now rejects unknown positions before writing.
- **Two menu hand-offs interpolated values into shell source** (`bash -c` string
  concatenation). App ids and the `dmenu` caller's file paths are now passed as
  arguments, so an id or path containing a quote or `$(` cannot alter the
  command.
- **`config.json` writers shared a fixed temp filename** (`config.json.new`),
  so two writers could clobber each other and publish a half-merged document.
  They now use `mktemp` beside the target, preserving the file's mode.
- **The menu's JSONC reader was regex-based and lossy**: a trailing-comma rule
  applied inside string literals, so a label containing `, }` was silently
  altered, and comments were stripped only at the start of a line, so one inline
  `// comment` made the whole menu fail to parse. Now a string-aware scanner.
- **A hand-edited matugen template could shadow derived colour tokens**, logging
  a read-only assignment for each. `Colors` now refuses derived keys.

### Documentation

- **`README.md` documents the Custom palette editor:** its keyboard map, what the
  WHAT CHANGES column means, where saved palettes live, and the four theme keys
  the picker writes. `docs/OTHER-PC.md` follows — `bin/icon-theme.sh`,
  `palette.json` and `matugenSource` in the runbook, the per-provider key files
  in Appendix B, and the Agent Usage troubleshooting rows now name a provider
  instead of assuming OpenRouter.
- The `dmenu` IPC signature in `README.md` was wrong in both arity and order;
  `bar settings`, `bar config`, `notify center` and `notify centerHide` were
  missing from the table.
- `CHANGELOG` claimed notification **action buttons**, which do not exist — a
  toast click dismisses it, and an action-bearing notification renders as text.
  This is the known limitation it always was.
- The test list in `README.md` and `AGENTS.md` covered four of the seven tests;
  both now glob `test/*.js` so the list cannot drift again.
- `CHANGELOG` no longer opens by saying the project is not under version
  control, and `README.md`'s requirement list no longer credits `fzf` for the
  clipboard picker, which uses the shell's own menu popup.

### Known limitations

- `show` is not invocable on any `IpcHandler` target from the command line:
  `qs ipc` parses `show` as its own "print IPC targets" subcommand, so
  `qs ipc call <target> show` prints the target list, changes nothing and
  exits 0. Use `toggle` (or `hide`). Affects `clock`, `battery`, `glance`,
  `lock`, `audio`, `wifi`, `bluetooth` and `system`; no shipped caller uses it.

### Removed

- **The pi integration: Quick Ask, the `pi` bar module, its completion toast,
  the `pi`/`ask` IPC targets, the `ocr.sh --ask` hand-off, and the
  `webb-shell-activity.ts` pi extension (`contrib/` is gone, along with the
  `install.sh` step that copied it into `~/.pi/agent/extensions/`).** A terminal
  pi session was the preferred way in, so the popup, the widget, the
  `PiAsk`/`PiActivity` services, their three menu rows and the `ask`/`pi` IPC
  handlers are deleted. `bin/ocr.sh` now only copies OCR text, and the unit's
  PATH comment no longer describes the removed rows.

## [1.0.0] — 2026-10-05

First release. Verified against `quickshell 0.3.1-1` on Arch Linux, Hyprland
with a Lua config.

### Added

- **Bar** — always-visible drag-shade top bar (4px strip ↔ 40px open),
  workspace indicators, right-side status buttons for audio / Wi-Fi /
  Bluetooth / system monitor, a fan indicator driven by `SysStats.fanActive`,
  and status-notifier tray icons.
- **System tray** — status-notifier items in the bar. Left click activates, or
  opens the item's menu when it is menu-only; right click prefers the menu and
  falls back to `secondaryActivate`. The DBus menu is rendered natively with
  separators, checkmarks, submenu drilling, hover/arrow selection and arrow-key
  navigation, in the same card style as the command menu.
- **Menu** (`Super+D`) — a data-driven command palette over
  `src/menu/menu.jsonc` with type-to-search, keyboard navigation, submenu
  drill-down, a dynamic Apps provider ranked by launch frequency, and a
  package install/uninstall catalog. Guarded rows (`when` hides, `disabled`
  dims, `checked` renders state) are batched into a single Bash process per
  evaluation.
- **Panels** — audio, Wi-Fi and Bluetooth control panels backed by
  `PulseService` / `NmcliService` / `BtService`, plus a system monitor with
  CPU/GPU gauges, fan cards, memory and disk usage.
- **File search** (`Alt+Space`) over `fd`, with a Node-tested backend.
- **Notifications** — the shell owns `org.freedesktop.Notifications`: toasts
  with hover-to-pause expiry, no expiry for critical urgency, do-not-disturb,
  and persistent history. Notification actions are not implemented: a toast
  click dismisses it, and an action-bearing notification renders as text.
- **Notification center** (`Super+D` → Notifications) — the persisted history as
  a panel that stays put, newest first, with app, summary, body, relative time
  and an urgency accent. Click a row to dismiss and delete that entry, or
  Clear all. Escape and the scrim close it; arrows move, Delete dismisses.
  Distinct from the existing *Notification History* row, which replays history
  as transient toasts.
- **Capture → Pick Colour** — `hyprpicker` picks a pixel and the hex value
  lands on the clipboard. Hidden until `hyprpicker` is installed.
- **Capture → Compress Newest** — transcodes the newest screen recording to a
  streamable MP4 (H.264 + AAC, `movflags +faststart`) and reports the size
  change.
- **Services → DNS** — a radio submenu over the active connection's resolver:
  Automatic (DHCP) or Cloudflare / Google / Quad9. The checked state is read
  from NetworkManager, so it reflects reality rather than the last click.
- **Services → Speed Test** — download throughput via Cloudflare's speed
  endpoint, measured with `curl` alone (no `speedtest-cli`), reported as a
  toast. A warm-up request precedes the measured one so TCP ramp-up is not
  mistaken for link speed.
- **Services → Share Files** — launches LocalSend. Hidden until `localsend`
  exists.
- **Reminders** — set, list and clear timed notifications.
- **Polkit agent** — in-shell authentication prompts.
- **Wallpaper** — the shell draws its own desktop background on the Wayland
  background layer: still images, animated GIFs and looping video via
  QtMultimedia, with playback paused whenever the surface is not visible. No
  `swww`/`awww` daemon involved.
- **Theming** — matugen-driven palette. Picking a wallpaper regenerates
  `~/.cache/matugen/webb-shell-colors.json`, which `Colors.qml` watches and
  applies live; GTK icon themes follow the shell's dark/light choice. A scheme
  picker previews all ten matugen schemes.
- **3D-printing wallpaper transition** — the incoming wallpaper rises with a
  printed-layer sweep over the outgoing one.
- **Lock screen** — screencopy blur background with a dedicated PAM service
  (`src/assets/pam.d/webb-shell`).
- **Capture** — full-screen, region and active-window screenshots; OCR to
  clipboard; QR decoding; screen recording.
- **Glance panel** — calendar and weather. **OSD clock** and **battery OSD**.
- **Keybind catalogs** (`Super+D` → Keybinds) for Hyprland, and for nvim,
  yazi, lazygit, herdr, pi — tool catalogs are guarded and only appear when
  the tool is installed.
- **IPC surface** — 20 `IpcHandler` targets, including a `dmenu` target that
  lets any script reuse the menu popup as a picker.
- **Portability** — no fixed paths anywhere in project code: `@shellDir@`
  tokens, `Quickshell.shellDir` and `ShellConfig` for per-machine values.
- `install.sh` (idempotent; `--packages` for the runtime and desktop package
  sets), `portabilize.sh`, Node tests for the menu model and find backend.

### Known limitations

- No Wi-Fi QR sharing. `nmcli device wifi show-password` cannot read the PSK
  without privileges (the shell's platform-theme/Qt icon situation is a red
  herring here), so the only honest QR would omit the password — and a QR
  without the password is not worth shipping. `bin/wifi-qr.sh` was not written
  rather than written as a stub.
- `bin/dns-set.sh` and the tray's LocalSend row are unverified end to end: the
  former needs a polkit authorisation to write a system connection, and the
  latter needs an AUR package. Both are read-verified only.
- Tray icon bitmaps resolve erratically. Quickshell's `image://icon/<name>`
  provider asks the active icon theme for one exact pixel size and only
  succeeds when the theme ships that size; here Qt resolves to `hicolor`
  rather than the desktop's Papirus-Dark, so most item icons fail and are
  shown as a themed glyph instead. A direct `file://` path to an icon file
  renders correctly, so resolving names to paths is the fix if real bitmaps
  matter.

### Fixed

- Removed an orphaned menu row that pointed at a printer dashboard deleted on
  2026-09-27; its handoff resolved to a `Popups` flag that no longer exists,
  so selecting it did nothing.
- Corrected two wrong rows in the Keybinds catalog: the scratchpad row claimed
  `Super+S` (unbound — the live bind is `Super+Shift+S`), and the region
  screenshot row claimed `Super+Shift+S` (region capture is `Shift+Print`).
  Added the missing `Super+H` battery OSD row.
- `install.sh` tool and package lists now match their actual consumers: dropped
  the retired `awww` and the unused `smartctl`/`hwinfo`/`dunst`/`wf-recorder`/
  `fuzzel`/`wofi`, and added `gpu-screen-recorder`, `libnotify`,
  `qt6-multimedia`/`qt6-multimedia-ffmpeg` and `python`, which the shell does
  use. `playerctl` and `brightnessctl` are kept and now labelled as
  compositor-bound rather than shell dependencies.
- README corrected against the code: quickshell 0.3.1, the real verification
  commands (`qmllint -p` does not exist in this toolchain), the complete
  20-target IPC table, the actual meaning of the `--packages` list, and the
  removal of the `awww` and `blueman` requirements.
- Deduplicated `splitTerse()` (`WifiPopup` now calls `NmcliService.splitTerse`).
- Moved the historical plans, backlog and audit out of the project root into
  `reference/`, which now documents what it holds.
