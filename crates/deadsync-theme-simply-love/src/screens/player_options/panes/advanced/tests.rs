use super::bitmask_custom::*;
use super::super::*;
use crate::screens::player_options::row::{
    BitMapping, BitmaskInit, BitmaskWriteback, CursorInit, Row, RowBehavior, RowId,
    init_bitmask_row_from_binding,
};
use crate::screens::player_options::state::{FaPlusMask, PlayerOptionMasks};
use crate::i18n::{LookupKey, lookup_key};
use deadsync_profile::PlayerOptionsData;

fn ensure_i18n() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        crate::i18n::init_for_tests();
    });
}

fn make_bitmask_row(id: RowId, name: LookupKey, choices: &[&str]) -> Row {
    // Placeholder Generic binding — these tests call
    // `init_bitmask_row_from_binding` with a *different* (production)
    // binding, so the row's own behavior is never exercised.
    let stub = BitmaskBinding::Generic {
        init: BitmaskInit {
            from_profile: |_| 0,
            get_active: |_| 0,
            set_active: |_, _| {},
            cursor: CursorInit::FirstActiveBit,
        },
        writeback: BitmaskWriteback {
            project: |_, _, _| {},
            bit_mapping: BitMapping::Sequential { width: 0 },
            sync_visibility: false,
        },
    };
    Row {
        id,
        behavior: RowBehavior::Bitmask(stub),
        name,
        choices: choices
            .iter()
            .map(|choice| TextContent::inline_str(choice).expect("test choice must fit inline"))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
        selected_choice_index: [0, 0],
        help: Box::new([]),
        choice_difficulty_indices: None,
        mirror_across_players: false,
        choice_widths: Box::new([]),
        choice_offsets: Box::new([]),
        choice_height: 0.0,
    }
}

/// HIDE binding's data-driven init must reproduce the bits and cursor
/// that the legacy `apply_profile_defaults` path produces for the same
/// profile.
/// `FA_PLUS_OPTIONS` binding's data-driven init must populate the bits
/// AND pin the cursor to 0 even when a non-first bit is the only one
/// set (Pattern E: cursor=Fixed(0)).
#[test]
fn fa_plus_binding_init_pins_cursor_to_zero() {
    ensure_i18n();
    let mut profile = PlayerOptionsData::default();
    profile.show_fa_plus_window = false;
    profile.show_ex_score = true;

    let mut row = make_bitmask_row(
        RowId::FAPlusOptions,
        lookup_key("PlayerOptions", "FAPlusOptions"),
        &["Window", "EX", "HardEX", "Pane"],
    );
    let mut masks = PlayerOptionMasks::default();
    let applied =
        init_bitmask_row_from_binding(&mut row, &FA_PLUS_OPTIONS, &profile, &mut masks, 0);
    assert!(applied, "FA_PLUS_OPTIONS binding has init contract");
    assert_eq!(
        masks.fa_plus,
        FaPlusMask::EX_SCORE,
        "data-driven FA+ bits match profile",
    );
    assert_eq!(
        row.selected_choice_index[0], 0,
        "Fixed(0) cursor pins to 0 even though EX_SCORE is the only active bit",
    );
}

#[test]
fn fa_plus_window_binding_reads_shifted_child_bits() {
    ensure_i18n();
    let mut profile = PlayerOptionsData::default();
    profile.split_15_10ms = true;

    let mut row = make_bitmask_row(
        RowId::FAPlusWindowOptions,
        lookup_key("PlayerOptions", "FAPlusWindowOptions"),
        &["Blue10", "Split"],
    );
    let mut masks = PlayerOptionMasks::default();
    let applied = init_bitmask_row_from_binding(
        &mut row,
        &FA_PLUS_WINDOW_OPTIONS,
        &profile,
        &mut masks,
        0,
    );
    assert!(applied, "FA_PLUS_WINDOW_OPTIONS binding has init contract");
    assert_eq!(
        masks.fa_plus,
        FaPlusMask::SPLIT_15_10MS,
        "child row init preserves the shared FA+ mask bits",
    );
    assert_eq!(
        row.selected_choice_index[0], 1,
        "child row cursor reads shifted bits so Split lands on choice index 1",
    );
}

/// Order assertion: Scroll choice index N maps to `ScrollMask` bit (1 << N)
/// maps to `ScrollOption` variant N. The SCROLL binding's `from_profile`
/// closure relies on this 1:1 ordering; if any of the three orderings
/// drifts, this test must fail before reaching production.
#[test]
fn scroll_choice_order_matches_scroll_option_bits() {
    use deadsync_profile::ScrollOption;
    let cases = [
        (0u8, ScrollOption::Reverse),
        (1, ScrollOption::Split),
        (2, ScrollOption::Alternate),
        (3, ScrollOption::Cross),
        (4, ScrollOption::Centered),
    ];
    for (idx, opt) in cases {
        let mut profile = PlayerOptionsData::default();
        profile.scroll_option = opt;
        let mut row = make_bitmask_row(
            RowId::Scroll,
            lookup_key("PlayerOptions", "Scroll"),
            &["Reverse", "Split", "Alternate", "Cross", "Centered"],
        );
        let mut masks = PlayerOptionMasks::default();
        let applied = init_bitmask_row_from_binding(&mut row, &SCROLL, &profile, &mut masks, 0);
        assert!(applied, "SCROLL binding has init contract");
        assert_eq!(
            masks.scroll.bits(),
            1u8 << idx,
            "ScrollOption variant at choice index {idx} must set bit (1 << {idx})",
        );
        assert_eq!(
            row.selected_choice_index[0], idx as usize,
            "FirstActiveBit cursor lands on choice index {idx}",
        );
    }
}
