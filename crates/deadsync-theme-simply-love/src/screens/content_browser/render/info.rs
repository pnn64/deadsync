use super::*;

// --- the info pane ------------------------------------------------------------

/// The pane beside the list: the selected pack, larger.
pub(super) fn push_info_pane(actors: &mut Vec<Actor>, state: &State) {
    let accent = accent(state);
    let x = lo::pane_x();
    let w = lo::pane_w();
    let top = lo::list_top(grid_showing(state));
    // The pane ends where the list ends. It used to run to the bottom of the
    // content area, which left the list stopping short of it by half a row --
    // two panels side by side that disagreed about where the screen ends.
    let h = visible_rows() as f32 * lo::ROW_H - 3.0;
    let picked = if state.zone == Zone::Featured {
        focused_pack(state)
    } else {
        selected_pack(state)
    };
    let Some(pack) = picked else {
        return;
    };

    actors.push(act!(quad:
        align(0.0, 0.0): xy(x, top): zoomto(w, h):
        diffuse(1.0, 1.0, 1.0, 0.07): z(Z_PANEL)
    ));

    // The banner is height-limited for every aspect SMO publishes, so it draws
    // 62px tall centred 38px down the pane.
    push_art_or_status(
        actors,
        state,
        pack.id,
        x + 20.0,
        top + 7.0,
        w - 40.0,
        62.0,
        Z_ART,
        accent,
        banner_expected(state, pack.id),
    );

    actors.push(act!(text:
        font("miso"): settext(pack.name.clone()):
        align(0.5, 0.5): xy(x + w * 0.5, top + 84.0): zoom(0.7): maxwidth(w - 24.0):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_TEXT)
    ));

    for (line, text) in pane_lines(state, pack).into_iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        actors.push(act!(text:
            font("miso"): settext(text):
            align(0.5, 0.5): xy(x + w * 0.5, top + 96.0 + (line + 1) as f32 * 13.0):
            zoom(0.5): maxwidth(w - 24.0): horizalign(center):
            diffuse(0.75, 0.75, 0.75, 1.0): z(Z_TEXT)
        ));
    }

    push_pane_histogram(actors, state, pack, x, top, w, h);
}

/// The pane's five lines, in the original's order and wording. The separator
/// is three spaces, hyphen, three spaces -- wider than the row's.
pub(super) fn pane_lines(state: &State, pack: &PackInfo) -> [String; 5] {
    let details = details_for(state, pack);
    let page = page_for(state, pack);

    let mut songs = crate::i18n::tr_fmt("ContentBrowser", "MessageSongs", &[("arg0", &(pack.song_count).to_string())]).to_string();
    if let Some(charts) = page.and_then(|p| p.chart_count.as_deref()) {
        songs.push_str(crate::i18n::tr_fmt("ContentBrowser", "MessageChartsCharts", &[("charts", &(charts).to_string())]).to_string().as_str());
    }

    let mut size = format_bytes(pack.size_bytes);
    if let Some((low, high)) = page.and_then(deadsync_online::pack_page::PackPage::difficulty_span)
    {
        size.push_str(crate::i18n::tr_fmt("ContentBrowser", "MessageDifficultyLowHigh", &[("low", &(low).to_string()), ("high", &(high).to_string())]).to_string().as_str());
    }

    let added = details
        .and_then(|d| d.date_added.as_deref())
        .map(|date| crate::i18n::tr_fmt("ContentBrowser", "MessageAddedToSMOOn", &[("arg0", &(format_date(date, false)).to_string())]).to_string())
        .unwrap_or_default();

    let authors = match page {
        Some(page) if !page.authors.is_empty() => {
            let shown = page.authors.len().min(3);
            let mut names = page.authors[..shown].join(", ");
            if page.authors.len() > shown {
                names.push_str(", ...");
            }
            crate::i18n::tr_fmt("ContentBrowser", "MessageChartsByNames", &[("names", &(names).to_string())]).to_string()
        }
        Some(_) => String::new(),
        None if state.page.pack_id == pack.id => match state.page.phase {
            PagePhase::Loading => crate::i18n::tr_fmt("ContentBrowser", "MessageLoadingDetails", &[("arg0", &(spinner::ellipsis()).to_string())]).to_string(),
            PagePhase::Error => crate::i18n::tr("ContentBrowser", "MessageCouldNotLoadDetails").to_string(),
            PagePhase::Idle | PagePhase::Ready => String::new(),
        },
        None => String::new(),
    };

    let sync = crate::i18n::tr_fmt("ContentBrowser", "MessageSync", &[("arg0", &super::localization::text(smo_sync_of(pack).short()).to_string())]).to_string();

    [songs, size, added, authors, sync]
}

/// The pack page for this pack, when it happens to be the one being read.
pub(in crate::screens::content_browser) fn page_for<'a>(
    state: &'a State,
    pack: &PackInfo,
) -> Option<&'a deadsync_online::pack_page::PackPage> {
    if state.page.pack_id != pack.id {
        return None;
    }
    state.page.page.as_deref()
}

/// The pane's difficulty histogram, along its bottom.
pub(super) fn push_pane_histogram(
    actors: &mut Vec<Actor>,
    state: &State,
    pack: &PackInfo,
    x: f32,
    top: f32,
    w: f32,
    h: f32,
) {
    let Some(page) = page_for(state, pack) else {
        return;
    };
    if page.meter_counts.is_empty() {
        return;
    }
    const HIST_H: f32 = 42.0;
    let hist_w = w - 48.0;
    let baseline = top + h - 24.0;
    let max_count = page.meter_counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    let bars = page.meter_counts.len();
    let bar_w = ((hist_w / bars as f32).floor() - 2.0).max(2.0);
    let x0 = x + 24.0 + (hist_w - bars as f32 * (bar_w + 2.0)) * 0.5;

    for (index, count) in page.meter_counts.iter().enumerate() {
        let meter = page.meter_labels.get(index).copied().unwrap_or(1);
        let rgba = meter_color(meter);
        let height = (*count as f32 / max_count * HIST_H).max(2.0);
        let bar_x = x0 + index as f32 * (bar_w + 2.0);
        actors.push(act!(quad:
            align(0.0, 1.0): xy(bar_x, baseline): zoomto(bar_w, height):
            diffuse(rgba[0], rgba[1], rgba[2], 0.95): z(Z_ART)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(bar_x, baseline + 3.0): zoomto(bar_w, 3.0):
            diffuse(rgba[0], rgba[1], rgba[2], 1.0): z(Z_ART)
        ));
    }

    if let Some((low, high)) = page.difficulty_span() {
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr_fmt("ContentBrowser", "MessageChartsPerDifficultyLowHigh", &[("low", &(low).to_string()), ("high", &(high).to_string())]).to_string()):
            align(0.5, 0.5): xy(x + w * 0.5, baseline + 16.0): zoom(0.5): horizalign(center):
            maxwidth(w - 16.0):
            diffuse(0.6, 0.6, 0.6, 1.0): z(Z_TEXT)
        ));
    }
}

/// The theme's own difficulty ramp, bucketed the way the original buckets it.
pub(in crate::screens::content_browser) fn meter_color(meter: u32) -> [f32; 3] {
    const COLORS: [[f32; 3]; 7] = [
        [0.28, 0.76, 0.45],
        [0.40, 0.84, 0.38],
        [0.62, 0.88, 0.32],
        [0.94, 0.84, 0.28],
        [0.97, 0.60, 0.24],
        [0.95, 0.34, 0.30],
        [0.85, 0.20, 0.44],
    ];
    let bucket = match meter {
        0..=4 => 0,
        5..=8 => 1,
        9..=11 => 2,
        12..=13 => 3,
        14..=15 => 4,
        16..=17 => 5,
        _ => 6,
    };
    COLORS[bucket]
}

// --- shared helpers -----------------------------------------------------------

/// SMO writes absent values as "None", "null" or "n/a" rather than leaving the
/// column empty, and showing those verbatim reads like a bug.
pub(in crate::screens::content_browser) fn meaningful(value: &str) -> bool {
    let trimmed = value.trim();
    !(trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.eq_ignore_ascii_case("n/a"))
}

/// Draw artwork, or say what is happening instead.
///
/// Three states, and telling them apart is the whole point: it is here, it is
/// coming, or it is not coming. A row that draws the same spinner for the last
/// two spins forever on a banner that 404s.
#[allow(clippy::too_many_arguments)]
pub(in crate::screens::content_browser) fn push_art_or_status(
    actors: &mut Vec<Actor>,
    state: &State,
    key: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    z: i16,
    accent: [f32; 4],
    expected: bool,
) {
    if push_art_fitted(actors, key, x, y, w, h, z) {
        return;
    }
    // A spinner is a promise that something is coming. Nothing is coming for
    // a pack no service has given a URL for, and nothing more is coming for
    // one whose fetch is settled -- both get the placeholder.
    if !expected || banner_is_lost(state, key) {
        // The site's own placeholder, dim. It says "this pack has no picture",
        // which is the truth and is not a thing that changes.
        actors.push(act!(sprite("content_browser/nobanner.png"):
            align(0.5, 0.5): xy(x + w * 0.5, y + h * 0.5): setsize(h * 2.5, h):
            diffuse(1.0, 1.0, 1.0, 0.17): z(z)
        ));
        return;
    }
    actors.push(spinner::accent_actor(
        x + w * 0.5,
        y + h * 0.5,
        (h * 0.7).clamp(16.0, 36.0),
        z,
        accent,
    ));
}

/// Draw one piece of fetched artwork into a box, aspect preserved and centred.
///
/// Returns whether anything was drawn, so the caller can say what is happening
/// in the space instead.
pub(in crate::screens::content_browser) fn push_art_fitted(
    actors: &mut Vec<Actor>,
    key: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    z: i16,
) -> bool {
    let name = banner_key(key);
    // texture_dims is registered synchronously by queue_texture_upload, so this
    // answers true on the frame the art is queued -- before the GPU texture
    // exists. Drawing early is safe: a sprite with no texture yet is skipped.
    let Some(meta) = deadlib_assets::texture_dims(name.as_str()) else {
        return false;
    };
    let zoom = lo::fit_zoom(meta.w as f32, meta.h as f32, w, h);
    actors.push(banner::sprite(
        name,
        x + w * 0.5,
        y + h * 0.5,
        meta.w as f32 * zoom,
        meta.h as f32 * zoom,
        1.0,
        z,
    ));
    true
}

// --- the footer ---------------------------------------------------------------

pub(super) fn push_footer(actors: &mut Vec<Actor>, state: &State, w: f32) {
    actors.push(act!(text:
        font("miso"): settext(footer_hint(state)):
        align(0.5, 0.5): xy(w * 0.5, lo::VERSION_Y): zoom(0.5): horizalign(center):
        maxwidth(w - 160.0):
        diffuse(FOOTER_RGBA[0], FOOTER_RGBA[1], FOOTER_RGBA[2], FOOTER_RGBA[3]): z(Z_TEXT)
    ));
    // Centred, under the hint line.
    //
    // Both bottom corners belong to the engine's version watermark, and which
    // corner it takes is a setting -- so a credit anchored to either one
    // overlaps it for half the people who see it.
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("ContentBrowser", "PackDataCredit")):
        align(0.5, 0.5): xy(w * 0.5, lo::VERSION_Y + 14.0): zoom(lo::VERSION_ZOOM):
        horizalign(center):
        diffuse(0.55, 0.55, 0.55, 0.75): z(Z_TEXT)
    ));
}

/// What the keys do here, which is different in every zone -- and the reason
/// the navigation can afford to be unusual at all.
pub(super) fn footer_hint(state: &State) -> String {
    if three_key(state) {
        return three_key_footer(state);
    }
    let exit = if state.zone == Zone::Tabs {
        "BACK exit"
    } else if state.zone == Zone::Rip && state.rip.picking.is_some() {
        "BACK done"
    } else {
        "BACK back"
    };
    let body = match state.zone {
        Zone::Detail if state.song_menu.is_some() => "LEFT/RIGHT choose   START go",
        Zone::Detail if super::preview::chart_showing(state) => {
            "UP/DOWN difficulty   SELECT/START stop the preview"
        }
        Zone::Detail if super::preview::busy(state) => {
            "UP/DOWN songs   SELECT/START stop the preview"
        }
        Zone::Detail if state.detail_on_button => {
            "START download this pack   DOWN back to the songs"
        }
        // No song to act on: START is the pack's download, and SELECT asks
        // for a page that never came, in the original's DetailLost words.
        Zone::Detail if state.page.page.is_none() && state.page.phase == PagePhase::Error => {
            "SELECT try again   START download"
        }
        Zone::Detail
            if state
                .page
                .page
                .as_ref()
                .is_none_or(|page| page.songs.is_empty()) =>
        {
            "START download"
        }
        Zone::Detail => "UP/DOWN songs   LEFT/RIGHT page   SELECT preview   START song options",
        Zone::Tabs if tab(state) == Tab::Search => "LEFT/RIGHT views   START type a search",
        Zone::Tabs if tab(state) == Tab::Rip => "LEFT/RIGHT views   DOWN options",
        Zone::Rip => rip_render::footer(state),
        Zone::Tabs => "LEFT/RIGHT views   DOWN open   SELECT reload",
        Zone::Years => "LEFT/RIGHT year   DOWN packs   UP views   SELECT reload",
        Zone::Featured => "LEFT/RIGHT packs   START details   DOWN the list",
        Zone::DoublesPick => "LEFT/RIGHT list   DOWN open   UP views",
        Zone::DoublesRows => "UP/DOWN browse   LEFT/RIGHT page   START details",
        Zone::Installed => "UP/DOWN  LEFT/RIGHT browse   START sync   SELECT delete",
        Zone::List => "UP/DOWN browse   LEFT/RIGHT page   START details   SELECT reload",
    };
    format!("{}   {}", super::localization::text(body), super::localization::text(exit))
}

/// The footer on a cabinet with only the three dedicated menu buttons, where
/// LEFT and RIGHT step through everything and both together go back.
pub(super) fn three_key_footer(state: &State) -> String {
    let exit = if state.zone == Zone::Tabs {
        "LEFT+RIGHT exit"
    } else if state.zone == Zone::Rip && state.rip.prompt.is_some() {
        "LEFT+RIGHT cancel"
    } else if state.zone == Zone::Rip && (state.rip.picking.is_some() || state.rip.adjusting) {
        "LEFT+RIGHT done"
    } else {
        "LEFT+RIGHT back"
    };
    let body = match state.zone {
        Zone::Detail if state.song_menu.is_some() => "LEFT/RIGHT choose   START go",
        Zone::Detail if super::preview::chart_showing(state) => {
            "LEFT/RIGHT difficulty   START stop the preview"
        }
        Zone::Detail if super::preview::busy(state) => "LEFT/RIGHT songs   START stop the preview",
        Zone::Detail if state.detail_on_button => {
            "START download this pack   RIGHT back to the songs"
        }
        Zone::Detail
            if state
                .page
                .page
                .as_ref()
                .is_none_or(|page| page.songs.is_empty()) =>
        {
            "START download"
        }
        Zone::Detail => "LEFT/RIGHT songs   START song options",
        Zone::Tabs if tab(state) == Tab::Search => "LEFT/RIGHT views   START type a search",
        Zone::Tabs if tab(state) == Tab::Rip => "LEFT/RIGHT views   START options",
        Zone::Rip => rip_render::three_key_footer(state),
        Zone::Tabs => "LEFT/RIGHT views   START open",
        Zone::Years => "LEFT/RIGHT year   START packs",
        Zone::Featured => "LEFT/RIGHT packs   START details",
        Zone::DoublesPick => "LEFT/RIGHT list   START open",
        Zone::DoublesRows | Zone::List => "LEFT/RIGHT browse   START details",
        Zone::Installed => "LEFT/RIGHT browse   START sync",
    };
    format!(
        "{}   {}",
        super::localization::text(body),
        super::localization::text(exit)
    )
}

// --- transitions --------------------------------------------------------------

pub fn get_actors(state: &State, asset_manager: &dyn AssetView) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(lo::ROWS * 8 + 120);
    push_actors(&mut actors, state, asset_manager, Default::default());
    actors
}

/// A line's width in logical pixels at zoom 1, as the font will lay it out.
pub(in crate::screens::content_browser) fn text_width(asset_manager: &dyn AssetView, font: &str, text: &str) -> f32 {
    asset_manager.with_fonts(|all_fonts| {
        asset_manager
            .with_font(font, |measure| {
                deadlib_present::font::measure_line_width_logical(measure, text, all_fonts) as f32
            })
            .filter(|w| w.is_finite() && *w > 0.0)
            .unwrap_or(0.0)
    })
}

pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}

