# Performance after the five background-service changes

**2026-12-28 UTC · main at `b6a0ff7` plus local changes** · Compare with the
[original baseline](PERFORMANCE-BASELINE.md) at `d7840b9`. This run includes
KDE Connect removal, native Bluetooth, Rust telemetry, [audio events](AUDIO-PERFORMANCE.md)
and [recorder detection](RECORDER-PERFORMANCE.md).

**Next: Agent Usage.** Quiet CPU was **0.20% / 0.22% of one core** in two
sets of three minutes. A separate 15-minute trace averaged **1.63%**.
Two jq processes under the scheduled local usage scan alone accounted for
at least **86%** of that trace's attributed CPU. Memory is **higher**, not
lower, than before. No sustained growth was visible during the soak.

The bar was collapsed (4 px) throughout. The original trace recorded a
mapped bar, not its height. The same shell process was also much older and
had hot-reloaded. These are observations on a working desktop, **not** a
controlled percentage improvement or a measurement of the expanded bar.

## Quiet windows

A started 16:33:34 and B 16:36:45. Values are CPU-seconds per 60 s except
where marked. Sum components per window, then take each row's median.

| Component | A1 / A2 / A3 | Median A | B1 / B2 / B3 | Median B |
|---|---|---:|---|---:|
| Quickshell self | .01 / .01 / .02 | .01 | .01 / .02 / .02 | .02 |
| Reaped children | .04 / .04 / .04 | .04 | .05 / .04 / .05 | .05 |
| Rust worker | .07 / .07 / .08 | .07 | .07 / .07 / .07 | .07 |
| Audio, udev and sleep listeners combined | 0 / 0 / 0 | 0 | 0 / 0 / 0 | 0 |
| **Attributed total** | .12 / .12 / .14 | **.12** | .13 / .13 / .14 | **.13** |
| **% of one core** | .200 / .200 / .233 | **.200** | .217 / .217 / .233 | **.217** |
| Whole unit %, not shell CPU | 3.76 / 3.75 / 3.74 | 3.75 | 3.77 / 3.81 / 3.76 | 3.77 |

- Original medians: **22.53% / 10.02%**, of which the phone watcher alone
  used 12.12 / 4.66 CPU-seconds per minute. It is absent from the observed
  shell tree. Reaped work fell from .77 / .76 CPU-seconds per minute.
  The previous calculation excluding the watcher (1.72% / 2.25%) was an
  estimate, not another measured revision.
- The worker made 24 writes every minute: twelve recording/telemetry pairs,
  not 24 polls. Median scheduler runtime 70.67 / 71.35 ms per minute.
  The Pulse subscriber had no observed writes or scheduler runtime delta.
  These counters are cross-checks, not additional CPU to add.
- Separate direct-child sampling at 5 ms, three 30 s windows from 16:57:09:
  **2 / 2 / 2** new PIDs, one battery and one USB check each, versus
  **46 / 44 / 45** previously. No recorder fallback, audio read, Bluetooth
  wrapper, phone or telemetry shell reader observed. These are lower bounds;
  the observer itself used a median 1.51 CPU-seconds per 30 s. Neither
  high-rate pass contributed to the quiet or soak CPU figures.

## The scheduled burst

A first child-count pass from 16:39:55 saw **2 / 4 / 2** starts, including
the local usage and account helpers in window two. Quickshell reaped
.02 / .03 / **13.05** CPU-seconds in those windows. A reap can cross
a window boundary; it is not a timestamp for the start of the work.

The independent **16:42:02–16:57:02** soak covered one scheduled refresh.
The fifteen one-minute totals as % of one core were:

```
0.200 0.200 0.217 0.200 0.217   0.200 0.217 0.200 0.200 0.217
0.200 0.183 0.233 0.217 21.600
```

Median **0.20%**, range **0.18–21.60%**. Over the full 900 seconds:
.21 s Quickshell + 13.47 s reaped + 1.02 s telemetry + 0 other measured
helper ticks = **14.70 CPU-seconds**. The 15 s interval ending 16:56:17
alone contained **12.83 s** of reaped work.

During the last part of the soak, sampled the shell's direct children
every 100 ms for [agent-usage.sh](../bin/agent-usage.sh) and followed only
its direct jq children. Their highest observed self-CPU counters were
**1.10 + 11.57 = 12.67 s**, or **86.2%** of 14.70 s. These are lower
bounds before exit and **already included** in the reaped total. No
session contents or provider responses were inspected. One covered
refresh does not establish a typical cost across accounts or days.

[AgentUsage.qml](../src/services/AgentUsage.qml) refreshes every 900 s.
Benchmark an incremental local summary against the full scan on synthetic
fixtures, including append, archive moves, truncation, deletion and partial
lines. Keep full-scan parity and last good results. Check the two account
request sites separately; the measured CPU above belongs to local parsing,
not proof that the provider requests dominate.

## Memory and graphics

Quickshell only, MiB, end-of-window medians unless noted. Private is
Private_Clean + Private_Dirty. The four persistent helpers together added
**3.58 MiB PSS** outside Quickshell in both quiet sets.

| Metric | Original A / B | New A / B |
|---|---:|---:|
| RSS | 319.44 / 310.41 | 374.37 / 374.39 |
| PSS | 224.14 / 214.86 | 263.03 / 263.05 |
| Private | 198.55 / 189.53 | 237.80 / 237.82 |
| Private dirty | 179.25 / 170.23 | 217.94 / 217.95 |
| SwapPss | 25.15 / 25.15 | 13.84 / 13.84 |
| FDs : threads | 83:31 / 83:31 | 87:30 / 87:30 |
| i915 render ms/min | 39.22 / 321.13 | 0 / 0 |
| QSG render-thread ms/min | 37.39 / 21.51 | 0 / 0 |
| Main thread timeslices/min | 1035 / 1823 | 62 / 63 |
| DRM resident system memory | 70.54 / 72.48 | 64.83 / 64.95 |

- Soak PSS range **263.04–263.05 MiB**. Private dirty rose just 4 KiB
  start to finish. FDs briefly reached 91 and returned to 87; threads
  stayed at 30. The higher absolute footprint warrants a matched fresh
  launch comparison, not a leak or regression conclusion from this process.
- One i915 client. Render-engine ms by quiet window: 0 / 0 / 0 and
  1.66 / 0 / 0. The soak accumulated 7.55 ms render and 4.51 ms QSG
  render-thread runtime. No copy/video delta. NVIDIA stayed suspended;
  no active-time increase. No power, compositor or frame-rate claim.
- During the later direct-child pass DRM residency reached **115.76 MiB**
  while shell PSS fell to about **257.6 MiB**. The cause was not identified.
  Don't sum GPU residency and PSS or treat quiet medians as peaks.

## Method and limits

- One checkout-matched Quickshell 0.3.2 user-service instance, Qt 6.12.1,
  Linux 6.18.71-2-lts, Hyprland 0.57.2. Process age ~22 hours, consistent
  with the original launch. Checked with `qs list --all`, unit MainPID, process
  arguments, cgroup and worker executable identity. No reload or tracked
  process turnover during measurement. No restart or desktop changes.
- Same [CPU accounting and sample protocol](PERFORMANCE-BASELINE.md#repeatable-beforeafter-protocol):
  monotonic 15 s boundaries, every fourth difference for minute windows,
  100 ticks/s. Use /proc stat fields 14–17 for Quickshell plus each live
  direct helper (webb-telemetry, pactl subscribe, udevadm and gdbus).
  The observer ran outside the unit. The cgroup held 22–25 processes,
  including unrelated work. Exclude its aggregate from shell attribution.
- Sampled smaps_rollup, FD and task counts, schedstat, io counters, DRM
  fdinfo deduplicated by client/device and passive PCI runtime power files.
  Checked Hyprland layers and monitor state at boundaries: background,
  collapsed bar, volume edge; 1920×1080 at ~60 Hz, scale 1, DPMS on.
  External power online, battery Full, still-class wallpaper. Recording
  reported off at entry and exit. Brief changes between checks can escape
  sampling. No matched application workload, forced display-off, cold-start
  or interactive panel measurement.
