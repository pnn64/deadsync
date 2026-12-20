# Simply Love layout tests and PNG exports

These commands target `deadsync-theme-simply-love`, not the main DeadSync binary
or the shell crate. Cargo still builds the theme's dependencies (including the
renderer). Run commands from the repository root.
These commands use the dev profile; only PNG encoder dependencies are optimized
there, so GUI code stays debuggable without a full release/LTO build. Add
`--release` when maximum export speed matters more than rebuild time.

For quick iteration, temporarily set `lto = false` in `[profile.local]` in
`Cargo.toml`, then pass `--profile local` to these commands. This release-based
profile builds without LTO. Restore the original LTO setting when finished.

## Export gameplay and menu screenshots

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- all
```

The exporter generates PNGs of the actual Simply Love gameplay/menu presentation,
using an isolated synthetic chart and sample gameplay statistics. It does not
read or modify your saved player settings. No song pack or audio device is
required. A desktop session and a Vulkan-capable GPU are required; the renderer
uses a hidden window.

The exporter is tuned for performance, running multiple captures in a queue,
and preferring RGBA swapchain to reduce colorspace overheads.

By default, every resolution preset is exported for P1, P2, versus, and doubles.

P1 and P2 also get centered-playfield variants. The viewer has separate Single,
Versus, P1, and P2 filters, plus Center 1P, HMR, Leaderboard, and resolution
filters. Filter preferences persist across refreshes. Select presets to export

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- gameplay --preset 720p --preset ultrawide
```

`--preset` may be repeated. If no preset is specified, all built-in presets are
used. Available presets: `vga`, `svga`, `xga`, `5-4`, `square`, `16-10`,
`720p`, `ultrawide`, `uwqhd`, and `portrait-9-16`. The viewer
includes every expected image link; a missing PNG appears as a broken image.

### Output

The destination is `<workspace-root>\target\gameplay-exports`. With the
`tools/reference-tests/run.py` commands shown here, the generated workspace
root is `target\reference-tests\workspace`, so exports go to
`target\reference-tests\workspace\target\gameplay-exports`. If you run Cargo
directly from the repository root, exports go to
`target\gameplay-exports`:

```text
target\gameplay-exports\
  index.html
  1280x720-16x9\
    p1\gameplay.png
    p1-centered\gameplay.png
    p2\gameplay.png
    p2-centered\gameplay.png
    versus\gameplay.png
    double\gameplay.png
```

Open `index.html` for a gallery, or inspect individual PNGs at full resolution.
Rerunning overwrites matching PNGs and regenerates the gallery for that run;
unrelated or older exports are not deleted.

### Enabled HUD

The preview enables all step-statistics widgets, including the density graph,
peak NPS, banners, song information, duration, step counts, and judgment counts.
It also enables FA+/EX presentation, timing/error displays, live timing stats,
life percentage, scorebox, cues, countdowns, run timer, and a subtractive mini
indicator. Sample judgment, combo, life, offset, and heart-rate data are supplied.
The preview also creates a synthetic pack banner and registers it in an isolated
song catalog, so the Pack Info image is included above the pack title.

Normal gameplay visibility rules still apply. For example, step statistics are
not forced onto unsupported aspect ratios, and widgets requiring external score
or hardware data do not acquire that data. Mutually exclusive display modes are
represented by one selection, not superimposed. This is a layout inspection
tool, not a pixel-golden assertion suite or a replay of a real score.

## Export-only snapshot tests

The offline Vulkan exporter is an opt-in Cargo example, gated by the
`offline-screenshot` feature. Ordinary builds and `cargo test --all-targets`
without that feature skip it. The feature makes the exporter available to
explicit test/export commands; it does not change the normal screenshot path.

The snapshot command only exports PNG files and the gallery for manual visual
inspection. It does not compare actual images against expected images, golden
files, or left/right values:

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- gameplay
```

This runs the example through Cargo, including graphics initialization.
It fails only if exporting fails (for example, invalid arguments, unavailable
graphics, or a file-write error). Pass exporter options after `--`:

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- gameplay --preset 720p
```

## Separate automated layout checks

These are ordinary assertion-based tests, separate from the export-only
snapshots:

Run the focused step-statistics layout tests:

```powershell
cargo test -p deadsync-theme-simply-love --test step_stats_layout
```

The layout tests cover side-pane anchors and notefield separation at 4:3 and
16:9, plus portrait aspect gating. For all theme tests:

```powershell
cargo test -p deadsync-theme-simply-love
```

Exporter source: [export_gameplay.rs](../examples/gameplay/export_gameplay.rs).
Gallery viewer: [export_gameplay_viewer.rs](../examples/gameplay/export_gameplay_viewer.rs), using
[export_gameplay_viewer.html](../examples/gameplay/export_gameplay_viewer.html).
Layout tests: [step_stats_layout.rs](step_stats_layout.rs).
