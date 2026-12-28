# Audio refresh comparison

Follow-up to [the performance baseline](PERFORMANCE-BASELINE.md), on
`b6a0ff7` with the local Bluetooth and phone changes. Quickshell 0.3.2,
PipeWire / pipewire-pulse 1.6.12, pactl 17.0.

**Keep native PipeWire for live volume, mute and peaks. Use Pulse events
for metadata.** The installed PwNode/PwNodeAudio types expose nodes,
properties and channels but not the active Pulse port, available routes,
card profiles or Pulse indexes. Node tracking saw a null sink appear,
change volume and disappear. It cannot by itself distinguish plugging
headphones into an existing sink from staying on speakers. Don't guess
from node names, substitute PipeWire IDs for Pulse indexes, or retarget
the slider trackers on every stream change.

## Service-only measurements

Medians of three fresh offscreen runs per row, settled with no audio
changes. **Accelerated work sample, not a minute of desktop CPU.** Query
counts exclude startup, the initial open and the persistent subscriber.

| Strategy | Queries | QS CPU ms | Reaped CPU ms | Subscriber PSS KiB |
|---|---:|---:|---:|---:|
| Original, closed | 6 | 7.813 | 30 | — |
| Original, open | 156 | 120.427 | 870 | — |
| Native node/default tracker probe | 0 | 0 | 0 | — |
| Tracker + subscription probe | 0 | 0 | 0 | 1,063 |
| Final, closed | 0 | 0 | 0 | 796 |
| Final, open | 0 | 0.182 | 0 | 820 |

- Before implementing, compared the original service against the two
  probes. Then repeated with [PulseService](../src/services/PulseService.qml)
  and [PulseQuery](../src/services/PulseQuery.qml). Original QS CPU ranges
  7.409–8.551 / 120.374–129.645 ms, reaped 20–30 / 870–920 ms. Final open
  QS 0.181–0.188 ms. No subscriber runtime delta detected. Zeros mean
  below observation, not free. A gated background timer alone would remove
  only six of the 156 open queries and none while closed.
- Method: private runtime, home, PipeWire and Pulse Unix sockets, no
  hardware/session manager. Load one module-null-sink and set synthetic
  default sink metadata. Run a windowless offscreen QS harness, one at a
  time. Track defaults with PwObjectTracker, observe audio node membership
  and default volume. Bind service outputs to headphone state and usable
  sinks; stub audioOpen and call refresh on open. Count reader onStarted
  signals. For the probes omit the reader service and compare with/without
  a filtered JSON subscriber. No rendering, mic capture or real input.
- Compress only the original periodic timers 10× (1,000 / 200 ms). Wait
  550 ms then difference counters across 6.01 s; rotate case order.
  QS and subscriber CPU: sum per-thread /proc schedstat runtime deltas;
  reaped children: QS stat cutime + cstime at 100 Hz. Subscriber PSS:
  smaps_rollup. Excludes startup, server CPU and unrelated processes.
  Don't extrapolate to battery life or an active playback workload.
- Live cross-check after reload, Audio closed: one persistent subscriber,
  **1,144 KiB PSS**, zero observed CPU or write-call deltas (medians of
  three adjacent 10 s windows; schedstat and /proc io syscw). No live
  microphone, hardware hot-plug, panel interaction or frame timing test.

## Regression checks

Run `bash test/pulse-service.sh` separately from `./tools/verify.sh`.
It uses isolated QML and a fake pactl. Check closed sink-only startup,
irrelevant events, duplicate names, active port type, immediate open,
25 changes collapsing to one read, and removal. The old 2 s / 10 s
periods now limit repeated change reads and reconnect attempts; they
don't schedule idle snapshots. New/removed devices and default changes
use a short settling window. Explicit controls still confirm their writes.

Additional isolated checks: changed the synthetic default, applied 25
null-sink volume steps (one sink read, last value matched), stopped and
restarted only the private Pulse server and verified subsequent hot-plug.
Mocked a slow read racing open, malformed JSON then recovery without a
further event, same-node headphone changes, port targeting and debounced
sink/source writes. Compare the live bar with `shot`; the tested 670×42
crop including the speaker icon was pixel-identical before/after.
