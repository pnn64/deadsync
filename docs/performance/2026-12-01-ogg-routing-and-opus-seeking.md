# Ogg routing and Opus playback timelines, 2026-12-01

Generic `.ogg` and `.oga` files now select native FLAC, Opus or Vorbis from their opening Ogg identification packets. Opus playback also keeps its selected logical stream through interleaved pages, stops at a packetless EOS page, normalizes positive initial timestamps, and restores complete decoder history when a backward seek reaches the beginning of a stream with long preskip.

The production baseline is `cb113758802bf70c629848bef3156eb8bf5659f0`. The [results JSON](2026-12-01-ogg-routing-and-opus-seeking-results.json) preserves failing controls, final checks, fixture and executable identities, source snapshots, commands, logs and private reproduction sources. This pass tests playback correctness; it makes no throughput or physical-device claim.

## Reproduced defects

| Case | Before | Corrected behavior |
|---|---|---|
| Ogg FLAC with `.ogg` or `.oga` extension | Opening and duration fell through to Vorbis and failed, while the same bytes under `.flac` worked | Native FLAC supplies PCM, duration and seeks under either container extension, including uppercase variants |
| Four valid multiplexed Opus layouts | Unknown initial BOS pages caused a missing-OpusHead error; interleaved streams caused a switched-tags-stream error | The selected Opus stream retains its header and audio assembly while foreign pages are ignored |
| Opus nil EOS followed by an ignored stream | All 24,648 valid frames were returned, followed by a false chained-stream error | Playback ends normally at the selected stream's nil EOS |
| Opus initial timestamp of 48,000 frames | Fresh decode returned 24,648 instead of 24,331 frames; duration described 72,331 frames; seeking to zero exposed cursor 47,688 | Full PCM and final trim match the 24,331-frame reference; duration and public cursors use the emitted timeline |
| Large initial timestamp, `(1 << 40) + 48,000` | The same trimming and cursor defects occurred with the larger absolute offset | Integer normalization precedes cursor conversion, including EOF and `u64::MAX` requests followed by rewind |
| Backward seek after 12,000 preskip frames across small pages | Full decode matched the reference, but seeking to zero changed 22,900 interleaved samples, with maximum absolute error 4,953, despite correct lengths and cursors | Near-start seeks restore the complete initial packet history and match the pinned reference |

The two initial routing failures were recorded before routing edits. The retained release executable used for the container, origin and long-preskip comparisons contains the initial routing candidate and the pre-fix Opus implementation. It is not described as an exact build of the committed tree. Its original binary hash and three recorded adapter source hashes are retained. The candidate uses a separate build directory and an 88-file source/configuration snapshot checked before and after the successful build, then sealed to the executable hash. The baseline outputs remain unchanged.

A separate intermediate routing regression was also retained. A complete FLAC identification header advertised 8,123 frames but contained no playable FLAC audio before a valid Vorbis stream. Opening already fell back to Vorbis, while duration incorrectly returned `0.16922916` seconds from the FLAC header instead of the Vorbis control's `0.38893425` seconds. Generic FLAC duration now confirms a playable prefix before using its frame hint. The failing intermediate test remains evidence of the review correction, not an additional committed-baseline failure.

## Codec selection and stream termination

The new [Ogg probe](../../crates/deadlib-audio-decode/src/ogg.rs) inspects CRC-verified pages in the opening BOS group, recognizes a complete first identification fragment, and rewinds the same file handle for the selected reader. Codec readers still validate their own headers. An inconclusive probe retains the previous Opus/Vorbis fallback; unusable recognized FLAC or Opus headers retain the Vorbis recovery fallback. The probe does not claim a fixed byte bound.

[Opening, duration and preview selection](../../crates/deadlib-audio-decode/src/lib.rs) use this codec decision. A selected playable FLAC or Opus stream does not take a preview snap from a later ignored Vorbis stream. For generic-container FLAC duration, a successful playable-prefix open permits its known frame hint; an unknown total uses the existing complete-duration path. Explicit `.flac` metadata-duration behavior remains unchanged.

The [Opus packet reader](../../crates/deadlib-audio-decode/src/opus/ogg.rs) selects Opus from the initial BOS group and passes only that serial to its existing packet capture. Foreign pages no longer become synthetic empty packets that look like stream changes. Selected header and audio packets can continue across intervening foreign pages. Capture completion is checked before reading another physical page, so an EOS page with no packet callback still terminates playback. The tests retain the previous permissive first-page missing-BOS path and reject an OpusHead-shaped later data packet as a selection candidate.

## Initial timestamps, preskip and seek history

[RFC 7845 section 4.5](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.5) permits a positive initial granule for cropped or live-joined streams. Preskip still applies to the decoded beginning. DeadSync's adapter exposes an emitted-frame timeline starting at zero, so it must distinguish that origin from both preskip and the final-page endpoint.

Immediately after reading the first audio packet, the adapter counts its TOC duration and the remaining complete packet fragments in the same already verified page. Subtracting that span from the page granule establishes the origin. A first audio page that is also EOS uses origin zero when its granule is no greater than the packet span; a larger granule establishes a positive origin. This preserves first-page final trimming without inventing an additional trim for a positive-origin single-page stream.

This calculation performs no additional file read, packet collection or heap allocation. It counts an assembled continued packet once, excludes already consumed header packets and unfinished trailing fragments, and reuses the first encoded packet's existing allocation. A later invalid TOC leaves the origin unproven and preserves the earlier origin-zero behavior until the ordinary decoding error occurs. The valid prefix is still playable; trustworthy timing for that malformed stream is not claimed.

The [decoder](../../crates/deadlib-audio-decode/src/opus.rs) keeps absolute granules internally for final clipping. Duration and public cursors subtract the initial origin and preskip. Page-seek calculations subtract the origin in `u64` before calculating bounded remaining preskip, and target additions saturate. Seeking from the beginning restores the stored origin and full preskip.

When 80 ms of preroll reaches the emitted beginning, the adapter explicitly restarts from the stream beginning. Merely adding preskip to a clipped target could otherwise choose a later page and discard required decoder history. The tracked regression places changing audio inside the discarded preskip region; the external fixture uses 100 continuously varying CELT packets with one packet per page. Both distinguish the lost-history defect from a cursor-only error.

Finite preroll later in predictive Opus audio has a different numerical contract. [RFC 7845 sections 4.2 and 4.6](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.6) describe the codec's dependence on prior input and recommend at least 3,840 frames of seek preroll. The [upstream maintainer's explanation](https://github.com/xiph/opus/issues/96) explicitly distinguishes convergence from guaranteed bit-exact equality with uninterrupted decoding. The continuous-signal study therefore compares native output with pinned libopus given the same reset point and packet history, while recording differences from uninterrupted decoding separately.

## Validation

| Check | Result | Scope |
|---|---|---|
| Five-package normal suite | 378 passed, 0 failed, 100 ignored; no compiler warnings | Adapter, audio runtime, stream engine, native Ogg and native Vorbis |
| Focused routing and Opus tests | 23 passed | Six routing and 17 Opus tests; included in the normal-suite total |
| Selected-stream matrix | Seven accepted cases pass; 56 exact seek suffixes and cursors | Two controls, four multiplex layouts and nil EOS followed by an ignored chain |
| Initial-origin matrix | Three cases pass; 24 exact seek suffixes and cursors | Origins zero, 48,000 and `(1 << 40) + 48,000`; common pinned PCM |
| Continuous long-preskip fixture | Full PCM and all eight seek clocks/lengths pass; all five exact-PCM gates pass | Near-start/rewind and empty EOF output are exact gates; other finite-preroll PCM is descriptive |
| Continuous-signal Opus study | All 15 native full decodes and 540 seek windows match pinned libopus with the same history | Five signals in three page layouts; ordinary and observed builds agree exactly; clocks, packet boundaries and required preroll pass |
| FFmpeg 9.1 whole-file comparison | All 15 full decodes match the pinned reference exactly | Explicit libopus/S16 selection; no FFmpeg seek comparison |
| Vorbis whole-file PCM and metadata | All 589 files match the pinned libvorbis oracle and retained metadata | 60 bundled files, 528 upstream files and one floor-0 fixture; established channel mapping |
| Vorbis duration/snap/seek records | All 61 records match both retained references | Exact records, not elapsed-time measurements; no fresh corpus seek replay |

Five additional container endings are observations rather than accepted strict-container gates: complete physical EOF without EOS, an unfinished final packet, a physically truncated EOS page, truncated Tags, and a cleared EOS flag with a contradictory trimmed granule. Their generic matrix `passed: false` fields are not five candidate failures. Their metadata, read records, PCM hashes, frame counts and process exits are unchanged from the retained executable. The cleared-EOS case still describes 24,331 frames while ordinary decode emits 24,648; it is malformed non-EOS timing, not a newly accepted guarantee.

The continuous-signal fixtures use pinned libopus 1.6.1 to encode five deterministic six-second inputs: stereo CELT, mono SILK, stereo hybrid, stereo mode transitions, and stereo CELT with 2.5/5/10/20/40/60 ms packet durations. Each packet sequence uses three Ogg layouts, with one, five or 50 packets per page, giving 15 fixtures and 540 seek requests, including repeated targets and reused histories. The ordinary and privately observed builds must produce identical metadata and PCM. The observer records only the normalized decoder reset position, allowing an independent packet-boundary and minimum-preroll check before the matching-history reference decode.

All 540 matching-history comparisons passed. Forty-five requests returned empty EOF windows; the remaining 495 nonempty windows all matched the pinned decoder. Of those nonempty windows, 201 also matched uninterrupted decoding exactly. These are repeated synthetic windows from five encoded signals, not 495 independent audio recordings.

| Signal | Exact native/pinned windows with matching history | Exact windows versus uninterrupted reference | Largest absolute S16 sample difference versus uninterrupted reference |
|---|---:|---:|---:|
| CELT stereo | 99/99 | 44/99 | 1,616 |
| SILK mono | 99/99 | 33/99 | 40,963 |
| Hybrid stereo | 99/99 | 33/99 | 5,295 |
| Mode transitions | 99/99 | 46/99 | 5,730 |
| Variable-duration CELT | 99/99 | 45/99 | 710 |

The SILK differences are substantial. In the five-packet-page fixture, target frame 144,037 had 5,149 frames of history before output; its 8,192-frame window differed from uninterrupted decoding by a maximum of 40,963 and RMS of 18,289 S16 units. The largest SILK window RMS was 25,267 over 4,097 near-EOF frames. Pinned libopus reproduces those reset-history differences exactly. This establishes matching-history decoder agreement, while leaving numerical and perceptual seek quality versus uninterrupted playback open. The existing minimum 80 ms policy is not presented as a guarantee of tiny differences or inaudible transitions.

FFmpeg 9.1 is selected by explicit executable path for a secondary whole-file comparison. This study requests S16 decoding and sets phase inversion consistently with the channel count. Those flags differ from the earlier container report's comparison; this report does not imply they were used in that earlier run. FFmpeg dimensions are a gate, while numeric PCM differences are retained as measurements. FFmpeg's seek implementation is not used as the seek oracle.

The first continuous-study build failed with Cargo exit 101 because the private observed copy incorrectly declared a nested workspace root. Removing that private declaration fixed the harness. The original build log and probe record are retained. The observed-feature build succeeded with one unused-dependency manifest warning for its inactive production adapter dependency; this is separate from the warning-free production build and normal suite.

The fresh Vorbis guard built release audit binaries in a new directory and verified unchanged adapter/native Vorbis/Ogg source snapshots throughout. Its 589 whole-file checks require normal EOF, exact playback-order PCM, sample rate, channels, total frames, duration bits, frame hints and final cursors. Its 61 timing rows are exact comparisons with two retained references. The earlier corpus seek windows, damaged-file matrix, timed-playback replay and parallel-load checks were not rerun or added to this pass's counts.

## Reproduction and limits

Run the normal checks from `C:\GitHub\deadsync`:

```powershell
cargo test --offline -p deadlib-audio-decode --test ogg_dispatch --test opus_seeking -- --nocapture
cargo test --offline -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream -p deadlib-audio-decode-ogg -p deadlib-audio-decode-vorbis
```

The JSON retains the exact private generation, build, sealing and execution commands plus their sources. Rebuilding the external studies requires the identified pinned libraries, fixture inputs and retained corpus paths. New result directories preserve prior failures and executable identities. Private binaries and media are identified by hashes rather than embedded in the repository report.

The retained evidence can be checked without rebuilding or decoding:

```powershell
python target/audio-decoder-ab/integration-20261201/package-ogg-routing.py --check
```

The tracked tests require no external encoder. This pass changes the adapter and its tests; native codec kernels, resampling, backend clocks, dependencies and CPU requirements are unchanged. Independent source review found no remaining blocker in the final changes. Formatting and whitespace checks are recorded alongside the final evidence.

The previous missing-EOS and combined legacy-granule/page-damage Vorbis work was already completed in the [recovery pass](2026-11-30-vorbis-recovery.md). Remaining work includes the Opus reset-history quality question above, the documented Vorbis/FFmpeg performance gaps and broader device validation. The [WASAPI report](2026-12-01-wasapi-device-clock.md) already verifies the shared API-clock correction on one endpoint, but acoustic/loopback latency, long-term drift, exclusive mode and broader endpoint/driver coverage remain open. This pass adds no hardware measurement or elapsed-time benchmark.
