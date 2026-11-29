# Options

The service/options menu (`ScreenOptionsService`) reached from the title menu OPTIONS row: system, graphics, sound, input and other settings in nested pages.

## Sub-features

- `options-open` OPTIONS opens ScreenOptionsService showing the page title "OPTIONS".
- `options-nav` up/down moves between rows, enter opens a sub-page.
- `options-back` Esc returns (to the title menu from the top page).

## How to get to it (user POV)

- Title menu -> OPTIONS -> Start.

## Driving it with ds

Preconditions: fresh launch at ScreenTitleMenu.

- **Open (PROVEN).** `ds key $RUN down enter=ScreenOptionsService`; `ds shot $RUN options` shows OPTIONS with rows System Options (highlighted), Graphics / Display, Sound / Audio, Input, Lights, Machine, Gameplay, Tournament Mode, Select Music, Arcade Options, a description panel, and "Search (Ctrl+F)".
- **Navigate.** `ds key $RUN down down`, `ds shot $RUN options-moved`: highlight moves two rows. UNVERIFIED (not exercised).
- **Back (PROVEN).** `ds key $RUN esc=ScreenTitleMenu` returns to ScreenTitleMenu (not Init). The first Esc was dropped once; the re-press worked.

## Gotchas

- `down` from the title menu's GAMEPLAY lands on OPTIONS (proven by the Enter result).
- Do not change settings in a verification run unless the feature requires it; only the run dir's `deadsync.ini` is touched (portable mode).
- Rows open sub-pages with other names (e.g. mappings ScreenMapControllers, test input ScreenTestInput); UNVERIFIED.
