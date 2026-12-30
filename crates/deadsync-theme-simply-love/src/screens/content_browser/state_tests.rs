use super::*;
use deadsync_online::itgdb::{ItgdbPhase, normalize_name};
use deadsync_online::smo_details::DetailsPhase;
use deadsync_online::smo_search::SearchHit;
use deadsync_online::stepmaniaonline::CatalogPhase;

fn pack(id: u64, name: &str, kind: Option<&str>, substyle: Option<&str>) -> PackInfo {
    PackInfo::new(
        id,
        name.to_owned(),
        10,
        1024 * 1024,
        None,
        kind.map(str::to_owned),
        substyle.map(str::to_owned),
        None,
    )
}

fn catalog() -> Vec<PackInfo> {
    vec![
        pack(1, "Stamina One", Some("itg"), Some("stamina")),
        pack(2, "Tech One", Some("itg"), Some("technical")),
        pack(3, "Keys One", Some("keyboard"), Some("None")),
        pack(4, "Plain One", Some("None"), Some("None")),
        pack(5, "Pump Only", Some("None"), Some("None")),
    ]
}

fn details_with_doubles(
    entries: &[(u64, &str, &[&str])],
    doubles: &[u64],
) -> Arc<DetailsSnapshot> {
    let mut by_id = HashMap::new();
    let mut newest_first = Vec::new();
    for (id, date, types) in entries {
        by_id.insert(
            *id,
            PackDetails {
                banner_url: Some(format!("https://example.test/{id}.jpg")),
                date_added: Some((*date).to_owned()),
                chart_types: types.iter().map(|t| (*t).to_owned()).collect(),
            },
        );
        newest_first.push(*id);
    }
    Arc::new(DetailsSnapshot {
        phase: DetailsPhase::Ready,
        by_id: Arc::new(by_id),
        newest_first: Arc::from(newest_first),
        doubles: Arc::new(doubles.iter().copied().collect()),
        has_more: false,
        revision: 1,
        message: None,
    })
}

fn details(entries: &[(u64, &str, &[&str])]) -> Arc<DetailsSnapshot> {
    details_with_doubles(entries, &[])
}

fn itgdb(names: &[&str]) -> Arc<ItgdbSnapshot> {
    Arc::new(ItgdbSnapshot {
        phase: ItgdbPhase::Ready,
        dedicated: Arc::new(names.iter().map(|n| normalize_name(n)).collect()),
        revision: 1,
        message: None,
    })
}

fn ready(state: &mut State, details: Arc<DetailsSnapshot>, installed: Vec<&str>) {
    ready_with(
        state,
        details,
        Arc::new(ItgdbSnapshot::default()),
        installed,
    );
}

fn library(names: &[&str]) -> Vec<InstalledPack> {
    names
        .iter()
        .map(|name| InstalledPack {
            name: (*name).to_owned(),
            lower: name.to_lowercase(),
            songs: 10,
            sync: SyncPref::Default,
            banner: None,
        })
        .collect()
}

fn ready_with(
    state: &mut State,
    details: Arc<DetailsSnapshot>,
    itgdb: Arc<ItgdbSnapshot>,
    installed: Vec<&str>,
) {
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    sync_stepmaniaonline(
        state,
        Services {
            catalog: Arc::new(snapshot),
            details,
            itgdb,
            ..Services::default()
        },
        Vec::new(),
        Some(library(installed.as_slice())),
    );
}

fn select_tab(state: &mut State, wanted: Tab) {
    state.tab_index = TABS.iter().position(|t| *t == wanted).expect("tab exists");
    rebuild_results(state, None);
}

fn names(state: &State) -> Vec<String> {
    state
        .results
        .iter()
        .map(|index| state.snapshot.catalog[*index].name.clone())
        .collect()
}

fn column_names(state: &State, column: usize) -> Vec<String> {
    doubles_column(state, column)
        .iter()
        .map(|index| state.snapshot.catalog[*index].name.clone())
        .collect()
}

/// A paged view is exactly the page the site handed over, in the order it
/// handed it over -- no local sort, and nothing from outside the page.
///
/// That is the whole saving: the catalogue is nine and a half thousand
/// packs, and a view built from it filtered and sorted all of them every
/// time any of the six services republished.
#[test]
fn a_paged_view_is_the_page_the_site_sent_in_its_order() {
    let mut state = init();
    ready(
        &mut state,
        details(&[(4, "2026-01-01", &["dance"]), (1, "2020-01-01", &["dance"])]),
        Vec::new(),
    );
    select_tab(&mut state, Tab::Pad);

    assert_eq!(
        names(&state),
        vec!["Plain One", "Stamina One"],
        "the page, in the site's order, and nothing else"
    );
}

fn ready_catalog(state: &mut State, catalog: Vec<PackInfo>, details: Arc<DetailsSnapshot>) {
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    sync_stepmaniaonline(
        state,
        Services {
            catalog: Arc::new(snapshot),
            details,
            ..Services::default()
        },
        Vec::new(),
        Some(Vec::new()),
    );
}

/// The tabs the CSV can answer whole are not paged: they are closed sets
/// of a few hundred packs, and paging them would hide rows the browser
/// already holds. They are newest pack first by id, as the original's are
/// -- known for every pack, where the details service's dates cover only
/// the newest couple of hundred and left everything else sorted by name.
#[test]
fn the_csv_views_are_newest_pack_first() {
    let mut state = init();
    ready_catalog(
        &mut state,
        vec![
            pack(10, "Alpha Keys", Some("keyboard"), Some("None")),
            pack(30, "Zeta Keys", Some("keyboard"), Some("None")),
            pack(20, "Mid Keys", Some("keyboard"), Some("technical")),
            pack(11, "Old Tech", Some("itg"), Some("technical")),
            pack(40, "New All Around", Some("itg"), Some("all around")),
            pack(25, "Some Stamina", Some("itg"), Some("stamina")),
            pack(5, "Ancient Stamina", Some("None"), Some("Stamina")),
        ],
        // A date that says the oldest keyboard pack is the newest. The
        // order does not follow it: it follows the id, which every pack
        // has, rather than a date only a few do.
        details(&[(10, "2026-06-01", &["dance"])]),
    );

    assert!(!Tab::Keyboard.is_paged(), "199 packs is not worth paging");
    select_tab(&mut state, Tab::Keyboard);
    assert_eq!(names(&state), vec!["Zeta Keys", "Mid Keys", "Alpha Keys"]);
    assert!(!state.can_load_more, "a whole set has no more to fetch");

    // technical and all-around together, and never a keyboard pack
    select_tab(&mut state, Tab::AllAround);
    assert_eq!(names(&state), vec!["New All Around", "Old Tech"]);

    select_tab(&mut state, Tab::Stamina);
    assert_eq!(names(&state), vec!["Some Stamina", "Ancient Stamina"]);

    // and none of them waits for the details service to put it in order
    select_tab(&mut state, Tab::Keyboard);
    assert!(!awaiting_order(&state));
}

/// A pack with no banner is not in the pad or year lists, as the original
/// has it. The site's "NO BANNER" stand-in counts as none.
#[test]
fn a_pack_with_no_banner_is_not_in_the_pad_list() {
    let mut state = init();
    let mut snap =
        (*details(&[(4, "2026-01-01", &["dance"]), (1, "2025-01-01", &["dance"])])).clone();
    let mut by_id = (*snap.by_id).clone();
    by_id.get_mut(&1).expect("pack 1").banner_url = None;
    snap.by_id = Arc::new(by_id);
    ready(&mut state, Arc::new(snap), Vec::new());
    select_tab(&mut state, Tab::Pad);
    assert_eq!(names(&state), vec!["Plain One"]);
}

/// The ITGmania rule: EVERY reported game type must be dance, and the
/// pack must not be a keyboard pack. A dance+pump pack is a multi-game
/// pack, and most of what it downloads is unplayable on a pad.
#[test]
fn the_pad_tab_requires_every_type_to_be_dance_and_excludes_keyboard() {
    let mut state = init();
    ready(
        &mut state,
        details(&[
            (5, "2026-01-01", &["pump"]),
            (4, "2025-01-01", &["dance"]),
            (2, "2024-01-01", &["dance", "pump"]),
            (3, "2023-01-01", &["dance"]),
        ]),
        Vec::new(),
    );
    select_tab(&mut state, Tab::Pad);

    let listed = names(&state);
    assert!(
        listed.contains(&"Plain One".to_owned()),
        "dance-only belongs"
    );
    assert!(
        !listed.contains(&"Stamina One".to_owned()),
        "a pack the page does not carry is not in the page"
    );
    assert!(
        !listed.contains(&"Pump Only".to_owned()),
        "pump is not a pad game"
    );
    assert!(
        !listed.contains(&"Tech One".to_owned()),
        "dance+pump is multi-game"
    );
    assert!(
        !listed.contains(&"Keys One".to_owned()),
        "a keyboard pack is excluded even with dance charts"
    );
}

/// Doubles is two lists side by side, not one list with a seam in it:
/// itgdb's curated category, and the packs the site merely says carry a
/// doubles chart. A pack in the first is never repeated in the second.
#[test]
fn doubles_splits_the_curated_list_from_the_candidates() {
    let mut state = init();
    ready_with(
        &mut state,
        details_with_doubles(
            &[
                (1, "2026-01-01", &["dance"]),
                (2, "2025-01-01", &["dance"]),
                (4, "2024-01-01", &["dance"]),
            ],
            // the site says all three carry a doubles chart
            &[1, 2, 4],
        ),
        // itgdb knows this one by a differently-punctuated name
        itgdb(&["plain  one!"]),
        Vec::new(),
    );

    assert_eq!(column_names(&state, 0), vec!["Plain One"]);
    // newest pack first, as every other list here
    assert_eq!(column_names(&state, 1), vec!["Tech One", "Stamina One"]);
    // and the single list is not what this view shows
    select_tab(&mut state, Tab::Doubles);
    assert!(state.results.is_empty());
}

/// Both doubles columns are main lists, so both hold only packs with a
/// banner. The candidates were described by the doubles pass and are
/// decided at once; a curated pack joins its column when a lookup
/// confirms it has art, and the column says it is filling in meanwhile.
#[test]
fn doubles_lists_hold_only_packs_with_banners() {
    let mut state = init();
    let mut snap = (*details_with_doubles(
        &[(1, "2026-01-01", &["dance"]), (2, "2025-01-01", &["dance"])],
        &[1, 2],
    ))
    .clone();
    let mut by_id = (*snap.by_id).clone();
    by_id.get_mut(&2).expect("pack 2").banner_url = None;
    snap.by_id = Arc::new(by_id);
    // itgdb curates a pack no details page described
    ready_with(&mut state, Arc::new(snap), itgdb(&["keys one"]), Vec::new());
    select_tab(&mut state, Tab::Doubles);

    assert_eq!(
        column_names(&state, 1),
        vec!["Stamina One"],
        "no banner, no row"
    );
    assert!(
        column_names(&state, 0).is_empty(),
        "not until its art is known"
    );
    assert_eq!(
        wanted_descriptions(&state)
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![3],
        "so it is looked up"
    );

    state.describe = Arc::new(DescribeSnapshot {
        pending: Arc::new(HashSet::from([3])),
        ..DescribeSnapshot::default()
    });
    rebuild_doubles(&mut state);
    assert!(state.doubles_left_waiting, "filling in, not empty");
    assert!(banner_expected(&state, 3), "and its row would spin");

    state.describe = Arc::new(DescribeSnapshot {
        by_id: Arc::new(HashMap::from([(
            3,
            PackDetails {
                banner_url: Some("https://example.test/3.jpg".to_owned()),
                ..PackDetails::default()
            },
        )])),
        ..DescribeSnapshot::default()
    });
    rebuild_doubles(&mut state);
    assert_eq!(column_names(&state, 0), vec!["Keys One"]);
    assert!(!state.doubles_left_waiting);
    assert!(
        wanted_descriptions(&state).is_empty(),
        "nothing left to ask"
    );
}

/// Stamina and all-around hold only packs with a banner, so they wait for
/// their whole set to be described. Keyboard keeps every pack -- most
/// keyboard packs have no banner -- and so does a set that could not be
/// described, rather than showing nothing.
#[test]
fn stamina_lists_only_packs_with_banners_once_its_set_is_described() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Stamina);
    assert!(awaiting_order(&state), "the set is not described yet");
    assert_eq!(wanted_view(&state), Some(View::Stamina));

    let described = |banner: Option<&str>| {
        Arc::new(DescribeSnapshot {
            view_rows: Arc::new(HashMap::from([(
                1,
                PackDetails {
                    banner_url: banner.map(str::to_owned),
                    ..PackDetails::default()
                },
            )])),
            stamina: ViewPhase::Ready,
            ..DescribeSnapshot::default()
        })
    };
    state.describe = described(None);
    select_tab(&mut state, Tab::Stamina);
    assert!(!awaiting_order(&state));
    assert!(state.results.is_empty(), "its only pack has no banner");

    state.describe = described(Some("https://example.test/1.jpg"));
    select_tab(&mut state, Tab::Stamina);
    assert_eq!(names(&state), vec!["Stamina One"]);

    state.describe = Arc::new(DescribeSnapshot {
        stamina: ViewPhase::Error,
        ..DescribeSnapshot::default()
    });
    select_tab(&mut state, Tab::Stamina);
    assert_eq!(names(&state), vec!["Stamina One"], "shown whole on failure");

    select_tab(&mut state, Tab::Keyboard);
    assert_eq!(names(&state), vec!["Keys One"], "keyboard needs no banner");
    assert_eq!(wanted_view(&state), None);
}

/// Search and keyboard rows no details page described are looked up while
/// on screen, and draw from the answer: art, date and types.
#[test]
fn rows_nothing_described_are_looked_up_and_drawn_from_the_answer() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Keyboard);
    let keys = state.snapshot.catalog[state.results[0]].clone();
    assert_eq!(
        wanted_descriptions(&state),
        vec![(keys.id, keys.name.as_str())],
        "the row on screen, once, though it is also the focused pack"
    );
    assert!(!banner_expected(&state, keys.id), "nothing coming yet");

    state.describe = Arc::new(DescribeSnapshot {
        by_id: Arc::new(HashMap::from([(
            keys.id,
            PackDetails {
                banner_url: Some("https://example.test/k.jpg".to_owned()),
                date_added: Some("2024-05-01".to_owned()),
                chart_types: vec!["kb7".to_owned()],
            },
        )])),
        ..DescribeSnapshot::default()
    });
    assert_eq!(
        banner_url_for(&state, keys.id),
        Some("https://example.test/k.jpg")
    );
    assert_eq!(
        details_for(&state, &keys).and_then(|d| d.date_added.as_deref()),
        Some("2024-05-01")
    );
    assert!(wanted_descriptions(&state).is_empty());

    // a lookup that found no row is an answer too, and is not asked again
    state.describe = Arc::new(DescribeSnapshot {
        missing: Arc::new(HashSet::from([keys.id])),
        ..DescribeSnapshot::default()
    });
    assert!(wanted_descriptions(&state).is_empty());
}

/// itgdb is optional: without it the right column still answers from SMO
/// alone, and the left one is simply empty.
#[test]
fn doubles_still_works_when_itgdb_is_unreachable() {
    let mut state = init();
    ready(
        &mut state,
        details_with_doubles(&[(1, "2026-01-01", &["dance"])], &[1]),
        Vec::new(),
    );
    assert!(column_names(&state, 0).is_empty());
    assert_eq!(column_names(&state, 1), vec!["Stamina One"]);
}

#[test]
fn substyle_tabs_select_on_the_csv_column() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());

    select_tab(&mut state, Tab::Stamina);
    assert_eq!(names(&state), vec!["Stamina One"]);
    select_tab(&mut state, Tab::AllAround);
    assert_eq!(names(&state), vec!["Tech One"], "technical is all-around");
}

#[test]
fn the_keyboard_tab_selects_on_pack_type() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Keyboard);
    assert_eq!(names(&state), vec!["Keys One"]);
}

/// The strip is a fixed run of years back to the floor plus one OLDER
/// bucket, exactly as the original -- not whichever years the catalogue
/// happened to mention, which changed shape as the walk went on.
#[test]
fn the_year_strip_is_fixed_and_ends_in_an_older_bucket() {
    let last = lo::year_slots() - 1;
    assert_eq!(year_at(0), Some(lo::current_year()));
    assert_eq!(year_at(1), Some(lo::current_year() - 1));
    assert_eq!(year_at(last), None, "the last slot is OLDER");
    assert_eq!(year_label(last), "OLDER");
    assert_eq!(year_at(last - 1), Some(lo::YEAR_FLOOR));
}

#[test]
fn a_year_slot_selects_that_years_packs_and_older_takes_the_rest() {
    let mut state = init();
    ready(
        &mut state,
        details(&[
            (1, "2026-05-04", &["dance"]),
            (2, "2020-02-02", &["dance"]),
            (4, "2014-02-02", &["dance"]),
        ]),
        Vec::new(),
    );

    select_tab(&mut state, Tab::Years);
    state.year_slot = 0;
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Stamina One"], "the current year");

    state.year_slot = (lo::current_year() - 2020) as usize;
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Tech One"]);

    state.year_slot = lo::year_slots() - 1;
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Plain One"], "before the floor");
}

/// The end of a paged list is marked under its last row rather than being
/// a row of its own -- so it never takes a slot, and never makes a page.
#[test]
fn a_paged_list_marks_its_end_instead_of_adding_a_row() {
    let mut state = init();
    let mut snap = details(&[(4, "2026-01-01", &["dance"])]);
    snap = Arc::new(DetailsSnapshot {
        has_more: true,
        ..(*snap).clone()
    });
    ready(&mut state, Arc::clone(&snap), Vec::new());
    select_tab(&mut state, Tab::Pad);

    assert_eq!(state.results.len(), 1);
    assert!(state.can_load_more);
    assert_eq!(row_count(&state), 1, "the mark is not a row");
    assert_eq!(total_pages(&state), 1);
    assert_eq!(more_mark(&state), Some(false));
    assert!(at_list_end(&state), "Down from the last pack asks for more");

    // The year view indexes itself in the background, so it never asks.
    let mut years = init();
    ready(&mut years, snap, Vec::new());
    select_tab(&mut years, Tab::Years);
    assert!(!years.can_load_more);
    assert_eq!(more_mark(&years), None);

    // and a view with everything already fetched has no mark
    let mut settled = init();
    ready(
        &mut settled,
        details(&[(4, "2026-01-01", &["dance"])]),
        Vec::new(),
    );
    select_tab(&mut settled, Tab::Pad);
    assert!(!settled.can_load_more);
    assert_eq!(more_mark(&settled), None);
}

fn many(count: u64) -> Vec<PackInfo> {
    (1..=count)
        .map(|id| pack(id, &format!("Pack {id:02}"), Some("None"), Some("None")))
        .collect()
}

/// A catalogue of twenty packs, and a beginner walk that has found these.
fn ready_beginner(state: &mut State, found: &[u64], phase: BeginnerPhase, exhausted: bool) {
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(many(20)),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    sync_stepmaniaonline(
        state,
        Services {
            catalog: Arc::new(snapshot),
            details: details(&[]),
            beginner: Arc::new(BeginnerSnapshot {
                phase,
                packs: Arc::from(found.to_vec()),
                checked: found.len(),
                candidates: 20,
                exhausted,
                revision: 1,
                message: None,
            }),
            ..Services::default()
        },
        Vec::new(),
        Some(Vec::new()),
    );
    select_tab(state, Tab::Beginner);
}

/// A helping is a page, and the mark asking for the next one sits at the
/// foot of that page -- not alone on the next one, where nobody reading
/// the first screen would find it.
#[test]
fn a_full_beginner_helping_keeps_its_more_mark_on_the_first_page() {
    let first: Vec<u64> = (1..=7).collect();
    let mut state = init();
    ready_beginner(&mut state, &first, BeginnerPhase::Ready, false);
    assert_eq!(state.results.len(), lo::ROWS);
    assert_eq!(total_pages(&state), 1, "seven packs are one page");
    assert_eq!(list_page(&state), 0);
    assert_eq!(more_mark(&state), Some(false));

    // A second helping is a second page, and the mark follows the list's
    // end onto it.
    let second: Vec<u64> = (1..=14).collect();
    let mut more = init();
    ready_beginner(&mut more, &second, BeginnerPhase::Ready, false);
    assert_eq!(total_pages(&more), 2);
    assert_eq!(
        more_mark(&more),
        None,
        "not under a page the list goes past"
    );
    more.cursor = 13;
    assert_eq!(more_mark(&more), Some(false));
}

/// Nothing to ask for more of before a walk has run, "finding more" while
/// one is, and no mark once the list is complete.
#[test]
fn the_beginner_list_offers_more_only_once_a_walk_has_run() {
    let mut idle = init();
    ready_beginner(&mut idle, &[], BeginnerPhase::Idle, false);
    assert!(
        !idle.can_load_more,
        "a lone mark would fetch the wrong thing"
    );
    assert_eq!(more_mark(&idle), None);
    assert!(
        beginner_building(&idle),
        "the popularity list is on its way"
    );
    idle.popular = Arc::new(PopularSnapshot {
        phase: PopularPhase::Error,
        ..PopularSnapshot::default()
    });
    assert!(
        !beginner_building(&idle),
        "nothing is coming once the popularity list failed"
    );

    let mut walking = init();
    ready_beginner(&mut walking, &[1, 2], BeginnerPhase::Loading, false);
    assert!(beginner_building(&walking));
    assert_eq!(more_mark(&walking), Some(true), "finding more");

    let mut done = init();
    ready_beginner(&mut done, &[1, 2], BeginnerPhase::Ready, true);
    assert!(!done.can_load_more);
    assert_eq!(more_mark(&done), None, "a complete list has no mark");

    // A helping that found nothing -- every page it read failed, say --
    // is still askable, or the tab is a dead end for the session.
    let mut empty = init();
    ready_beginner(&mut empty, &[], BeginnerPhase::Ready, false);
    assert!(empty.results.is_empty());
    assert!(empty.can_load_more);
    assert!(at_list_end(&empty));
    assert_eq!(more_mark(&empty), Some(false));
}

/// Lookups for the curated doubles column that land while another tab is
/// open are still applied when the doubles tab shows again.
#[test]
fn doubles_lookups_that_land_elsewhere_are_not_lost() {
    let mut state = init();
    let snapshot = Arc::new(Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    });
    let services = |describe: Arc<DescribeSnapshot>| Services {
        catalog: Arc::clone(&snapshot),
        details: details(&[]),
        itgdb: itgdb(&["keys one"]),
        describe,
        ..Services::default()
    };
    let pending = Arc::new(DescribeSnapshot {
        pending: Arc::new(HashSet::from([3])),
        revision: 1,
        ..DescribeSnapshot::default()
    });
    sync_stepmaniaonline(&mut state, services(Arc::clone(&pending)), Vec::new(), None);
    select_tab(&mut state, Tab::Doubles);
    sync_stepmaniaonline(&mut state, services(pending), Vec::new(), None);
    assert!(state.doubles_left_waiting);

    // the answer lands while PAD is open
    select_tab(&mut state, Tab::Pad);
    let answered = Arc::new(DescribeSnapshot {
        by_id: Arc::new(HashMap::from([(
            3,
            PackDetails {
                banner_url: Some("https://example.test/3.jpg".to_owned()),
                ..PackDetails::default()
            },
        )])),
        revision: 2,
        ..DescribeSnapshot::default()
    });
    sync_stepmaniaonline(
        &mut state,
        services(Arc::clone(&answered)),
        Vec::new(),
        None,
    );

    // and nothing new is published by the time DOUBLES is back
    select_tab(&mut state, Tab::Doubles);
    sync_stepmaniaonline(&mut state, services(answered), Vec::new(), None);
    assert_eq!(column_names(&state, 0), vec!["Keys One"]);
    assert!(!state.doubles_left_waiting);
}

/// No lookups for a query still being typed: its list is the catalogue's
/// own name matches, about to change on the next key.
#[test]
fn a_query_being_typed_asks_the_site_about_nothing() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Search);
    state.query = "one".to_owned();
    state.query_idle = 0.0;
    rebuild_results(&mut state, None);
    assert!(!state.results.is_empty(), "the catalogue answers meanwhile");
    assert!(wanted_descriptions(&state).is_empty());
    let first = state.snapshot.catalog[state.results[0]].id;
    assert!(
        banner_expected(&state, first),
        "its rows wait rather than go blank"
    );

    state.query_idle = SEARCH_DEBOUNCE;
    assert!(
        !wanted_descriptions(&state).is_empty(),
        "and ask once it rests"
    );
}

/// The set landing does not swap an open pack page out from under the
/// reader, even when that pack turns out to have no banner.
#[test]
fn an_open_pack_survives_its_set_landing() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    state.describe = Arc::new(DescribeSnapshot {
        stamina: ViewPhase::Error,
        ..DescribeSnapshot::default()
    });
    select_tab(&mut state, Tab::Stamina);
    assert_eq!(names(&state), vec!["Stamina One"]);
    state.zone = Zone::Detail;

    // the retry lands: the set is described, and this pack has no banner
    state.describe = Arc::new(DescribeSnapshot {
        view_rows: Arc::new(HashMap::from([(1, PackDetails::default())])),
        stamina: ViewPhase::Ready,
        ..DescribeSnapshot::default()
    });
    rebuild_results(&mut state, Some(1));
    assert_eq!(names(&state), vec!["Stamina One"], "still open");

    // and it leaves the list once the reader backs out
    state.zone = Zone::List;
    rebuild_results(&mut state, Some(1));
    assert!(state.results.is_empty());
}

/// A list drawn before its order is known is a list in the wrong order,
/// and it reshuffles under the reader when the order arrives.
#[test]
fn a_list_is_not_drawn_before_its_order_is_known() {
    let mut state = init();
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    // the catalogue has landed but the ordering service has not
    let loading = DetailsSnapshot {
        phase: DetailsPhase::Loading,
        ..DetailsSnapshot::default()
    };
    sync_stepmaniaonline(
        &mut state,
        Services {
            catalog: Arc::new(snapshot),
            details: Arc::new(loading),
            ..Services::default()
        },
        Vec::new(),
        Some(Vec::new()),
    );
    select_tab(&mut state, Tab::Pad);
    assert!(awaiting_order(&state), "wait rather than show it wrong");

    // the library is local, so it never waits on the network to be ordered
    select_tab(&mut state, Tab::Installed);
    assert!(!awaiting_order(&state));

    // and once one page of the walk has landed, the list is drawable
    select_tab(&mut state, Tab::Pad);
    ready(
        &mut state,
        details(&[(1, "2026-01-01", &["dance"])]),
        Vec::new(),
    );
    assert!(!awaiting_order(&state));
}

/// Deciding a candidate costs reading its page, so the ones that cannot
/// possibly pass are dropped before a request is spent on them.
#[test]
fn the_beginner_walk_does_not_spend_requests_on_hopeless_candidates() {
    let mut state = init();
    // every catalogue pack is popular, so only the rules do the filtering
    let popular = PopularSnapshot {
        phase: deadsync_online::popular_packs::PopularPhase::Ready,
        packs: Arc::from(
            catalog()
                .iter()
                .map(|pack| deadsync_online::popular_packs::PopularPack {
                    name: pack.name.clone(),
                    popularity: 1.0,
                    simfile_count: 1,
                    // every one with art but one
                    banner_url: (pack.name != "Tech One")
                        .then(|| format!("https://example.test/{}.jpg", pack.id)),
                })
                .collect::<Vec<_>>(),
        ),
        revision: 1,
        message: None,
    };
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    sync_stepmaniaonline(
        &mut state,
        Services {
            catalog: Arc::new(snapshot),
            details: details(&[(5, "2026-01-01", &["pump"])]),
            popular: Arc::new(popular),
            ..Services::default()
        },
        Vec::new(),
        Some(Vec::new()),
    );

    let names: Vec<String> = beginner_candidates(&state)
        .into_iter()
        .filter_map(|id| {
            state
                .snapshot
                .catalog
                .iter()
                .find(|pack| pack.id == id)
                .map(|pack| pack.name.clone())
        })
        .collect();

    // a pack the site calls stamina cannot be mostly easy charts
    assert!(!names.contains(&"Stamina One".to_owned()));
    // a keyboard pack is not a pad pack
    assert!(!names.contains(&"Keys One".to_owned()));
    // and a pump pack is not a dance pack
    assert!(!names.contains(&"Pump Only".to_owned()));
    // a pack with no banner could not be shown in the list anyway
    assert!(!names.contains(&"Tech One".to_owned()));
    // what is left is worth a request
    assert_eq!(names, vec!["Plain One".to_owned()]);
}

/// The walk only runs while its own tab is open. It is the most expensive
/// thing this screen does -- about four pack pages read per row kept.
#[test]
fn the_beginner_walk_runs_only_on_its_own_tab() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    state.popular = Arc::new(PopularSnapshot {
        phase: deadsync_online::popular_packs::PopularPhase::Ready,
        packs: Arc::from(vec![deadsync_online::popular_packs::PopularPack {
            name: "Plain One".to_owned(),
            popularity: 1.0,
            simfile_count: 1,
            banner_url: None,
        }]),
        revision: 1,
        message: None,
    });

    select_tab(&mut state, Tab::Pad);
    assert!(!wants_beginner_walk(&state));

    select_tab(&mut state, Tab::Beginner);
    assert!(wants_beginner_walk(&state));

    // Only the first walk starts unasked: once it has run, later helpings
    // are asked for. That also keeps the shell from building candidates
    // every frame the tab is open.
    state.beginner = Arc::new(BeginnerSnapshot {
        phase: BeginnerPhase::Ready,
        ..BeginnerSnapshot::default()
    });
    assert!(!wants_beginner_walk(&state));
    state.beginner = Arc::new(BeginnerSnapshot::default());
    assert!(wants_beginner_walk(&state));

    // and never before there is a ranking to walk
    state.popular = Arc::new(PopularSnapshot::default());
    assert!(!wants_beginner_walk(&state));
}

/// Ten tabs, in the original's order. The strip is what a reader learns
/// first, so a port that reorders it is a port they have to relearn.
#[test]
fn the_strip_is_the_originals_ten_in_its_own_order() {
    assert_eq!(
        TABS.map(Tab::label),
        [
            "SEARCH",
            "PAD",
            "KEYBOARD",
            "BEGINNER",
            "ALL AROUND",
            "STAMINA",
            "DOUBLES",
            "YEARS",
            "RIP PACKS",
            "INSTALLED",
        ]
    );
    // PAD stays where init() lands, and YEARS at its fixture position.
    assert_eq!(TABS[1], Tab::Pad);
    assert_eq!(TABS[7], Tab::Years);
}

/// Every tab's icon is a file the theme ships and registers -- BEGINNER's
/// was named for years without either, and drew nothing.
#[test]
fn every_tab_icon_is_shipped_and_registered() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for tab in TABS {
        let icon = tab.icon();
        assert!(
            root.join("assets/graphics").join(icon).is_file(),
            "{icon} is not in assets/graphics"
        );
        assert!(
            crate::resources::CONTENT_BROWSER_TEXTURE_ASSETS
                .iter()
                .any(|asset| asset.key == icon),
            "{icon} is not registered"
        );
    }
}

/// Every view without the featured grid above it is headed by the band.
/// A filtered list with nothing saying what filtered it is the complaint
/// this answers.
#[test]
fn every_view_without_a_grid_has_a_heading() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());

    for (wanted, expected) in [
        (Tab::Keyboard, Some("KEYBOARD PACKS")),
        (Tab::AllAround, Some("ALL AROUND")),
        (Tab::Stamina, Some("HARD CONTENT / STAMINA")),
        (Tab::Doubles, Some("DOUBLES")),
        // these head themselves: the grid, the year strip, the rip
        // stage, a count
        (Tab::Pad, None),
        (Tab::Years, None),
        (Tab::Rip, None),
        (Tab::Installed, None),
    ] {
        select_tab(&mut state, wanted);
        assert_eq!(band(&state).map(|(title, _)| title), expected, "{wanted:?}");
    }

    // and a running search heads every tab, whichever one is open
    select_tab(&mut state, Tab::Pad);
    state.query = "stam".to_owned();
    assert_eq!(band(&state).map(|(title, _)| title), Some("SEARCH RESULTS"));
}

/// The library grid is built from the game's own song cache, not from the
/// catalogue -- a pack can be installed without ever having come from the
/// site -- but a name the catalogue also knows is matched case-blind, so
/// the rest of the browser can badge it "In Library".
#[test]
fn the_library_is_matched_to_the_catalogue_case_insensitively() {
    let mut state = init();
    ready(&mut state, details(&[]), vec!["tech one"]);

    let tech = state
        .snapshot
        .catalog
        .iter()
        .find(|pack| pack.name == "Tech One")
        .expect("in the fixture catalogue");
    assert!(is_installed(&state, tech));

    let entry = state.installed.first().expect("one library pack");
    assert_eq!(
        installed_catalog_entry(&state, entry).map(|pack| pack.name.as_str()),
        Some("Tech One")
    );

    // and the tab shows the grid rather than the single list
    select_tab(&mut state, Tab::Installed);
    assert!(installed_showing(&state));
    assert!(state.results.is_empty(), "the grid is not the list");
}

/// The SEARCH tab with nothing typed has no answer, and the whole
/// catalogue is not one. The box is the instruction, so the list below it
/// shows the shape of an answer rather than a sentence telling the reader
/// what to press.
#[test]
fn the_search_tab_shows_nothing_until_something_is_searched_for() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Search);
    assert!(state.results.is_empty());
    assert!(search_field_showing(&state), "the box is the instruction");

    // and with a query it is the search's own answer, not a tab filter
    state.query = "stamina".to_owned();
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Stamina One"]);
}

/// The sync column has its own vocabulary, and `null` is a value in it.
///
/// Running it through the generic "is this field set" filter reported
/// 1,248 packs as having no sync listed when the site had said precisely
/// what their sync was.
#[test]
fn a_null_sync_is_an_answer_rather_than_an_empty_field() {
    assert_eq!(SmoSync::read(Some("null")), SmoSync::Null);
    assert_eq!(SmoSync::read(Some("NULL")), SmoSync::Null);
    assert_eq!(SmoSync::read(Some("0")), SmoSync::Null);
    assert_eq!(SmoSync::read(Some("mixed")), SmoSync::Mixed);
    assert_eq!(SmoSync::read(Some("other")), SmoSync::Mixed);
    // these genuinely are absent
    assert_eq!(SmoSync::read(Some("n/a")), SmoSync::Unknown);
    assert_eq!(SmoSync::read(Some("")), SmoSync::Unknown);
    assert_eq!(SmoSync::read(None), SmoSync::Unknown);

    assert_eq!(SmoSync::Null.short(), "NULL (0 ms), per SMO");
    assert_ne!(SmoSync::Null.short(), SmoSync::Unknown.short());
}

/// Every lookup the screen makes is a map built once per catalogue, not a
/// scan per row -- twenty-two library cells a frame against nine and a
/// half thousand packs is what a stall is made of.
#[test]
fn catalogue_lookups_do_not_scan() {
    let mut state = init();
    ready(&mut state, details(&[]), vec!["tech one"]);

    assert_eq!(state.index.by_id.len(), 5);
    assert_eq!(state.index.by_lower_name.len(), 5);
    assert_eq!(state.index.revision, state.snapshot.revision);

    let entry = state.installed.first().expect("one library pack");
    assert_eq!(
        installed_catalog_entry(&state, entry).map(|pack| pack.name.as_str()),
        Some("Tech One")
    );
    // a library pack the catalogue has never heard of simply misses
    let stranger = InstalledPack {
        name: "Homemade".to_owned(),
        lower: "homemade".to_owned(),
        songs: 3,
        sync: SyncPref::Default,
        banner: None,
    };
    assert!(installed_catalog_entry(&state, &stranger).is_none());
}

/// Search asks a narrower question than any tab, so it ignores the tab
/// rather than intersecting with it.
#[test]
fn search_overrides_the_tab() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Keyboard);

    state.query = "stamina".to_owned();
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Stamina One"]);
}

/// The whole point of the search service: a charter's name is not a pack
/// name, so the answer comes from the site's credit index and arrives in
/// the service's relevance order -- which must not be re-sorted by date.
#[test]
fn a_charter_search_keeps_the_services_own_order_and_its_reasons() {
    let mut state = init();
    // "Plain One" is the newest pack, so a date sort would put it first
    ready(
        &mut state,
        details(&[(4, "2026-01-01", &["dance"]), (2, "2020-01-01", &["dance"])]),
        Vec::new(),
    );

    state.query = "rosewood".to_owned();
    let hits = vec![
        SearchHit {
            pack_id: 2,
            score: 160,
            why: "all charts by rosewood".to_owned(),
        },
        SearchHit {
            pack_id: 4,
            score: 61,
            why: "1 chart by rosewood".to_owned(),
        },
    ];
    state.search = Arc::new(SearchSnapshot {
        phase: SearchPhase::Ready,
        query: "rosewood".to_owned(),
        hits: Arc::from(hits),
        capped: false,
        revision: 1,
        message: None,
    });
    rebuild_results(&mut state, None);

    assert_eq!(
        names(&state),
        vec!["Tech One", "Plain One"],
        "relevance, not recency"
    );
    assert_eq!(
        state.search_why.get(&2).map(String::as_str),
        Some("all charts by rosewood"),
        "the row has to say why it is an answer"
    );
    assert!(!search_running(&state));
}

/// A service that has not caught up with what was typed must not blank the
/// list: the catalogue's own names are answerable without it.
#[test]
fn a_stale_search_snapshot_falls_back_to_pack_names() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());

    state.query = "stamina".to_owned();
    state.search = Arc::new(SearchSnapshot {
        phase: SearchPhase::Ready,
        query: "something else entirely".to_owned(),
        hits: Arc::from(Vec::new()),
        capped: false,
        revision: 1,
        message: None,
    });
    rebuild_results(&mut state, None);
    assert_eq!(names(&state), vec!["Stamina One"]);
    assert!(state.search_why.is_empty());
}

/// The browser has to work before -- or without -- the enrichment service.
///
/// The paged views cannot: without dates there is no order and no page, so
/// they wait rather than showing the catalogue in the CSV's own
/// alphabetical order and reshuffling it later. The views the CSV answers
/// on its own carry on regardless.
#[test]
fn the_csv_views_still_work_when_details_never_arrive() {
    let mut state = init();
    let snapshot = Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    };
    sync_stepmaniaonline(
        &mut state,
        Services {
            catalog: Arc::new(snapshot),
            ..Services::default()
        },
        Vec::new(),
        Some(Vec::new()),
    );

    // The keyboard tab is a CSV property, so it answers with no network
    // enrichment at all.
    select_tab(&mut state, Tab::Keyboard);
    assert_eq!(names(&state), vec!["Keys One"]);

    // The paged views have no page yet, so they have nothing to show --
    // and say so rather than showing the catalogue in the wrong order.
    select_tab(&mut state, Tab::Pad);
    assert!(state.results.is_empty());
    select_tab(&mut state, Tab::Years);
    assert!(state.results.is_empty());
}

/// The grid only ever holds packs that actually have artwork -- a row of
/// blank plates is worse than a shorter grid -- and never more than it has
/// slots for.
#[test]
fn the_featured_grid_holds_only_packs_with_artwork() {
    let mut state = init();
    let entries: Vec<(u64, &str, &[&str])> = vec![
        (1, "2026-01-01", &["dance"]),
        (2, "2026-01-01", &["dance"]),
        (3, "2026-01-01", &["dance"]),
    ];
    let mut snap = details(&entries);
    // strip one banner to prove the filter bites
    {
        let mut by_id = (*snap.by_id).clone();
        if let Some(entry) = by_id.get_mut(&2) {
            entry.banner_url = None;
        }
        snap = Arc::new(DetailsSnapshot {
            phase: snap.phase,
            by_id: Arc::new(by_id),
            newest_first: Arc::clone(&snap.newest_first),
            doubles: Arc::clone(&snap.doubles),
            has_more: snap.has_more,
            revision: snap.revision,
            message: None,
        });
    }
    ready(&mut state, snap, Vec::new());

    assert_eq!(state.featured.len(), 2, "the banner-less pack is left out");
    assert!(state.featured.len() <= FEATURED_MAX);
    for index in &state.featured {
        let pack = &state.snapshot.catalog[*index];
        assert!(
            state.details.by_id[&pack.id].banner_url.is_some(),
            "every card has artwork"
        );
    }
}

/// The grid leads the landing tab only. On a filtered view the list is the
/// answer, and unrelated packs above it would be noise.
#[test]
fn the_grid_shows_on_the_landing_tab_only() {
    let mut state = init();
    ready(
        &mut state,
        details(&[(1, "2026-01-01", &["dance"]), (4, "2025-01-01", &["dance"])]),
        Vec::new(),
    );

    select_tab(&mut state, Tab::Pad);
    assert!(grid_showing(&state));

    select_tab(&mut state, Tab::Keyboard);
    assert!(!grid_showing(&state), "only the landing tab");

    // and a search replaces the grid with its own answer
    select_tab(&mut state, Tab::Pad);
    state.query = "stam".to_owned();
    rebuild_results(&mut state, None);
    assert!(!grid_showing(&state));
    assert!(band_showing(&state));
}

/// Seven rows a page, and the page the cursor is on is arithmetic on the
/// cursor -- so paging and stepping can never disagree about which rows
/// are on screen.
#[test]
fn the_page_is_derived_from_the_cursor() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    select_tab(&mut state, Tab::Search);
    assert_eq!(visible_rows(), lo::ROWS);

    for cursor in 0..state.results.len() {
        state.cursor = cursor;
        let start = window_start(&state);
        assert!(
            state.cursor >= start && state.cursor < start + visible_rows(),
            "cursor {cursor} fell outside its own page"
        );
    }
}

/// Song art and pack banners share one fetcher, so their keys must not be
/// able to collide -- a song jacket appearing as a pack banner would be a
/// very confusing bug to find.
#[test]
fn song_art_keys_cannot_collide_with_pack_ids() {
    let key = song_art_key("https://example.test/a.png");
    assert!(key >= 1 << 63, "song keys live in the top half");
    assert_ne!(key, song_art_key("https://example.test/b.png"));
    assert_eq!(key, song_art_key("https://example.test/a.png"));
}

/// Scrolling must not read a pack page per row: only a cursor that has
/// come to rest asks for one, and the detail page asks immediately.
#[test]
fn a_pack_page_is_only_read_once_the_cursor_rests() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());
    // a tab with rows in it: SEARCH has none until something is searched
    // for, and PAD has none until a page has been fetched
    select_tab(&mut state, Tab::Keyboard);
    assert!(wanted_pack_page(&state).is_none(), "not on arrival");

    // the first tick only notices which pack is in view; the wait starts
    // from there
    update(&mut state, 0.016);
    assert!(wanted_pack_page(&state).is_none());
    update(&mut state, SELECTION_DWELL + 0.01);
    let resting = wanted_pack_page(&state);
    assert!(resting.is_some(), "and yes once it has settled");

    // the detail page does not wait at all
    state.zone = Zone::Detail;
    assert!(wanted_pack_page(&state).is_some());
}

/// Opening the browser is a fresh question, so it always opens on the same
/// answer: the landing tab, at the top, with no query.
///
/// The tab used to survive leaving, which meant a session that ended on
/// INSTALLED or half a search put the next reader somewhere they had not
/// asked to be.
#[test]
fn entering_always_lands_on_the_pad_tab() {
    let mut state = init();
    ready(&mut state, details(&[]), Vec::new());

    for wherever in [Tab::Doubles, Tab::Years, Tab::Installed, Tab::Search] {
        select_tab(&mut state, wherever);
        state.query = "left over".to_owned();
        state.cursor = 3;
        state.year_slot = 4;

        on_enter(&mut state);

        assert_eq!(tab(&state), Tab::Pad, "after leaving {wherever:?}");
        assert_eq!(state.zone, Zone::Tabs, "the strip is the first question");
        assert_eq!(state.cursor, 0);
        assert_eq!(state.year_slot, 0);
        assert!(state.query.is_empty(), "and no leftover search");
    }
}

#[test]
fn finished_installs_are_handed_over_once() {
    let mut state = init();
    let dir = PathBuf::from("songs/Some Pack");
    let snapshot = Arc::new(Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(catalog()),
        revision: 1,
        message: None,
        installs: Vec::new(),
    });
    sync_stepmaniaonline(
        &mut state,
        Services {
            catalog: Arc::clone(&snapshot),
            ..Services::default()
        },
        vec![dir.clone()],
        None,
    );
    sync_stepmaniaonline(
        &mut state,
        Services {
            catalog: snapshot,
            ..Services::default()
        },
        vec![dir.clone()],
        None,
    );

    // remembered once, and not rescanned behind the reader's back
    assert_eq!(state.installed_dirs, vec![dir]);
    assert!(take_pending_reload_dirs(&mut state).is_empty());
}

/// The rescan's progress feeds the dialog, and only the finish of the
/// rescan this screen handed over counts as its own.
#[test]
fn the_reload_dialog_follows_its_own_rescan() {
    use crate::views::SimplyLoveContentReloadEvent as Event;
    let mut state = init();
    state.installed_dirs = vec![PathBuf::from("songs/Some Pack")];
    state.reload_prompt = Some(ReloadPrompt {
        reloading: true,
        ..ReloadPrompt::default()
    });
    state.pending_reload_dirs = state.installed_dirs.clone();

    // an earlier job's finish, before this one was handed over
    assert!(!sync_reload_events(
        &mut state,
        [Event::Finished {
            song_packs: Vec::new()
        }]
    ));
    assert!(state.reload_prompt.is_some());

    assert_eq!(take_pending_reload_dirs(&mut state).len(), 1);
    assert!(state.reload_prompt.as_ref().is_some_and(|p| p.started));
    assert!(!sync_reload_events(
        &mut state,
        [Event::Song {
            done: 3,
            total: 10,
            pack: "Some Pack".to_owned(),
            song: "A Song".to_owned(),
        }]
    ));
    assert_eq!(
        state
            .reload_prompt
            .as_ref()
            .and_then(|p| p.progress.clone()),
        Some((3, 10, "Some Pack".to_owned()))
    );
    assert!(sync_reload_events(
        &mut state,
        [Event::Finished {
            song_packs: Vec::new()
        }]
    ));
    assert!(state.reload_prompt.is_none());
    assert!(
        state.installed_dirs.is_empty(),
        "rescanned, so nothing owed"
    );
}

/// Single songs a finished rescan loaded are not asked about again: their
/// install records outlive it, so they are remembered as loaded.
#[test]
fn a_rescan_settles_the_single_songs_it_loaded() {
    use crate::views::SimplyLoveContentReloadEvent as Event;
    use deadsync_online::smo_songs::{SongInstall, SongInstallPhase, SongInstallsSnapshot};
    let song = |title: &str, phase| SongInstall {
        pack_id: 7,
        title: title.to_owned(),
        artist: String::new(),
        group: deadsync_online::smo_songs::SINGLES_GROUP.to_owned(),
        phase,
        downloaded_bytes: 0,
        total_bytes: None,
        message: None,
    };
    let mut state = init();
    state.song_installs = Arc::new(SongInstallsSnapshot {
        installs: Arc::from(vec![
            song("Song A", SongInstallPhase::Installed),
            song("Song B", SongInstallPhase::Error),
        ]),
        revision: 1,
    });
    assert_eq!(super::super::preview::songs_added(&state), 1);
    state.reload_prompt = Some(ReloadPrompt {
        reloading: true,
        started: true,
        ..ReloadPrompt::default()
    });
    assert!(sync_reload_events(
        &mut state,
        [Event::Finished {
            song_packs: Vec::new()
        }]
    ));
    assert_eq!(
        state.reloaded_songs,
        vec![(7, "Song A".to_owned(), String::new())]
    );
    assert_eq!(
        super::super::preview::songs_added(&state),
        0,
        "nothing owed"
    );

    // A song added after that rescan is owed one of its own.
    state.song_installs = Arc::new(SongInstallsSnapshot {
        installs: Arc::from(vec![
            song("Song A", SongInstallPhase::Installed),
            song("Song B", SongInstallPhase::Installed),
        ]),
        revision: 2,
    });
    assert_eq!(super::super::preview::songs_added(&state), 1);
}
