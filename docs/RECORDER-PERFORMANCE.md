# Recorder detection · 2026-12-28

The recording dot and idle hold share [Recorder.recording](../src/services/Recorder.qml).
Keep the five-second check: external recordings have no required shell launch
event. A private test saw **no** inotify create/delete events on `/proc` for
three short-lived children. A pidfd signalled all three exits, but only after
we already knew which processes to watch. Launch hints would still require
the idle scan. No additional privileges or process listener.

## No-recorder benchmark

On this host, 325 numeric process directories at the start of the final run.
Median per-check milliseconds across five rotating batches of 20 checks
per method, after one warm-up each. A fresh comparison after the initial
prototype used the actual optimized binary built by `./tools/build-telemetry.sh`.

| Detector | Wall ms | CPU ms | Batch CPU range (ms/check) |
|---|---:|---:|---:|
| Previous Bash + pgrep | 9.70 | 9.49 | 8.16–11.57 |
| Direct pgrep | 7.99 | 7.79 | 6.50–15.25 |
| Rust worker, record request only | 1.05 | 0.99 | 0.85–1.00 |

Python `perf_counter` around subprocess completion or one flushed pipe
round trip. For Bash use the original command from `b6a0ff7:src/services/Recorder.qml`;
for direct pgrep use the same bracket-escaped pattern and `-f`. Capture output
and check no match (Bash prints 0, pgrep exits 1). CPU: deltas of
`getrusage(RUSAGE_CHILDREN)` user + system for those cases, first
`/proc/PID/schedstat` field for the persistent single-threaded worker. Send
`record\n`, require `false` on every reply. No command lines saved.

About **90% less detector CPU** in this sample. At 720 checks/hour that's
roughly 6 CPU-seconds/hour saved, not a measured whole-shell or power result.
The scan remains; routine Bash and pgrep launches do not. Menu guards and
explicit recording actions are separate.

## Behaviour and checks

- [The detector](../telemetry/recorder.rs) looks for either recorder substring
  in readable command lines, including wrapper arguments. Matching only
  `comm` loses wrappers and truncates the longer name. As with the previous
  check, unrelated arguments containing a recorder name can match.
- [SysStats](../src/services/SysStats.qml) requests a separate boolean before
  periodic telemetry. Old binaries ignore the request; an unreadable process
  directory root returns null. When no valid sample arrives, direct pgrep
  takes over. A late fallback cannot overwrite fresher worker data.
- Run `./tools/build-telemetry.sh --test` for synthetic process directories,
  concurrent recorders, exits, PID reuse, long and non-UTF-8 arguments, and
  the existing telemetry tests. Offscreen QML with fake worker/pgrep also
  checked start → exit → start, legacy output, missed sample, fallback error,
  recovery during a delayed fallback, and lock/monitor requests mid-poll.
- Live check: matched the worker executable to the rebuilt binary. Three
  10-second windows showed four worker writes each (two pairs), no fallback
  observed sampling direct children every 2 ms. Short processes can escape
  sampling. The idle IPC reported no recording. No real recording, lock or
  display-power transition was initiated.
