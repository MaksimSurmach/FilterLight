# OBS Studio

Enable the WebSocket server and authentication under **Tools → WebSocket Server Settings** in OBS Studio. Use the same port (normally 4455) in FilterLight on the same PC. Store the password through the target editor. The saved target contains only an OS credential reference. This adapter connects directly to IPv4 loopback, with no proxy, redirects, DNS, event subscriptions or media access.

- **Save replay** requires Replay Buffer to be configured and running in OBS. FilterLight checks the buffer and requests a single save. An acknowledgement means OBS accepted the command. OBS decides when and where to write the file.
- **Switch scene** changes the program scene, including during a stream. It stays there until another change.
- **Source visibility** selects a uniquely named top-level item in a scene. The adapter checks current visibility, applies the change, waits 250 ms to 10 seconds, and checks the item again before restoring. Allow extra time in the target timeout for the round trips. Cancellation skips the wait. The adapter leaves an already restored item alone. A missing or replaced item, a lost write acknowledgement or a failed restore may require manual correction. Check the source in OBS. OBS has no atomic compare-and-set, so avoid simultaneous edits and overlapping automation on the same item.

Use one target per OBS instance. The editor reads at most 32 scenes and shows up to 64 unique sources in each, with an overall 38 KB inventory budget. Duplicate source names and unsupported names are omitted. Refresh after changing scenes. Server replies larger than 256 KiB are rejected. The adapter discards server-provided error text.

## Implementation and verification

The [v5 protocol](https://github.com/obsproject/obs-websocket/blob/master/docs/generated/protocol.md) specifies identification, authentication and JSON requests. The adapter reuses the workspace WebSocket, SHA-256, Base64 and JSON libraries. [obws 0.15.0](https://crates.io/crates/obws/0.15.0) is an MIT-licensed, actively released alternative with a broader API. It would introduce a second WebSocket stack and new transitive dependencies for this small request set. No new third-party packages are added.

Run `cargo test --locked -p fl-plugin-obs` for the local protocol fixture. It never connects to a running OBS instance. Live streaming, disk writes by OBS and hardware capture are outside this fixture.
