//! Drawing, ported from the ITGmania Content Browser's own screen files.
//!
//! Draw order matters and is the original's: a full-screen scrim, the opaque
//! band along the bottom, the tab strip, whichever strip this tab puts under
//! it, the list, the info pane and the footer. Two things draw over all of
//! that and hide everything else while they do -- the detail page, and the
//! search prompt.

use crate::color;
use deadlib_assets::AssetView;
use deadlib_present::actors::{Actor, TextContent};
use deadsync_online::itgdb::ItgdbPhase;
use deadsync_online::pack_page::PagePhase;
use deadsync_online::popular_packs::PopularPhase;
use deadsync_online::smo_details::DetailsPhase;
use deadsync_online::stepmaniaonline::{CatalogPhase, InstallPhase, PackInfo};
use std::fmt::Write as _;

use super::chart_window;
use super::detail;
use super::layout as lo;
use super::localization;
use super::preview;
use super::rip;
use super::rip_render;
use super::spinner;
use super::state::{
    FEATURED_VISIBLE, ReloadPrompt, SmoSync, State, TABS, Tab, Zone, awaiting_order, band,
    band_count, band_showing, banner_expected, banner_is_lost, banner_key, beginner_building,
    beginner_showing, details_for, doubles_column, doubles_cursor, doubles_showing,
    featured_heading, focused_pack, grid_showing, install_for, installed_catalog_entry,
    installed_page, installed_pages, installed_showing, installed_smo_sync, is_installed,
    list_page, more_mark, rip_showing, row_count, search_capped, search_field_showing,
    search_running, selected_pack, smo_sync_of, tab, three_key, total_pages, typing_search,
    visible_rows, window_start, year_at, year_indexing, year_label, years_showing,
};
use super::sync_dialog::{self, PackCheck, SHIFT_MS, SyncAction, SyncDialog, SyncStep};
use crate::act;
use crate::screens::components::shared::{banner, transitions, visual_style_bg};
use deadsync_chart::song::SyncPref;

const TRANSITION_IN_DURATION: f32 = 0.4;
const TRANSITION_OUT_DURATION: f32 = 0.4;

// Draw order, back to front.
pub(super) const Z_SCRIM: i16 = 2;
pub(super) const Z_PANEL: i16 = 8;
pub(super) const Z_ROW_BG: i16 = 12;
pub(super) const Z_ART: i16 = 16;
pub(super) const Z_TEXT: i16 = 20;
pub(super) const Z_BADGE: i16 = 24;
const Z_MODAL_SCRIM: i16 = 80;
pub(super) const Z_MODAL_PANEL: i16 = 84;
pub(super) const Z_MODAL_TEXT: i16 = 90;
/// Just under the shared pack sync review, which draws at 1496 and up.
const Z_PACK_SYNC_SCRIM: i16 = 1490;

/// The original's greys, kept as named values because several are close and
/// swapping two of them is invisible in a diff and obvious on screen.
const RULE_RGBA: [f32; 4] = [1.0, 1.0, 1.0, 0.16];
pub(super) const META_RGBA: [f32; 4] = [0.6, 0.6, 0.6, 1.0];
const READOUT_RGBA: [f32; 4] = [0.62, 0.62, 0.62, 1.0];
const TAB_IDLE_LABEL: [f32; 4] = [0.62, 0.62, 0.62, 1.0];
const TAB_IDLE_ICON: [f32; 4] = [0.55, 0.55, 0.55, 1.0];
const TAB_FOCUS_INK: [f32; 4] = [0.08, 0.08, 0.08, 1.0];
const FOOTER_RGBA: [f32; 4] = [0.75, 0.75, 0.75, 1.0];
/// A finished download this session, versus a group that was already there.
pub(super) const INSTALLED_NOW: [f32; 4] = [0.4, 1.0, 0.4, 1.0];
const IN_LIBRARY: [f32; 4] = [0.45, 0.8, 0.45, 1.0];
pub(super) const ERROR_RGBA: [f32; 4] = [1.0, 0.4, 0.4, 1.0];

/// Simply Love's active colour, which is what the original accents with --
/// not a fixed blue.
pub(super) fn accent(state: &State) -> [f32; 4] {
    color::simply_love_rgba(state.active_color_index)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let w = lo::width();
    let h = lo::height();

    actors.reserve(lo::ROWS * 8 + 120);

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    // The scrim the whole browser sits on, then the opaque band the footer
    // lives against.
    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.66): z(Z_SCRIM)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, lo::CONTENT_BOT): zoomto(w, h - lo::CONTENT_BOT):
        diffuse(0.0, 0.0, 0.0, 1.0): z(Z_SCRIM)
    ));

    push_header(actors, w);

    // The original refuses to lay out below 700 wide rather than squashing:
    // the tab strip alone needs 851px and nothing here reflows.
    if lo::too_narrow() {
        push_too_narrow(actors, w, h);
        return;
    }

    // The detail page fills the screen, and everything else stands down.
    if state.zone == Zone::Detail {
        detail::push_page(actors, state);
        chart_window::push_window(actors, state, w);
        push_footer(actors, state, w);
        chart_window::push_song_menu(actors, state, w, h);
        return;
    }

    // So does a rip's text prompt, as the original hides the whole browser
    // behind its text entry screen.
    if rip_showing(state) && state.rip.prompt.is_some() {
        rip_render::push_prompt(actors, state, asset_manager, w, h);
        rip_render::push_toast(actors, state, w);
        return;
    }

    push_tabs(actors, state);
    push_readout(actors, state, w);

    if search_field_showing(state) {
        push_search_field(actors, state, asset_manager, w);
    } else if band_showing(state) {
        push_context_band(actors, state, w);
    } else if years_showing(state) {
        push_year_strip(actors, state, w);
    } else if grid_showing(state) {
        push_featured(actors, state, w);
    }

    if doubles_showing(state) {
        push_doubles(actors, state);
    } else if installed_showing(state) {
        push_installed(actors, state, w);
    } else if rip_showing(state) {
        rip_render::push_rip(actors, state, asset_manager, w, h);
    } else {
        push_list(actors, state);
        push_info_pane(actors, state);
    }
    push_footer(actors, state, w);

    // Over everything, because it is the only question on the screen while it
    // is up and the only thing any key will answer.
    if let Some(name) = state.removing.as_deref() {
        push_remove_confirm(actors, state, name, w, h);
    } else if let Some(dialog) = state.sync_dialog.as_ref() {
        push_sync_dialog(actors, state, dialog, w, h);
    } else if let Some(prompt) = state.reload_prompt.as_ref() {
        push_reload_dialog(actors, state, prompt, w, h);
    }

    // A refused rip or reset says why, over everything, as the original's
    // toast does.
    if rip_showing(state) {
        rip_render::push_toast(actors, state, w);
    }

    // DeadSync's pack sync review, over everything once a measure starts.
    if sync_dialog::overlay_visible(state) {
        actors.push(act!(quad:
            align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
            diffuse(0.0, 0.0, 0.0, 0.8): z(Z_PACK_SYNC_SCRIM)
        ));
        crate::screens::pack_sync::push_overlay(
            actors,
            &state.pack_sync_overlay,
            state.active_color_index,
            visual_policy.machine_font,
        );
    }
}

mod chrome;
mod info;
mod list;
mod modals;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "chrome_data_perf.rs"]
mod course_data_perf;

pub(super) use self::chrome::commify;
use self::chrome::{
    push_bordered, push_context_band, push_featured, push_header, push_readout,
    push_search_field, push_tabs, push_too_narrow, push_year_strip,
};
pub use self::info::{get_actors, in_transition, out_transition};
pub(super) use self::info::{meaningful, meter_color, page_for, push_art_or_status, text_width};
use self::info::{push_footer, push_info_pane};
#[cfg(test)]
use self::info::footer_hint;
pub(super) use self::list::{format_bytes, format_date};
use self::list::{push_doubles, push_installed, push_list};
use self::modals::{push_reload_dialog, push_remove_confirm, push_sync_dialog};
#[cfg(test)]
use self::modals::installed_counts;
