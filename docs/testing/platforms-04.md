# FL-49 · Sound-open feasibility

**Hold both hosts.** Neither evaluated approach supplies a verified game reader
under [P1–P5](../spec/SPEC.md#safety-and-product-boundaries). No detector or host
technology is approved. FL-50 and FL-51 depend on owner review and an ADR.

## Reproduce the synthetic trials

Run `python3 -I tools/probes/sound_open.py` from the repository as a regular
user on each target (CPython 3.9+ with standard modules, local temporary storage).
The [probe](../../tools/probes/sound_open.py) generates a private temporary PCM WAV,
watches only that file, then removes the fixture on normal exit. It takes no paths,
starts no game, plays no audio and sends no actions.

A child opens and reads the header once, then 16 times before the observer drains
the queue. The observer separately reopens the file once as an unrelated reader.
Each sample waits up to 250 ms for the first signal. Record OS version, architecture,
filesystem and stdout. Discard a run without a passing control. A missed signal is
the shortfall against known child opens. False candidates count signals in the
unrelated trial if every notification were treated as a drop. Delayed or incidental
signals can skew these counts. No sample establishes who opened the file.

| Target | Control | Measured single / burst / unrelated |
| --- | --- | --- |
| Linux | One self-open must produce one IN_OPEN | Pending native run |
| macOS | Changing a PCM byte must trigger a vnode event | Pending native run |

Windows preparation covered the fixture, child reader and counters with simulated
signals. Cross-building `fl-engine` for `aarch64-apple-darwin` and
`x86_64-apple-darwin` checks portable compilation only. No native observation,
real game, compatibility layer or desktop integration was exercised.

## Linux

[Inotify](https://man7.org/linux/man-pages/man7/inotify.7.html) can watch a
readable file for IN_OPEN without elevation. Expect a signal from either reader.
Identical unread notifications can collapse into one, losing burst counts.
Queue overflow invalidates results. Replacement requires a fresh inode watch.
[Unprivileged fanotify](https://man7.org/linux/man-pages/man2/fanotify_init.2.html)
also withholds another process's PID. Neither API can distinguish a game open
from a scanner, backup or preview during a verified session.

Test Windows PoE 1 and 2 separately under Proton and Wine. Confirm which process
opens the file, including compatibility helpers, before considering attribution.
Start with the selected Steam library's
[`steamapps/compatdata/<appid>/pfx`](https://github.com/ValveSoftware/Proton/wiki/Proton-FAQ)
or the selected Wine prefix. Resolve the Windows user's Documents folder inside
that environment, including redirection. Look under `My Games/Path of Exile` or
`My Games/Path of Exile 2` for local filters and respectively
`production_Config.ini` or `poe2_production_Config.ini`. Check the confirmed
installation's `logs/Client.txt` separately. These are candidates, never proof
of active selection.

## macOS

Apple's [vnode flags](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/event.h)
include write and attribute changes but no open notification. Expect read-only
opens to be missed. Even an attribute signal cannot establish an open or identify
the reader. [FSEvents](https://developer.apple.com/library/archive/documentation/Darwin/Conceptual/FSEvents_ProgGuide/Introduction/Introduction.html)
tracks filesystem changes. Endpoint Security offers open events but requires
[privilege](https://developer.apple.com/documentation/endpointsecurity/es_new_client_result_err_not_privileged)
and an [entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.endpoint-security.client).
Exclude it under P5.

For native PoE 1, check Steam and standalone installations. Community leads place
[settings](https://www.poecommunity.help/information/config-file) under
`~/Library/Application Support/Path of Exile/Preferences/production_Config.ini`,
[filters](https://karuipolska.pl/Poradnik/filtry) in the adjacent `Item Filters`
directory and [Client.txt](https://www.poecommunity.help/information/log-file)
under `~/Library/Caches/com.GGG.PathOfExile/Logs/`. Confirm using the client's
folder picker and the user's installation. Native PoE 2 availability and paths
remain unverified. Do not infer them from PoE 1.

## Host options for review

Keep session verification and pipeline policy in the Rust core. On either system,
preloading or reloading can create opens without drops and cached playback can
skip opens. Repeat the [real-game checks](game-manual-checklist.md) for each build
only after a candidate meets attribution requirements. Record background opens,
loss and latency separately. A verified running process alone cannot resolve them.

- **macOS** — Swift/AppKit via the existing C ABI, Keychain for secrets,
  NSStatusItem for menu access, NSWindow with WKWebView for the dashboard and
  [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice)
  for opt-in login on macOS 13+. Respect denied access and login approval.
- **Linux** — A Rust host can compose the library directly. Evaluate GTK with
  WebKitGTK, [Secret Service](https://specifications.freedesktop.org/secret-service/latest-single/),
  [StatusNotifierItem](https://specifications.freedesktop.org/status-notifier-item/latest-single/)
  and [XDG autostart](https://specifications.freedesktop.org/autostart-spec/latest/).
  Keep a launcher entry when the shell lacks a tray and disable secret-dependent
  targets when the keyring is unavailable.

These options need dependency, distribution and lifecycle review before adoption.
