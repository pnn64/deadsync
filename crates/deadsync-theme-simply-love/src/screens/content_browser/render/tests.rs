use super::*;

/// A three-key cabinet's footer names its own buttons in every zone, in
/// words en.ini has; every other cabinet's is as it was.
#[test]
fn a_three_key_cabinet_gets_its_own_footer() {
    let mut state = crate::screens::content_browser::state::init();
    state.only_dedicated_menu_buttons = true;
    state.three_key_navigation = true;
    for zone in [
        Zone::Tabs,
        Zone::List,
        Zone::Featured,
        Zone::Years,
        Zone::DoublesPick,
        Zone::DoublesRows,
        Zone::Installed,
        Zone::Detail,
        Zone::Rip,
    ] {
        state.zone = zone;
        let footer = footer_hint(&state);
        assert!(!footer.contains("ContentBrowser."), "{zone:?}: {footer}");
        assert!(footer.contains("LEFT+RIGHT"), "{zone:?}: {footer}");
        assert!(
            !footer.contains("UP/DOWN") && !footer.contains("BACK "),
            "{zone:?}: {footer}"
        );
    }
    state.zone = Zone::Tabs;
    assert!(footer_hint(&state).ends_with("LEFT+RIGHT exit"));
    for key in [
        "ChooseGoBackThreeKeyHint",
        "DeletePackThreeKeyHint",
        "ChooseDoneThreeKeyHint",
        "KeepNameThreeKeyHint",
        "MessageMENURIGHTMore",
    ] {
        let text = crate::i18n::tr("ContentBrowser", key);
        assert!(!text.starts_with("ContentBrowser."), "{key} is in en.ini");
    }

    state.three_key_navigation = false;
    assert!(footer_hint(&state).ends_with("BACK exit"));
}

#[test]
fn commify_groups_from_the_right() {
    assert_eq!(commify(0), "0");
    assert_eq!(commify(999), "999");
    assert_eq!(commify(1000), "1,000");
    assert_eq!(commify(9639), "9,639");
    assert_eq!(commify(1_234_567), "1,234,567");
}

/// The original's `FormatBytes`: two decimals at GB, one at MB.
#[test]
fn sizes_read_the_way_the_original_prints_them() {
    assert_eq!(format_bytes(640 * 1024 * 1024), "640.0 MB");
    assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
    assert_eq!(format_bytes(419_304_234), "399.9 MB");
}

#[test]
fn dates_are_spelled_out_and_anything_else_is_left_alone() {
    assert_eq!(format_date("2026-03-14", false), "March 14, 2026");
    assert_eq!(format_date("2026-03-14", true), "Mar 14, 2026");
    assert_eq!(format_date("Mar. 14, 2026", false), "Mar. 14, 2026");
    assert_eq!(format_date("", false), "");
}

/// A booster kept this session is a pack folder on disk, but what the
/// player asked for was its songs: the way out counts it as them.
#[test]
fn a_kept_booster_is_counted_as_its_songs() {
    use deadsync_online::rip_packs::{KeepPhase, KeepState, RipPhase, RipSnapshot, SongState};
    let booster = "Content Booster Pack 3 - 2026-10-17";
    let mut state = super::super::state::init();
    let snapshot = std::sync::Arc::new(RipSnapshot {
        phase: RipPhase::Ready,
        set: 1,
        keep: Some(std::sync::Arc::new(KeepState {
            set: 1,
            folder: booster.to_owned(),
            phase: KeepPhase::Done,
            songs: std::sync::Arc::from(vec![SongState::Done; 12]),
            done_bytes: 12,
            total_bytes: 12,
            got: 12,
            failed: 0,
            group_dir: Some(std::path::PathBuf::from("Songs").join(booster)),
            message: None,
        })),
        revision: 1,
        ..RipSnapshot::default()
    });
    let authors = std::sync::Arc::clone(&state.rip.authors);
    rip::sync(&mut state.rip, snapshot, authors);

    state.installed_dirs = vec![std::path::PathBuf::from("Songs").join(booster)];
    assert_eq!(installed_counts(&state), (0, 12));
    let words = |state: &State| {
        let mut actors = Vec::new();
        push_reload_dialog(&mut actors, state, &ReloadPrompt::default(), 854.0, 480.0);
        actors
            .iter()
            .filter_map(|actor| match actor {
                Actor::Text { content, .. } => Some(content.as_str().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let only = words(&state);
    assert!(only.iter().any(|word| word == "NEW SONGS INSTALLED"));
    assert!(only.iter().any(|word| word == "12 songs added."));

    state
        .installed_dirs
        .push(std::path::PathBuf::from("Songs/Some Pack"));
    assert_eq!(installed_counts(&state), (1, 12));
    assert!(
        words(&state)
            .iter()
            .any(|word| word == "1 pack and 12 songs added.")
    );
    // a booster folder this session did not keep is just a pack
    state.installed_dirs = vec![std::path::PathBuf::from(
        "Songs/Content Booster Pack 1 - 2026-01-01",
    )];
    assert_eq!(installed_counts(&state), (1, 0));
}

#[test]
fn absent_catalogue_values_are_not_shown_verbatim() {
    assert!(!meaningful("None"));
    assert!(!meaningful("null"));
    assert!(!meaningful("n/a"));
    assert!(!meaningful("   "));
    assert!(meaningful("technical"));
}

/// The ramp has to climb through its buckets, or a harder chart can come
/// out a cooler colour than an easier one.
#[test]
fn the_difficulty_ramp_climbs_without_repeating() {
    let low = meter_color(1);
    let mid = meter_color(12);
    let high = meter_color(20);
    assert_ne!(low, mid);
    assert_ne!(mid, high);
    assert!(low[1] > high[1], "green at the bottom, red at the top");
}

/// The detail page's hint says what its keys do now: the song keys, the
/// button's, or -- with no song list -- the pack's download and a retry.
#[test]
fn the_detail_hint_follows_what_start_would_do() {
    use deadsync_online::pack_page::{PackPage, PageSnapshot, SongRow};
    let mut state = super::super::state::init();
    state.zone = Zone::Detail;
    state.page = std::sync::Arc::new(PageSnapshot {
        phase: PagePhase::Error,
        pack_id: 7,
        page: None,
        message: Some("timed out".to_owned()),
        revision: 1,
    });
    assert!(footer_hint(&state).starts_with("SELECT try again   START download"));

    state.page = std::sync::Arc::new(PageSnapshot {
        phase: PagePhase::Ready,
        pack_id: 7,
        page: Some(std::sync::Arc::new(PackPage {
            songs: vec![SongRow {
                title: "Song A".to_owned(),
                ..SongRow::default()
            }],
            ..PackPage::default()
        })),
        message: None,
        revision: 2,
    });
    assert!(footer_hint(&state).contains("START song options"));
    state.detail_on_button = true;
    assert!(footer_hint(&state).starts_with("START download this pack"));
}

/// Each step of the sync dialog says what it is about to do, or doing.
#[test]
fn the_sync_dialog_names_each_step() {
    let mut state = super::super::state::init();
    let mut dialog = SyncDialog {
        group: "Old Pack".to_owned(),
        songs: 20,
        declared: SyncPref::Itg,
        check: PackCheck::Usable,
        action: SyncAction::Shift,
        record: SyncPref::Itg,
        step: SyncStep::Choose,
    };
    let texts = |state: &State, dialog: &SyncDialog| {
        let mut actors = Vec::new();
        push_sync_dialog(&mut actors, state, dialog, 854.0, 480.0);
        actors
            .iter()
            .filter_map(|actor| match actor {
                Actor::Text { content, .. } => Some(content.as_str().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let choose = texts(&state, &dialog);
    assert!(choose.iter().any(|text| text == "SYNC THIS PACK"));
    assert!(choose.iter().any(|text| text == "MEASURE WITH NULL-OR-DIE"));
    assert!(choose.iter().any(|text| text == "SHIFT ITG TO NULL"));
    assert!(
        !choose
            .iter()
            .any(|text| text.starts_with("RECORD IN PACK.INI"))
    );
    state.pack_ini_offsets_on = true;
    assert!(
        texts(&state, &dialog)
            .iter()
            .any(|text| text.starts_with("RECORD IN PACK.INI"))
    );

    dialog.step = SyncStep::ConfirmShift;
    assert!(
        texts(&state, &dialog)
            .iter()
            .any(|text| text == "SHIFT ITG TO NULL?")
    );
    dialog.step = SyncStep::Working {
        frames: 0,
        sent: false,
    };
    assert!(
        texts(&state, &dialog)
            .iter()
            .any(|text| text == "SHIFTING ITG TO NULL")
    );

    // recorded NULL, the shift is the way back
    dialog.declared = SyncPref::Null;
    dialog.step = SyncStep::Choose;
    assert!(
        texts(&state, &dialog)
            .iter()
            .any(|text| text == "SHIFT NULL TO ITG")
    );

    // and a pack that cannot be changed says why
    dialog.check = PackCheck::Refused("'Old Pack' is in a read-only song folder".to_owned());
    assert!(
        texts(&state, &dialog)
            .iter()
            .any(|text| text.contains("cannot be changed here"))
    );
}
