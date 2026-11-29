# Start a song

The core user journey: from the title menu pick GAMEPLAY, pass the profile, color, style and play-mode screens, choose the song in the music wheel, play it (autoplay so no stepping is needed) and land on the evaluation screen.

## Sub-features

- `flow-session` GAMEPLAY leads through SelectProfile -> SelectColor -> SelectStyle -> SelectPlayMode -> ProfileLoad -> SelectMusic.
- `select-song` the wheel shows pack `Verify` / song `Goin' Under`.
- `play-autoplay` F8 in Gameplay toggles autoplay and the song runs.
- `result` the song ends in ScreenEvaluationStage.

## How to get to it (user POV)

- Title menu -> GAMEPLAY -> Start.
- (Other entries, not covered here: course mode via SelectCourse, practice.)

## Driving it with ds

Preconditions: fresh `ds launch` at ScreenTitleMenu with GAMEPLAY highlighted; window not covered by another app (see SKILL.md occlusion note) when taking shots.

- **Flow (PROVEN via socket, 2026-11-29).** `ds key $RUN enter=ScreenSelectProfile enter=ScreenSelectColor enter=ScreenSelectStyle enter=ScreenSelectPlayMode enter=ScreenProfileLoad`, then `ds wait-screen $RUN ScreenSelectMusic 20` (ProfileLoad advances by itself). `actions.log` shows each before/after pair with `expect=OK`.
- **Pick the song (PROVEN).** `ds shot --settle $RUN selectmusic` (wheel shows pack `Verify` and `Goin' Under`, BPM 210, length 2:03; the wheel animates, so settle), then `ds key $RUN enter=ScreenGameplay`. The first Enter on SelectMusic is sometimes dropped (intermittent: dropped in 3 runs, worked first time in cold1); `ds key` re-presses once after 5 s and logs `retry=1`. ScreenPlayerOptions did not appear in this path. Behaviour with a bigger library is UNVERIFIED.
- **Gameplay (PROVEN).** `ds wait-log $RUN 'Starting music with'` (gameplay entry; there is no "fade out to screen: Gameplay" line), `ds key $RUN f8`, `ds wait-log $RUN 'Autoplay enabled'`, then `ds wait-log $RUN 'TIMING HIT: grade=' 40` (first judged note, ~10 s in) and `ds shot $RUN gameplay-playing`: playfield with `Goin' Under` bar, arrows, `FANTASTIC`, `AutoPlay` label, score 0.00. Before that the screen shows a black `EVENT` intro card.
- **Evaluation (PROVEN).** `ds wait-screen $RUN ScreenEvaluationStage 240` (~2.5 min after gameplay starts), then `ds shot --settle $RUN evaluation`. The screen name flips while a dim FAILED card is still fading in, which is why `--settle` is needed; the settled image (proof5) shows the large FAILED overlay over the results, plus grade F, "DISQUALIFIED FROM RANKING", 0.00, judgment histogram. Expected autoplay result: grade F, "DISQUALIFIED FROM RANKING", score 0.00 (autoplay scores are not saved); that is not a failure. `ds key $RUN esc` returns to ScreenSelectMusic (observed).
- **Proof.** `actions.log` chain TitleMenu -> SelectProfile -> SelectColor -> SelectStyle -> SelectPlayMode -> ProfileLoad -> (SelectMusic) -> Gameplay -> EvaluationStage; `deadsync.log` has `Autoplay enabled (F8)` and fade-out lines for most hops (not Gameplay); window shots of SelectMusic, gameplay-playing and evaluation.

## Gotchas

- Occlusion: if another app covers the window, transitions can stall and shots are stale (ds refuses them). A stall shows as `expect=FAIL` with after=before; check `deadsync.log` for `occluded=true`.
- Autoplay scores are NOT saved (game says so); do not assert a score/profile file.
- A first run uses a guest/default profile; ScreenSelectProfile still appears and Enter passes it.
- Long wait for the song to end; keep the explicit timeout, then `ds shot` the state and report.
- Each press is a separate socket command; sending Enter before the next screen appears is what `=Screen` expectations prevent.
- A covered window is never captured (ds refuses; it does not raise windows). Take shots while the window is uncovered.
