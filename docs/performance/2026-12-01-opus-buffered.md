# Opus buffered forward seeks and public-media validation — 2026-12-01

This pass preserves live Opus decoder history when a forward target can be
reached using PCM and complete packets already buffered. It fixes a regression
case in which a seek discarded useful SILK history and changed the first sample
after the target. It also avoids repeated decoding and file positioning on those
eligible seeks. The production cold-seek preroll remains 80 ms and the existing
short-forward threshold remains 120 ms.

The focused generated-SILK benchmark measured 11.92–49.25% less seek-plus-first-
packet time in its five eligible cases. Three fallback controls were slower by
0.02010–0.07065 ms in this run; their causes are not isolated. On six public Opus
files from four curated collections, the guard avoided 22 resets, reduced
inferred seek packet decodes by 4.12%, and introduced no measured PCM regression.
The three improved real-media windows corrected only 38 S16 samples by one unit
each. These are numerical and work measurements, not audibility findings.

The machine-readable evidence is
[2026-12-01-opus-buffered-results.json](2026-12-01-opus-buffered-results.json).
The earlier finite-preroll investigation remains in
[2026-12-01-opus-history.md](2026-12-01-opus-history.md).

## Implementation and scope

The change is in
[`opus.rs`](../../crates/deadlib-audio-decode/src/opus.rs) and
[`opus/ogg.rs`](../../crates/deadlib-audio-decode/src/opus/ogg.rs).
Before a longer forward seek performs a page search or decoder reset, the reader
calculates a conservative audible-frame budget:

```text
pending PCM frames
+ max(0, complete queued packet frames + unread complete page packet frames
         - outstanding pre-skip)
```

Pending PCM has already had pre-skip removed. Encoded packets have not necessarily
had it removed, especially after a rewind. The guard counts packets queued by a
previous cold seek as well as packets remaining on the verified current page.
The packet reader's completion counter prevents counting queued packets twice.

The current-page calculation requires the selected serial, a non-EOS page and
no leading continuation. It excludes incomplete trailing packets, rejects
invalid TOC durations, and uses checked addition. EOS packet durations cannot
establish an audible budget because final granules can trim multiple packets.
Continued pages are excluded because capture can discard an unavailable leading
fragment without a packet callback. Unknown budgets use the existing seek path.
The helper reads buffered metadata without advancing capture or reading the
file. It adds no allocation, decoder snapshot, unsafe code, dependency or CPU
requirement. Eligible requests use the existing linear seek/partial-packet loop.

This preserves the reader's current decoding trajectory. If an earlier cold
seek already discarded history, retaining that state does not reconstruct the
uninterrupted state. The engine's playback worker opens a new reader for a new
`PlayMusic` request, so the change does not retain decoder history across separate
playback commands. Fresh cuts inside the initially buffered page can benefit.

[RFC 7845 section 4.6](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.6)
recommends at least 3,840 frames of preroll and beginning-of-stream decoding when
the target's preroll reaches the beginning. That recommendation does not provide
the byte-for-byte uninterrupted-PCM guarantee tested in the earlier report.

## Regression and package validation

The new fixture, `tests/fixtures/silk-history.opus`, is a 13,068-byte generated
mono signal, with no third-party recording. Its 300 packets contain 960 frames
each; pre-skip is 312 and final trim is 31, yielding 287,657 audible frames.
Its encoder settings, integer source formula and hashes are documented in the
[fixture README](../../crates/deadlib-audio-decode/tests/fixtures/README.md).
Ordinary tests require no encoder or external corpus.

Before changing production code, the new live-history test failed on commit
`a390eb3c23844240e66f43b014b1a532f8919c99`: after reading to frame 110,088, seeking
to 129,325 produced a different sample immediately at the target. The retained
baseline log reports `first different sample=Some(0)` and the expected test exit
101. With the guard, the entire remaining native PCM suffix matches uninterrupted
decoding. The test also covers partially consumed pending PCM and the exact
buffered-page endpoint at frame 143,688.

Four added tests cover:

- Live SILK history, including partial PCM and the exact buffered endpoint.
- Packets queued by a prior cold seek, compared with continuation of that same
  cold seek rather than with an assumed uninterrupted history.
- Outstanding pre-skip after rewind, including 312 and 6,000 frames.
- A corrupt next page: seeking within or exactly to the buffered endpoint
  succeeds, the subsequent read reports the CRC error, and seeking one frame
  beyond the endpoint reports the error.

The rewind test labels Tags/audio co-location as the existing permissive,
nonconforming input path. RFC 7845 sections 3 and 4 require the comment header to
finish its page and the final header page to have granule zero. This test does
not establish new acceptance rules for ordinary conforming streams.

All 21 Opus seek tests passed. The fresh four-package command passed **276 tests,
zero failed**, with **12 existing ignored** and no compiler warnings:

```powershell
cargo test -p deadlib-audio -p deadlib-audio-decode -p deadlib-audio-decode-ogg -p deadlib-audio-decode-opus
```

The separate release correctness gate exercised 14 scenarios, including short,
backward, cross-page, final-trim, EOF and maximal-u64 targets. Both full decodes
matched pinned C libopus. All 66 request checks across the two builds matched C
given the observed reset history; these include setup requests and empty
controls, so they are not 66 independent media cases. The observed candidate
avoided resets in all intended buffered cases and did reset at the one-frame-
beyond control. Four distinct C histories were required.

## Public-media corpus and method

The original compressed files were acquired from
[Jean-Marc Valin's Opus 1.3 demonstration](https://jmvalin.ca/opus/opus-1.3/) and
[Monty's Opus 1.1 demonstration](https://people.xiph.org/~xiphmont/demo/opus/demo3.shtml),
using the exact URLs retained in `sources.json`. Rates below are source labels,
not measured average container bitrates.

| Existing file | Duration at 48 kHz | Observed packet modes |
| --- | ---: | --- |
| Speech, 12 kb/s | 25.023583 s | 1,252 SILK |
| Speech, 24 kb/s | 25.023583 s | 1,252 hybrid |
| Speech, 32 kb/s | 25.023583 s | 1,252 hybrid |
| Mixed speech/music, 45 kb/s | 134.272813 s | 3,337 CELT + 3,377 hybrid |
| Harpsichord, 64 kb/s | 25.000188 s | 1,251 CELT |
| Hurricane, 64 kb/s | 25.000000 s | 1,251 CELT |

These are six encoding variants from four curated source collections. The three
speech encodes are one recording, and the mixed demonstration may overlap other
material. No statistical representativeness is asserted. The mixed source page
describes alternation roughly every fifteen seconds; that is not its total
duration. Its observed Tags vendor is `libopus 1.1-beta`, retained separately from
the webpage's encoder description.

All six files passed independent CRC, lacing, continuation, sequence, header,
Tags, packet-clock and EOS-trim inspection. They have version-one mapping-zero
stereo headers, zero gain, zero granule origin, pre-skip 312 and an input-rate
header of 48,000. The C API independently confirmed parsed packet durations and
channel counts. Original pages were retained; no re-encoding was performed.
Four original WAVs were also acquired and inspected, but serve only as
provenance in this pass. Paper Lights returned HTTP 403; its zero-byte failed
acquisition is retained and excluded, with no retry or replacement.

Each Opus file received 24 request sets: nineteen fresh start/fraction/page/mode/
EOF targets, followed by a five-request state sequence with two advances greater
than 120 ms inside a non-EOS page, a page-crossing advance, and backward reuse.
All three arms received the same requests. There were 144 request sets and 432
native windows; 132 sets were nonempty and twelve were EOF/past-EOF controls.

One uninterrupted C decode per file supplies the full reference. A private
observer records the actual raw packet position after a native reset. Requests
without a reset inherit the preceding decoder history. Every native seek window
is checked against C starting from that same history, separately from comparison
with uninterrupted decoding. The observer changes no packet data or seeking
decision.

Native seek windows contain up to **8,192 frames**. The longer descriptive
continuations contain up to **122,880 frames (2.56 seconds)** from the target and
are decoded by C from the observed history. Required preceding history is decoded
before that horizon. These longer results are not native full-tail measurements.
The study reused 66 distinct C histories across all three arms, decoding 22,566
reference packets. RMS, maximum error, successive bands, per-channel correlation,
DC, energy and rail counts are retained without a numerical acceptance tolerance.

## Real-media results

All **18 full native decodes** matched C exactly. All **432 matching-history
checks** passed, with matching dimensions and cursor records. Final input hash
validation completed successfully.

The table below compares native seek output with uninterrupted C decoding. Each
file contributes 22 nonempty requests. Exactness against the same reset history,
which passed everywhere, is a different check.
The exact-window columns exclude the twelve empty controls; packet-work totals
include all 144 request sets, including those EOF/past-EOF controls.

| File | Exact windows: 80 ms | Buffered guard | 640 ms experiment | Seek packets: 80 / guard / 640 |
| --- | ---: | ---: | ---: | ---: |
| Speech 12 | 14 | 14 | 16 | 940 / 901 / 1,290 |
| Speech 24 | 18 | 18 | 21 | 940 / 901 / 1,290 |
| Speech 32 | 14 | 14 | 16 | 940 / 901 / 1,290 |
| Mixed | 19 | 20 | 22 | 944 / 907 / 1,144 |
| Harpsichord | 17 | 18 | 22 | 932 / 893 / 1,282 |
| Hurricane | 16 | 17 | 22 | 932 / 893 / 1,282 |
| **Total** | **98 / 132** | **101 / 132** | **119 / 132** | **5,628 / 5,396 / 7,578** |

Against the 80 ms arm, the guard improved three nonempty windows, worsened none,
and left 129 unchanged. The other 141 native windows, including twelve empty
controls, are byte-identical. All three improvements occur on the first buffered
advance and make that window exact:

| File | Samples corrected out of 16,384 | Largest sample correction | RMS error before → after |
| --- | ---: | ---: | ---: |
| Mixed | 1 | 1 S16 unit | 0.0078125 → 0 |
| Harpsichord | 4 | 1 S16 unit | 0.015625 → 0 |
| Hurricane | 33 | 1 S16 unit | 0.0448794 → 0 |

The guard also introduced no RMS regression in the bounded C continuations.
Hurricane's longer C continuation corrects 39 samples; the additional six lie
beyond the native collection window. That is not evidence that native output
past frame 8,192 was measured by this harness.

There were 22 avoided resets: twelve buffered advances and ten early fresh seeks
inside the initially queued page. Inferred seek packet decodes fell by 232,
from 5,628 to 5,396 (**4.12%**). Request fresh-open work stayed at 120 packet
decodes and collection work at 1,062. These counts exclude the full-file passes
and unused initial harness opens and are not elapsed-time measurements.

General cold-seek differences remain. The guard's worst native window is still
Hurricane's page-crossing request at frame 630,409: RMS error 9.422373795 and
maximum absolute error 91 S16 units, identical to the existing policy. Checked
native windows and bounded C continuations had no rail samples. There is no
audibility conclusion or claim of universal exact seeking.

The 640 ms experiment improved 21 of 132 nonempty windows, worsened none here,
and raised exact windows to 119. Its worst native RMS was 5.949227727, but it
required 1,950 additional seek packet decodes (**34.65%**). No 640 ms latency
measurement was added in this pass. The earlier investigation records cases
that worsened with longer preroll and a substantial latency tradeoff; this small
curated corpus does not overturn those results. The production threshold remains
80 ms, with the bounded history-preservation change applied independently.

## Focused elapsed-time comparison

Timing used fresh baseline and candidate builds from the same source snapshots,
with no reset observer or packet counter in either timing adapter. Both used the
same release configuration and Windows host, with process/child affinity `0x10`.
Three ABBA rounds provided twelve processes, 1,920 measured samples and 288
warmups: twenty measurements and three warmups per case per process. Every
returned first-packet checksum and cursor matched the preceding C/native correctness
gate. The parent affinity was restored.

Open, setup, seek and first read were timed separately with `std::time::Instant`.
The table reports seek plus first read, excluding open and setup. Setup can read
115 packets or perform a prior seek. Caller-buffer allocation, checksums,
validation, process startup and output writing are outside the measured calls;
internal adapter allocation, decoding and file access remain inside them.
The fixture is the generated six-second SILK signal, not the public-media corpus.

Each displayed time is the median of three per-round arm medians; each round
combines forty measured samples per case and arm. Percentages use the ratio of
those displayed medians. Paired-round ratios and all raw samples are also retained.

| Scenario | Committed baseline | Buffered guard | Change |
| --- | ---: | ---: | ---: |
| Fresh cut within first buffered page | 0.68170 ms | 0.60045 ms | −11.92% |
| Forward from continuous live history | 0.88340 ms | 0.48285 ms | −45.34% |
| Forward with partial pending PCM | 0.88495 ms | 0.44910 ms | −49.25% |
| Exact buffered-page endpoint | 1.22020 ms | 0.82380 ms | −32.49% |
| Forward through cold-seek queued packets | 0.85870 ms | 0.69615 ms | −18.93% |
| One frame beyond buffered page | 1.20975 ms | 1.22985 ms | +1.66% |
| Backward control | 1.85590 ms | 1.91575 ms | +3.22% |
| EOF control | 2.21035 ms | 2.28100 ms | +3.20% |

All five eligible cases improved in all three rounds. The one-frame-beyond
control had mixed paired deltas (+20.10, −1.80 and +19.05 microseconds). Backward
and EOF controls were slower in every round. Their final arm-median increases
were 59.85 and 70.65 microseconds. The backward request does not enter the new
forward-budget calculation; this experiment does not isolate the cause of the
control costs. They are retained as measured tradeoffs, not dismissed as noise.
The measurements describe warm host/file caches with uncontrolled unrelated OS
activity. They establish neither an end-to-end playback latency nor a bound.

## Provenance and reproduction

The committed baseline is `a390eb3c23844240e66f43b014b1a532f8919c99`.
Preparation captured the working candidate and required the only normalized
production source changes to be `src/opus.rs` and `src/opus/ogg.rs`. It pinned
17 adapter files per copy and 308 shared native source/configuration files.
Observed correctness and plain timing copies were built separately and serially.

The real-media 80/640 arms use retained historical observed executables. All
sixteen historical80 Rust adapter files were compared with the fresh committed
baseline after only line-ending normalization: the differences are exactly eight
added documentation/comment lines in two files. This establishes functional
source equivalence, not binary identity. Historical executable timings are not
used in the table above. The evidence records the private observation injection,
the sole correctness-harness getter adaptation, compiler, commands, lock and
source/binary hashes.

The pinned floating-point C reference is libopus 1.6.1, DLL SHA-256
`79f1a43639755e898268776150a7d4689e3f190ad18e11427d0ffed60cec3d98`.
The freshly built candidate correctness executable is
`41bfb513ca3cfb9ec3ecfb3ac14e34b87e106ed50972947c2337b81a7ab9287a`;
its uninstrumented timing executable is
`9d195bf587db0d65b889f414b01debfea320d1d488458c6b23a70f47771b73a0`.

Root executed all acquisition, builds, codecs, tests and timings serially where
they could contend. Independent workers reviewed source, test coverage,
reference/cursor arithmetic, final results and timing aggregation. The evidence
bundle preserves exact UTF-8 helpers and canonical reports, reconstructible
duplicate JSON sidecars, raw TSV/log text and file identities. Acquired media,
raw packet/PCM files and executables remain private and are represented by hashes.

Commands below ran from `C:\GitHub\deadsync`. Outputs are exclusive; populated
output directories and previous failures/results must be retained.

```powershell
python target/audio-decoder-ab/opus-buffered-20261201/prepare.py --output target/audio-decoder-ab/opus-buffered-20261201/prepared-001
python target/audio-decoder-ab/opus-buffered-20261201/build.py --prepared target/audio-decoder-ab/opus-buffered-20261201/prepared-001
python target/audio-decoder-ab/opus-buffered-20261201/run.py --prepared target/audio-decoder-ab/opus-buffered-20261201/prepared-001 --phase correctness --output target/audio-decoder-ab/opus-buffered-20261201/correctness-001
python target/audio-decoder-ab/opus-media-20261201/study.py --guard-prepared target/audio-decoder-ab/opus-buffered-20261201/prepared-001 --output target/audio-decoder-ab/opus-media-20261201/study-001
python target/audio-decoder-ab/opus-buffered-20261201/run.py --prepared target/audio-decoder-ab/opus-buffered-20261201/prepared-001 --phase timing --correctness target/audio-decoder-ab/opus-buffered-20261201/correctness-001/results.json --output target/audio-decoder-ab/opus-buffered-20261201/timing-001
python target/audio-decoder-ab/opus-buffered-20261201/analyze.py
python target/audio-decoder-ab/opus-buffered-20261201/package.py --write
python target/audio-decoder-ab/opus-buffered-20261201/package.py --check
```

These commands record this run's layout. `analyze.py` reads `timing-001` and
`study-001` and exclusively creates `analysis-001.json`. `package.py` also selects
the recorded `001` inputs and a fixed tracked destination. A reproduction must
use an isolated checkout with the recorded layout and required pinned inputs,
or versioned copies of these post-processing helpers with paths and destination
adjusted. Changing only a study's `--output` argument does not retarget those
helpers.

The current source-snapshot preparer requires the baseline commit at HEAD. After
this patch is committed, reproduction should use an isolated checkout of that
baseline with the retained production diff applied. Bundle `--check` validates
embedded evidence internally without requiring private media or binaries.

This pass does not close general Opus cold-seek history differences, the
remaining Vorbis/FFmpeg performance gaps, or physical output-device clock and
long-run drift validation. It provides a tested, bounded forward-seek improvement
and retains the measured costs and limits alongside the result.
