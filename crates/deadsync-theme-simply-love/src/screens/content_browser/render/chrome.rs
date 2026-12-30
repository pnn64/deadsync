use super::*;

/// The title and the 1px rule under it.
pub(super) fn push_header(actors: &mut Vec<Actor>, w: f32) {
    // Wendy at 0.6, left-aligned at (10, 15) -- the theme's own header text,
    // reproduced here because the browser is a screen rather than an overlay.
    actors.push(act!(text:
        font("wendy"): settext(crate::i18n::tr("ContentBrowser", "Title")):
        align(0.0, 0.5): xy(10.0, 15.0): zoom(0.6): horizalign(left):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_TEXT)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0): xy(lo::LIST_X, lo::HEADER_RULE_Y): zoomto(w - 2.0 * lo::LIST_X, 1.0):
        diffuse(RULE_RGBA[0], RULE_RGBA[1], RULE_RGBA[2], RULE_RGBA[3]): z(Z_TEXT)
    ));
}

pub(super) fn push_too_narrow(actors: &mut Vec<Actor>, w: f32, h: f32) {
    actors.push(act!(text:
        font("miso"):
        settext(crate::i18n::tr("ContentBrowser", "WidescreenRequired")):
        align(0.5, 0.5): xy(w * 0.5, h * 0.5): zoom(0.7): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.8): z(Z_TEXT)
    ));
}

// --- the search prompt --------------------------------------------------------

/// The search box, live the moment the tab is open.
///
/// Not a prompt to open: the reader arrives on this tab and types. It sits in
/// the band's own space, so it displaces the heading rather than floating over
/// anything, and the list below it answers as the characters land.
pub(super) fn push_search_field(actors: &mut Vec<Actor>, state: &State, asset_manager: &dyn AssetView, w: f32) {
    /// Where the typed line starts, clear of the magnifier.
    const TEXT_X: f32 = 40.0;
    const TEXT_ZOOM: f32 = 0.68;
    /// Air between the last glyph and the caret, so the bar does not touch it.
    const CARET_GAP: f32 = 2.0;

    let accent = accent(state);
    let x = lo::LIST_X;
    let y = lo::BAND_Y;
    let field_w = w - 2.0 * lo::LIST_X;
    let field_h = lo::BAND_H;

    // Ringed in the accent on every side and darker inside, so it reads as the
    // thing the keyboard is pointed at.
    //
    // A single edge along the bottom was not enough: against a screen that is
    // mostly translucent plates, one accent line looks like a divider rather
    // than a focused control, and nothing said where typing would go.
    //
    // Only while it is: with the cursor on the strip above, the keys are the
    // pad's, so the ring is grey and there is no caret until the reader goes
    // down into it -- or types a key that is no button, which takes them.
    let typing = typing_search(state);
    let ring = if typing {
        [accent[0], accent[1], accent[2], 1.0]
    } else {
        [0.32, 0.32, 0.36, 1.0]
    };
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x - 2.0, y - 2.0): zoomto(field_w + 4.0, field_h + 4.0):
        diffuse(ring[0], ring[1], ring[2], ring[3]): z(Z_PANEL)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x, y): zoomto(field_w, field_h):
        diffuse(0.04, 0.04, 0.06, 1.0): z(Z_ROW_BG)
    ));
    actors.push(act!(sprite("content_browser/search.png"):
        align(0.5, 0.5): xy(x + 22.0, y + field_h * 0.5): setsize(17.0, 17.0):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
    ));

    let blink = (state.caret_elapsed * 2.0) as u32;
    let lit = typing && blink.is_multiple_of(2);
    let max_w = field_w - 200.0;
    let (line, alpha) = if state.query.is_empty() {
        (crate::i18n::tr("ContentBrowser", "MessageSearchPacksChartAuthorsAndSongs").to_string(), 0.5)
    } else {
        (state.query.clone(), 1.0)
    };
    actors.push(act!(text:
        font("miso"): settext(line):
        align(0.0, 0.5): xy(x + TEXT_X, y + field_h * 0.5): zoom(TEXT_ZOOM): horizalign(left):
        maxwidth(max_w):
        diffuse(1.0, 1.0, 1.0, alpha): z(Z_TEXT)
    ));
    // A drawn caret rather than an underscore glyph, so it is the accent and
    // is visible against the placeholder too -- an empty box with no cursor in
    // it does not look like somewhere to type.
    //
    // It sits where the text actually ends, measured in the font the line is
    // drawn in. A per-character guess drifts: miso is proportional, so every
    // narrow letter left the bar further from the word. `maxwidth` follows the
    // zoom above, so it caps the zoomed width, and the caret caps with it.
    if lit {
        let typed = if state.query.is_empty() {
            0.0
        } else {
            (text_width(asset_manager, "miso", state.query.as_str()) * TEXT_ZOOM).min(max_w)
                + CARET_GAP
        };
        actors.push(act!(quad:
            align(0.0, 0.5): xy(x + TEXT_X + typed, y + field_h * 0.5):
            zoomto(2.0, 20.0):
            diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
        ));
    }

    if search_running(state) {
        actors.push(spinner::accent_actor(
            w - lo::LIST_X - 34.0,
            y + field_h * 0.5,
            26.0,
            Z_TEXT,
            accent,
        ));
    }
}

/// A filled rectangle with a 2px white border, centred on a point.
pub(super) fn push_bordered(
    actors: &mut Vec<Actor>,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    fill: [f32; 4],
    z: i16,
) {
    actors.push(act!(quad:
        align(0.5, 0.5): xy(cx, cy): zoomto(w + 4.0, h + 4.0):
        diffuse(1.0, 1.0, 1.0, 1.0): z(z)
    ));
    actors.push(act!(quad:
        align(0.5, 0.5): xy(cx, cy): zoomto(w, h):
        diffuse(fill[0], fill[1], fill[2], fill[3]): z(z + 1)
    ));
}

// --- the tab strip ------------------------------------------------------------

pub(super) fn push_tabs(actors: &mut Vec<Actor>, state: &State) {
    let accent = accent(state);
    let focused_zone = state.zone == Zone::Tabs;

    for (index, entry) in TABS.iter().enumerate() {
        let x = lo::tab_x(index);
        let selected = index == state.tab_index;

        // Three states, exactly as the original: focus (solid accent plate,
        // near-black ink), shown (accent plate at 0.26, accent ink), idle
        // (white 0.05 plate, grey label).
        // The original gives the icon its own grey, a shade darker than the
        // label's, in the idle state only.
        let (plate, ink, icon_ink) = if selected && focused_zone {
            (
                [accent[0], accent[1], accent[2], 1.0],
                TAB_FOCUS_INK,
                TAB_FOCUS_INK,
            )
        } else if selected {
            let lit = [accent[0], accent[1], accent[2], 1.0];
            ([accent[0], accent[1], accent[2], 0.26], lit, lit)
        } else {
            ([1.0, 1.0, 1.0, 0.05], TAB_IDLE_LABEL, TAB_IDLE_ICON)
        };

        actors.push(act!(quad:
            align(0.0, 0.5): xy(x - 3.0, lo::TABS_Y): zoomto(lo::TAB_W, lo::TAB_H):
            diffuse(plate[0], plate[1], plate[2], plate[3]): z(Z_PANEL)
        ));
        // The icon takes the ink colour too, so a focused pill reads as one
        // object rather than as a bright label beside a grey glyph.
        actors.push(act!(sprite(entry.icon()):
            align(0.5, 0.5): xy(x + lo::TAB_ICON_INSET, lo::TABS_Y):
            setsize(lo::TAB_ICON_PX, lo::TAB_ICON_PX):
            diffuse(icon_ink[0], icon_ink[1], icon_ink[2], icon_ink[3]): z(Z_TEXT)
        ));
        actors.push(act!(text:
            font("miso"): settext(super::localization::text(entry.label())):
            align(0.0, 0.5): xy(x + lo::TAB_LABEL_INSET, lo::TABS_Y): zoom(lo::TAB_LABEL_ZOOM):
            maxwidth(lo::TAB_W - lo::TAB_LABEL_INSET - 4.0): horizalign(left):
            diffuse(ink[0], ink[1], ink[2], ink[3]): z(Z_TEXT)
        ));
    }

    // The strip's own spinner, at the far right, turning whenever a service
    // this view depends on is still working. Never in the year view: that one
    // has a spinner of its own beside the year being indexed, and two wheels
    // for one job is one too many.
    if services_busy(state) && !years_showing(state) {
        actors.push(spinner::accent_actor(
            lo::width() - lo::LIST_X - 12.0,
            lo::TABS_Y,
            20.0,
            Z_TEXT,
            accent,
        ));
    }
}

/// Whether anything the browser depends on is still loading.
pub(super) fn services_busy(state: &State) -> bool {
    state.snapshot.phase == CatalogPhase::Loading
        || state.details.phase == DetailsPhase::Loading
        || search_running(state)
        || (doubles_showing(state) && state.itgdb.phase == ItgdbPhase::Loading)
}

/// The right-hand readout: what this view is showing, in its own words.
pub(super) fn push_readout(actors: &mut Vec<Actor>, state: &State, w: f32) {
    let text = readout_text(state);
    if text.is_empty() {
        return;
    }
    actors.push(act!(text:
        font("miso"): settext(text):
        align(1.0, 0.5): xy(w - lo::LIST_X - 16.0, lo::FEAT_LABEL_Y): zoom(0.5):
        horizalign(right):
        diffuse(READOUT_RGBA[0], READOUT_RGBA[1], READOUT_RGBA[2], READOUT_RGBA[3]): z(Z_TEXT)
    ));
}

/// The original's branches, in the original's order -- first match wins.
pub(super) fn readout_text(state: &State) -> String {
    match tab(state) {
        Tab::Installed => crate::i18n::tr_fmt("ContentBrowser", "MessageInstalled", &[("arg0", &(state.installed.len()).to_string())]).to_string(),
        // The rip stage has its own heading, and nothing to count or page.
        Tab::Rip => String::new(),
        // Never a status here. The year view says it is indexing with the
        // progress bar beside this line, and a second indicator that flips
        // between "indexing..." and a count reads as a glitch rather than as
        // progress.
        Tab::Years => crate::i18n::tr_fmt("ContentBrowser", "MessagePacks", &[("arg0", &(commify(state.results.len())).to_string())]).to_string(),
        // The doubles view is not paged and has two counts, so it reports
        // neither here; its columns say how long they are themselves.
        Tab::Doubles if state.query.is_empty() => String::new(),
        // Nor the beginner list: it stops after a helping and waits to be
        // asked, so it has no page count worth reporting.
        Tab::Beginner if state.query.is_empty() => String::new(),
        _ if !state.query.is_empty() => {
            // The "+" is the only thing on screen that says more matched than
            // the search will show.
            let more = if search_capped(state) { "+" } else { "" };
            let still = if search_running(state) {
                spinner::ellipsis()
            } else {
                ""
            };
            crate::i18n::tr_fmt("ContentBrowser", "MessageMoreResultsForStill", &[("arg0", &(commify(state.results.len())).to_string()), ("more", &(more).to_string()), ("arg1", &format!("{:?}", state.query)), ("still", &(still).to_string())]).to_string()
        }
        _ if state.snapshot.phase == CatalogPhase::Loading => {
            crate::i18n::tr_fmt("ContentBrowser", "MessageLoading", &[("arg0", &(spinner::ellipsis()).to_string())]).to_string()
        }
        // Nor a count over skeleton rows, which is a count of what is not
        // on screen yet.
        _ if state.results.is_empty() || awaiting_order(state) => String::new(),
        _ => crate::i18n::tr_fmt("ContentBrowser", "MessagePagePacks", &[("arg0", &(list_page(state) + 1).to_string()), ("arg1", &(total_pages(state)).to_string()), ("arg2", &(commify(state.results.len())).to_string())]).to_string(),
    }
}

/// Groups of three from the right, as the original's `Commify`.
pub(in crate::screens::content_browser) fn commify(mut n: usize) -> String {
    const DIGITS: usize = usize::MAX.ilog10() as usize + 1;
    let mut bytes = [0; DIGITS + (DIGITS - 1) / 3];
    let mut start = bytes.len();
    let mut group = 0;
    loop {
        start -= 1;
        bytes[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
        group += 1;
        if group == 3 {
            start -= 1;
            bytes[start] = b',';
            group = 0;
        }
    }
    std::str::from_utf8(&bytes[start..])
        .expect("decimal digits and commas are ASCII")
        .to_owned()
}

// --- the search results band --------------------------------------------------

/// The heading band: what this view is, and what it is made of.
///
/// It stands where the featured grid would be, and its subtitle deliberately
/// overhangs the bottom of it -- which is why the list's tight top is
/// `FEAT_TOP + 63` rather than the band's own height.
pub(super) fn push_context_band(actors: &mut Vec<Actor>, state: &State, w: f32) {
    let accent = accent(state);
    let Some((title, blurb)) = band(state) else {
        return;
    };
    actors.push(act!(quad:
        align(0.0, 0.0): xy(lo::LIST_X, lo::BAND_Y): zoomto(w - 2.0 * lo::LIST_X, lo::BAND_H):
        diffuse(1.0, 1.0, 1.0, 0.05): z(Z_PANEL)
    ));
    actors.push(act!(text:
        font("wendy"): settext(super::localization::text(&title)):
        align(0.0, 0.5): xy(lo::BAND_TITLE_X, lo::BAND_TITLE_Y): zoom(0.42): horizalign(left):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
    ));

    // A search quotes the query; every other view states its rule and then
    // says how many packs matched it. Two spaces before the count, as the
    // original's format string has.
    let busy = band_busy(state) || search_running(state);
    let subtitle = if state.query.is_empty() {
        if busy && tab(state) == Tab::Beginner {
            // The count matters here: the walk reads about four packs for
            // every one it keeps, so "checking..." alone reads as stuck.
            crate::i18n::tr_fmt("ContentBrowser", "MessageBlurbCheckingPackOf", &[("blurb", &super::localization::text(&(blurb).to_string()).to_string()), ("arg0", &(state.beginner.checked.max(1)).to_string()), ("arg1", &(state.beginner.candidates.max(1)).to_string()), ("arg2", &(spinner::ellipsis()).to_string())]).to_string()
        } else if busy {
            crate::i18n::tr_fmt("ContentBrowser", "MessageBlurbCheckingPacks", &[("blurb", &super::localization::text(&(blurb).to_string()).to_string()), ("arg0", &(spinner::ellipsis()).to_string())]).to_string()
        } else {
            crate::i18n::tr_fmt("ContentBrowser", "MessageBlurbFound", &[("blurb", &super::localization::text(&(blurb).to_string()).to_string()), ("arg0", &(band_count(state)).to_string())]).to_string()
        }
    } else {
        format!("{:?} {}", state.query, super::localization::text(blurb))
    };
    actors.push(act!(text:
        font("miso"): settext(subtitle):
        align(0.0, 0.5): xy(lo::BAND_TITLE_X, lo::BAND_SUB_Y): zoom(0.55): horizalign(left):
        maxwidth(w - 2.0 * lo::LIST_X - 120.0):
        diffuse(0.78, 0.78, 0.78, 1.0): z(Z_TEXT)
    ));

    if busy {
        actors.push(spinner::accent_actor(
            w - lo::LIST_X - 34.0,
            lo::BAND_Y + lo::BAND_H * 0.5,
            32.0,
            Z_TEXT,
            accent,
        ));
    }
}

/// Whether the band's own view is still being assembled.
pub(super) fn band_busy(state: &State) -> bool {
    match tab(state) {
        // Reading a pack page per candidate, and saying so: this is the one
        // view that takes real time, and a bare spinner over a short list
        // looks like it has finished and found almost nothing.
        Tab::Beginner => state.beginner.phase == deadsync_online::beginner::BeginnerPhase::Loading,
        // Both doubles columns come from services rather than from the CSV,
        // so this view is not finished until both have landed.
        Tab::Doubles => {
            state.itgdb.phase == ItgdbPhase::Loading || state.details.phase == DetailsPhase::Loading
        }
        // Stamina and all-around wait for their set to be described, and say
        // they are checking rather than print a count of the undescribed set.
        _ => state.snapshot.phase == CatalogPhase::Loading || awaiting_order(state),
    }
}

// --- the year strip -----------------------------------------------------------

/// The year picker: a header, an index progress bar, and one chip per year
/// back to the floor plus an OLDER bucket.
///
/// The focus ring is drawn first so the chips land on top of it and it reads
/// as a border rather than as a box behind them.
pub(super) fn push_year_strip(actors: &mut Vec<Actor>, state: &State, w: f32) {
    let accent = accent(state);
    let indexing = year_indexing(state);
    let chip_w = lo::year_chip_w();
    let slots = lo::year_slots();
    let focused = state.zone == Zone::Years;

    actors.push(act!(text:
        font("miso"): settext(year_header(state)):
        align(0.0, 0.5): xy(lo::LIST_X, lo::FEAT_LABEL_Y): zoom(0.55): horizalign(left):
        maxwidth(w - 2.0 * lo::LIST_X - 200.0):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
    ));

    // The walk's progress, and never a full bar left sitting there afterwards:
    // a finished bar is furniture.
    //
    // It sits below the readout rather than beside it. The two were a couple
    // of pixels apart, which at this size reads as one of them being drawn on
    // top of the other.
    if indexing {
        let track_x = w - lo::LIST_X - 156.0;
        let track_y = lo::FEAT_LABEL_Y + 16.0;
        actors.push(act!(quad:
            align(0.0, 0.5): xy(track_x, track_y):
            zoomto(lo::YEAR_PROGRESS_W, lo::YEAR_PROGRESS_H):
            diffuse(1.0, 1.0, 1.0, 0.16): z(Z_PANEL)
        ));
        let fill = (lo::YEAR_PROGRESS_W * index_fraction(state)).max(1.0);
        actors.push(act!(quad:
            align(0.0, 0.5): xy(track_x, track_y): zoomto(fill, lo::YEAR_PROGRESS_H):
            diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_ROW_BG)
        ));
        actors.push(spinner::accent_actor(
            track_x - 14.0,
            track_y,
            18.0,
            Z_TEXT,
            accent,
        ));
    }

    if focused {
        let x = lo::year_chip_x(state.year_slot.min(slots - 1));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x - 2.0, lo::YEAR_CHIP_Y - 2.0):
            zoomto(chip_w + 4.0, lo::YEAR_CHIP_H + 4.0):
            diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_PANEL)
        ));
    }

    for slot in 0..slots {
        let x = lo::year_chip_x(slot);
        let selected = slot == state.year_slot;
        let plate = if selected {
            [
                accent[0],
                accent[1],
                accent[2],
                if focused { 0.5 } else { 0.3 },
            ]
        } else {
            [0.0, 0.0, 0.0, 0.55]
        };
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, lo::YEAR_CHIP_Y): zoomto(chip_w, lo::YEAR_CHIP_H):
            diffuse(plate[0], plate[1], plate[2], plate[3]): z(Z_ROW_BG)
        ));
        // Never accent-coloured: white on the picked chip, grey on the rest.
        let lit = if selected { 1.0 } else { 0.6 };
        actors.push(act!(text:
            font("wendy"): settext(year_label(slot)):
            align(0.5, 0.5): xy(x + chip_w * 0.5, lo::YEAR_CHIP_Y + lo::YEAR_CHIP_H * 0.5 - 1.0):
            zoom(0.42): horizalign(center): maxwidth(chip_w - 8.0):
            diffuse(lit, lit, lit, 1.0): z(Z_TEXT)
        ));
    }
}

/// The year view's own heading: which slice, and how much is in it.
///
/// Always the count. It used to swap to "building index..." whenever a request
/// was in flight, which -- once the view started fetching a page per round
/// trip -- meant the line rewrote itself several times a second while the
/// reader was trying to read it.
pub(super) fn year_header(state: &State) -> String {
    let slice = match year_at(state.year_slot) {
        Some(year) => crate::i18n::tr_fmt("ContentBrowser", "MessagePACKSADDEDTOSMOINYear", &[("year", &(year).to_string())]).to_string(),
        None => crate::i18n::tr_fmt("ContentBrowser", "MessagePACKSADDEDTOSMOBEFORE", &[("arg0", &(lo::YEAR_FLOOR).to_string())]).to_string(),
    };
    crate::i18n::tr_fmt("ContentBrowser", "MessageSlicePacks", &[("slice", &(slice).to_string()), ("arg0", &(commify(state.results.len())).to_string())]).to_string()
}

/// How far through the catalogue the details walk has got.
///
/// The walk publishes after every page, so this is real progress rather than a
/// guess: what has been indexed against what the catalogue says exists.
pub(super) fn index_fraction(state: &State) -> f32 {
    let total = state.snapshot.catalog.len();
    if total == 0 {
        return 0.0;
    }
    (state.details.by_id.len() as f32 / total as f32).clamp(0.0, 1.0)
}

// --- the featured grid --------------------------------------------------------

/// A heading, a plate, two rows of cards, and the page dots.
pub(super) fn push_featured(actors: &mut Vec<Actor>, state: &State, w: f32) {
    let accent = accent(state);
    let focused = state.zone == Zone::Featured;
    let panel_w = lo::feat_panel_w();
    let card_w = lo::feat_card_w();

    actors.push(act!(text:
        font("miso"): settext(super::localization::text(featured_heading(state))):
        align(0.0, 0.5): xy(lo::LIST_X, lo::FEAT_LABEL_Y): zoom(0.55): horizalign(left):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
    ));

    actors.push(act!(quad:
        align(0.0, 0.0): xy(lo::LIST_X, lo::FEAT_PANEL_Y): zoomto(panel_w, lo::FEAT_PANEL_H):
        diffuse(1.0, 1.0, 1.0, 0.04): z(Z_PANEL)
    ));

    for slot in 0..FEATURED_VISIBLE {
        let column = slot % lo::FEAT_COLS;
        let row = slot / lo::FEAT_COLS;
        let x = lo::LIST_X + lo::FEAT_PAD + column as f32 * (card_w + lo::FEAT_GAP);
        let y = lo::FEAT_TOP + row as f32 * (lo::FEAT_CARD_H + lo::FEAT_ROW_GAP);
        let card = state.featured_window + slot;
        let selected = focused && card == state.featured_index;

        let Some(index) = state.featured.get(card) else {
            // An empty slot still draws its plate, so the grid keeps its shape
            // while the catalogue is still arriving.
            actors.push(act!(quad:
                align(0.0, 0.0): xy(x, y): zoomto(card_w, lo::FEAT_CARD_H):
                diffuse(1.0, 1.0, 1.0, 0.045): z(Z_ROW_BG)
            ));
            continue;
        };
        let Some(pack) = state.snapshot.catalog.get(*index) else {
            continue;
        };

        if selected {
            actors.push(act!(quad:
                align(0.0, 0.0): xy(x - 2.0, y - 2.0):
                zoomto(card_w + 4.0, lo::FEAT_CARD_H + 4.0):
                diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_PANEL)
            ));
        }
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, y): zoomto(card_w, lo::FEAT_CARD_H):
            diffuse(1.0, 1.0, 1.0, 0.06): z(Z_ROW_BG)
        ));

        push_art_or_status(
            actors,
            state,
            pack.id,
            x,
            y,
            card_w,
            lo::FEAT_CARD_H,
            Z_ART,
            accent,
            banner_expected(state, pack.id),
        );
    }

    // Page dots, one per page of cards, centred under the grid.
    let pages = state.featured.len().div_ceil(FEATURED_VISIBLE).max(1);
    if pages > 1 {
        const SPACING: f32 = 13.0;
        let here = state.featured_window / FEATURED_VISIBLE;
        let x0 = w * 0.5 - (pages - 1) as f32 * SPACING * 0.5;
        for dot in 0..pages {
            let lit = dot == here;
            // Round, not square. The original's comment: square quads with a
            // slightly wider rectangle for the current page "reads as grit on
            // the screen rather than as an indicator" at five pixels across.
            let size = if lit { 7.0 } else { 5.0 };
            let rgba = if lit {
                [accent[0], accent[1], accent[2], 1.0]
            } else {
                [1.0, 1.0, 1.0, 0.28]
            };
            actors.push(act!(sprite("content_browser/dot.png"):
                align(0.5, 0.5): xy(x0 + dot as f32 * SPACING, lo::FEAT_RULE_Y):
                setsize(size, size):
                diffuse(rgba[0], rgba[1], rgba[2], rgba[3]): z(Z_TEXT)
            ));
        }
    }
}
