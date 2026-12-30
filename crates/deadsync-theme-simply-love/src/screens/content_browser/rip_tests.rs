use super::*;
use crate::screens::content_browser::state;
use deadsync_online::rip_packs::{CardBpm, RipAuthor};

fn song(index: usize, meter: u32) -> RipSong {
    RipSong {
        key: format!("{}:{}", 100 + index, 7000 + index),
        pack_id: 100 + index as u64,
        pack_name: format!("Pack {index}"),
        song_id: 7000 + index as u64,
        title: format!("Song {index}"),
        artist: "Artist".to_owned(),
        credit: if index == 0 {
            String::new()
        } else {
            "Zaia".to_owned()
        },
        meter,
        year: index.is_multiple_of(2).then_some(2021),
        bpm: match index {
            0 => CardBpm::default(),
            1 => CardBpm {
                text: "???".to_owned(),
                tempo: 0,
            },
            _ => CardBpm {
                text: "150-190".to_owned(),
                tempo: 175,
            },
        },
        art_url: Some(format!("https://example.test/{index}.png")),
        folder: format!("Song {index}"),
        bytes: 1024 * 1024,
    }
}

fn ready_snapshot(set: u64, meters: &[u32], revision: u64) -> Arc<RipSnapshot> {
    Arc::new(RipSnapshot {
        phase: RipPhase::Ready,
        set,
        songs: Arc::from(
            meters
                .iter()
                .enumerate()
                .map(|(index, meter)| song(index, *meter))
                .collect::<Vec<_>>(),
        ),
        short: meters.len() < BOOSTER_SONGS,
        message: None,
        keep: None,
        kept_count: Some(2),
        revision,
    })
}

fn on_rip_tab() -> State {
    let mut state = state::init();
    state.tab_index = state::TABS
        .iter()
        .position(|tab| *tab == state::Tab::Rip)
        .expect("the rip tab");
    state.zone = Zone::Rip;
    state
}

fn sync_with(state: &mut State, snapshot: Arc<RipSnapshot>) {
    let authors = Arc::clone(&state.rip.authors);
    sync(&mut state.rip, snapshot, authors);
}

fn tick(state: &mut State, seconds: f32) {
    state::update(state, seconds);
}

/// UP and DOWN walk the nine rows; DOWN off the last is invalid on a
/// press and silent held; UP off the first is the tab row.
#[test]
fn the_rows_are_walked_and_their_ends_are_solid() {
    let mut state = on_rip_tab();
    assert_eq!(press(&mut state, Key::Down, true), Heard::Change);
    assert_eq!(state.rip.row, 1);
    state.rip.row = Row::ALL.len() - 1;
    assert_eq!(press(&mut state, Key::Down, true), Heard::Invalid);
    assert_eq!(press(&mut state, Key::Down, false), Heard::Nothing);
    assert_eq!(state.rip.row, Row::ALL.len() - 1);

    state.rip.row = 0;
    // held against the top it stays, and still says so
    assert_eq!(press(&mut state, Key::Up, false), Heard::Change);
    assert_eq!(state.zone, Zone::Rip);
    assert_eq!(press(&mut state, Key::Up, true), Heard::Change);
    assert_eq!(state.zone, Zone::Tabs, "a press climbs to the tabs");

    state.zone = Zone::Rip;
    assert_eq!(press(&mut state, Key::Back, true), Heard::Change);
    assert_eq!(state.zone, Zone::Tabs);
}

/// The meter's ends hold each other in: FROM never passes TO, and both
/// stay inside 1..30, saying so with the change even at a limit.
#[test]
fn the_meter_ends_clamp_against_each_other() {
    let mut state = on_rip_tab();
    state.rip.row = 4; // EXPERT FROM
    state.rip.lo = 13;
    state.rip.hi = 14;
    assert_eq!(press(&mut state, Key::Right, true), Heard::Change);
    assert_eq!(press(&mut state, Key::Right, false), Heard::Change);
    assert_eq!(state.rip.lo, 14, "not past TO");
    state.rip.lo = 1;
    assert_eq!(press(&mut state, Key::Left, true), Heard::Change);
    assert_eq!(state.rip.lo, 1);

    state.rip.row = 5; // EXPERT TO
    state.rip.hi = 30;
    press(&mut state, Key::Right, true);
    assert_eq!(state.rip.hi, 30);
    state.rip.lo = 9;
    state.rip.hi = 9;
    press(&mut state, Key::Left, true);
    assert_eq!(state.rip.hi, 9, "not under FROM");

    // a row that cannot change says so once, and is silent held
    state.rip.row = 0;
    assert_eq!(press(&mut state, Key::Right, true), Heard::Invalid);
    assert_eq!(press(&mut state, Key::Right, false), Heard::Nothing);
    // a yes-or-no does not repeat
    state.rip.row = 6;
    assert_eq!(press(&mut state, Key::Right, true), Heard::Change);
    assert!(state.rip.full);
    assert_eq!(press(&mut state, Key::Right, false), Heard::Nothing);
    assert!(state.rip.full);
}

/// The picker ticks rows in, unticks them, clears them all, and opens on
/// the first one ticked; eras are shown in the list's order whatever the
/// order they were ticked.
#[test]
fn the_picker_ticks_and_clears() {
    let mut state = on_rip_tab();
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    assert_eq!(state.rip.picking, Some(Pick::Eras));
    assert_eq!(
        press(&mut state, Key::Up, true),
        Heard::Invalid,
        "at the top"
    );
    assert_eq!(press(&mut state, Key::Down, true), Heard::Change);
    assert_eq!(press(&mut state, Key::Down, true), Heard::Change);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Change);
    assert_eq!(press(&mut state, Key::Up, true), Heard::Change);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Change);
    assert_eq!(state.rip.eras, vec![Era::Vintage, Era::Mid], "as ticked");
    assert_eq!(row_value(&state.rip, Row::Era), "Mid-era, Vintage");
    assert_eq!(
        eras_in_order(&state.rip).collect::<Vec<_>>(),
        vec![Era::Mid, Era::Vintage]
    );
    assert_eq!(press(&mut state, Key::Start, true), Heard::Change);
    assert_eq!(state.rip.eras, vec![Era::Vintage], "unticked");

    assert_eq!(press(&mut state, Key::Back, true), Heard::Change);
    assert_eq!(state.rip.picking, None);
    // and opens again on the first ticked
    press(&mut state, Key::Start, true);
    assert_eq!(state.rip.pick_at, 2);
    assert_eq!(press(&mut state, Key::Select, true), Heard::Change);
    assert!(state.rip.eras.is_empty());
    assert_eq!(press(&mut state, Key::Select, true), Heard::Invalid);
}

/// The author picker pages a screenful at a time and keeps its window on
/// the cursor, with the popular count beside a name.
#[test]
fn the_author_picker_pages_and_follows_the_cursor() {
    let mut state = on_rip_tab();
    let authors = Arc::new(AuthorsSnapshot {
        phase: AuthorsPhase::Ready,
        authors: Arc::from(
            (0..30)
                .map(|index| RipAuthor {
                    name: format!("Charter {index}"),
                    popular: u32::from(index < 2),
                })
                .collect::<Vec<_>>(),
        ),
        revision: 1,
        message: None,
    });
    let snapshot = Arc::clone(&state.rip.snapshot);
    sync(&mut state.rip, snapshot, authors);
    assert_eq!(state.rip.author_rows[0].note.as_deref(), Some("1 popular"));
    assert!(state.rip.author_rows[2].note.is_none());

    state.rip.row = 1;
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    assert_eq!(state.rip.picking, Some(Pick::Authors));
    assert_eq!(press(&mut state, Key::Right, true), Heard::Change);
    assert_eq!(state.rip.pick_at, 12);
    assert_eq!(state.rip.pick_top, 1, "the window follows");
    press(&mut state, Key::Right, true);
    assert_eq!(state.rip.pick_at, 24);
    assert_eq!(press(&mut state, Key::Right, true), Heard::Change);
    assert_eq!(state.rip.pick_at, 29, "clamped to the last");
    assert_eq!(press(&mut state, Key::Right, true), Heard::Invalid);
    assert_eq!(press(&mut state, Key::Right, false), Heard::Nothing);
    assert_eq!(state.rip.pick_top, 18);
    press(&mut state, Key::Start, true);
    press(&mut state, Key::Back, true);
    assert_eq!(state.rip.chosen, vec!["Charter 29"]);
    assert_eq!(row_value(&state.rip, Row::Author), "Charter 29");
    assert_eq!(press(&mut state, Key::Select, true), Heard::Change);
    assert!(state.rip.chosen.is_empty());
}

/// The author row says how its list is doing, and START on a list that
/// failed asks for it again rather than opening nothing.
#[test]
fn the_author_row_says_how_the_list_is_doing() {
    let mut state = on_rip_tab();
    state.rip.row = 1;
    state.rip.authors = Arc::new(AuthorsSnapshot {
        phase: AuthorsPhase::Loading,
        ..AuthorsSnapshot::default()
    });
    assert_eq!(row_value(&state.rip, Row::Author), "loading the list...");
    assert_eq!(press(&mut state, Key::Start, true), Heard::Invalid);

    state.rip.authors = Arc::new(AuthorsSnapshot {
        phase: AuthorsPhase::Error,
        ..AuthorsSnapshot::default()
    });
    assert_eq!(
        row_value(&state.rip, Row::Author),
        "list unavailable  (START to retry)"
    );
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    assert_eq!(
        take_rip_requests(&mut state),
        vec![RipRequest::RetryAuthors]
    );
    assert_eq!(press(&mut state, Key::Select, true), Heard::Start);
    assert_eq!(
        take_rip_requests(&mut state),
        vec![RipRequest::RetryAuthors]
    );

    state.rip.authors = Arc::new(AuthorsSnapshot::default());
    assert_eq!(
        row_value(&state.rip, Row::Author),
        "Anyone  (START to choose)"
    );
    state.rip.chosen = vec!["A".into(), "B".into(), "C".into(), "D".into()];
    assert_eq!(row_value(&state.rip, Row::Author), "A, B  +2 more");
}

/// The prompts: typed names are trimmed, a cancel applies nothing, a
/// meter takes digits only, and an end typed past the other moves it.
#[test]
fn the_prompts_accept_and_cancel() {
    let mut state = on_rip_tab();
    state.rip.row = 2;
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    assert_eq!(
        state.rip.prompt.as_ref().map(|p| p.kind.question()),
        Some("Chart authors, separated by commas")
    );
    assert!(prompt_type(&mut state.rip, "  Zaia, dimo "));
    assert_eq!(press_prompt(&mut state.rip, Key::Start), Heard::Start);
    assert_eq!(state.rip.typed, "Zaia, dimo");
    assert!(!row_muted(&state.rip, Row::Typed));

    press(&mut state, Key::Start, true);
    assert_eq!(
        state.rip.prompt.as_ref().map(|p| p.text.as_str()),
        Some("Zaia, dimo")
    );
    prompt_type(&mut state.rip, "x");
    assert_eq!(press_prompt(&mut state.rip, Key::Back), Heard::Change);
    assert_eq!(state.rip.typed, "Zaia, dimo", "a cancel applies nothing");

    // 160 characters at most
    press(&mut state, Key::Start, true);
    prompt_type(&mut state.rip, &"n".repeat(400));
    assert_eq!(
        state.rip.prompt.as_ref().map(|p| p.text.chars().count()),
        Some(NAMES_MAX_CHARS)
    );
    cancel_prompt(&mut state.rip);

    state.rip.row = 4; // EXPERT FROM
    state.rip.hi = 14;
    press(&mut state, Key::Start, true);
    assert_eq!(
        state.rip.prompt.as_ref().map(|p| p.text.as_str()),
        Some("8")
    );
    assert!(prompt_backspace(&mut state.rip));
    assert!(!prompt_backspace(&mut state.rip));
    assert!(!prompt_type(&mut state.rip, "ab"), "digits only");
    prompt_type(&mut state.rip, "2");
    prompt_type(&mut state.rip, "345");
    assert_eq!(
        state.rip.prompt.as_ref().map(|p| p.text.as_str()),
        Some("23")
    );
    accept_prompt(&mut state.rip);
    assert_eq!((state.rip.lo, state.rip.hi), (23, 23), "TO moved to match");

    state.rip.row = 5; // EXPERT TO
    press(&mut state, Key::Start, true);
    state.rip.prompt.as_mut().expect("open").text = "99".to_owned();
    accept_prompt(&mut state.rip);
    assert_eq!(state.rip.hi, 30, "held to 30");
    press(&mut state, Key::Start, true);
    state.rip.prompt.as_mut().expect("open").text = "4".to_owned();
    accept_prompt(&mut state.rip);
    assert_eq!((state.rip.lo, state.rip.hi), (4, 4), "FROM moved to match");
    press(&mut state, Key::Start, true);
    state.rip.prompt.as_mut().expect("open").text = String::new();
    accept_prompt(&mut state.rip);
    assert_eq!(state.rip.hi, 4, "no number, no answer");
}

/// A rip sends the options in the list's order with names merged; the
/// pack's cards arrive, and for a second START is not a choice. A re-rip
/// leaves out the cards on the table; a keep asks to keep.
#[test]
fn the_guard_and_the_re_rip() {
    let mut state = on_rip_tab();
    state.rip.row = 7;
    state.rip.eras = vec![Era::Vintage, Era::Modern];
    state.rip.chosen = vec!["Zaia".into()];
    state.rip.typed = "zaia, dimo".into();
    state.rip.avoid = "Someone, someone".into();
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    let requests = take_rip_requests(&mut state);
    let [RipRequest::Rip { options, exclude }] = requests.as_slice() else {
        panic!("one rip, got {requests:?}");
    };
    assert!(exclude.is_empty(), "a first rip leaves nothing out");
    assert_eq!(options.eras, vec![Era::Modern, Era::Vintage]);
    assert_eq!(options.authors, vec!["Zaia", "dimo"]);
    assert_eq!(options.avoid, vec!["Someone"]);
    assert!(busy(&state.rip), "until the snapshot says so");
    assert_eq!(press(&mut state, Key::Start, true), Heard::Invalid);
    assert_eq!(
        state.rip.toast.as_ref().map(|t| t.text.as_str()),
        Some("a pack is still being ripped")
    );

    sync_with(&mut state, ready_snapshot(1, &[8, 9, 10], 2));
    assert_eq!(state.rip.stage, Stage::Choosing);
    assert_eq!(state.rip.choice, Choice::Keep);
    assert_eq!(
        press(&mut state, Key::Start, true),
        Heard::Nothing,
        "guarded"
    );
    assert!(take_rip_requests(&mut state).is_empty());
    tick(&mut state, 0.5);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Nothing);
    tick(&mut state, 0.6);

    assert_eq!(press(&mut state, Key::Right, true), Heard::Change);
    assert_eq!(state.rip.choice, Choice::ReRip);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    let requests = take_rip_requests(&mut state);
    let [RipRequest::Rip { exclude, .. }] = requests.as_slice() else {
        panic!("a re-rip, got {requests:?}");
    };
    assert_eq!(exclude, &vec!["100:7000", "101:7001", "102:7002"]);

    sync_with(&mut state, ready_snapshot(2, &[8], 3));
    assert_eq!(
        state.rip.choice,
        Choice::Keep,
        "a new pack offers KEEP first"
    );
    tick(&mut state, 1.1);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Start);
    assert_eq!(take_rip_requests(&mut state), vec![RipRequest::Keep]);
}

/// RESET puts every option back and throws the pack away -- but not while
/// a kept pack is still coming in.
#[test]
fn reset_is_refused_while_a_pack_fills() {
    let mut state = on_rip_tab();
    state.rip.row = 8;
    state.rip.typed = "x".into();
    state.rip.lo = 3;
    state.rip.full = true;
    state.rip.eras = vec![Era::Mid];

    let mut filling = (*ready_snapshot(1, &[8, 9], 2)).clone();
    filling.keep = Some(Arc::new(KeepState {
        set: 1,
        folder: "Content Booster Pack 3 - 2026-10-17".into(),
        phase: KeepPhase::Filling,
        songs: Arc::from(vec![SongState::Downloading, SongState::Waiting]),
        done_bytes: 0,
        total_bytes: 2 * 1024 * 1024,
        got: 0,
        failed: 0,
        group_dir: None,
        message: None,
    }));
    sync_with(&mut state, Arc::new(filling));
    assert_eq!(state.rip.stage, Stage::Filling);
    assert_eq!(press(&mut state, Key::Start, true), Heard::Invalid);
    assert_eq!(
        state.rip.toast.as_ref().map(|t| t.text.as_str()),
        Some("a pack is still downloading")
    );
    assert_eq!(state.rip.typed, "x", "nothing reset");
    assert!(take_rip_requests(&mut state).is_empty());

    sync_with(&mut state, ready_snapshot(1, &[8, 9], 3));
    assert_eq!(press(&mut state, Key::Start, true), Heard::Change);
    assert_eq!(take_rip_requests(&mut state), vec![RipRequest::Reset]);
    assert!(state.rip.typed.is_empty() && state.rip.eras.is_empty());
    assert_eq!((state.rip.lo, state.rip.hi, state.rip.full), (8, 14, false));
    assert_eq!(state.rip.row, 8, "the cursor stays");
}

/// The hardest card is gold while three or fewer share its meter; a
/// failed song still counts toward the top but is never gold itself.
#[test]
fn the_gold_card_rule() {
    let gold = gold_cards(&[8, 12, 10, 12], &[false; 4]);
    assert_eq!(&gold[..4], &[false, true, false, true]);
    assert!(!gold[4..].iter().any(|g| *g));

    let gold = gold_cards(&[12, 12, 12, 12, 9], &[false; 5]);
    assert!(
        !gold.iter().any(|g| *g),
        "four at the top is the pack's level"
    );

    let gold = gold_cards(&[14, 13, 13], &[true, false, false]);
    assert_eq!(
        &gold[..3],
        &[false, false, false],
        "the failed one held the top"
    );
    assert_eq!(gold_cards(&[], &[]), [false; BOOSTER_SONGS]);
}

/// The deal, as the original times it: card one from half a second,
/// fifteen from 1.48, each turning over 0.43 after its deal starts.
#[test]
fn the_deal_and_the_flip_follow_the_clock() {
    let before = card_motion(0, 0.49, 0.0);
    assert!(!before.shown);
    let start = card_motion(0, 0.5, 0.0);
    assert!(start.shown && !start.face_up);
    assert!(
        (start.x - lo::RIP_STAGE_X).abs() < 1e-3 && (start.y - lo::RIP_STAGE_Y).abs() < 1e-3,
        "out of the pack"
    );
    assert!((start.sx - 0.6).abs() < 1e-5 && (start.rot + 14.0).abs() < 1e-5);
    assert!(
        (card_motion(1, 0.57, 0.0).rot - 14.0).abs() < 1e-4,
        "even cards lean right"
    );

    let landed = card_motion(0, 0.9, 0.0);
    assert_eq!((landed.x, landed.y), lo::rip_card_xy(0));
    assert!((landed.sy - 1.0).abs() < 1e-6 && landed.rot.abs() < 1e-6);
    assert!(!card_motion(0, 1.08, 0.0).face_up);
    assert!(
        card_motion(0, 1.10, 0.0).face_up,
        "halfway through the turn"
    );
    let turned = card_motion(0, 1.25, 0.0);
    assert!((turned.sx - 1.0).abs() < 1e-5);

    let last = BOOSTER_SONGS - 1;
    assert!(!card_motion(last, 1.47, 0.0).shown);
    assert!(card_motion(last, 1.481, 0.0).shown);
    assert!(!card_motion(last, 2.06, 0.0).face_up);
    assert!(card_motion(last, 2.24, 0.0).face_up);

    // the overshoot
    assert!((ease_back(0.61) - 1.071).abs() < 0.01);
    assert!((ease(1.0) - 1.0).abs() < 1e-6);
    // and the bump when a song lands
    assert_eq!(bump(-0.1), 0.0);
    assert!((bump(0.15) - 0.07).abs() < 1e-6);
    assert_eq!(bump(0.3), 0.0);
}

/// The tear: the strip is gone by 0.45 s, the body by 0.75, and the flash
/// peaks at a tenth of a second.
#[test]
fn the_tear_follows_the_clock() {
    let start = torn_pack(0.0);
    assert!(start.shown && start.flash == 0.0 && start.strip_alpha == 1.0);
    assert!((torn_pack(0.1).flash - 0.7).abs() < 1e-5);
    assert_eq!(torn_pack(0.45).strip_alpha, 0.0);
    assert!((torn_pack(0.45).strip_rot + 28.0).abs() < 1e-5);
    assert_eq!(torn_pack(0.55).flash, 0.0);
    assert!(torn_pack(0.74).shown);
    assert!(!torn_pack(0.75).shown);

    let idle = idle_pack(0.0, false, 0.0);
    assert_eq!(idle.strip_y, -97.0);
    assert_eq!(idle.glow, 0.0);
    let searching = idle_pack(std::f64::consts::FRAC_PI_2 / 7.0, true, 20.0);
    assert!(
        (searching.glow - 0.8).abs() < 1e-4,
        "the halo while it looks"
    );
}

/// The pack opens once per rip and is heard tearing only if the stage
/// sees it within half a second; coming back to it is silent, and is
/// drawn where it should be.
#[test]
fn the_tear_is_heard_once_and_only_fresh() {
    let mut state = on_rip_tab();
    sync_with(&mut state, ready_snapshot(1, &[8, 9], 2));
    tick(&mut state, 0.1);
    let tear = AudioRequest::PlaySfx(crate::resources::CONTENT_BROWSER_TEAR_SFX);
    assert_eq!(state.pending_audio, vec![tear.clone()]);
    tick(&mut state, 0.1);
    assert_eq!(state.pending_audio.len(), 1, "once");

    // a second rip lands while another tab is open
    state.pending_audio.clear();
    state.tab_index = 1;
    sync_with(&mut state, ready_snapshot(2, &[8], 3));
    tick(&mut state, 0.6);
    state.tab_index = state::TABS
        .iter()
        .position(|t| *t == state::Tab::Rip)
        .unwrap();
    tick(&mut state, 0.016);
    assert!(state.pending_audio.is_empty(), "seen too late to be heard");
    assert!(opened_elapsed(&state.rip).is_some_and(|e| e > 0.5));

    // leaving and coming back finds the deal finished
    state::on_enter(&mut state);
    assert!(opened_elapsed(&state.rip).is_some_and(|e| e > 3.0));
    assert!(!guarded(&state.rip));
}

/// A kept song landing lights its card with a bump, and a finished
/// booster is counted by its songs on the way out.
#[test]
fn landings_are_timed_and_boosters_remembered() {
    let mut state = on_rip_tab();
    sync_with(&mut state, ready_snapshot(1, &[8, 9], 2));
    tick(&mut state, 3.0);
    let keep = |states: Vec<SongState>, phase, got, revision| {
        let mut snapshot = (*ready_snapshot(1, &[8, 9], revision)).clone();
        snapshot.keep = Some(Arc::new(KeepState {
            set: 1,
            folder: "Content Booster Pack 3 - 2026-10-17".into(),
            phase,
            songs: Arc::from(states),
            done_bytes: 1024 * 1024,
            total_bytes: 2 * 1024 * 1024,
            got,
            failed: 0,
            group_dir: (phase == KeepPhase::Done)
                .then(|| std::path::PathBuf::from("Songs/Content Booster Pack 3 - 2026-10-17")),
            message: None,
        }));
        Arc::new(snapshot)
    };
    sync_with(
        &mut state,
        keep(
            vec![SongState::Done, SongState::Downloading],
            KeepPhase::Filling,
            1,
            3,
        ),
    );
    assert_eq!(state.rip.stage, Stage::Filling);
    assert_eq!(state.rip.landed[0], state.rip.now);
    assert!(state.rip.landed[1] < 0.0);
    assert_eq!(button_label(&state.rip), "DOWNLOADING  1 / 2");
    assert_eq!(fill_fraction(&state.rip), Some(0.5));
    assert_eq!(heading(&state.rip), "CONTENT BOOSTER PACK 3 - 2026-10-17");
    assert_eq!(
        under_line(&state.rip).0,
        "1 of 2 songs in   -   1.0 MB of 2.0 MB"
    );
    assert!(keeping(&state.rip));

    sync_with(
        &mut state,
        keep(
            vec![SongState::Done, SongState::Done],
            KeepPhase::Done,
            2,
            4,
        ),
    );
    assert_eq!(state.rip.stage, Stage::Done);
    assert_eq!(
        kept_songs(
            &state.rip,
            std::ffi::OsStr::new("Content Booster Pack 3 - 2026-10-17")
        ),
        Some(2)
    );
    assert_eq!(
        under_line(&state.rip).0,
        "2 songs added, synced NULL   -   only 2 matched   -   reload songs when you leave to play them"
    );
    assert_eq!(button_label(&state.rip), "RIP A PACK");
}

/// The stage's words in every phase, verbatim from the original.
#[test]
fn the_stage_says_what_is_happening() {
    let mut state = on_rip_tab();
    assert_eq!(heading(&state.rip), "RIP A BOOSTER PACK");
    assert_eq!(under_line(&state.rip).0, IDLE_LINE);
    assert_eq!(
        info_text(&state.rip),
        "15 random songs, each from a different pack on stepmaniaonline.net, as a new pack in your library."
    );

    let searching = Arc::new(RipSnapshot {
        phase: RipPhase::Searching,
        set: 1,
        revision: 1,
        ..RipSnapshot::default()
    });
    sync_with(&mut state, searching);
    tick(&mut state, 3.4);
    assert_eq!(heading(&state.rip), "LOOKING FOR SONGS...");
    assert_eq!(button_label(&state.rip), "RIPPING...");
    assert_eq!(
        under_line(&state.rip).0,
        "Searching stepmaniaonline.net for songs that fit...   3s"
    );

    sync_with(&mut state, ready_snapshot(1, &[8; BOOSTER_SONGS], 2));
    assert_eq!(heading(&state.rip), "KEEP THIS PACK?");
    assert_eq!(
        under_line(&state.rip).0,
        "15 songs, 15.0 MB   -   KEEP downloads them, RE-RIP brings a new set"
    );
    assert!(info_text(&state.rip).ends_with("\nPacks ripped so far: 2"));

    let failed = Arc::new(RipSnapshot {
        phase: RipPhase::Failed,
        set: 2,
        message: Some("no songs fit those limits".into()),
        revision: 3,
        ..RipSnapshot::default()
    });
    sync_with(&mut state, failed);
    assert_eq!(heading(&state.rip), "NO PACK THIS TIME");
    assert_eq!(
        under_line(&state.rip),
        (Cow::Borrowed("no songs fit those limits"), true)
    );
    assert!(
        opened_elapsed(&state.rip).is_none(),
        "no cards on a failure"
    );
}

/// The pack's foot reads the live options.
#[test]
fn the_recipe_reads_the_options() {
    let mut rip = Rip::default();
    assert_eq!(recipe(&rip), "ANY ERA  -  EXPERT 8-14");
    rip.eras = vec![Era::Vintage, Era::Modern];
    rip.lo = 12;
    rip.hi = 12;
    rip.typed = "zaia".into();
    rip.full = true;
    assert_eq!(
        recipe(&rip),
        "MODERN + VINTAGE  -  EXPERT 12  -  ZAIA  -  FULL"
    );
    rip.eras = Era::ALL.to_vec();
    rip.chosen = vec!["Dimo".into()];
    assert_eq!(recipe(&rip), "ANY ERA  -  EXPERT 12  -  2 AUTHORS  -  FULL");
}

/// A card's words: the credit only when there is one, the year only when
/// the pack's dates are its own.
#[test]
fn a_cards_words_are_made_once_per_rip() {
    let mut state = on_rip_tab();
    sync_with(&mut state, ready_snapshot(1, &[8, 9], 2));
    assert_eq!(state.rip.cards.len(), 2);
    assert!(state.rip.cards[0].credit.is_none(), "no credit, no line");
    assert_eq!(state.rip.cards[1].credit.as_deref(), Some("by Zaia"));
    assert_eq!(state.rip.cards[0].year.as_deref(), Some("2021"));
    assert!(state.rip.cards[1].year.is_none());
    let bpm = |card: &CardText| {
        card.bpm
            .as_ref()
            .map(|(text, pace)| (text.to_string(), *pace))
    };
    assert_eq!(bpm(&state.rip.cards[0]), None, "no tempo, no BPM");
    assert_eq!(
        bpm(&state.rip.cards[1]),
        Some(("??? BPM".to_owned(), Pace::Unknown))
    );
    assert_eq!(
        bpm(&card_texts(&[song(2, 10)])[0]),
        Some(("150-190 BPM".to_owned(), Pace::Medium)),
        "a range, coloured by the tempo it plays at"
    );
    let before = Arc::as_ptr(&state.rip.cards[1].title);
    sync_with(&mut state, ready_snapshot(1, &[8, 9], 2));
    assert_eq!(
        Arc::as_ptr(&state.rip.cards[1].title),
        before,
        "same revision, same words"
    );

    let mut out = Vec::new();
    wanted_art(&state.rip, &mut out);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].0, song_art_key("https://example.test/0.png"));
}

/// Two lines at most; past that whole words go and "..." ends it.
#[test]
fn titles_fit_two_lines() {
    // ten units a character, wrapping at 204: twenty characters a line
    let measure = |text: &str| text.chars().count() as f32 * 10.0;
    assert_eq!(fit_title(&measure, "Short"), ("Short".to_owned(), 1));
    assert_eq!(
        fit_title(&measure, "A title that wraps once"),
        ("A title that wraps\nonce".to_owned(), 2)
    );
    let (cut, lines) = fit_title(
        &measure,
        "Words words words words words words words words words",
    );
    assert_eq!(lines, 2);
    assert!(cut.ends_with("..."), "{cut}");
    assert_eq!(cut, "Words words words\nwords words words...");
}

/// Held directions repeat on the rows the original repeats, with their
/// sound, and stop with the key.
#[test]
fn held_keys_repeat() {
    let mut state = on_rip_tab();
    state.rip.row = 4;
    state.rip.lo = 3;
    hold(&mut state, Key::Right);
    tick(&mut state, 0.3);
    assert_eq!(state.rip.lo, 3, "not yet");
    tick(&mut state, 0.13);
    assert_eq!(state.rip.lo, 4);
    assert_eq!(state.pending_audio, vec![AudioRequest::PlaySfx(SFX_CHANGE)]);
    tick(&mut state, 0.13);
    assert_eq!(state.rip.lo, 5);
    release(&mut state, Key::Right);
    tick(&mut state, 1.0);
    assert_eq!(state.rip.lo, 5, "let go");

    // not while a prompt is up, and not off the tab
    hold(&mut state, Key::Right);
    state.zone = Zone::Tabs;
    tick(&mut state, 1.0);
    assert_eq!(state.rip.lo, 5);
}

/// The toast holds two seconds and fades over four tenths.
#[test]
fn the_toast_holds_then_fades() {
    assert_eq!(toast_alpha(0.0), Some(1.0));
    assert_eq!(toast_alpha(1.99), Some(1.0));
    assert!((toast_alpha(2.2).unwrap() - 0.5).abs() < 1e-4);
    assert_eq!(toast_alpha(2.4), None);
    let mut state = on_rip_tab();
    rip_refused(&mut state, "this pack was already kept".into());
    tick(&mut state, 2.5);
    assert!(state.rip.toast.is_none());
}

/// The tear's sound is a file the theme ships and prepares.
#[test]
fn the_tear_sound_is_shipped_and_prepared() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        root.join(crate::resources::CONTENT_BROWSER_TEAR_SFX)
            .is_file()
    );
    assert!(crate::resources::SFX_PATHS.contains(&crate::resources::CONTENT_BROWSER_TEAR_SFX));
}
