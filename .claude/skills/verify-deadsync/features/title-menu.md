# Title menu

The first interactive screen. Shows the DeadSync logo, version line ("1 songs in 1 groups, 2 courses"), the rows GAMEPLAY, OPTIONS, FIND CONTENT, EXIT, plus "PRESS START" and EVENT MODE labels.

## Sub-features

- `menu-render` the menu appears with the fixture counts.
- `menu-nav` up/down moves the highlighted row.
- `menu-select` Start on a row navigates to its screen.
- `menu-back` Back returns to the Init (logo) screen.

## How to get to it (user POV)

- Start the game; it reaches the menu after the init screen.
- Back out from SelectColor/SelectStyle/Options with Esc.

## Driving it with ds

Preconditions: fresh `ds launch`, `ds doctor` OK.

- **Render.** `ds wait-screen $RUN ScreenTitleMenu`, `ds shot $RUN title`. PROVEN: window shows version line "DeadSync 0.6.177 / 1 songs in 1 groups, 2 courses", rows GAMEPLAY (highlighted, orange), OPTIONS, FIND CONTENT, EXIT, plus PRESS START and EVENT MODE.
- **Navigate (PROVEN).** `ds key $RUN down` moves GAMEPLAY -> OPTIONS (Enter then opens ScreenOptionsService); `up` returns. The screen name does not change, so prove it with the follow-up Enter or a `ds shot`.
- **Select.** GAMEPLAY + Enter: see start-song.md (PROVEN). OPTIONS: `ds key $RUN down enter=ScreenOptionsService` (see options.md).
- **Back.** Esc on the title menu itself should reach `ScreenInit` (code: menu.rs p1_back -> `Navigate(Screen::Init)`); UNVERIFIED. Esc from Options returns here (proven).

## Gotchas

- Enter on EXIT quits the game; `ds stop` afterwards is still safe.
