# Bundled sound provenance

## `default-whistle.wav`

FilterLight selected this original two-note whistle for OWNER-3 on 2026-12-20. The checked-in [generator](generate-default-whistle.mjs) creates each note from a sine oscillator, a quiet second harmonic, a short upward pitch glide, and smooth attack and release envelopes. It uses Node.js standard libraries and synthesizes the complete waveform from equations. It uses no recordings, samples, downloads, game audio, or third-party assets.

Copyright (c) 2026 Maksim Surmach. The WAV and generator are distributed under the project MIT license. It permits use, copying, modification, redistribution, sublicensing, and sale. Include the copyright notice and complete MIT permission notice with copies or substantial portions, including when distributing the WAV separately. The license provides the work as is, without warranty. [Full project MIT license](../LICENSE)

## Reproduction and verification

Run from the repository root with Node.js. The first command rewrites the bundled WAV. The second reads it, regenerates the expected bytes in memory, and checks its PCM header, frame count, note boundaries, inter-note silence, peak amplitude, and pitches.

```powershell
node sounds/generate-default-whistle.mjs
node sounds/generate-default-whistle.mjs --verify
```

| Measurement | Result |
| --- | --- |
| Encoding | RIFF/WAVE PCM, signed 16-bit little-endian, 48,000 Hz, mono |
| Duration | 342 ms, 16,416 frames |
| File size | 32,876 bytes |
| Note pitches after the glide | 1,175 Hz and 1,567 Hz |
| Peak and RMS | −14.67 dBFS peak, −19.72 dBFS RMS across the full file |
| SHA-256 | `d44ebb5baa011ab932eeeee7ca7145d2532ec941496ad709e3b15d137302d75b` |

Node.js 26.15.1 generated the asset, and Node.js 24.24.0 independently reproduced the same bytes in verification mode. Verification used file data only. Game behavior remains unverified here.
