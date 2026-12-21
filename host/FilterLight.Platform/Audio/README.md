# Audio boundary

[NAudio.Wasapi 3.4.0](https://www.nuget.org/packages/NAudio.Wasapi/3.4.0)
brings NAudio.Core 3.4.0 and System.Numerics.Tensors 9.0.0. All three
use MIT. Carry their copyright, license and bundled third-party notices
into the distribution. No external codec executable or driver is bundled.
The .NET BCL has no comparable PCM conversion and MP3 decoding pipeline.
The adapter uses the Windows Media Foundation stream decoder without
opening a player or endpoint. Missing OS codecs result in an import error.

NuGet search reported over 11 million downloads across Wasapi versions.
The project is used by the NAudio suite. The [release history](https://github.com/naudio/NAudio/releases)
shows successive 3.2, 3.3 and 3.4 releases and fixes to Windows playback
disposal. Preview platform APIs can break across minor versions. Pin the
stable packages and exercise the wave and MP3 paths before updates.
Review upstream advisories and run transitive NuGet Audit at low severity
on every restore. No guaranteed security response time is assumed.

## Composition

Bind a publisher to one approved local source, sibling output and game.
Resolve uploaded IDs or original filter references to approved absolute files
before import. Original WAV and MP3 references may be relative or drive-qualified.
Require regular files on a fixed drive inside the confirmed game settings folder,
outside game installations. Check every ancestor before reading. The metadata
check briefly exposes [Windows placeholder attributes](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/content/ntifs/nf-ntifs-rtlsetthreadplaceholdercompatibilitymode)
on the calling thread and restores its previous mode before returning.

Validate the entire decoded stream even when the file is already a supported
16-bit PCM WAV at 44.1 or 48 kHz. Keep those original bytes to avoid rounding
samples during conversion. A null audio path means the embedded default. Supply a new
GUID per generation. Give SoundDirectory to the Rust planner and pass back
its complete rendered filter, source hash and preparations together.
For Cloud Files, open the generation root with CloudRoot.Open before staging
and supply the registered placeholder preparation and verification callback.
Run publication and checks serially on a worker. Re-arm observation after
repair. Retry Busy on the next E9 check. A missing source makes E8 stale
but does not disable backup repair. The published filter selects a manifest
by digest, so interrupted generations remain inactive. Retain prior sets
while a game may still have the old filter loaded.
