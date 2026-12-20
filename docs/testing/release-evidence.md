# FilterLight release evidence

Copy this template for one release candidate. Keep one result per scenario and
environment. The [manual checklist](game-manual-checklist.md) specifies how to
run each scenario. This blank template records no trial results.

## Candidate

- Commit and build identifier —
- FilterLight version —
- Test owner and date —
- Windows edition and full build per environment —
- Standard user verified per environment —
- PoE1 / PoE2 versions —
- Detector modes exercised —
- Fixture and test profile aliases —
- Approved hardware/action scope for C19, if any —

## Recording a verdict

| Result | When to use it |
| --- | --- |
| `pass` | The scenario was exercised on this candidate and the evidence satisfies its approved criterion. |
| `fail` | The scenario was exercised and the evidence contradicts an approved criterion. |
| `blocked` | A prerequisite is missing or the procedure cannot safely proceed. Record the reason. |
| `unverified` | The scenario was not exercised, a sample was insufficient, or the evidence cannot establish the result. |

Keep empirical observations with the relevant scenario. These include the
PoE2 INI format and save timing, detector reload flags, natural burst and
repeat-open loss, and zone-entry behavior. Compare them with approved behavior
where applicable. There is no blanket numeric threshold for opener delay,
drop loss or detection latency. Record the configured bound for controlled
timeouts when applying a deadline.

### Evidence for one scenario

Copy this table for each test ID, OS build, game, detector and relevant
variant. For C14 record both games and for C16 record each sound mode. Use the
[blank JSON record](../../tests/fixtures/manual/evidence.blank.json) if a
machine-readable record is convenient. When taking counts, omit unmeasured
counts and reserve zero for an observed absence.

| Field | Observation |
| --- | --- |
| Test ID and variant | |
| Windows edition/build, standard-user status | |
| Game and version, effective detector, confidence | |
| Candidate revision and relevant fixture version | |
| Prerequisites and setup notes | |
| Operation and time window | |
| OS open evidence | Owned file alias, observed count, detector and game attribution if available. |
| Pipeline evidence | Trace/run aliases, disposition, expected and observed action counts. |
| API acknowledgement | Protocol response and delivery classification, or absent. |
| Independent downstream observation | Expected and observed subscriber, device, entity, event or loopback-recorder result, or absent. |
| Problem code, severity, safe text or message key | |
| Measurements and uncertainty | Include only the scenario's applicable counts, timing, memory/handles or flag observations. |
| Cleanup and recovery | |
| Result | unverified |
| Sanitized evidence reference / blocker | |

An open is evidence about the sound file. An HTTP response or PUBACK is
evidence about transport or recipient acknowledgement. A subscriber receipt,
entity update or device observation records the downstream result. Each
answers a different question. See [delivery semantics](../architecture/reliability.md#delivery-semantics).

Replace usernames, paths, real target names and identifiers with consistent
aliases. Exclude credentials, device IDs, auth headers, token-bearing URLs,
private chat, raw INI files, raw logs and unsanitized diagnostic bundles.
Attach only sanitized evidence that was checked locally. A privately retained
artifact may be represented by an opaque reference.

## Release summary

| Gate or claim | What to attach | Result |
| --- | --- | --- |
| Automated quality | Candidate's local `nmake check` outcome, including audit results, and applicable contract checks. | unverified |
| Windows file-open smoke | [Controlled smoke results](m1-smoke.md) for both detectors where supported, with separate helper, webhook and trace counts. | unverified |
| Oplock safety | Separate-process results for acknowledgement, delayed completion, cancel race and hang recovery. | unverified |
| C11 filter reload | Both games and detector modes, false-drop counts, flags and a genuine drop as positive control. | unverified |
| C14 saved selection and load evidence | Save and load evidence from both games, with any unresolved representations identified. | unverified |
| C16 real opens | All four sound mode rows and source immutability evidence. | unverified |
| C24 diagnostics | Export and reference-storage checks with redacted marker/category outcomes. | unverified |
| C19 integration validation claim | Separate authorized HA and MQTT results. List each integration the release claims as validated. | unverified |
| C23 production-readiness claim | 24-hour run, resource trend and recovery evidence. | unverified |
| Production discovery | Applicable [discovery catalogue](../architecture/discovery.md#failure-behavior-and-acceptance) results. | unverified |
| C20 direct Tuya release | Hardware acceptance for direct Tuya. | unverified |

Record the release decision after checking the blocking gates in the
[reliability test catalogue](../architecture/reliability.md#test-catalogue-and-release-gates).
C19 is required to claim an integration as validated. C23 is required to claim
production readiness. A production discovery release needs discovery evidence.
A direct Tuya release needs C20. A blocked or unverified required result leaves
the corresponding gate pending.

- Release decision —
- Date and candidate revision —
- Blocking or unverified rows and evidence references —
- Integration validation claims supported —
- Production-readiness claim supported —
- Review reference —
