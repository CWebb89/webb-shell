# webb-shell performance baseline

**Phase 1 · 2026-12-28 UTC · d7840b9 · before any optimization**

**Retire webb-shell's KDE Connect integration first.** The owner doesn't use it. Its notification watcher alone accounted for **91% and 78%** of attributed CPU in two sets of live samples, even with the phone panel closed. The render loop was not the main idle cost. Measure again after removal before changing unrelated services, visual quality or animation timing.

- **CPU:** total median **22.53%** of one core in set A and **10.02%** in B. Quickshell itself was **0.43% / 0.98%**. Both sets are the same build, not a before/after comparison.
- **Memory:** median shell PSS **224 / 215 MiB**, private resident **199 / 190 MiB**. No sustained rise in these short traces. No long-term leak verdict.
- **Graphics:** one Intel client. NVIDIA stayed suspended in five windows; one wake in B was **not attributable to the shell** from available evidence. A synthetic test found a separate weakness in the suspended-GPU guard.
- **Limits:** no restart, new shell, UI interaction, live service toggles, active GPU probes, power changes, installation or implementation edits. Current cold startup, popup presentation latency, binding counts, display-off cost and battery savings remain unmeasured. Historical, synthetic and projected results below are not substitutes.

## Live results

### CPU and helper attribution

Per-window values below are **CPU-seconds in 60 seconds** unless marked otherwise. Medians are computed row by row; don't add independent medians.

| Component | A1 | A2 | A3 | Median A | B1 | B2 | B3 | Median B |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Quickshell self | 0.53 | 0.26 | 0.11 | 0.26 | 0.59 | 0.77 | 0.15 | 0.59 |
| Children reaped by Quickshell | 0.87 | 0.77 | 0.76 | 0.77 | 0.76 | 0.88 | 0.72 | 0.76 |
| Notification wrapper self | 0.94 | 0.77 | 1.00 | 0.94 | 0.37 | 0.32 | 0.42 | 0.37 |
| Children reaped by wrapper | 11.06 | 9.04 | 12.32 | 11.06 | 4.22 | 3.74 | 4.78 | 4.22 |
| Live bridge monitor + watchdog incl. sleeps | 0.12 | 0.11 | 0.11 | 0.11 | 0.07 | 0.05 | 0.06 | 0.06 |
| **Watcher subtotal** | **12.12** | **9.92** | **13.43** | **12.12** | **4.66** | **4.11** | **5.26** | **4.66** |
| **Attributed total** | **13.52** | **10.95** | **14.30** | **13.52** | **6.01** | **5.76** | **6.13** | **6.01** |
| Watcher share (%) | 89.6 | 90.6 | 93.9 | **90.6** | 77.5 | 71.4 | 85.8 | **77.5** |
| Attributed % of one core | 22.53 | 18.25 | 23.83 | **22.53** | 10.02 | 9.60 | 10.22 | **10.02** |
| Whole unit % of one core, contaminated | 40.98 | 44.78 | 27.09 | 40.98 | 11.35 | 11.16 | 11.59 | 11.35 |

The workload varied even though monitor write-call medians were similar (848 / 835 per minute). The cause of the cost variation is unresolved. Subtracting the watcher window by window leaves **1.72% / 2.25%** median CPU, still including phone state queries. This is an arithmetic budget, **not** a measured post-removal floor. The observed watcher cost alone is equivalent to ~20 / ~8 percentage points of a core; no watt-hour claim follows.

### Memory and resource retention

Quickshell only. End-of-window snapshots in MiB from `smaps_rollup` (KiB ÷ 1024). RSS counts shared pages fully; PSS apportions them. Private = Private_Clean + Private_Dirty, not total heap. SwapPss is nonresident and separate.

| Metric | A1 / A2 / A3 | Median A | B1 / B2 / B3 | Median B |
|---|---|---:|---|---:|
| RSS | 319.34 / 319.79 / 319.44 | 319.44 | 310.17 / 314.25 / 310.41 | 310.41 |
| PSS | 214.55 / 224.49 / 224.14 | 224.14 | 214.09 / 216.02 / 214.86 | 214.86 |
| Private | 196.09 / 198.91 / 198.55 | 198.55 | 189.21 / 191.15 / 189.53 | 189.53 |
| Private dirty | 179.15 / 179.60 / 179.25 | 179.25 | 169.98 / 171.92 / 170.23 | 170.23 |
| SwapPss | 25.16 / 25.15 / 25.15 | 25.15 | 25.15 / 25.15 / 25.15 | 25.15 |
| FDs / threads (pairs) | 83:31 / 84:32 / 83:31 | 83:31 | 83:31 / 83:31 / 83:31 | 83:31 |

A1 → A2 PSS increased ~10 MiB, of which **9.49 MiB was file PSS**; dirty private grew only 0.45 MiB. Sharing changed as other applications came and went. Start to finish private dirty fell 183.80 → 179.25 MiB in A and 179.45 → 170.23 in B. Initial VmHWM snapshot ~360 MiB RSS; no launch-time PSS sample. The five persistent helper processes combined used ~4 MiB PSS at a spot check, excluding transient descendants. Reducing their CPU is a stronger case than reducing their resident memory.

### GPU and repaint proxies

| Per 60 s unless noted | A1 / A2 / A3 | Median A | B1 / B2 / B3 | Median B |
|---|---|---:|---|---:|
| i915 client render-engine ms | 120.67 / 39.22 / 15.85 | 39.22 | 407.11 / 321.13 / 40.89 | 321.13 |
| QSGRenderThread aggregate runtime ms | 37.39 / 37.39 / 12.45 | 37.39 | 21.51 / 21.05 / 26.99 | 21.51 |
| Render-thread timeslices | 143 / 120 / 52 | 120 | 166 / 94 / 176 | 166 |
| Main-thread timeslices | 1226 / 1035 / 454 | 1035 | 2599 / 1823 / 914 | 1823 |
| DRM resident system memory, end MiB | 70.54 / 70.54 / 70.54 | 70.54 | 72.48 / 116.71 / 70.49 | 72.48 |
| NVIDIA runtime-active delta ms | 0 / 0 / 0 | 0 | 0 / 0 / 31881 | 0 |

Five initial render-node FDs referred to **one** i915 client. Copy and video-engine deltas were zero. Render time corresponds to ~0.065% / 0.54% of elapsed time, **not** whole-GPU utilization, compositor cost, frame count or proof of zero off-screen work. Scheduler timeslices are not wakeups or repaints. Don't count render-thread CPU twice.

**Keep B3 visible:** NVIDIA switched from suspended to active. Spot checks around the end found three other same-unit processes holding NVIDIA device nodes, while Quickshell had only Intel and no mapped CUDA, NVIDIA, VDPAU or QtMultimedia libraries. That does not identify the waking process or exclude a transient helper. B is not a controlled power comparison. Capture a matched quiet session without offload clients before claiming a power regression or fix.

## What was measured

- **Source:** main, `d7840b967e34987726d31d8d26f9aea1a90a83a9`. No tracked changes. [SHELL-REVIEW.md](SHELL-REVIEW.md) was already present locally; its experiments were leads, not live data. Checked [AGENTS-REFERENCE.md](../AGENTS-REFERENCE.md) and the hybrid-graphics notes. Older discrete-GPU RSS and per-window figures are not baselines for this Intel session.
- **Identity:** `qs list --all` showed one instance pointing at this checkout. Matched to `systemctl --user show webb-shell.service -p MainPID -p ControlGroup`, process arguments and cgroup. About ten hours old at entry; no reload in its text log, and checked QML/JS source mtimes predated launch. Strong match, not proof of the exact bytes in memory.
- **Environment:** Arch, Linux 6.18.71-2-lts, Quickshell 0.3.2-1, Qt Declarative 6.12.1, Hyprland 0.57.2, systemd 263. One 1920×1080 output at ~60 Hz, scale 1, DPMS on, external power online, battery Full. Nonempty still-class wallpaper record. No personal content or bus traffic captured.
- **Idle definition:** no benchmark input, no interactive shell panel seen. Read-only monitor/layer snapshots at 15 s boundaries showed background, bar and the always-mapped volume edge. This is a working desktop, **not** an isolated machine. Normal activity, transient overlays between samples, changing application load, power management and asynchronous refreshes can affect results.
- **Design:** two separate sets of three adjacent, non-overlapping 60 s windows, same session. First set A started ~04:49 UTC, repeat B ~04:54 UTC. No synthetic benchmarks or high-rate child sampling during these windows. Each has four nominal phone periods and twelve telemetry periods. Report median of three per set, not independent boots or statistical confidence bounds. Short runs do not characterize the 15-minute account scan.
- **CPU accounting:** 100 ticks/s, monotonic wall clock. For each live PID use deltas of `/proc/PID/stat` fields 14+15 (self), 16+17 (waited-for children, including their waited-for work). Include the shell, its reaped work, and the separately live notification wrapper, monitor and watchdog with their reaped work. A child is not also charged to its parent until reaped. The long-lived sleep signal and udev listeners were at zero ticks at spot checks. Excludes their possible sub-tick cost, unrelated apps, compositor, D-Bus peers, backend daemons and unreaped work crossing boundaries. A large reap may land in one window. Reject PID turnover. 1 CPU-second per 60 s = 1.67% of **one core**.
- **Do not benchmark the whole unit as the shell.** Its cgroup also contained unrelated applications, browser helpers and their caches. Early snapshot: ~6 GiB current, 7.32 GiB peak, 2.31 GiB anon, 3.24 GiB file (including ~0.99 GiB shmem). Later current ~3.66 GiB. Neither that fall nor the peak describes Quickshell. `cpu.stat usage_usec` is a useful cross-check, not the numerator here. Do not subtract process RSS from unit memory to infer a leak.

## Why the phone integration comes first

[The service](../src/services/KdeConnect.qml) starts a state query **and** a persistent [notification bridge](../bin/kdeconnect-notify.sh) on positive installation detection. The query repeats every 15 s without needing a visible phone panel. The bridge runs a busctl monitor, a Bash watchdog with a 2 s sleep loop, and **two separate printf → jq pipelines for every input line before dispatch**. Posted/removed events need more work. The dominant cost was waited-for child CPU in this wrapper, not the resident busctl process or QML.

**Separate attribution pass:** three 30 s windows. Sampled the main thread's direct children every 5 ms, the wrapper's child branches for jq every 20 ms, and CPU and monitor write-call deltas each second. Used distinct process IDs and fixed service labels; discarded arguments. No ptrace, bus subscription or message inspection. Observer itself used a median 1.12 CPU-s per 30 s; do **not** use this pass for idle CPU. Short processes escape detection; these are lower bounds, not exec counts.

| Observed starts per 30 s | 1 | 2 | 3 | Median |
|---|---:|---:|---:|---:|
| New direct shell children, all labels | 46 | 44 | 45 | 45 |
| Bluetooth wrappers | 15 | 15 | 15 | 15 |
| Temperature + fan + CPU readers identified | 12 | 12 | 13 | 12 |
| Recorder checks | 6 | 6 | 6 | 6 |
| Audio sink reads | 3 | 3 | 3 | 3 |
| Phone state | 2 | 2 | 2 | 2 |
| Battery / USB | 1 / 1 | 1 / 1 | 1 / 1 | 1 / 1 |
| **Additional** jq descendants under notification wrapper | 211 | 80 | 68 | 80 |

All six state starts fell in seconds with a burst of monitor writes. Over the corresponding six 15 s periods the monitor made 194, 208, 205, 194, 194, 231 write syscalls; the wrapper plus reaped work used 3.01, 3.80, 1.49, 1.01, 1.02, 1.24 CPU-s (median **1.365 s**). CPU frequently continued after writes stopped. A write is not a message. This supports investigating the monitor's effective match breadth and parser fan-out, **not** a claim about specific payloads, phone count or causality. No need to redesign the filter if retiring the feature.

**Removal boundary for the next review:** remove only webb-shell's integration. Hiding its widget is not an acceptance test. Trace the singleton and qmldir, three `bin/kdeconnect-*.sh` helpers, Phone widget/panel, `shell.qml` loader and IPC, catalogue, default layout, exclusive state, menu/settings rows, installer checks and user docs. Preserve unrelated Bluetooth phone classification, generic notifications, shared dependencies and unknown config keys. Old layouts containing `phone` must still render other modules. Explicitly account for loss of phone actions, IPC and mirrored notifications. No uninstall, daemon management, pairing changes or edits to personal configuration. The bridge documents orphan risk on hot reload: on a later approved clean session verify **no** leftover reader, watchdog, state poll or duplicate toasts. Don't kill arbitrary busctl processes.

## Controlled work samples

New measurements on this host, **not** live UI latency or expected savings. Bash 5.3.20, jq 1.8.2, Python 3.14.10. For each subprocess case one warm-up then median of five fresh invocations, serial, with captured output and result checks. Wall = `time.perf_counter()` around `subprocess.run`; CPU = delta of user + system via `resource.getrusage(RUSAGE_CHILDREN)`. Pipelines can use more CPU than elapsed time.

| Fixture | Median wall ms | Median CPU ms | Result |
|---|---:|---:|---|
| Notification pre-dispatch fragment, 100 ignored lines | 410.83 | 443.87 | 200 jq invocations by construction |
| Phone state, 0 / 1 / 2 devices | 6.27 / 23.20 / 40.17 | 7.42 / 27.62 / 47.55 | 2 / 16 / 30 mocked busctl calls |
| SysStats GPU reader, 24 synthetic PCI entries | 25.69 | 25.45 | Intel selected with valid clocks |
| Menu, 30 direct package guards, hits / misses | 15.95 / 16.18 | 15.67 / 16.07 | 1 / 31 mocked package calls including enumeration |
| Agent Usage, 1k / 10k messages | 39.15 / 377.55 | 44.82 / 411.63 | 9.6× wall time adding 9k archived rows |

**Fixture recipes** (run outside idle samples; never point mocks at a live service):

1. Extract only the two assignments and nonempty check between `member="$(printf` and `case "$member"` in the notification loop. Run in `bash -c`, `set -uo pipefail`, plain `while read -r line` on stdin. Feed 100 lines of `{"member":"PropertiesChanged","path":"/demo"}`, assert both fields and 100 passes. Do **not** run the watcher. This excludes busctl, watchdog, dispatch and actual message sizes.
2. Source [the state helper](../bin/kdeconnect-state.sh) in a new Bash with a counting `busctl()` function writing markers to FD 3. Return header + listed daemon, typed array of 0–2 synthetic IDs, zero active notifications, unmounted, other properties unavailable. Assert device length, running flag and call count. No real D-Bus costs.
3. Concatenate the JSON string literals after `"bash", "-c"` in [SysStats.gpuProc](../src/services/SysStats.qml), redirect **all** three `/sys/` prefixes to a fresh fixture and shadow `nvidia-smi` with a sentinel function. Use card1 with driver link to i915, legacy actual/max frequency and RC6 files all 123, PCI entries 00–23, first 23 Intel, last NVIDIA display class suspended. Assert `-1,123,123,123,Intel`. Then omit actual frequency, with no GT fallback: **the sentinel was called despite suspended status**. This is a branch test, not an observed hardware wake. Detection requires a readable Intel clock to set `ic`; no `ic` takes the discrete path. Test missing clocks, absent/reset RC6, long gaps and GPU switches separately. A missing RC6 file currently yields zero, so repeated samples can look like 100% busy.
4. Load [MenuModel](../src/menu/MenuModel.js) in Node and parse the current JSONC. Of 111 guards, 42 mention `pkg_has`, 30 match `^pkg_has [a-z0-9-]+$`. Run only those 30 in the popup's subshell format with `guardPrelude()`, temporary empty config and counting Bash `pacman()` returning all names or one unrelated name on `-Qq`, failure on individual checks. Verify all 30 answers. The stub makes misses cheap; do not extrapolate real package-query time.
5. Give `bin/agent-usage.sh` (since removed) temporary HOME, PI_SESSIONS_DIR and PI_ARCHIVE_DIR. Write 1,000 copies of the following compact JSONL line in one active file, then add 9,000 in one archive file. Assert messages, tokens and cost. No real sessions or provider calls.

   ```json
   {"type":"message","timestamp":"2026-01-01T00:00:00Z","message":{"role":"assistant","provider":"demo","model":"x","usage":{"totalTokens":10,"cost":{"total":1}}}}
   ```

**Find, JS only:** Node 26.15.1, `vm` with leading `.pragma library` removed from [FindBackend.js](../src/popups/FindBackend.js). Use the [review fixture](SHELL-REVIEW.md#find-less-work-and-more-useful-results): 500 weak directories then 500 stronger files under `/demo`, non-system, query `bracket`, relevance, limit 60. Set first 300 raw mtimes to 1000; **0/60** displayed had dates, order unchanged. Alternate one/two ranking calls, discard three batches each, median of seven batches of 20 queries: **1.536 / 3.051 ms per query**. The ~1.5 ms difference excludes fd, stat, model repopulation, Qt JS, rendering and the 200 ms debounce. The stronger reason to change this is useful metadata and stable selection.

## Work by state and architectural risks

### Polls and binding fan-out

These are **source-derived budgets**, not measured CPU. Assume services instantiated, every timer eligible, no busy skips, actions, startup or retry work. Counts are top-level Process requests, not all pipeline processes. Shorten neither animation nor freshness budgets just to improve a number.

| Owner in [src/services](../src/services) | Eligible background work | Extra work / what to test |
|---|---|---|
| SysStats | 3 Bash readers / 5 s = 2,160/h | Also GPU on lock or Monitor, memory + disk on Monitor; immediate open poll. GPU discovery forks cat per PCI entry. Combine shared reads, cache topology with invalidation, preserve sample deltas. |
| BtService | 5 wrappers / 10 s = 1,800/h when eligible | 5 / 3 s open **plus** background. Separate results replace lists/maps; `allDevices` merges and sorts, feeding headphone detection and panel. Avoid intermediate snapshots, test disconnect, scan, queued actions, name and battery changes. |
| PulseService | 1 sink query / 10 s = 360/h | 5 / 2 s open plus background sink. Audio button needs headphone state. Keep PipeWire tracking and volume-write debounce; test hot-plug and rapid changes. |
| Recorder | Bash + pgrep / 5 s = 720 wrappers/h | Searches process command lines even idle. External recorders matter to the dot and idle inhibition. Do not trade safety for fewer forks. |
| KdeConnect | 240 state requests/h + persistent watcher | Query also on open/actions. JSON replaces devices, invalidating active-device derivations. Not just a widget visibility cost. |
| BatteryService / UsbStorage | 120/h each | Battery reads capacity/status; USB also has udev monitor, debounce and delayed refresh. Both `listProc.running: true` and completion refresh request initial USB work; verify actual starts before deduplicating. |
| Reminders / SleepMonitor / IdleState | 5 s in-process due check; signal reader; three IdleMonitors | Keep due alarms, logind events, recording hold, dim, wake and locking independent of cosmetic work. |
| AgentUsage | 4 scheduled refreshes/h plus initial scan | Reads both trees, slurps and groups history. `refresh()` requests account data before and after scan if eligible; provider can change. Preserve last good results on errors. |
| NmcliService / Weather / PackageService | No evidence for continuous idle scans from these timers | Wi-Fi rescan every 3 s open; weather 30 min in Glance with conditional retry and on-demand refresh; package operation timer starts at 750 ms only for active work. Don't throttle operations or trigger real scans for a benchmark. |

**QML hypotheses, not profiler counts:** replacing arrays and maps can invalidate consumers even when contents match. In particular, inspect Bluetooth list rebuilds, Pulse sink filtering and [MenuPopup.currentRows](../src/popups/MenuPopup.qml) before adding caches. A guard result replaces the entire object; row changes measure up to 100 labels and reset selection. `BarModules.required()` consults filtered sections and overrides; forced-map replacement may invalidate multiple loaders. These are specific dependency paths, not evidence of per-frame work. Compare same-data vs one-change recordings of binding evaluations, delegate creation and elapsed JS time on an approved profiling seat. Avoid a global heartbeat or new service layer without evidence.

### Startup, popup lifetime and retention

- **Historical measurement:** `journalctl --user -u webb-shell.service -o json --grep='Launching config:|Configuration Loaded'`; order by realtime, match checkout and PID, take first loaded marker after launch, ignore reloads. Latest three on Dec 27 UTC: 498.3, 473.0, 501.5 ms; **median 498.3 ms**. Earlier two predate the latest source edit; this is context, **not a three-run current-build cold start**. Only one current run log. Package detection and selection messages followed “Loaded”; that marker does not establish first presented frame or readiness. The log also contained 21 undefined-to-QUrl warnings at MenuPopup:724 in one cluster; investigate icon fallback, not a demonstrated latency cause.
- [shell.qml](../shell.qml) declares **17** ModulePopup loaders plus direct roots including the bar, background, lock, toast server, volume edge and SoftwarePopup. [BarModules.required](../src/state/BarModules.qml) keeps in-bar, keep-loaded (including menu and battery by default) or forced modules mounted. A removed module may load synchronously on first use; forced release waits until hidden after presentation. Object creation, window mapping and active timers are different. Lazy mounting everything risks slower first input, lost IPC opens and broken exit tails; earlier project experiments did not establish an RSS win.
- [FindPopup](../src/popups/FindPopup.qml) clears and appends the model twice and accumulates `mtimesMap` without an observed per-close reset. Cancellation alone doesn't clear that map. Mounted lifetime can span many queries. Test unique and repeated paths independently. Preserve generations, pending refresh, date ordering over the whole bounded candidate set and selected path under Enter.
- [IconResolver](../src/services/IconResolver.qml) batches and caches hits/misses until theme change. Notification history trims to 50, replay to 15, but toast file jobs are serialized without a visible queue cap. Stress distinct icons and notification bursts with synthetic data before blaming JS retention. Wi-Fi history caps at 40; Monitor shifts old samples. Track counts before/after settling, not just high-water RSS.

### Rendering, wallpaper and power

- Three mapped surfaces matched the expected steady state. [VolumePopup](../src/popups/VolumePopup.qml) keeps its edge hover target available; hiding it removes functionality. Toast windows unmap after 220 ms and stay hidden while locked. The fan spins only on hover with activity; recording, scan and low-battery motion are state-driven. No evidence for removing these animations.
- [SystemMonitorPopup](../src/popups/SystemMonitorPopup.qml) has two trend canvases requesting glow paints at 10 Hz each while open: up to **1,200 requests/minute** plus sample-growth and theme work, although samples arrive every 5 s. Requests may coalesce. Test static trace reuse with the same moving glow only if profiling shows a bottleneck. Keep the visual rhythm, transitions and frame pacing.
- [Background](../src/popups/Background.qml) creates a surface per output. A tightly packed RGBA8 1080p raster is **7.91 MiB**, two **15.82 MiB** during a nominal 320 ms still crossfade. Nine 563×360 picker rasters would be ~7 MiB. These are geometry estimates, **not** measured texture allocations, peak decode memory or incremental RSS. Stills request output-sized asynchronous uncached decode; picker requests ¾ card dimensions. Empty record enables a 5 s fallback read. GIF uses uncached AnimatedImage without a corresponding size request; the front Image still binds its source even when hidden. Check actual decodes before assuming duplication. [BackgroundVideo](../src/popups/BackgroundVideo.qml) loads only for video. Preserve this isolation.
- Lock or fullscreen covers playback, not explicitly DPMS. [IdleState](../src/services/IdleState.qml) records requested display-off, not independently verified output power. [LockScreen](../src/popups/LockScreen.qml) gates its clock and keyboard query (each 1 Hz), halo (10 Hz) and recent-history read (15 s) on visibility. If timers continue while blanked, that permits 3,600 keyboard queries/h and 36,000 halo updates/h, plus GPU telemetry. **Not measured off-screen.** Suspend only proven invisible work, account for multiple outputs and external DPMS, and refresh on wake. The clock also drives retry display: never suppress PAM, cooldown enforcement, input, resume or locking.
- No measured battery watts or runtime improvement. AC snapshots and CPU time cannot supply those. Historical hybrid trouble is a reason to protect runtime suspension, not to change driver settings.

## Ranked plan and proposed acceptance targets

Planning goals, **not measured post-change results**. Stop after each step to compare. Apart from the owner's phone-feature decision, preserve appearance, information freshness, animation timing, input and functionality.

| Rank / phase | Experiment | Expected benefit and complexity | Proposed pass condition / risk |
|---|---|---|---|
| 1 · next change | Retire KDE Connect integration as scoped above | Highest confidence; removes measured watcher workload plus query work. Medium cross-file change. | Zero shell phone workers/actions on old and fresh layouts; ≥75% lower attributed idle CPU on matched workload, aim ≤2% of one core including reaped helpers. Investigate residuals, don't average away slow scans. |
| 2 · background | Combine telemetry reads, make BT/audio foreground and background polls mutually exclusive, then test reducing stable BT reads | 1,440 fewer scheduled Bash starts/h for three readers → one; avoid up to 1,800 BT and 360 audio requests/h **while open**. Low–medium. | Preserve 5 s live telemetry and current hot-plug/foreground freshness. No duplicate requests, partial device states, stale actions or failed reconnects. Re-rank services after step 1. |
| 3 · power | Separate hardware presence from readable counters; validate DPMS, then gate proven invisible work | Avoid possible dGPU wakes and unnecessary locked/off work; high regression sensitivity, watts unknown. | Zero unexplained dGPU active-time increase on matched still/Intel tests including locked Monitor-related telemetry. No off-screen cosmetic work on confirmed blank outputs, no change to visible animation or wake security. |
| 4 · latency | Find ranked metadata + scoped cache; verify negative package lookups after successful enumeration | Better result completeness and roughly one ranking pass avoided; package savings workload-dependent. Medium. | 60/60 dated for accessible fixture, stable selection, correct date sort, no stale guards. Target warm usable panel ≤100 ms median, no p95 regression; measure data readiness separately. |
| 5 · bursts (superseded by removal) | Deduplicate account fetch; evaluate incremental usage summaries only if justified | Avoid redundant provider work and archive-dependent rescan cost. Low then medium/high. | One correct-provider request per eligible refresh, no requests to old provider. Exact parity on append, truncation, archive moves, deletion and malformed input. |
| 6 · only with evidence | Profile retained objects, startup jobs, canvas and media paths | Conditional savings; high risk of visual or first-open regressions. | No persistent FD/thread/surface growth; investigate >5 MiB private-dirty increase per settled 50-cycle block or repeated upward slope. No >5% matched startup/PSS regression; target p95 frame interval within one refresh plus measurement tolerance in continuous motion. |

## Repeatable before/after protocol

1. From repo root, record revision, status, versions and instance identity as above. Use a single matching shell. Verify unit membership, process tree and persistent children each time. Match layout, loaded modules, wallpaper class, scale, refresh, power, apps, phone installation and recording state. Let activity settle. Reject reloads, PID changes, unexpected panels, suspend and unrelated foreground launches; record interruptions. Never start a second shell on this seat.
2. Run the compact core sampler below with Python 3. It reproduces the CPU and memory calculation, handles an absent watcher and prints three windows then medians. Repeat the set at least once. Keep the observer outside the unit. For the fuller trace, sample every 15 s and difference every fourth sample. Also do a separate ≥15-minute soak to catch scheduled scans. Keep raw rows in a new private evidence directory; don't log command lines, notifications, searches or device identifiers.

```python
import os, subprocess, time, statistics
from pathlib import Path as P

p = P('/proc') / subprocess.check_output(
    ['systemctl','--user','show','webb-shell.service','-p','MainPID','--value'],
    text=True).strip()
assert os.fsencode(os.getcwd()) in (p/'cmdline').read_bytes()
def children(q):
    return [P('/proc')/i for i in (q/'task'/q.name/'children').read_text().split()]
def watcher(q):
    try: return b'bin/kdeconnect-notify.sh' in (q/'cmdline').read_bytes()
    except FileNotFoundError: return False
w = [q for q in children(p) if watcher(q)]
assert len(w) <= 1
group = w + [x for q in w for x in children(q)
             if (x/'comm').read_text().strip() in ('bash','busctl')]
assert not w or len(group) == 3
hz = os.sysconf('SC_CLK_TCK')
def ticks(q):
    f = (q/'stat').read_text().rsplit(')',1)[1].split()
    return int(f[19]), sum(map(int,f[11:13])), sum(map(int,f[13:15]))
def sample():
    t = time.monotonic()
    a = [ticks(q) for q in [p]+group]
    m = {x[0][:-1]:int(x[1]) for x in
         (l.split() for l in (p/'smaps_rollup').read_text().splitlines())
         if len(x)>1 and x[1].isdigit()}
    cpu = [*a[0][1:],sum(u+c for _,u,c in a[1:])]
    mem = [m['Rss'],m['Pss'],m['Private_Clean']+m['Private_Dirty'],m['SwapPss']]
    return t,[x[0] for x in a],cpu,mem
start,ids,old,_ = sample()
runs = []
for i in range(3):
    time.sleep(60)
    end,newids,new,mem = sample()
    assert newids == ids and [q for q in children(p) if watcher(q)] == w
    pct = [100*(x-y)/hz/(end-start) for x,y in zip(new,old)]
    assert min(pct) >= 0
    runs.append([*pct,sum(pct),*mem])
    start,old = end,new
print('qs%, waited%, watcher%, total%, RSS/PSS/private/SwapPss KiB')
for row in runs + [list(map(statistics.median,zip(*runs)))]:
    print(*(round(x,3) for x in row))
```

3. At boundaries check `hyprctl -j monitors` and `hyprctl -j layers` for DPMS and shell namespaces only. Record FD/thread counts, `smaps_rollup`, unit `memory.stat`, `cpu.stat` and `/proc/PID/task/TID/schedstat` runtime and timeslices. For graphics, group DRM fdinfo by device and client ID; compare `drm-engine-*` ns and `drm-resident-system0` KiB. For NVIDIA display-class PCI devices use **only passive** power/runtime_status, runtime_active_time and runtime_suspended_time deltas. Don't run a GPU query to see if it slept. Never add shared graphics residency to PSS. Repeat the separate child-count pass above if process topology changes; include new persistent workers rather than hiding their CPU.
4. Compare matched A/B windows, ideally interleaved across sessions, with one change at a time. Publish raw values, medians, range and confounders. Require improvement beyond run variation. Use three or more independent runs per state; for latency collect enough events (e.g. 50 per run) to report median and p95, not a p95 from three opens. Validate functional parity and `./tools/verify.sh` before acceptance.

### Deferred measurements — require a separately approved test session

| State | Before/after experiment and failure checks |
|---|---|
| Cold and warm startup | At least three normal logins and three warm launches per revision, never concurrent. Separate launch → loaded, first presented bar, first accepted input and settled initial jobs. Record cache state; don't drop system caches. |
| Popup responsiveness | Time input → presented usable panel → stable data using synchronized input/presentation trace or high-speed video, not IPC return. Separate first forced load, already mounted and reopen. Repeat Menu, Find, Audio, Bluetooth, Monitor and picker. Test rapid reopen, stale query completion, Esc, Enter, focus, dmenu return, lock guards and actual device disconnect simulations. |
| Memory and leaks | Three same-workload sessions. Warm once, then blocks of 50 open/close cycles, repeated vs unique queries/icons, toast bursts, media swaps. Record live and +60 s/+5 min settled private dirty, PSS components, swap, DRM, mapped surfaces, tasks and FDs. Extend ordinary idle to 1 h and 8 h. Compare slopes after warm-up; distinguish plateau, changed sharing, swap and persistent live-object growth before heap profiling. |
| Frames and power | Three 60 s runs per idle, hover, recording simulation, Monitor, transition, still/GIF/video, covered/fullscreen and wake state. Capture QML profiler and presentation/frame timings separately from uninstrumented CPU. Compare screenshots via `shot` on the intended surface and check motion, not just final frames. Test first video load and return to still for lingering contexts. |
| Battery / DPMS | With owner present on a safe seat: three ≥15 min windows per matched brightness/load/charge band on battery; compare energy-counter Wh deltas × 3600 / elapsed seconds, whole-machine only. Separate unlocked on, dim, locked on, confirmed all outputs off and resume. Record GPU counters, helper bursts, CPU and late alarms. Verify wake focus, Caps Lock, authentication, retry cooldown, inhibitors and suspend/resume. No forced lock or power change during this audit. |

**Stop point:** Review these results before implementation. No rollout, service restart or desktop configuration change is included.
