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
- **Pick the song (PROVEN).** `ds shot $RUN selectmusic` (wheel shows pack `Verify` and `Goin' Under`, BPM 210, length 2:03), then `ds key $RUN enter=ScreenGameplay`. The first Enter on SelectMusic is dropped in practice (3 of 3 runs); `ds key` re-presses once after 5 s (`retry=1` in actions.log). ScreenPlayerOptions did not appear in this path. Behaviour with a bigger library is UNVERIFIED.
- **Gameplay (PROVEN).** `ds shot $RUN gameplay-before`, `ds key $RUN f8` (log `Autoplay enabled (F8). Scores for this stage will not be saved.`), `ds shot $RUN gameplay-autoplay`: first the black `EVENT` intro card with `AutoPlay` label, after ~15 s the playfield (`Goin' Under` bar, arrows, `FANTASTIC` judgments, `AutoPlay` label, score stays 0.00): take `ds shot $RUN gameplay-playing` then.
- **Evaluation check (screen PROVEN, window shot UNVERIFIED).** `ds wait-screen $RUN ScreenEvaluationStage 240` (about 2.5 min after Gameplay starts; reached in proof4 and hook2), then `ds shot $RUN evaluation` must show the results screen. The evaluation shot was refused in every proof run because another app covered the window by then; do it right after the wait and only count it if `ds shot` succeeded. `ds key $RUN esc` returns to ScreenSelectMusic (observed, occluded run).
- **Proof.** `actions.log` has the chain ScreenTitleMenu -> SelectProfile -> SelectColor -> SelectStyle -> SelectPlayMode -> ProfileLoad -> (SelectMusic) -> Gameplay -> EvaluationStage; `deadsync.log` has `Starting global fade out to screen:` per hop and `Autoplay enabled (F8)`; three window shots (title, gameplay with AutoPlay, evaluation).

## Gotchas

- Occlusion: if another app covers the window, transitions can stall and shots are stale (ds refuses them). A stall shows as `expect=FAIL` with after=before; check `deadsync.log` for `occluded=true`.
- Autoplay scores are NOT saved (game says so); do not assert a score/profile file.
- A first run uses a guest/default profile; ScreenSelectProfile still appears and Enter passes it.
- Long wait for the song to end; keep the explicit timeout, then `ds shot` the state and report.
- Each press is a separate socket command; sending Enter before the next screen appears is what `=Screen` expectations prevent.
