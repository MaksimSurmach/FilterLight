# FL-06 actor and queue limits

The driver owns the only receiver and the only mutable core. Producers share queue metadata only. Validate type and size at the transport before enqueueing. Pass the original byte count and preserve monotonic receipt time on retries. Dequeue assigns a sequence including duplicates. The replay clock must be monotonic. Duplicate receipt refreshes the 10-second LRU interval. The one-second idle sweep also cleans up expired IDs. Timers use the earliest deadline for idle wakeup and stable operation IDs for ties. Re-arming replaces the previous entry. Reject a new timer at 4096 entries before starting its operation.

Q1-data retains 1024 facts of at most 64 KiB each. On overflow it atomically replaces the oldest. Q1-ctl has a shared budget of 128 slots, sized for 32 pending process checks (core §6), 32 other host requests, 32 worker replies and 32 controller operations. The latter three are sizing allowances. Each command or completion owns one slot, whether queued or still pending. Reserve before launch. On timeout, cancel and release the permit. A response consumes its permit exactly once. When no slot is free, refuse new work immediately. Persistent saturation means a refusal with no slot released for one housekeeping interval. Sample QueueStats and compare against the previous snapshot for Problem reporting. No callbacks or destructors for displaced values execute under the queue lock.

Shutdown rejects new input, stops dispatching source backlog and drains reserved replies. The supervisor must cancel pending workers and bound shutdown by the host deadline. Dropping the receiver rejects late completions. A poisoned queue is a fault. A worker cannot silently treat an undelivered completion as success.

## Local evidence

Run `cargo test -p fl-runtime ingress -- --nocapture` and `cargo test -p fl-engine loop`. On Windows x64, a 100,000-event burst reached 1024 data slots, evicted 98,976 older entries and retained events 98,976 through 99,999 in order. The control response was first. Four concurrent producers submitted 40,000 events with the same bound. The reservation test drained all 128 control replies after closing admission. Two virtual replays of 20,000 events each had identical outputs and final state.

## Dependency review

[Tokio 1.54.2](https://crates.io/crates/tokio/1.54.2) already ships in the test graph. Use stable 1.x current-thread runtime, Notify and timers behind the driver. This December 2026 patch followed October's 1.54.1 with simultaneous maintenance of 1.53 and 1.51. Around 1.38 billion downloads across versions. Used by the Hyper ecosystem. [Maintainer issue tracker](https://github.com/tokio-rs/tokio/issues/8936) and [security reporting](https://github.com/tokio-rs/tokio/security/policy). MIT, retain license and copyright. No networking, macros, drivers, elevation or new packages. The selected features use pin-project-lite. Check the locked graph with cargo-deny and cargo-audit on each change.
