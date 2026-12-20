# Game context fixtures

All lines, process IDs, character identifiers, filenames and timestamps used by
the tests are synthetic. Parse only records with a complete timestamp, counter,
hexadecimal marker and INFO Client envelope. The approved input is a line
associated by the host with a verified process lifetime and current source
generation. The parser also checks the line's client PID. Observation times in
the tests come from the caller. The timestamp in the log envelope has no UTC
offset. [PoE1 log format and zone evidence](https://github.com/peterm2024/PoE-VIEW2/blob/main/docs/api-notes/poe-verhalten.md#2-clienttxt-as-an-event-source)

The English zone-entry and death messages use the colon-prefixed system
channel. The same words in chat, NPC dialogue, whispers and global notices have
no meaning to FilterLight. A death fact carries no character name.
[Sanitized PoE1 death example](https://www.reddit.com/r/pathofexile/comments/h9z4x5)
[PoE2 project observations](../../../docs/research/research.md#6-что-ещё-можно-повесить-на-свет-бонус-из-clienttxt)

PoE2 scene messages are recognized only as zone events for the exact known
area names in the profile. A scene can also identify the Atlas interface, so
Atlas does not alter zone context. An unclassified scene clears location
evidence. Explicit zone-entry messages can supply a name while leaving town
and hideout flags Unknown. Town and hideout are separate classes.
[PoE2 published area observations](https://github.com/S-Borkowski/ExilePact2/blob/main/docs/quest-tracker/quest-tracker-research.md)
[PoE2 hideout names](https://www.poe2wiki.net/wiki/Hideout)
[PoE1 zone names](https://github.com/timeloop-vault/poe-inspect/blob/main/docs/research/trade-api-and-logs.md#part-2-clienttxt-log-file)

The selection scenarios represent only the two approved INI values. The
verified PoE1 form is an unquoted local filename ending in `.filter` and is
compared with the exact generated filename. A case-only difference remains
Unknown. Missing, empty or unverified variants supply no mismatch evidence.
The repeated reads use injected monotonic time. The 500 ms stability window
and the 10-second session grace period must both expire before a mismatch is
reported. A verified sound open remains independent evidence across INI
changes. [Saved filter evidence and timing](../../../docs/architecture/reliability.md#43-проверка-игры-и-фильтра)

PoE2 1.0.0c on Windows 11 saved both keys as `Sample A.filter` after Save
in the pre-login menu. Selecting without saving left both absent. A second
file and a return to A changed both values together. Even a disposable file
with an unknown directive produced matching names and no visible rejection.
Returning to None saved both keys as `None`. These sanitized observations
support local filename selection only. Keep load status Unknown until C14
captures an actual rejection. Live gameplay remains unverified.
[Manual acceptance](../../../docs/testing/game-manual-checklist.md#c14--saved-and-loaded-filter-selection)
