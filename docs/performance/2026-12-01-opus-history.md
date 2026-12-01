# Opus seek history and preroll, 2026-12-01

The production Opus seek preroll remains 80 ms. This pass explains the large SILK differences recorded in the [previous integration report](2026-12-01-ogg-routing-and-opus-seeking.md), measures an isolated 640 ms candidate, and clarifies the public seek contract. It does not change decoder arithmetic, seek policy, dependencies, CPU requirements, or device behavior. The [complete results JSON](2026-12-01-opus-history-results.json) preserves numerical records, commands, protocols, source and binary identities, and retained-output hashes.

The tested production baseline is `5a1064744196106fabe8f53a1a5195aaefa417a1`. In the tested cases, native output agrees exactly with pinned libopus when both decoders start with the same history. Discarding earlier predictive state can nevertheless produce substantial differences from uninterrupted decoding. The 640 ms candidate reduces the largest synthetic-window RMS error from 25,267 to 1,239 S16 units, but has numerical regressions and additional seek cost. Neither policy is presented as a guarantee of tiny or inaudible differences.

[RFC 7845 sections 4.2 and 4.6](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.6) describe the history dependence and recommend at least 3,840 frames, or 80 ms, before a seek target. This recommendation concerns convergence; it does not guarantee bit-exact equality with uninterrupted playback. The [libopusfile seeking documentation](https://opus-codec.org/docs/opusfile_api-0.12/group__stream__seeking.html) also distinguishes sample position from numerical PCM identity. The [upstream maintainer's explanation](https://github.com/xiph/opus/issues/96) says that a fixed amount of history cannot in general guarantee exact output. Those statements do not establish that the large SILK differences here are acceptable or inaudible.

The comments on [`Reader::seek_frame` and `seek_frame_with_preroll`](../../crates/deadlib-audio-decode/src/lib.rs) now describe this distinction. The comment beside the [Opus preroll constant](../../crates/deadlib-audio-decode/src/opus.rs) also explains that page selection can require more work than the nominal preroll duration. All executable production code is unchanged by this pass.

The first experiment independently reconstructs the five retained six-second packet sequences: stereo CELT, mono SILK, stereo hybrid, stereo mode transitions, and stereo CELT with variable packet duration. Each sequence was previously packaged with one, five, or 50 packets per page. These are five synthetic inputs, not 15 independent recordings. The reconstruction validates Ogg CRCs, packet bytes, headers, durations, granules, preskip, and final trimming before comparing strictly equal-length PCM slices at the same audible target.

For three targets per sequence, fresh pinned libopus decoders start at packet boundaries corresponding to 80, 160, 320, 640, or 1,280 ms of requested history. Controls use the beginning and the actual reset positions observed in the earlier native page1/page5/page50 runs. This produces 120 target/history cases from 110 unique decoded histories. All 45 retained native windows are reproduced exactly. Beginning controls are exact at all 15 target positions, reusing five complete-history decodes.

The table below gives window RMS error in S16 sample units for the mono SILK sequence. The first two windows contain 8,192 frames; the near-EOF window contains the remaining 4,097 frames. Packet-rounded histories are deliberately kept separate from actual page-selected histories.

| Starting history | Target 144,037 | Target 192,001 | Target 283,560 |
|---|---:|---:|---:|
| Packet-rounded 80 ms | 12,973.14 | 1,707.64 | 25,267.14 |
| Packet-rounded 160 ms | 18,519.22 | 62.90 | 1,990.25 |
| Packet-rounded 320 ms | 15,087.88 | 10.06 | 79.10 |
| Packet-rounded 640 ms | 733.02 | 12.61 | 86.06 |
| Packet-rounded 1,280 ms | 343.80 | 21.30 | 107.88 |
| Beginning | 0 | 0 | 0 |

Longer history does not improve every target monotonically. At target 144,037, 160 ms is worse than 80 ms. At target 192,001, 320 ms is better than 640 or 1,280 ms. All finite SILK histories in this sweep still differ at the final tail frame. Across all five profiles and 15 targets, exact windows increase from one at 80 ms to seven at 640 ms and nine at 1,280 ms; beginning controls are exact at all 15 targets.

The large SILK differences are not explained by clipping in the input or by a simple DC offset. The input peak is 8,899, and uninterrupted decoded peak is 9,123; neither reaches an S16 endpoint. The original page5 window at target 144,037 contains 512 endpoint samples out of 8,192, or 6.25%. The original page1 near-EOF window contains 1,090 endpoint samples out of 4,097, or 26.60%. Subtracting the mean error barely changes RMS in the state experiment below. These endpoint counts describe returned PCM, not an instrumented count of internal saturation operations.

The second experiment tests whether discarded decoder history or the 16-to-48 kHz output conversion is necessary to reproduce the discrepancy. It decodes the same 300-packet mono wideband SILK sequence at both 48 kHz and its native 16 kHz rate. At two packet boundaries it saves the complete, valid C decoder state, copies it into independently created decoders, and compares an intact copy with a reset copy. The source decoder and aligned snapshot remain alive while the consumers run. Controls preserve the output rate, channel count, and zero output gain.

All 13 gates pass. Copying complete state reproduces the uninterrupted PCM suffix and packet final ranges exactly in all four cases. Resetting that state reproduces the retained 48 kHz outliers and also produces large differences at 16 kHz. All 328 reset-versus-continuous packet final-range comparisons agree. This count covers overlapping 155-packet and nine-packet suffixes at two output rates; it is not 328 distinct packets or recordings.

For a shared time boundary, this table truncates the comparison windows to multiples of three 48 kHz frames. The rates have different sample counts, so the two rates are not compared sample for sample.

| Reset case and output rate | Compared frames | RMS error | RMS after removing mean error | Reset endpoint samples | Continuous endpoint samples |
|---|---:|---:|---:|---:|---:|
| Middle, 48 kHz | 8,190 | 18,291.27 | 18,290.94 | 512 | 0 |
| Middle, 16 kHz | 2,730 | 19,554.92 | 19,554.52 | 442 | 0 |
| Near EOF, 48 kHz | 4,095 | 25,261.24 | 25,261.16 | 1,088 | 0 |
| Near EOF, 16 kHz | 1,365 | 29,661.38 | 29,661.13 | 920 | 0 |

The unshortened 48 kHz windows reproduce the original 18,289.15 and 25,267.14 RMS measurements exactly. The native-rate result shows that 16-to-48 kHz upsampling is not required for this failure to converge. Restoring complete decoder history restores exact output. The particular LPC, LTP, interpolation, or saturation operation responsible for the transient has not been traced, so this report does not assign the effect to one arithmetic instruction or claim an internal clipping count.

Source review is consistent with that result. Pinned libopus 1.6.1 and the native decoder both preserve gain/rate/channel configuration while clearing predictive history on reset. SILK independently decodes parameters at the first reset packet, but synthesis still uses recursive state. The pure mono SILK, zero-gain path produces S16 synthesis/resampling output before the outer floating conversion; the outer soft clip is not an explanation for the large gain here. Relevant pinned source locations are `src/opus_decoder.c`, `silk/dec_API.c`, `silk/decode_parameters.c`, `silk/decode_core.c`, and `silk/resampler.c`, at upstream commit `22244de5a79bd1d6d623c32e72bf1954b56235be`. The pinned API explicitly permits copying complete C decoder state. This experiment does not add a Rust checkpoint API or assume that the Rust decoder has the C state's memory layout or size.

The actual adapter experiment changes one functional constant in a private observed copy: 3,840 preroll frames become 30,720 frames. The forward-seek threshold remains 5,760 frames, or 120 ms, to isolate that single variable. The observer and correctness executable otherwise reproduce the retained baseline harness. The real page choices, buffered packet handling, target discard, cursor updates, preskip, and EOS clipping all run through the adapter. Fresh pinned C comparisons use each observed reset position; they do not substitute the packet-rounded sweep's start positions.

| Actual adapter check | 80 ms baseline | Private 640 ms candidate |
|---|---:|---:|
| Full native files exactly matching pinned C | 15/15 in retained study | 15/15 freshly checked |
| Seek requests matching C with the observed history | 540/540 in retained study | 540/540 freshly checked |
| Nonempty windows exactly matching uninterrupted decoding | 201/495 | 326/495 |
| Largest nonempty-window RMS error | 25,267.14 | 1,239.50 |
| Inferred packet decodes during `seek_frame` for the 540-request mix | 11,965 | 19,020 |

All candidate position, length, EOF, full-file PCM, and matching-history gates pass. Forty-five requests are empty EOF controls; including them would give 246 versus 371 exact windows, so they are excluded from the nonempty accuracy totals above. Of the 495 nonempty windows, 245 improve in RMS, 27 worsen, and 223 are unchanged. These include repeated targets and reused histories from the same five signals. The inferred packet counts in the table cover `seek_frame` only. Each policy additionally performs 2,664 packet decodes during subsequent window collection and 468 during fresh opens, for request totals of 15,097 and 22,152. Separately performed full-file validation is excluded. These are inferred decode counts, not instrumented allocation counts or elapsed times.

All six CELT fixtures have exact output in all 33 nonempty windows per fixture with the candidate. The remaining maximum error is SILK page5 at target 172,487: RMS falls from 2,933.11 to 1,239.50. None of the candidate's retained nonempty windows contains an S16 endpoint sample. That observation does not establish a general absence of clipping or an audible-quality threshold.

The 27 numerical regressions comprise 15 SILK, seven hybrid, and five mode-transition windows. Candidate RMS is at most 26.5723 within this regressed subset, and maximum absolute error is at most 80. The largest RMS increase is a one-frame, two-sample transition tail, from 8.5147 to 20. A separate complete-tail comparison also matters: hybrid page5 at target 192,001 worsens from RMS 32.8818 to 38.0026 across the remaining 95,656 frames, with peak error increasing from 172 to 278. It is the only RMS regression among the 45 selected full-tail reference comparisons. A better opening window therefore does not guarantee a better whole tail.

For the original page5 SILK outlier at target 144,037, the adapter's actual reset moves from raw frame 139,200 to 110,400. History before the audible target increases from 5,149 frames to 33,949 frames, approximately 107.27 to 707.27 ms. Window RMS drops from 18,289.15 to 706.84, and full-tail RMS drops from 6,420.45 to 225.75. The candidate decodes 36 packets during the seek instead of six. Its start is different from the packet-rounded 640 ms sweep's raw frame 113,280, explaining the different measured output.

Fresh native timing measures the cost of the same two policies. Both executables use the same Rust benchmark source and release build configuration. The host is an Intel Xeon E5-2696 v4 at 2.20 GHz with 22 cores and 44 logical processors, Windows x86-64 MSVC, rustc 1.100.0 (`0ef1bc386059596dada8fb65b50425aab2ea637a`) and LLVM 23.1.5. The private Cargo workspace uses its default release profile and the repository's static CRT target flag; it is not described as the earlier Vorbis benchmark's custom build configuration.

There are 45 cases: three selected fresh-seek targets in each of 15 fixtures. Three rounds alternate baseline, candidate, candidate, baseline. Every process performs three warmups and 20 measured samples for each of its three targets. This gives 180 processes, 1,620 warmups, and 10,800 measured samples. The two same-policy processes supply 40 samples per target in each round; the final value is the median of three round medians. Paired-round deltas and ratios are also retained separately from differences between the final policy medians.

The controller pins itself to affinity mask `0x10`, checks that every child inherits it, and restores the original mask. No other controlled codec run or build overlaps the timing interval. File and host caches are warm, and unrelated operating-system activity is not controlled. Caller PCM capacity is allocated before timing. The measured seek-plus-first-read total sums the separately measured calls and includes their internal allocation, file access, reset, discard decoding, and observer store. It excludes process startup, the separately measured open call, caller-buffer allocation, checksums, validation, and output writes. First-packet dimensions, cursor, observed reset point, and PCM fingerprints are checked against the correctness run.

| Timing observation | Measured result |
|---|---:|
| Median paired added seek-plus-first-read time across 45 cases | +1.1673 ms |
| Maximum paired added time | +6.2426 ms |
| Largest candidate median seek-plus-first-read time | 7.96145 ms |
| SILK page1/page5 additions | +0.579 to +0.662 ms |
| CELT page1/page5 additions, including variable duration | +1.167 to +1.491 ms |
| Hybrid page1/page5 additions | +1.808 to +2.046 ms |
| Transition page1/page5 additions | +0.980 to +1.934 ms |

The largest penalty is variable-duration CELT page50 at target 192,001: 1.71885 ms becomes 7.96145 ms. The candidate selects raw frame 53,160 instead of 165,000, increasing history from 27,121 to 138,961 frames and inferred seek decoding from 27 to 127 packets. Both policies' window and complete selected reference tail are already exact in this case. Page granularity can therefore add much more work than the nominal preroll change suggests. Fourteen other page50 cases keep identical reset positions; their mixed paired changes range from -0.05835 to +0.04145 ms and are treated as timing variability around comparable work.

The final experiment extends packet and mode coverage with four upstream conformance sequences. The local old and revised vector sets contain 24 `.bit` files, verified as 12 identical input pairs using SHA-256 and the published SHA-1 values. The [RFC 8251 vector update](https://www.rfc-editor.org/rfc/rfc8251.html#section-11) changes reference decoded output while retaining the compressed inputs. This run uses fresh pinned libopus as the numerical reference, rather than the published `.dec` files. [RFC 6716 Appendix A.4](https://www.rfc-editor.org/rfc/rfc6716.html#appendix-A.4) explicitly describes the vectors as decoder exercises with lower output quality than normal Opus use; they are not representative speech or music recordings.

| Sequence | Additional coverage |
|---|---|
| 04 | Wideband SILK, mono/stereo changes, 10/20/40/60 ms packet durations |
| 12 | Narrowband/mediumband/wideband SILK and superwideband hybrid transitions |
| 10 | Fullband CELT/hybrid transitions, 64 encoded channel changes, bundled packets up to 100 ms |
| 11 | CELT bundling from 20 to 120 ms |

The four original packet sequences are repackaged without payload changes into page1/page5/page50 layouts, bounded by the Ogg lacing limit. Output is fixed at stereo 48 kHz, with zero preskip and gain and a 31-frame EOS trim. Independent reassembly verifies packet bytes, CRCs, and page clocks. Four fresh targets per layout give 48 target pairs and 96 native windows across both policies. This is four unique input sequences in 12 container layouts, not 96 independent recordings.

All 24 native full decodes match the pinned reference, and all 96 windows match fresh C decodes with the same observed history. Against uninterrupted decoding, the 640 ms candidate improves 31 of 48 pairs, worsens none, and leaves 17 unchanged. Exact windows rise from 16 to 41, leaving seven candidate windows nonexact. Maximum window RMS falls from 46.3579 to 5.25694; these maxima occur in different cases. The former worst case becomes exact, while the candidate's worst case improves from 6.40372 to 5.25694. There are 74 unique reset histories/reference packet spans. These are additional successful numerical and path checks; no timing or perceptual evaluation is inferred from this run.

The pinned C library is libopus 1.6.1, with DLL SHA-256 `79f1a43639755e898268776150a7d4689e3f190ad18e11427d0ffed60cec3d98`. The private candidate correctness executable is `52f23389b8d24b17d28a4b7d2563a88c11fa3932ff23be02cc9bc62e3e459684`. The recorded adapter, native codec, helper, and relevant upstream source files are hashed before and after the relevant runs. The later production-source edits only add documentation; the JSON retains the historical source identities of the measured builds separately from those comment edits.

One preparation failure is retained: the first private preparer reconstructed LF bytes where the retained Windows observer used CRLF, so its strict `Cargo.toml` equality check rejected the reconstruction before writing generated files. Correcting only the preparer's newline reproduction allowed the exact reconstruction checks to pass. Both candidate and baseline benchmark release builds then completed with no warnings. The failed-attempt log, successful preparation, build logs, and every study command remain recorded; the preparer's original pre-correction bytes were not separately preserved. The Python wrapper's cargo-test counters are zero for these standalone experiments; their actual gates are the numerical checks reported above.

Private reproduction sources and evidence are under `target/audio-decoder-ab/opus-convergence-20261201`; they are embedded or identified in the tracked JSON. The retained previous fixture set is under `target/audio-decoder-ab/opus-preroll-20261201`, and the pinned external library/vectors are under `target/opus-lab`. Reproduction requires those identified inputs and binaries, or rebuilding them from the recorded sources and toolchain. Raw PCM and executables remain private, identified by hashes rather than embedded in the repository report. Existing result directories are intentionally not overwritten.

The principal execution commands, run from `C:\GitHub\deadsync`, are:

```powershell
python target/audio-decoder-ab/opus-convergence-20261201/sweep.py --output target/audio-decoder-ab/opus-convergence-20261201/reference-001
python target/audio-decoder-ab/opus-convergence-20261201/mechanism_probe.py --output target/audio-decoder-ab/opus-convergence-20261201/mechanism-001
python target/audio-decoder-ab/opus-convergence-20261201/candidate-640/run.py --output target/audio-decoder-ab/opus-convergence-20261201/candidate-640/correctness-001
python target/audio-decoder-ab/opus-convergence-20261201/candidate-640/timing.py --output target/audio-decoder-ab/opus-convergence-20261201/candidate-640/timing-001
python target/audio-decoder-ab/opus-convergence-20261201/vectors_probe.py --output target/audio-decoder-ab/opus-convergence-20261201/vectors-001
```

The tracked bundle can be checked without rebuilding, decoding, or access to the private inputs. This validates its embedded records and hashes; packaging separately verifies the local retained-output hashes before writing the bundle:

```powershell
python target/audio-decoder-ab/opus-convergence-20261201/package.py --check
```

Packaging and a separate internal bundle check both passed. The JSON as generated with LF line endings is 18,845,292 bytes and contains 202 distinct embedded payloads and 3,188 file identities. Its SHA-256 is `ba0450def013bdc7c00bf006a16c51f5c18c5321e5bdfcbcd5205676caaf5bb5`. Git may convert its outer line ending on checkout; the internal check is unaffected. The checker reconstructs embedded original bytes, validates their hashes and links, verifies experiment gates and sidecars, and recomputes the paired timing aggregation. The original decoded PCM is identified by its verified hashes and is not embedded.

The 640 ms candidate is a useful measured mitigation, but it is not promoted to the default in this pass. Its strongest quality evidence comes from five synthetic streams and four conformance sequences. There is no representative speech/music listening evaluation, no established acceptable error threshold, and no guarantee of exact convergence. The remaining SILK error, 27 numerical regressions, complete-tail regression, and page-cost outlier are all preserved rather than hidden in an average.

Changing the default also needs a coherent forward-seek policy and sustained page-path tests. The isolated candidate retains a 120 ms linear-seek threshold, so a forward move between 120 and 640 ms can reset and decode more history than simply continuing the existing state. The existing tracked Opus seek fixture lasts about 520 ms. With a 640 ms near-start rule, every valid target that reaches reset selection would restart from the beginning; some short forward moves could still take the linear path. Its valid targets would therefore lose later-page reset coverage. Those issues are documented here, not implemented or counted as fixes.

For exact random-access PCM, the demonstrated mechanism is preserving complete decoder history, either by decoding from the beginning or by restoring a valid state associated with the correct packet and timeline. A production checkpoint design would need ownership, state completeness, invalidation, and memory-cost analysis; the C state-copy probe does not supply that implementation. The current evidence supports investigating that option and representative-media quality before changing the general seek policy.

This pass adds no new normal-suite test counts to the previous report. The broad 378-test run, Vorbis corpus checks, and physical-device observations belong to earlier commits. Fresh validation here consists of the history sweep, four state cases, actual-candidate correctness, paired native timing, conformance comparisons, evidence integrity review, and checks of the documentation-only source diff. The broader remaining work also includes the documented Vorbis/FFmpeg performance gaps and acoustic/loopback latency, long-term drift, exclusive mode, and wider endpoint/driver validation described in the [WASAPI report](2026-12-01-wasapi-device-clock.md).
