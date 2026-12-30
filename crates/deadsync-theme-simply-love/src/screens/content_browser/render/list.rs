use super::*;

// --- the pack list ------------------------------------------------------------

/// Where one row goes and how it is lit. The doubles columns hand different
/// values to the same drawing code, so the two lists cannot drift apart.
pub(super) struct RowPlacement {
    x: f32,
    y: f32,
    width: f32,
    art_cx: f32,
    art_w: f32,
    text_x: f32,
    selected: bool,
    /// Whether the cursor is actually in this list, as opposed to on a strip
    /// above it. The original dims the focus rather than dropping it.
    focused: bool,
    badges: bool,
}

/// Seven rows: art on the left, name and meta beside it, badges on the right.
pub(super) fn push_list(actors: &mut Vec<Actor>, state: &State) {
    let accent = accent(state);
    let list_w = lo::list_w();
    let top = lo::list_top(grid_showing(state));
    let rows = visible_rows();
    let list_focused = state.zone == Zone::List;
    let start = window_start(state);

    // The scrollbar sits behind the rows, 3px off the list's right edge.
    if row_count(state) > rows {
        let track_h = rows as f32 * lo::ROW_H - 3.0;
        let x = lo::LIST_X + list_w + 3.0;
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, top): zoomto(lo::SCROLL_W, track_h):
            diffuse(1.0, 1.0, 1.0, 0.10): z(Z_PANEL)
        ));
        let frac = rows as f32 / row_count(state) as f32;
        let thumb_h = (track_h * frac).max(14.0);
        let travel = track_h - thumb_h;
        let pages = total_pages(state).saturating_sub(1).max(1) as f32;
        let progress = (list_page(state) as f32 / pages).clamp(0.0, 1.0);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, top + travel * progress): zoomto(lo::SCROLL_W, thumb_h):
            diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_ROW_BG)
        ));
    }

    // Skeletons while the catalogue is coming, while it is here but cannot yet
    // be put in the right order, and while a search is bringing its passes in.
    let loading = (state.snapshot.phase == CatalogPhase::Loading && state.results.is_empty())
        || awaiting_order(state)
        || (search_running(state) && state.results.is_empty());
    // The search tab before anything is typed. Not a loading state but a
    // shape: it shows where results will appear, which an empty half-screen
    // does not. So it has no spinners -- nothing is coming until the reader
    // types, and a wheel would promise otherwise.
    let search_placeholder =
        search_field_showing(state) && state.query.is_empty() && state.results.is_empty();
    // A beginner list still being gathered fills its empty slots with
    // skeletons, as the original does, so a list that is still assembling
    // reads as working rather than as empty.
    let building = beginner_building(state);

    for slot in 0..rows {
        let y = top + slot as f32 * lo::ROW_H;

        if loading || search_placeholder {
            push_skeleton_row(
                actors,
                lo::LIST_X,
                y,
                list_w,
                lo::ROW_ART_CX,
                accent,
                !search_placeholder,
            );
            continue;
        }
        let Some(index) = state.results.get(start + slot) else {
            if building {
                push_skeleton_row(actors, lo::LIST_X, y, list_w, lo::ROW_ART_CX, accent, true);
            } else if slot == 0 {
                push_empty_state(actors, state, top);
            }
            continue;
        };
        let Some(pack) = state.snapshot.catalog.get(*index) else {
            continue;
        };

        push_row(
            actors,
            state,
            pack,
            &RowPlacement {
                x: lo::LIST_X,
                y,
                width: list_w,
                art_cx: lo::ROW_ART_CX,
                art_w: lo::ROW_ART_W,
                text_x: lo::ROW_TEXT_X,
                selected: start + slot == state.cursor,
                focused: list_focused,
                badges: true,
            },
            accent,
        );
    }

    // The end of a list with more to find, marked under its last row. Not
    // while skeletons still fill the page: they already say more is coming,
    // and the mark would land on top of one.
    let on_page = state.results.len().saturating_sub(start).min(rows);
    let page_filling = building && on_page < rows;
    // Under the empty-state line when there are no rows at all, rather than on
    // top of it.
    let rows_bottom = if on_page == 0 {
        top + lo::ROW_H + 14.0
    } else {
        top + on_page as f32 * lo::ROW_H
    };
    if !loading
        && !page_filling
        && let Some(finding) = more_mark(state)
    {
        push_more_mark(
            actors,
            rows_bottom,
            list_w,
            finding,
            three_key(state),
            accent,
        );
    }
}

pub(super) fn push_row(
    actors: &mut Vec<Actor>,
    state: &State,
    pack: &PackInfo,
    at: &RowPlacement,
    accent: [f32; 4],
) {
    let focus_alpha = if at.selected && at.focused {
        0.16
    } else if at.selected {
        0.09
    } else {
        0.05
    };
    actors.push(act!(quad:
        align(0.0, 0.0): xy(at.x, at.y): zoomto(at.width, lo::ROW_FOCUS_H):
        diffuse(1.0, 1.0, 1.0, focus_alpha): z(Z_ROW_BG)
    ));

    // Art, or the accent spinner standing in for it.
    let art_x = at.x + at.art_cx - at.art_w * 0.5;
    let art_y = at.y + lo::ROW_ART_CY - lo::ROW_ART_H * 0.5;
    push_art_or_status(
        actors,
        state,
        pack.id,
        art_x,
        art_y,
        at.art_w,
        lo::ROW_ART_H,
        Z_ART,
        accent,
        banner_expected(state, pack.id),
    );

    let reserve = if at.badges {
        lo::ROW_TEXT_RESERVE
    } else {
        at.text_x + 12.0
    };
    let text_w = (at.width - reserve).max(40.0);
    actors.push(act!(text:
        font("miso"): settext(pack.name.clone()):
        align(0.0, 0.5): xy(at.x + at.text_x, at.y + lo::ROW_NAME_Y):
        zoom(lo::ROW_NAME_ZOOM): maxwidth(text_w): horizalign(left):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_TEXT)
    ));

    let meta = meta_line(state, pack);
    if !meta.is_empty() {
        actors.push(act!(text:
            font("miso"): settext(meta):
            align(0.0, 0.5): xy(at.x + at.text_x, at.y + lo::ROW_META_Y):
            zoom(lo::ROW_META_ZOOM): maxwidth(text_w): horizalign(left):
            diffuse(META_RGBA[0], META_RGBA[1], META_RGBA[2], META_RGBA[3]): z(Z_TEXT)
        ));
    }

    if at.badges {
        push_type_badge(actors, state, pack, at.width, at.y);
    }
    push_status_badge(actors, state, pack, at.x + at.width, at.y);
}

/// The mark under a list's last row that says there is more to find.
///
/// The original's three states in one spot: "more" with the down arrow while
/// a press would fetch another helping, "finding more" while one is being
/// gathered, and nothing once the list is complete. `rows_bottom` is where the
/// last drawn row ends. A three-key cabinet's arrow is RIGHT, which is its
/// DOWN.
pub(super) fn push_more_mark(
    actors: &mut Vec<Actor>,
    rows_bottom: f32,
    list_w: f32,
    finding: bool,
    three_key: bool,
    accent: [f32; 4],
) {
    let (label, rgba) = if finding {
        (
            crate::i18n::tr_fmt("ContentBrowser", "MessageFindingMore", &[("arg0", &(spinner::ellipsis()).to_string())]).to_string(),
            [0.6, 0.6, 0.6, 1.0],
        )
    } else {
        (
            crate::i18n::tr(
                "ContentBrowser",
                if three_key {
                    "MessageMENURIGHTMore"
                } else {
                    "MessageMENUDOWNMore"
                },
            )
            .to_string(),
            [accent[0], accent[1], accent[2], 1.0],
        )
    };
    actors.push(act!(text:
        font("miso"): settext(label):
        align(0.5, 0.5): xy(lo::LIST_X + list_w * 0.5, rows_bottom + lo::MORE_MARK_DY):
        zoom(0.5): horizalign(center):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]): z(Z_TEXT)
    ));
}

/// Nothing to show, and why. An empty list with no explanation is the one
/// thing a marketplace must never be.
pub(super) fn push_empty_state(actors: &mut Vec<Actor>, state: &State, top: f32) {
    let accent = accent(state);
    if state.snapshot.phase == CatalogPhase::Loading {
        spinner::with_label(
            actors,
            lo::LIST_X + 20.0,
            top + lo::ROW_H,
            spinner::SMALL_PX,
            "loading the catalogue",
            Z_TEXT,
            accent,
        );
        return;
    }
    if state.snapshot.phase == CatalogPhase::Error {
        let message = state
            .snapshot
            .message
            .clone()
            .unwrap_or_else(|| crate::i18n::tr("ContentBrowser", "MessageCouldNotReachStepmaniaonlineNet").to_string());
        actors.push(act!(text:
            font("miso"): settext(message):
            align(0.0, 0.5): xy(lo::LIST_X, top + lo::ROW_H): zoom(0.55):
            maxwidth(lo::list_w()): horizalign(left):
            diffuse(ERROR_RGBA[0], ERROR_RGBA[1], ERROR_RGBA[2], ERROR_RGBA[3]): z(Z_TEXT)
        ));
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("ContentBrowser", "RetryHint")):
            align(0.0, 0.5): xy(lo::LIST_X, top + lo::ROW_H + 22.0): zoom(0.5): horizalign(left):
            diffuse(1.0, 1.0, 1.0, 0.5): z(Z_TEXT)
        ));
        return;
    }
    // A search still bringing its passes in is not an empty answer yet, and
    // saying so is the difference between "no results" and "not finished".
    if search_running(state) {
        spinner::with_label(
            actors,
            lo::LIST_X + 20.0,
            top + lo::ROW_H,
            spinner::SMALL_PX,
            "searching names, charters and songs",
            Z_TEXT,
            accent,
        );
        return;
    }
    // A view that is genuinely empty, in its own words -- except the beginner
    // list when the popularity list it walks never arrived. "None found"
    // would be a claim about packs; this is a failure to ask.
    let message = if beginner_showing(state) && state.popular.phase == PopularPhase::Error {
        "could not load the popular packs to look through"
    } else if beginner_showing(state) && state.can_load_more {
        // A helping that found nothing is not an answer about packs: it may
        // be that every page it read failed. The mark under this asks again.
        "none found in the packs checked so far"
    } else if state.query.is_empty() {
        tab(state).empty_message()
    } else {
        "nothing matches that search"
    };
    actors.push(act!(text:
        font("miso"): settext(super::localization::text(&message)):
        align(0.0, 0.5): xy(lo::LIST_X, top + lo::ROW_H): zoom(0.55): horizalign(left):
        diffuse(1.0, 1.0, 1.0, 0.55): z(Z_TEXT)
    ));
}

/// A row that has no data yet: the plate, two bars where the name and the meta
/// line will be, and -- when something really is on its way -- the spinner
/// that says so.
pub(super) fn push_skeleton_row(
    actors: &mut Vec<Actor>,
    x: f32,
    y: f32,
    width: f32,
    art_cx: f32,
    accent: [f32; 4],
    coming: bool,
) {
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x, y): zoomto(width, lo::ROW_FOCUS_H):
        diffuse(1.0, 1.0, 1.0, 0.045): z(Z_ROW_BG)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x + 76.0, y + 10.0): zoomto(width / 3.0, 6.0):
        diffuse(1.0, 1.0, 1.0, 0.07): z(Z_ART)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0): xy(x + 76.0, y + 22.0): zoomto(width / 6.0, 4.0):
        diffuse(1.0, 1.0, 1.0, 0.05): z(Z_ART)
    ));
    if coming {
        actors.push(spinner::accent_actor(
            x + art_cx,
            y + lo::ROW_ART_CY,
            22.0,
            Z_ART,
            accent,
        ));
    }
}

/// `78 songs  -  640.5 MB  -  added Mar 14, 2026`, with any part absent.
/// Two spaces, hyphen, two spaces -- the original's separator.
pub(super) fn meta_line(state: &State, pack: &PackInfo) -> String {
    let bytes = format_bytes(pack.size_bytes);
    let date = details_for(state, pack)
        .and_then(|details| details.date_added.as_deref())
        .map(|date| format_date(date, true));
    let why = state.search_why.get(&pack.id);
    let song_len = if pack.song_count > 0 {
        pack.song_count.ilog10() as usize + 1 + " songs  -  ".len()
    } else {
        0
    };
    let mut line = String::with_capacity(
        song_len
            + bytes.len()
            + date
                .as_ref()
                .map_or(0, |date| date.len() + "  -  added ".len())
            + why.map_or(0, |why| why.len() + "  -  ".len()),
    );
    if pack.song_count > 0 {
        write!(line, "{}", crate::i18n::tr_fmt("ContentBrowser", "MessageSongse409b6", &[("arg0", &(pack.song_count).to_string())]).to_string()).expect("writing to String cannot fail");
    }
    line.push_str(&bytes);
    if let Some(date) = date {
        line.push(' ');
        line.push_str(&crate::i18n::tr_fmt("ContentBrowser", "MessageAdded7e1639", &[("arg0", &date)]));
    }
    // Keep an empty explanation's separator too, just as the joined fields did.
    if let Some(why) = why {
        line.push_str("  -  ");
        line.push_str(why);
    }
    line
}

/// `2026-03-14` as `March 14, 2026`, or `Mar 14, 2026` in short form.
///
/// Anything that is not an ISO date is handed back untouched, because the only
/// other thing it can be is a date the site already formatted.
pub(in crate::screens::content_browser) fn format_date(iso: &str, short: bool) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = iso.split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return iso.to_owned();
    };
    let (Ok(month), Ok(day)) = (month.parse::<usize>(), day.parse::<u32>()) else {
        return iso.to_owned();
    };
    let Some(name) = MONTHS.get(month.wrapping_sub(1)) else {
        return iso.to_owned();
    };
    let name = if short { &name[..3] } else { name };
    crate::i18n::tr_fmt("ContentBrowser", "MessageNameDayYear", &[("name", &super::localization::text(&(name).to_string()).to_string()), ("day", &(day).to_string()), ("year", &(year).to_string())]).to_string()
}

/// The original's `FormatBytes`: two decimals for GB, one for MB.
pub(in crate::screens::content_browser) fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        crate::i18n::tr_fmt("ContentBrowser", "Message2GB", &[("arg0", &format!("{:.2}", bytes / GB))]).to_string()
    } else if bytes >= MB {
        crate::i18n::tr_fmt("ContentBrowser", "Message1MB", &[("arg0", &format!("{:.1}", bytes / MB))]).to_string()
    } else {
        crate::i18n::tr_fmt("ContentBrowser", "Message0KB", &[("arg0", &format!("{:.0}", bytes / 1024.0))]).to_string()
    }
}

/// The badge left of the status: which tab this row would otherwise have been
/// found under.
///
/// It reports the catalogue's **pack type**, never its substyle. A search
/// draws results from every tab at once, so every row says where it belongs;
/// outside a search the tab already implies the type, so only the two that it
/// does not -- a mixed pad/keyboard pack and a DDR pack -- say anything.
///
/// Substyle deliberately does not appear here. The catalogue tags packs
/// "stamina" or "technical" on the uploader's say-so, and printing that beside
/// a search result reads as a claim the browser is making about the pack.
pub(super) fn push_type_badge(actors: &mut Vec<Actor>, state: &State, pack: &PackInfo, list_w: f32, y: f32) {
    const KEYBOARD_INK: [f32; 4] = [0.55, 0.72, 1.0, 1.0];
    const DDR_INK: [f32; 4] = [1.0, 0.72, 0.35, 1.0];
    const PAD_INK: [f32; 4] = [0.55, 0.55, 0.55, 1.0];

    let kind = pack.pack_type.as_deref().map(str::trim).unwrap_or_default();
    let (text, rgba) = if kind.eq_ignore_ascii_case("mixed") {
        ("PAD+KEY", KEYBOARD_INK)
    } else if kind.eq_ignore_ascii_case("ddr") {
        ("DDR", DDR_INK)
    } else if state.query.is_empty() {
        return;
    } else if kind.eq_ignore_ascii_case("keyboard") {
        ("KEY", KEYBOARD_INK)
    } else {
        ("PAD", PAD_INK)
    };

    actors.push(act!(text:
        font("miso"): settext(super::localization::text(text)):
        align(0.0, 0.5):
        xy(lo::LIST_X + list_w - lo::ROW_TYPE_BADGE_INSET, y + lo::ROW_BADGE_Y):
        zoom(0.5): maxwidth(40.0): horizalign(left):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]): z(Z_BADGE)
    ));
}

/// The right-hand badge: what the download queue or the library says.
pub(in crate::screens::content_browser) fn push_status_badge(
    actors: &mut Vec<Actor>,
    state: &State,
    pack: &PackInfo,
    right: f32,
    y: f32,
) {
    let accent = accent(state);
    let (text, rgba) = if let Some(install) = install_for(state, pack) {
        match install.phase {
            InstallPhase::Queued => (TextContent::Shared(super::localization::text("queued")), META_RGBA),
            InstallPhase::Downloading => {
                let pct = if install.total_bytes > 0 {
                    (install.downloaded_bytes as f64 / install.total_bytes as f64 * 100.0) as u32
                } else {
                    0
                };
                (
                    TextContent::inline_format(format_args!("{pct}%"))
                        .expect("a u32 percentage fits inline text"),
                    accent,
                )
            }
            InstallPhase::Extracting => (TextContent::Shared(super::localization::text("Installing")), accent),
            InstallPhase::Installed => (TextContent::Shared(super::localization::text("Installed")), INSTALLED_NOW),
            InstallPhase::Error => (TextContent::Shared(super::localization::text("Error")), ERROR_RGBA),
        }
    } else if is_installed(state, pack) {
        (TextContent::Shared(super::localization::text("In Library")), IN_LIBRARY)
    } else {
        return;
    };

    actors.push(act!(text:
        font("miso"): settext(text):
        align(1.0, 0.5): xy(right - lo::ROW_STATUS_BADGE_INSET, y + lo::ROW_BADGE_Y):
        zoom(0.5): horizalign(right):
        diffuse(rgba[0], rgba[1], rgba[2], rgba[3]): z(Z_BADGE)
    ));
}

// --- the doubles view ---------------------------------------------------------

/// Two columns side by side.
///
/// A pack built for doubles and a pack with four doubles charts buried in it
/// are two different things to go looking for, so each gets a column rather
/// than one list with a seam in it the reader has to find.
pub(super) fn push_doubles(actors: &mut Vec<Actor>, state: &State) {
    let accent = accent(state);
    let width = lo::dbl_w();
    let top = lo::dbl_top();
    let in_rows = state.zone == Zone::DoublesRows;
    let here = doubles_cursor(state);

    for column in 0..2usize {
        let x = lo::dbl_x(column);
        let list = doubles_column(state, column);
        let picked = column == state.doubles_column;

        // The picker's focus is the whole column lit as one thing, so "you are
        // choosing between two lists" is something the screen says rather than
        // something the reader has to deduce from a cursor.
        if picked && !in_rows {
            actors.push(act!(quad:
                align(0.0, 0.0): xy(x - 4.0, lo::LIST_TOP_TIGHT):
                zoomto(width + 8.0, lo::DBL_HEAD + lo::DBL_ROWS as f32 * lo::ROW_H):
                diffuse(accent[0], accent[1], accent[2], 0.10): z(Z_PANEL)
            ));
        }

        let head = if column == 0 {
            "MADE FOR DOUBLES"
        } else {
            "SOME DOUBLES"
        };
        let heading = if list.is_empty() {
            head.to_owned()
        } else {
            format!("{head}   {}", list.len())
        };
        let head_rgba = if picked { accent } else { [0.6, 0.6, 0.6, 1.0] };
        actors.push(act!(text:
            font("miso"): settext(heading):
            align(0.0, 0.5): xy(x, lo::LIST_TOP_TIGHT + 7.0): zoom(0.5): horizalign(left):
            maxwidth(width - 8.0):
            diffuse(head_rgba[0], head_rgba[1], head_rgba[2], head_rgba[3]): z(Z_TEXT)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, lo::LIST_TOP_TIGHT + 15.0): zoomto(width, 1.0):
            diffuse(1.0, 1.0, 1.0, 0.13): z(Z_TEXT)
        ));

        // Each column is still coming on its own terms: the curated list is
        // complete the moment itgdb answers, while the candidates are not done
        // until the details walk is. One spinner for the whole tab left a
        // finished column looking busy.
        let building = if column == 0 {
            state.itgdb.phase == ItgdbPhase::Loading || state.doubles_left_waiting
        } else {
            state.details.phase == DetailsPhase::Loading
        };

        for slot in 0..lo::DBL_ROWS {
            let y = top + slot as f32 * lo::ROW_H;
            let at = state.doubles_window[column] + slot;
            let Some(index) = list.get(at) else {
                if building {
                    push_skeleton_row(actors, x, y, width, lo::DBL_ART_CX, accent, true);
                }
                continue;
            };
            let Some(pack) = state.snapshot.catalog.get(*index) else {
                continue;
            };
            push_row(
                actors,
                state,
                pack,
                &RowPlacement {
                    x,
                    y,
                    width,
                    art_cx: lo::DBL_ART_CX,
                    art_w: lo::DBL_ART_W,
                    text_x: lo::DBL_TEXT_X,
                    selected: picked && at == here,
                    focused: in_rows,
                    badges: false,
                },
                accent,
            );
        }

        // What a column says when it has nothing in it and nothing coming.
        if list.is_empty() && !building {
            let message = if column == 0 && state.itgdb.phase == ItgdbPhase::Error {
                "itgdb.net could not be reached, so this list is unavailable."
            } else {
                "Nothing here."
            };
            actors.push(act!(text:
                font("miso"): settext(super::localization::text(&message)):
                align(0.0, 0.5): xy(x + 4.0, top + 14.0): zoom(0.5): horizalign(left):
                maxwidth(width - 12.0):
                diffuse(0.55, 0.55, 0.55, 1.0): z(Z_TEXT)
            ));
        }

        // One scrollbar per column, 5px off its right edge.
        if list.len() > lo::DBL_ROWS {
            let track_h = lo::DBL_ROWS as f32 * lo::ROW_H - 8.0;
            let frac = lo::DBL_ROWS as f32 / list.len() as f32;
            let thumb_h = (track_h * frac).max(14.0);
            let span = (list.len() - lo::DBL_ROWS) as f32;
            let progress = (state.doubles_window[column] as f32 / span).clamp(0.0, 1.0);
            actors.push(act!(quad:
                align(0.0, 0.0): xy(x + width + 5.0, top): zoomto(lo::SCROLL_W, track_h):
                diffuse(1.0, 1.0, 1.0, 0.10): z(Z_PANEL)
            ));
            actors.push(act!(quad:
                align(0.0, 0.0): xy(x + width + 5.0, top + (track_h - thumb_h) * progress):
                zoomto(lo::SCROLL_W, thumb_h):
                diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_ROW_BG)
            ));
        }
    }
}

// --- the library grid ---------------------------------------------------------

/// What is already in the library: two columns of eleven, paged.
///
/// A list would waste half the screen on packs whose names are short, and the
/// library is the one view where somebody is looking for a name they already
/// know rather than reading rows -- so it fits twenty-two on a page instead of
/// seven, and orders them alphabetically.
pub(super) fn push_installed(actors: &mut Vec<Actor>, state: &State, w: f32) {
    let accent = accent(state);
    let cell_w = lo::inst_w();
    let focused = state.zone == Zone::Installed;
    let window = installed_page(state) * lo::INST_ROWS;

    let mut heading = crate::i18n::tr_fmt("ContentBrowser", "MessagePACKSINYOURLIBRARY", &[("arg0", &(state.installed.len()).to_string())]).to_string();
    if state.installed.len() > lo::INST_ROWS {
        heading.push_str(
            crate::i18n::tr_fmt("ContentBrowser", "MessagePAGE", &[("arg0", &(installed_page(state) + 1).to_string()), ("arg1", &(installed_pages(state)).to_string())]).to_string()
            .as_str(),
        );
    }
    actors.push(act!(text:
        font("miso"): settext(heading):
        align(0.0, 0.5): xy(lo::LIST_X, lo::FEAT_LABEL_Y): zoom(0.55): horizalign(left):
        maxwidth(w - 2.0 * lo::LIST_X - 200.0):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_TEXT)
    ));

    if state.installed.is_empty() {
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("ContentBrowser", "NoInstalledPacks")):
            align(0.5, 0.5): xy(w * 0.5, lo::INST_TOP + 60.0): zoom(0.6): horizalign(center):
            diffuse(0.7, 0.7, 0.7, 1.0): z(Z_TEXT)
        ));
        return;
    }

    for slot in 0..lo::INST_ROWS {
        let column = slot / lo::INST_PER_COL;
        let row = slot % lo::INST_PER_COL;
        let x = lo::inst_x(column);
        let y = lo::inst_y(row);
        let Some(entry) = state.installed.get(window + slot) else {
            continue;
        };
        let selected = window + slot == state.installed_cursor;

        // Alternating plates rather than a flat field: twenty-two rows of the
        // same colour is a wall, and the cursor has to be findable in it.
        let plate = if selected && focused {
            [accent[0], accent[1], accent[2], 0.30]
        } else if selected {
            [accent[0], accent[1], accent[2], 0.14]
        } else if slot.is_multiple_of(2) {
            [0.0, 0.0, 0.0, 0.34]
        } else {
            [0.0, 0.0, 0.0, 0.5]
        };
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, y): zoomto(cell_w, lo::INST_ROW_H - 4.0):
            diffuse(plate[0], plate[1], plate[2], plate[3]): z(Z_ROW_BG)
        ));

        // The pack is on this machine and so is its artwork. Nothing here goes
        // to the network and nothing spins.
        //
        // Pushed unconditionally rather than gated on the texture already
        // being loaded: drawing the sprite is what asks for it. Checking
        // `texture_dims` first meant the answer was always no, because nothing
        // had asked -- so the grid drew no artwork at all, ever.
        let known = installed_catalog_entry(state, entry);
        let art_h = lo::INST_ROW_H - 8.0;
        let art_cx = x + lo::INST_ART_CX;
        let art_cy = y + 2.0 + art_h * 0.5;
        match entry.banner.as_deref() {
            Some(key) => actors.push(banner::cover_sprite(
                key.to_owned(),
                art_cx,
                art_cy,
                lo::INST_ART_W,
                art_h,
                1.0,
                Z_ART,
            )),
            None => actors.push(act!(sprite("content_browser/nobanner.png"):
                align(0.5, 0.5): xy(art_cx, art_cy):
                setsize(art_h * 2.5, art_h):
                diffuse(1.0, 1.0, 1.0, 0.17): z(Z_ART)
            )),
        }

        let text_w = cell_w - lo::INST_TEXT_X - 96.0;
        actors.push(act!(text:
            font("miso"): settext(entry.name.clone()):
            align(0.0, 0.5): xy(x + lo::INST_TEXT_X, y + 8.0): zoom(0.55): horizalign(left):
            maxwidth(text_w):
            diffuse(1.0, 1.0, 1.0, 1.0): z(Z_TEXT)
        ));

        // What the game knows for certain, then what the catalogue adds.
        let mut detail = crate::i18n::tr_fmt("ContentBrowser", "MessageSongs", &[("arg0", &(entry.songs).to_string())]).to_string();
        if let Some(pack) = known {
            detail.push_str(format!("  -  {}", format_bytes(pack.size_bytes)).as_str());
            if let Some(date) = details_for(state, pack).and_then(|d| d.date_added.as_deref()) {
                detail.push_str(crate::i18n::tr_fmt("ContentBrowser", "MessageAdded7e1639", &[("arg0", &(format_date(date, true)).to_string())]).to_string().as_str());
            }
        }
        actors.push(act!(text:
            font("miso"): settext(detail):
            align(0.0, 0.5): xy(x + lo::INST_TEXT_X, y + 20.0): zoom(0.42): horizalign(left):
            maxwidth(text_w):
            diffuse(META_RGBA[0], META_RGBA[1], META_RGBA[2], META_RGBA[3]): z(Z_TEXT)
        ));

        // What this pack's own Pack.ini says about its sync -- the thing START
        // edits. Spelled out rather than abbreviated: "ITG" alone in a corner
        // is a word, not a statement, and a reader has no way to tell whether
        // it is a label, a genre or a warning.
        let (chip, chip_rgba) = match entry.sync {
            SyncPref::Itg => ("sync: ITG", [0.97, 0.78, 0.30, 1.0]),
            SyncPref::Null => ("sync: NULL", [0.40, 0.85, 0.45, 1.0]),
            SyncPref::Default => ("sync: not set", [0.45, 0.45, 0.45, 1.0]),
        };
        actors.push(act!(text:
            font("miso"): settext(super::localization::text(chip)):
            align(1.0, 0.5): xy(x + cell_w - 10.0, y + 20.0): zoom(0.4): horizalign(right):
            diffuse(chip_rgba[0], chip_rgba[1], chip_rgba[2], chip_rgba[3]): z(Z_BADGE)
        ));
    }

    // What the last delete did. Kept on screen rather than flashed, because a
    // partial delete is the case worth reading.
    if let Some(note) = state.remove_result.as_deref() {
        actors.push(act!(text:
            font("miso"): settext(super::localization::text(note)):
            align(1.0, 0.5): xy(w - lo::LIST_X - 16.0, lo::FEAT_LABEL_Y + 14.0): zoom(0.45):
            horizalign(right): maxwidth(w * 0.5):
            diffuse(0.8, 0.8, 0.8, 1.0): z(Z_TEXT)
        ));
    }

    // One scrollbar for the whole grid, off the right of the second column.
    if state.installed.len() > lo::INST_ROWS {
        let track_h = lo::INST_PER_COL as f32 * lo::INST_ROW_H - 4.0;
        let x = lo::inst_x(lo::INST_COLS - 1) + cell_w + 5.0;
        let frac = lo::INST_ROWS as f32 / state.installed.len() as f32;
        let thumb = (track_h * frac).max(14.0);
        let pages = installed_pages(state).saturating_sub(1).max(1) as f32;
        let progress = (installed_page(state) as f32 / pages).clamp(0.0, 1.0);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, lo::INST_TOP): zoomto(lo::SCROLL_W, track_h):
            diffuse(1.0, 1.0, 1.0, 0.10): z(Z_PANEL)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(x, lo::INST_TOP + (track_h - thumb) * progress):
            zoomto(lo::SCROLL_W, thumb):
            diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_ROW_BG)
        ));
    }
}
