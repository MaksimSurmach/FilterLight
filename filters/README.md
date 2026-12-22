# Local filter plans

[minimal.filter](minimal.filter) is the original starter template for both games. It highlights two high-value currency types and unique items, then shows everything else. The planner applies sound bindings to a separate copy of the template or a local filter snapshot.

## Supported input

- The scanner reads UTF-8 with an optional BOM and retains the original byte offsets, including LF or CRLF line endings. It recognizes `Show`, `Hide`, `Minimal`, `Continue`, and top-level `Import`. Imported files remain external and cannot be selected through the current document. Later matching blocks can supersede an alert after `Continue`.
- Selected blocks can use one built-in or custom alert directive, including positional built-in and optional custom forms. The generated directive is `CustomAlertSound`. The planner copies an explicit volume token exactly and carries forward the documented default of 50 for an active built-in alert without a volume token. A selected block without an active alert gets the default sound unless the event has a different configured preference.
- Sound preparation records refer to existing local custom audio, the bundled default, or a configured custom sound. Multiple alert directives, randomized custom sound lists, and unknown alert directive variants are reported for selected blocks. The host resolves local source references and stages all owned WAV files before publication. [Grinding Gear Games filter syntax and alert defaults](https://www.pathofexile.com/item-filter/about)

## Identity and publication

The Windows host accepts a relative path such as `LedDrop/plain/t1.wav` or the full
drive path to the same file under the confirmed My Games folder. Keep the sound
folder with the source when moving a filter. Absolute references still point to
the old folder until the filter author updates them. A named pipe, placeholder,
missing file or path outside that game's folder cannot supply original audio.

For alerts with an original file, generation validates the sound and uses a
FilterLight-owned copy. A compatible 16-bit PCM WAV at 44.1 or 48 kHz is copied
byte for byte. Other supported formats are normalized. The source filter and
audio remain read-only. If import fails, the previous published copy remains
in place. No alternate sound is silently substituted for a failed import.

## Rule coverage and review

The wizard searches the entire snapshot and displays bounded pages. An exact base name
such as `Chaos Orb` takes precedence over substring matches such as `Tainted Chaos Orb`.
Use an author category and tier together, for example `currency/b`. The labels come
from inline `$type->` and `$tier->` comments. Only executable predicates control coverage.
The unique preset shows possible bases with a unique rarity restriction. Neither a
specific unique identity nor market value can be inferred from those bases.

For local sources, the Windows host reads the file again before reusing a snapshot.
The core keeps one source and up to eight encoded pages for the current search.
A forward scan shares its ordered index within that window. The first page stays
available for checking the complete source digest when confirming a selection.
The scenario editor accepts up to 32 MiB of serialized coverage across pages and
discards incomplete results if the digest changes or the cursor skips a row.
A scan paces page requests to leave room for other calls within the socket rate limit.

Stack and area examples subtract earlier terminal matches, partitioned by exact class.
Other conditions can prevent an example from reaching the selected line. The wizard
lists up to 16 earlier lines. It preserves preceding style-only `Continue` rules and
excludes uncertain inherited audio, unresolved imports, partial base matches, unknown
predicates, duplicate rules, `Hide` and `Minimal`. It never inserts new thresholds.
Select existing branches for conditional events. Raw class-only rules can have
unenumerated membership. A selection records physical bindings for this snapshot,
so review any new or changed tiers before selecting them in a replacement filter.

For an exact multi-value selector without `Continue`, a `specific-v1-` binding identifies
the parent block, selector kind and literal. The planner inserts a narrowed rule at
the original position with all other conditions and styling preserved. A whole-block
binding can provide the fallback for the remaining members. Item and class overrides
on the same block can overlap and are rejected. The order of saved bindings cannot
change the rendered rule order.

**Select eligible on page** applies only to displayed eligible branches. The review
shows each assigned event and audio change. Exclude unwanted rows before approving.
Built-in alerts normally become the bundled whistle. A silent branch also gains
audio. Different original input paths require distinct event names, which can feed
the same automation. The original filter always stays read-only.

`block-v1-` identifiers use SHA-256 over length-framed block tokens, excluding comments and unquoted formatting. The planner encodes the digest using the already locked `base64` package with its URL-safe alphabet and no padding. IDs survive comment edits, indentation changes, and block movement. Identical blocks are ambiguous. A missing identifier requires fresh selection, and a plan can be rendered only against the exact bytes inspected for it.

The named output is a sibling of the source. The planner validates distinct filenames and creates one absolute owned WAV path for each selected event. The host confirms directory ownership and checks actual source and destination file identities before publishing, including aliases and links. [Windows filename rules](https://learn.microsoft.com/en-us/windows/desktop/fileio/naming-a-file)

## Parser and dependency notes

Filter Spirit is a GPL-3.0 compiler for a separate DSL. The MIT Tree-sitter grammar has Rust bindings and editor integrations. Its reviewed grammar has gaps in current PoE2 conditions and randomized alerts, and its GitHub repository lists no release. Keeping the rest of the grammar opaque allows byte-preserving changes without adopting a full parser or rejecting filters for unfamiliar unrelated commands. [Filter Spirit](https://github.com/Xeverous/filter_spirit) · [Tree-sitter PoE grammar](https://github.com/tree-sitter-grammars/tree-sitter-poe-filter) · [Alert grammar](https://github.com/tree-sitter-grammars/tree-sitter-poe-filter/blob/master/grammar.js)

RustCrypto `sha2` 0.11.3 supplies fixed-size SHA-256 digests through its `Digest` API. It supports Rust 1.88. The registry reported 1.48 billion `sha2` downloads, including 19.6 million downloads of 0.11.3 at review time. It is also a dependency of production software such as `revm`-based Ethereum clients. Version 0.11.3 shipped on November 30, 2026, with fixes tied to upstream reports. The project provides private security reporting. The planner disables default allocation and OID features, exposes only digests and opaque strings, and runs on Windows x64 without elevation. `sha2` is dual-licensed MIT or Apache-2.0. Retain the applicable notices when distributing the binary. The lockfile records the seven added packages, including the direct dependency. [Registry metadata](https://crates.io/api/v1/crates/sha2) · [Downstream production usage](https://github.com/ethereum-optimism/optimism/issues/22890) · [Release history](https://github.com/RustCrypto/hashes/releases/tag/sha2-v0.11.3) · [Security policy](https://github.com/RustCrypto/hashes/security/policy)

The locked dependency graph passed `cargo deny` and `cargo audit` in the Windows local checks. The digest is computed in-process over the supplied bytes with ordinary user privileges.
