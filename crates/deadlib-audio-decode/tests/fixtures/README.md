`timeline.mp3` is a generated 2.4-second stereo chirp, containing an Info/LAME
header, encoder delay and padding. It contains no third-party recording.
Generated with FFmpeg 7.1 / libmp3lame using:

```sh
ffmpeg -f lavfi -i 'aevalsrc=0.3*sin(2*PI*(220*t+70*t*t))|0.2*sin(2*PI*(330*t+110*t*t)):s=44100:d=2.4' -c:a libmp3lame -b:a 96k -map_metadata -1 -id3v2_version 0 -write_id3v1 0 timeline.mp3
```

The MP3 tests derive Xing, ID3-prefixed and headerless variants from these same
encoded audio frames. The PCM hashes, duration bits and seek hashes were captured
from the decoder before adding timeline options. Tests do not require FFmpeg.

`silk-history.opus` contains six seconds of generated mono signal with no silent
reset interval and no third-party recording. It exercises preservation of live
SILK history during forward seeks. Normal tests require no encoder or external
corpus. The complete generator and its provenance are retained in the evidence
bundle accompanying `docs/performance/2026-12-01-opus-history.md`.

It was encoded by the pinned floating-point libopus 1.6.1 Windows build
(`79f1a43639755e898268776150a7d4689e3f190ad18e11427d0ffed60cec3d98`), at
48 kHz, mono, VOIP application, forced SILK wideband, 16 kbit/s VBR, complexity
10, voice signal, no DTX, no FEC, and zero requested packet loss. There are 300
packets of 960 frames, grouped into 50 packets per Ogg page. Pre-skip is 312
frames and the final page trims 31 frames; the audible length is 287,657 frames.
For input index `i` in `0..288000`, integer arithmetic generates:

```python
phase = (i * 173 + i * i // 137) % 48000
other = (i * 997 + i * i // 431) % 48000
noise = ((i + 1) * 1664525 + 1013904223) & 0xffffffff
noise ^= noise >> 13
sample = ((min(phase, 48000 - phase) - 12000) // 2
          + (min(other, 48000 - other) - 12000) // 5
          + ((noise >> 16) - 32768) // 64)
```

The input PCM16LE SHA-256 is
`f61a49b49439e74afcfb45811b9a2ee1c7d47de687fba5fee30a8e138f641d59`;
the fixture is 13,068 bytes with SHA-256
`90a4d24e11437c6fbeb306455b191433307d365ec9a5a0c171fc822c0e454e4f`.
