# webb-shell: what would actually save work?

Review of `d7840b9`. This is a design notebook, not a change to the [roadmap](ROADMAP.md).
No feature below is approved or implemented by this review.

- [New experiments](#new-experiments) — ways to prevent mistakes or remove a repeated chore.
- [Performance](#performance) — three isolated experiments, where to look next, and how to tell if a change helped.
- [Original review](#original-review) — findings, evidence and the earlier suggestions, kept for reference.

**My first two bets:** make it obvious when you're testing the wrong build, and
fix Find so it fetches dates for the files you're actually looking at. Neither
needs another permanent bar icon.

## New experiments

The useful moment for a desktop shell is often **between two applications**.
The editor knows what changed, the terminal knows what built, and the running
window knows what launched. Usually you're the one joining those facts together.

### 1. “Am I running the build I just made?”

You change a slicer setting, rebuild, reopen a model and see exactly the old
behaviour. Before debugging the code, point at the window:

```text
NextLayer                  Running since 14:02
Expected build             debug · finished 14:11
Running executable         Previous file, replaced on disk
                           [Show both paths]  [Copy evidence]
```

Start with an opt-in build wrapper recording the resolved output path, device,
inode and finish time. Compare against the running process's executable identity,
not its window title. Distinguish “installed copy”, “replaced since launch” and
“can't identify”. For wrappers, interpreters or sandboxed apps, say unknown
rather than guessing. Never relaunch over an unsaved document.

**Why the shell:** this works even if the app has no version screen. First test:
launch a disposable local app, replace its executable with a new build, then
confirm that only a fresh launch matches. No polling.

### 2. Find the file I just made

An export dialog closed. Where did the STL, screenshot or recording actually go?
Open **Last output** to see the last few completed files from folders you chose,
with **Reveal**, **Copy path**, **Open with…** and **Compare with previous**.
An overwritten file counts even if its name didn't change.

Start with output paths already known to the capture helpers. Later, watch only
selected directories for completed writes and final renames. Fold temporary
files into the final result, ignore partial downloads, keep a small in-memory
list and show the producing app only when known. No home-directory index.

### 3. The two-file answer

Select two exports and ask one question: **“What would I notice if I used B?”**

```text
bracket-A.gcode → bracket-B.gcode       Example
Estimated time      +18 min
Filament            −6.3 g
Layer count         unchanged
Nozzle target       210 → 235 °C
First changed layer  12                 [Reveal both]
```

Read supported slicer header fields locally and label them as estimates. Compare
like units, report missing fields, and don't infer print safety. Add first-layer
difference detection only for recognised formats. For images, offer a registered
A/B blink at native size; for text, open the selected diff tool. No upload or
printer control. A useful first version needs only two file pickers and one parser.

### 4. Lend a window, don't rearrange the desktop

While working in an editor, briefly bring a reference document from workspace 6
beside it. **Return** puts that exact window back and restores focus. Useful for a
schematic, an error log or a sizing chart that you need for twenty seconds.

Keep one in-memory return ticket: window identity, original monitor/workspace and
focus. Use the Hyprland Lua bridge. Cancel the ticket if the window closes or
you move it yourself. Start with floating references; don't promise exact
restoration of arbitrary tiling trees.

### 5. “Let me know when this changes”

A one-shot watch, not another recurring reminder. Examples:

- The process I picked exits → offer to return to its terminal.
- A new PDF arrives in this folder → reveal it once.
- This mounted volume has enough free space for my export → tell me once.
- The next build writes a new binary → enable the comparison in experiment 1.

Start with one process or one folder, a visible expiry and **Cancel**. Prefer
events; if a deadline expires, stop watching. An exited process isn't necessarily
a successful job. Only claim success if a cooperating wrapper supplied the status.

### 6. A safe handoff for removable media

“Can I pull this drive?” is more useful than a generic disk percentage. When
you copy a file through the shell, show **copy finished → contents verified →
safe eject succeeded** as three distinct results. If eject fails, show the
reason and keep the drive visible.

First version: one manually chosen file and destination, no overwrite, optional
read-back comparison, explicit eject through the existing USB service. Verify
the destination is still the same mounted volume. Don't claim physical durability
from a cached read or automatically kill an app holding the drive.

### 7. Save the *difference* between two desktops

An app works on one machine but not the other. Export a small, reviewable local
receipt for that application: executable identity, package version, selected
Qt platform, renderer if known, portal availability, scaling and default file
handler. Import the other receipt and show **only differences**.

Start with a pair of offline JSON files and an allowlist. No remote access,
environment dump, window titles, account names or automatic sharing. For an
Arch/NixOS comparison, distinguish “not present” from “not detectable”.

### 8. Undo the last desktop mistake

A single **Undo** for changes made through webb-shell: wrong audio output,
wrong wallpaper, misplaced bar module or accidental DND toggle. Store the old
value *and the value the shell set*. Revert only if the current value still
matches the latter; don't override a newer change from another app.

Start with one reversible operation and a short-lived in-memory record. Exclude
files, package transactions, authentication, power actions and anything sent
to someone else.

### More ideas worth testing cheaply

| When this happens… | What the shell could do | Smallest useful version |
|---|---|---|
| You need dimensions from a non-selectable drawing | **Screen calipers:** mark a known span, then measure other spans in that same image. | One user-selected still; label estimates and invalidate calibration on scale change. |
| You need to type six values into a terrible form | **Paste queue:** split selected text into rows and advance one per explicit copy. | Preview and skip rows; no synthetic keystrokes or background clipboard logging. |
| A browser download is buried under other windows | **Next file goes here:** arm one folder for the next completed download. | Offer an explicit copy with a collision preview, then disarm. |
| A long error vanishes before you can compare it | **Pin a fragment:** keep a user-selected image crop above a different app. | One frozen, dismissible reference; hide on lock, never persist by default. |
| A compile and a slice compete for the last RAM | **Start when there's room:** hold a second, explicitly queued job until the first finishes. | Only shell-started jobs, with an expiry and cancel button. Never suspend another app. |
| The laptop is about to leave its dock | **Leaving desk check:** identify active shell copies, recordings and windows on the departing monitor. | An on-demand checklist; offer to gather windows, never disconnect hardware. |
| A dialog is stranded on a disconnected display | **Rescue this window:** bring one selected off-screen window into view. | Preview the target by app and workspace; never rearrange everything. |
| A change made things worse but you can't remember what changed | **Since the last good run:** compare two user-marked checkpoints of build identity, selected settings and package versions. | Local allowlisted differences only; no automatic rollback. |

Choose by pain: wrong build → **1**; missing exports → **2**; repeated test
comparisons → **3**; constant workspace juggling → **4**. If none happened
recently, skip the feature. Don't build a generic automation framework first.

## Performance

**Start with wasted work, not a blanket increase in timer intervals.** The
measurements below are isolated tests, not a profile of the live shell. Counts,
wall time, CPU time, battery use and frame latency are different quantities.

### Find: less work and more useful results

[FindPopup.qml](../src/popups/FindPopup.qml) lines 231–307 ranks raw items,
rebuilds the model, requests timestamps for the first 300 **raw** items, then
ranks and rebuilds again. [FindBackend.js](../src/popups/FindBackend.js) allows
500 directories and 500 files. The default display limit is 60.

**Observed:** with 500 weaker directory matches followed by 500 better file
matches, **0 of the 60 displayed results** had a date after the 300-item batch.
The second ranking returned the same 60 paths in the same order.

| Synthetic relevance-ranking work | Median per query |
|---|---:|
| Rank twice, as in the current two-pass flow | 3.06 ms |
| Rank once, reuse that order | 1.52 ms |

**Method:** Node 26.15.1, loading the actual backend through `vm` as in
[test/find-backend.js](../test/find-backend.js). Use names `archive-bracket-0`
through `archive-bracket-499` for directories, then `bracket-500` through
`bracket-999` for files, under a synthetic `/demo` root, all non-system.
Query `bracket`, relevance, limit 60. Assign a nonzero mtime to the first
300 and compare the returned paths. Alternate variant order, discard three
warm-up batches, take the median of seven batches of 20 queries each. This
measures **JS ranking only**, not Qt rendering, filesystem latency or typing.

**Change to try:** for relevance/name order, fetch dates for the ranked rows
and update the timestamp roles in place. Don't clear the list or disturb
selection. For date order, obtain dates across the bounded candidate set in
chunks *before* claiming which files are newest. Preserve generation checks
and test a new query arriving while an old metadata request is running.
Bound the path cache to the search session. Don't start by shortening debounce.

### Phone: spend less time asking questions nobody can see

[The state helper](../bin/kdeconnect-state.sh) queries media, notifications,
mounts and signal data even when the [bar widget](../src/bar/widgets/PhoneWidget.qml)
only needs presence, reachability and charge.

| Simulated unmounted devices | Calls to `busctl` per refresh | Projected calls/hour at 15 s |
|---:|---:|---:|
| 0 | 2 | 480 |
| 1 | 16 | 3,840 |
| 2 | 30 | 7,200 |

**Method:** source the helper in an isolated Bash subshell with a counting
`busctl` function in place of the executable. Return a listed KDE Connect
daemon, device arrays of length 0/1/2, empty notifications, false for mounted
and unavailable properties. Count invocations on a separate descriptor and
check the JSON device count. No phone or live bus involved. Projection assumes
[KdeConnect.qml](../src/services/KdeConnect.qml) is loaded, integration installed
and 240 completed polls/hour; it excludes panel opens, skipped polls and extra
mount-point reads. These are command invocations, not measured CPU usage.

**Change to try:** separate cheap presence/charge reads from full details.
Refresh details on open and after actions; coalesce competing refreshes. Keep
the existing `phone state` IPC contract: don't silently replace valid media or
mount data with empty fields. Consider grouped property reads or change signals
before introducing another daemon. Test disconnect, reconnect and device switch.

### Agent Usage: make refresh cost follow new activity, not account age

[agent-usage.sh](../bin/agent-usage.sh) scans both session trees and aggregates
all assistant records. [AgentUsage.qml](../src/services/AgentUsage.qml) calls
`fetchAccount()` both in `refresh()` and when the scan finishes. On a provider
change the early call can even be for the previous provider.

| Synthetic input | Median helper wall time |
|---|---:|
| 1,000 active messages, empty archive | 38.4 ms |
| Same active file plus 9,000 archived messages | 395.9 ms |

**Method:** run `bash bin/agent-usage.sh` with `HOME`, `PI_SESSIONS_DIR` and
`PI_ARCHIVE_DIR` pointing only at temporary fixtures. One JSONL file per tree,
one provider/model/day, 10 tokens and cost 1 per message. Python
`time.perf_counter()` around the subprocess including stdout collection; one
warm-up then median of five runs per case. Verify exit status, total messages
and cost every run. No private sessions or provider API. These are small
synthetic records, not a prediction of anyone's actual refresh time.

**Change to try:** first request account data only once, after identifying the
provider. Then cache per-file aggregates, not message bodies. Recompute changed
files; handle truncation, moves to archive, deleted files and incomplete trailing
lines. Never sum a file twice. Compare every category with a full scan on the
same fixtures. Don't start with a new database or a permanent watcher.

### Where to measure next

These are code-derived budgets, **not** measured savings. Don't add the rows
together: some count QML launches, some count child commands or paint requests.

| Situation | Current work if every timer fires | First experiment |
|---|---|---|
| Desktop idle | [SysStats](../src/services/SysStats.qml) starts three Bash readers every 5 s: 2,160 starts/hour. | Combine CPU, temperature and fan sampling into one read cycle. Keep the GPU asleep when unused. |
| Bluetooth | [BtService](../src/services/BtService.qml) starts five processes per eligible background refresh every 10 s. A 3 s foreground timer runs alongside it. | Make the timers mutually exclusive. Fetch stable adapter identity on change rather than every poll. |
| Audio | [PulseService](../src/services/PulseService.qml) runs a 10 s sink poll even during 2 s foreground refreshes. | Skip the background poll while open. Check hot-plug with the popup closed. |
| Display off | [LockScreen](../src/popups/LockScreen.qml) gates a 1 Hz keyboard query and 10 Hz halo on window visibility, not display power. | Test whether they continue under DPMS. Pause cosmetic work only; refresh immediately on wake. Keep authentication and idle handling live. |
| Monitor popup | Two [trend cards](../src/popups/SystemMonitorPopup.qml) each request a full canvas repaint at 10 Hz for glow; samples arrive every 5 s. | Compare static traces plus a separately animated overlay. Check frame pacing as well as CPU. |
| Menu open | 42 unique guards mention `pkg_has` (30 directly). [MenuModel](../src/menu/MenuModel.js) preloads package names but runs a separate check for misses. | If the bulk query succeeded, reuse negative results for exact names. Keep the fallback for failed enumeration and test equivalent answers. |
| Recording | [Recorder](../src/services/Recorder.qml) scans process command lines every 5 s. | Track shell-owned recordings by verified process identity; retain a fallback for externally launched recorders. Test natural exit while idle. |

**Things to preserve:** lazy video-player creation, bounded image decoding,
pausing hidden wallpaper playback, unmapping empty toast windows and the
suspended-GPU guard. A lower RSS number alone isn't proof of a faster shell.

### How to judge a performance change on the desktop

1. Use the same checkout, wallpaper, monitor layout, power source and open
   applications for each comparison. Identify the one intended shell instance;
   don't launch a second shell to measure the first.
2. Record at least three equal runs per state: idle with panels closed, repeated
   Find queries, Monitor open, then locked with the display off where safe.
   Report medians. Compare one change at a time.
3. For a systemd-managed shell, use deltas of the unit's `CPUUsageNSec` over
   each interval to include short-lived helpers. Check the unit's scope first.
   Compare proportional memory from `smaps_rollup` for the shell separately;
   sample after closing the same panels. A launch count isn't a CPU measurement.
4. For responsiveness, measure keypress to first usable result and final stable
   selection, not just backend completion. Test empty, busy, offline and
   disconnected states. Reject a saving that makes a device look connected
   after it vanished, loses an idle transition or moves selection under Enter.

## Original review

### What to keep

The existing separation of QML services, state, theme tokens and reusable
controls is sound. The bar catalogue, per-module placement, searchable menu,
IPC, notification history and Rust-backed Software Manager are worth extending
rather than replacing. The menu test reported 392 items and 111 unique guard
expressions. The main testing gap is transitions across services and panels.

### Findings and proof cases

**Priority 1 — session safety and unintended actions**

- **Lock:** [LockScreen.qml](../src/popups/LockScreen.qml) uses a transparent
  overlay with exclusive keyboard focus and PAM, not a compositor-enforced
  Wayland session lock. Notes, reminder text, recent notification details and
  weather location are shown. Evaluate compositor session locking and private
  previews. Verify multi-output coverage, hot-plug, restart and suspend in a
  disposable session, not on the owner's desktop. This is a design finding,
  not a demonstrated live bypass.
- **Power actions:** [MenuPopup.activate](../src/popups/MenuPopup.qml) honours
  `confirm` only in the Right-arrow path. Enter and clicks activate directly.
  A mock runner received one start for a flagged entry. Confirm logout,
  reboot and shutdown before dispatch; keep Lock immediate. Test all input
  paths with a fake runner, including cancellation.
- **Idle:** [ShellConfig.applyText](../src/state/ShellConfig.qml) falls back to
  the last loaded timeout. In an isolated sequence, 600 → 0 → missing → invalid
  stayed disabled until a valid value was supplied. Use fixed defaults. In
  [IdleState](../src/services/IdleState.qml), a timeout suppressed while held
  has no release-time recheck. Test a recording ending after the timeout with
  no new input; decide explicitly whether to apply the overdue stage or rearm.

**Priority 2 — trustworthy data and persistence**

- **GPU:** an unreadable Intel RC6 counter falls back to zero. Two zero samples
  five seconds apart fed to `SysStats.applyIntel` gave 100% load on the second.
  Distinguish missing counters from valid zeros, reset on GPU changes and label
  estimated temperature. Test missing, reset and resumed counters.
- **Package search:** [PackageService.search](../src/services/PackageService.qml)
  silently drops a request while busy. With a stub process, `inkscape` followed
  by `krita` kept the first query. Queue the latest submission and prevent
  stale results, including when the query is cleared.
- **Usage accounting:** two synthetic messages costing 1 each totalled 2.
  A malformed record between them produced 1 with `ok: true` despite pipeline
  exit 5. Check exit status, preserve the last complete result and mark
  incomplete data rather than claiming success.
- **Notes and reminders:** both loaders threw on a null array element. Both
  writers clear dirty state before a successful save and redirect straight
  to the destination. Validate rows, use atomic replacement, serialize writes
  and test failed saves plus edits during a write.

**Priority 3 — verification**

[verify.sh](../tools/verify.sh) passes multiple filenames to one `bash -n`.
Only the first is parsed. A valid first input plus invalid second input
returned 0; checking the invalid input alone returned 2. Loop over the scripts,
including extensionless helpers, nested helpers and packaging tools.

At the review baseline, `./tools/verify.sh` passed including all 12 Node
suites, systemd unit and portable-path checks. Qt 6.12.1 emitted 199 advisory
warnings, not 199 confirmed defects. An independent `bash -n` per file passed
for 60 scripts. No Rust build, live UI, physical-device, package mutation or
battery-life test was conducted for this document.

### Earlier feature list — retained, not recommended again

The first pass proposed a unified command palette, Klipper overview, quick
settings, native settings window and workspace overview. Smaller suggestions
included per-app audio, timed Stay Awake, battery health, power profiles, VPN
controls, notification actions and grouping, clipboard favourites, screenshot
annotation, reminder management, calendar events, package completion notices,
per-monitor bars and microphone activity. It also proposed desktop profiles,
a developer dashboard and shell diagnostics.

The original sequence was reliability → efficiency → everyday tools → personal
integrations → desktop experience. **This was not accepted as a roadmap.**
The ideas at the top of this document deliberately start with separate,
testable chores rather than a suite of new panels.
