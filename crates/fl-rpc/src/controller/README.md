# Controller integration

Create one Controller on the application actor. FFI submits Caller::Host after native validation. The authenticated loopback adapter supplies Caller::AuthenticatedUi with an identity assigned by its session layer. Bind each controller identity to one notification stream. Issue a new identity for a distinct connection or enforce a single connection for a session. The caller never comes from request parameters. Controller::respond accepts a validated generated request and produces the JSON envelope. Controller::receive also validates framing and request size. Neither method owns a transport.

ApplicationPort::supports declares the methods linked at this boundary. Only supported public methods appear in UI hello capabilities. UI callers receive the same forbidden fault for unknown and host-only names to avoid disclosing private methods. ApplicationPort::call accepts typed commands and can return an immediate result, an accepted asynchronous operation or typed diagnostic facts. Report the actor’s current execution mode through ApplicationPort::execution_mode. Real test requests require Live mode and an explicit confirmation. Switching into Paused or LogOnly clears active stage windows, including throttles, and cancels waiting intents.

| Method | Named parameters |
|---|---|
| core.hello, status.snapshot, status.subscribe, status.unsubscribe | Empty object or omitted |
| problems.list, health.checkAll, config.get, app.pause, app.resume, plugins.list | Empty object or omitted |
| problems.ack, health.check | problemId or subject respectively |
| config.validate | document |
| config.patch | revision and patch |
| app.setMode | mode set to Live, LogOnly or Paused |
| sources.recheck, sources.restart, filters.generate, filters.regenerate | game |
| sounds.folders | Game and optional absolute local path. Returns candidate folders and their preliminary status, plus the verified published folder if available. Uses an operation receipt. Does not publish or arm a detector. |
| games.discover | Empty object. Returns bounded game and saved filter choices through an operation receipt. |
| filters.inspect | game and committed path, optionally kind (item or class), query and blockOffset. Search covers the full file independently of the manual rule page. With coverage=true, return sourceSha256 and ordered coverage instead of legacy suggestions. Pass nextCoverageOffset as coverageOffset for the next page of the same search. Recheck the digest before combining pages. With coverage=true, opt into includeAppearance=true for explicit text/background/border colors. Each slash-separated field is #RRGGBBAA or a dash for unspecified. Omitted when no literal color is available. |
| sounds.import | game, eventName and path |
| sounds.preview, sounds.restore | game and eventName |
| sounds.upload.begin | game, eventName, name, length and checksum |
| sounds.upload.chunk | uploadId, offset and base64 data |
| sounds.upload.finish, sounds.upload.cancel | uploadId |
| plugins.validate | target conforming to TargetConfig |
| discovery.scan | Empty object for Home Assistant, or service wled, hue or all. The combined scan includes bounded unverified suggestions and scan status. |
| ha.login | User-confirmed Home Assistant URL. Returns a protected credential reference or a bounded sign-in failure after browser authorization. |
| plugins.discover | Saved Home Assistant or OBS targetId and current revision. Returns a read-only entity or scene and source inventory through an operation receipt. |
| plugins.testAction | targetId, action, params, confirmed and optional revision |
| pipeline.dryRun | game, type, optional name, optional localDay (Monday = 1) and localMinute (0–1439) supplied together. For an isolated draft simulation add draft (one PipelineConfig), burstCount (1–16), spacingMs (0–10000) and optional zone, town and hideout. The simulator validates against saved targets and returns chronological dry-run traces. |
| pipeline.testEvent | game, type, optional name and confirmed |
| runs.get | runId |
| tests.feedback | runId, intentId and observed |
| secrets.set | Logical target secret id and the new value |
| secrets.delete | Versioned target secret reference |

The shared status result conforms to AppView. Native bootstrap may add host-local fields. The controller reads the generated AppView for authenticated UI callers and drops those extra fields. Use status.subscribe to enroll atomically and return the initial snapshot. Publish typed status.delta notifications as state changes. When the queue lags, only a new snapshot resynchronizes it.

Pass the configuration revision shown during confirmation to bind a test action to the saved target settings. The actor rejects a mismatch with `config.revision_conflict` and `currentRevision` before dispatch. If the matching commit is still being activated, the actor returns `rpc.busy`. Callers can omit the revision to use the current active target.

For asynchronous commands, retain the supplied OperationId when returning Pending. Complete it through Controller::complete_operation. Supply the current actor clock through ApplicationPort::now when reserving a request. Drive Controller::advance with that same clock and include its next deadline when scheduling the actor. A timeout only means the controller could not confirm completion. The domain service still owns its recovery and any accepted storage or device work.

Send the response before draining that caller's notifications. Drain from the registered transport identity only and disconnect when the transport closes. Operation completions remain independent of status subscription, with their own bounded reservations. Never echo credential values. A successful secrets.set result contains a reference field.
