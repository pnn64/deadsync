# Simply Love layout tests and PNG exports

Run the commands from the repository root. The reference test runner registers
`export_screenshot` in a separate Cargo workspace and enables `reference-tests`
for the theme. Pass `--features offline-screenshot` to enable offline Vulkan captures.

The default dev profile keeps the theme debuggable and optimizes PNG encoding.
For an optimized build without link-time optimization, add
`--profile local --config profile.local.lto=false` before `--example`. This applies
only to that command. Use `--release` for a full release build.

## Export gameplay and menu screenshots

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- all
```

Replace `all` with `menus` or `gameplay` to export just one gallery. Pass exporter
options after `--`. The exporter produces images for manual inspection. It does
not compare them against reference images.

The exporter uses a hidden window and requires a desktop session and a
Vulkan-capable GPU. A synthetic chart and sample statistics let you run it
without a song pack or audio device. Your saved player settings stay untouched.

The exporter queues captures and prefers RGBA surfaces to avoid swapping color
channels during readback. Default game builds keep their usual surface preference.

Gameplay exports cover every resolution preset for P1, P2, versus, and doubles.
P1 and P2 also get centered-playfield variants. The viewer has separate Single,
Versus, P1, and P2 filters, plus Center 1P, HMR, Leaderboard, and resolution
filters. Filter preferences persist across refreshes. To limit the export to
two presets, run the following command.

```powershell
python tools/reference-tests/run.py run -p deadsync-theme-simply-love --features offline-screenshot --example export_screenshot -- gameplay --preset 720p --preset ultrawide
```

`--preset` may be repeated. If no preset is specified, all built-in presets are
used. Available presets: `vga`, `svga`, `xga`, `5-4`, `square`, `16-10`,
`720p`, `ultrawide`, `uwqhd`, and `portrait-9-16`. The viewer
includes a link for each expected image, so missing PNGs appear as broken images.

### Output

Open either gallery in a browser after the export finishes.

- `target\reference-tests\workspace\target\menu-exports\index.html`
- `target\reference-tests\workspace\target\gameplay-exports\index.html`

The gameplay gallery groups images by resolution and layout.

```text
gameplay-exports\
  index.html
  1280x720-16x9\
    p1\gameplay.png
    p1-centered\gameplay.png
    p2\gameplay.png
    p2-centered\gameplay.png
    versus\gameplay.png
    double\gameplay.png
```

Rerunning overwrites matching PNGs and regenerates the gallery for that run.
It preserves unrelated files and older exports.

### Enabled HUD

The preview enables all step-statistics widgets, including the density graph,
peak NPS, banners, song information, duration, step counts, and judgment counts.
It also enables FA+/EX presentation, timing/error displays, live timing stats,
life percentage, scorebox, cues, countdowns, run timer, and a subtractive mini
indicator. Sample judgment, combo, life, offset, and heart-rate data are supplied.
The preview also creates a synthetic pack banner and registers it in an isolated
song catalog, so the Pack Info image is included above the pack title.

Normal gameplay visibility rules still apply. The holds, mines and rolls (HMR)
and leaderboard images can be identical when a layout hides the scorebox,
including in versus mode.
The menu gallery marks Content Browser captures as disabled outside 16:9.

## Automated layout checks

The [step statistics test](../tests/step_stats_layout.rs) checks side-pane
anchors and notefield separation at 4:3 and 16:9, plus portrait visibility.

```powershell
cargo test -p deadsync-theme-simply-love --test step_stats_layout
```

Run the theme's default test suite with Cargo.

```powershell
cargo test -p deadsync-theme-simply-love
```

The [exporter](export_screenshot.rs) dispatches to the
[menu](menus/export_menus.rs) and [gameplay](gameplay/export_gameplay.rs)
exporters. Each generates its own [menu gallery](menus/export_menus_viewer.html)
or [gameplay gallery](gameplay/export_gameplay_viewer.html).
