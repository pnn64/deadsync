use super::*;

/// The original's reload dialog: what this session added, and whether to
/// rescan the library now so it shows up in the song wheel.
pub(super) fn push_reload_dialog(
    actors: &mut Vec<Actor>,
    state: &State,
    prompt: &ReloadPrompt,
    w: f32,
    h: f32,
) {
    const CHOICE_W: f32 = 180.0;
    const CHOICE_H: f32 = 30.0;
    let accent = accent(state);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let panel_w = (w * 0.62).min(520.0);
    let panel_h = 150.0;

    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.62): z(Z_MODAL_SCRIM)
    ));
    push_bordered(
        actors,
        cx,
        cy,
        panel_w,
        panel_h,
        [0.05, 0.05, 0.07, 1.0],
        Z_MODAL_PANEL,
    );
    // The original's words for what changed: it said "New Packs Installed"
    // over a single song, because it only ever knew that something had.
    let (packs, booster_songs) = installed_counts(state);
    let songs = super::preview::songs_added(state) + booster_songs;
    let title = if packs == 0 && songs > 0 {
        "NEW SONGS INSTALLED"
    } else {
        "NEW CONTENT INSTALLED"
    };
    actors.push(act!(text:
        font("wendy"): settext(super::localization::text(&title)):
        align(0.5, 0.5): xy(cx, cy - 50.0): zoom(0.5): horizalign(center):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_MODAL_TEXT)
    ));

    if prompt.reloading {
        let line = match prompt.progress.as_ref() {
            Some((done, total, pack)) => crate::i18n::tr_fmt("ContentBrowser", "MessageDoneOfTotalSongsPack", &[("done", &(done).to_string()), ("total", &(total).to_string()), ("pack", &(pack).to_string())]).to_string(),
            None => crate::i18n::tr("ContentBrowser", "MessageStarting").to_string(),
        };
        spinner::with_label(
            actors,
            cx - 70.0,
            cy - 10.0,
            spinner::SMALL_PX,
            "Reloading songs",
            Z_MODAL_TEXT,
            accent,
        );
        actors.push(act!(text:
            font("miso"): settext(line):
            align(0.5, 0.5): xy(cx, cy + 22.0): zoom(0.5): horizalign(center):
            maxwidth(panel_w - 40.0):
            diffuse(0.75, 0.75, 0.75, 1.0): z(Z_MODAL_TEXT)
        ));
        return;
    }

    let what = if packs == 0 && songs > 0 {
        "song"
    } else {
        "content"
    };
    let pack_word = if packs == 1 { "pack" } else { "packs" };
    let song_word = if songs == 1 { "song" } else { "songs" };
    let added = match (packs, songs) {
        (0, 0) => crate::i18n::tr("ContentBrowser", "MessageLibraryChanged").to_string(),
        (0, _) => crate::i18n::tr_fmt("ContentBrowser", "MessageSongsSongWordAdded", &[("songs", &(songs).to_string()), ("song_word", &super::localization::text(&(song_word).to_string()).to_string())]).to_string(),
        (_, 0) => crate::i18n::tr_fmt("ContentBrowser", "MessagePacksPackWordAdded", &[("packs", &(packs).to_string()), ("pack_word", &super::localization::text(&(pack_word).to_string()).to_string())]).to_string(),
        _ => crate::i18n::tr_fmt("ContentBrowser", "MessagePacksPackWordAndSongsSongWordAdded", &[("packs", &(packs).to_string()), ("pack_word", &super::localization::text(&(pack_word).to_string()).to_string()), ("songs", &(songs).to_string()), ("song_word", &super::localization::text(&(song_word).to_string()).to_string())]).to_string(),
    };
    actors.push(act!(text:
        font("miso"): settext(added):
        align(0.5, 0.5): xy(cx, cy - 26.0): zoom(0.6): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_MODAL_TEXT)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr_fmt("ContentBrowser", "MessageReloadSongsNowSoTheNewWhatShowsUp", &[("what", &super::localization::text(&(what).to_string()).to_string())]).to_string()):
        align(0.5, 0.5): xy(cx, cy - 8.0): zoom(0.5): horizalign(center):
        maxwidth(panel_w - 40.0):
        diffuse(0.85, 0.85, 0.85, 1.0): z(Z_MODAL_TEXT)
    ));
    for (index, label) in ["Reload songs", "Not yet"].into_iter().enumerate() {
        let picked = prompt.choice == index;
        let x = cx + (index as f32 - 0.5) * (CHOICE_W + 12.0);
        let plate = if picked {
            [accent[0], accent[1], accent[2], 0.9]
        } else {
            [1.0, 1.0, 1.0, 0.07]
        };
        let ink = if picked {
            [0.08, 0.08, 0.08, 1.0]
        } else {
            [0.75, 0.75, 0.75, 1.0]
        };
        actors.push(act!(quad:
            align(0.5, 0.5): xy(x, cy + 24.0): zoomto(CHOICE_W, CHOICE_H):
            diffuse(plate[0], plate[1], plate[2], plate[3]): z(Z_MODAL_PANEL + 2)
        ));
        actors.push(act!(text:
            font("miso"): settext(super::localization::text(&label)):
            align(0.5, 0.5): xy(x, cy + 24.0): zoom(0.58): horizalign(center):
            diffuse(ink[0], ink[1], ink[2], ink[3]): z(Z_MODAL_TEXT)
        ));
    }
    let hint = if three_key(state) {
        "ChooseGoBackThreeKeyHint"
    } else {
        "ChooseGoBackHint"
    };
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("ContentBrowser", hint)):
        align(0.5, 0.5): xy(cx, cy + 56.0): zoom(0.5): horizalign(center):
        diffuse(FOOTER_RGBA[0], FOOTER_RGBA[1], FOOTER_RGBA[2], FOOTER_RGBA[3]):
        z(Z_MODAL_TEXT)
    ));
}

/// The folders installed since the last rescan, as packs and songs.
///
/// The singles folder is neither: its songs are counted one by one. A booster
/// this session kept is a pack folder too, but what the player asked for was
/// its songs, so it is counted as them -- "15 songs added", not "1 pack".
pub(super) fn installed_counts(state: &State) -> (usize, usize) {
    let mut packs = 0;
    let mut songs = 0;
    for dir in &state.installed_dirs {
        let name = dir.file_name();
        if name
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == deadsync_online::smo_songs::SINGLES_GROUP)
        {
            continue;
        }
        let booster = name
            .filter(|name| {
                name.to_str()
                    .is_some_and(deadsync_online::rip_packs::is_booster_folder)
            })
            .and_then(|name| rip::kept_songs(&state.rip, name));
        match booster {
            Some(got) => songs += got,
            None => packs += 1,
        }
    }
    (packs, songs)
}

/// The sync dialog: what the pack says about itself, then DeadSync's ways of
/// changing its sync, a confirm before every simfile is rewritten, and a panel
/// that stays up while the rewrite runs.
pub(super) fn push_sync_dialog(actors: &mut Vec<Actor>, state: &State, dialog: &SyncDialog, w: f32, h: f32) {
    const ROW_H: f32 = 40.0;
    const ROW_GAP: f32 = 6.0;
    let accent = accent(state);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let panel_w = (w * 0.72).min(600.0);
    let offered = sync_dialog::actions(state);
    let to_null = dialog.shift_to_null();
    let (from, to) = if to_null {
        ("ITG", "NULL")
    } else {
        ("NULL", "ITG")
    };
    let way = if to_null { "later" } else { "earlier" };
    let panel_h = match dialog.step {
        SyncStep::Choose => 170.0 + offered.len() as f32 * (ROW_H + ROW_GAP),
        SyncStep::ConfirmShift | SyncStep::Working { .. } => 190.0,
    };
    let top = cy - panel_h * 0.5;

    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.62): z(Z_MODAL_SCRIM)
    ));
    push_bordered(
        actors,
        cx,
        cy,
        panel_w,
        panel_h,
        [0.05, 0.05, 0.07, 1.0],
        Z_MODAL_PANEL,
    );

    let title = match dialog.step {
        SyncStep::Choose => crate::i18n::tr("ContentBrowser", "MessageSYNCTHISPACK").to_string(),
        SyncStep::ConfirmShift => crate::i18n::tr_fmt("ContentBrowser", "MessageSHIFTFromTOTo", &[("from", &(from).to_string()), ("to", &(to).to_string())]).to_string(),
        SyncStep::Working { .. } => crate::i18n::tr_fmt("ContentBrowser", "MessageSHIFTINGFromTOTo", &[("from", &(from).to_string()), ("to", &(to).to_string())]).to_string(),
    };
    actors.push(act!(text:
        font("wendy"): settext(super::localization::text(&title)):
        align(0.5, 0.5): xy(cx, top + 24.0): zoom(0.46): horizalign(center):
        diffuse(accent[0], accent[1], accent[2], 1.0): z(Z_MODAL_TEXT)
    ));
    actors.push(act!(text:
        font("miso"): settext(dialog.group.clone()):
        align(0.5, 0.5): xy(cx, top + 48.0): zoom(0.66): horizalign(center):
        maxwidth(panel_w - 40.0):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_MODAL_TEXT)
    ));

    let body_line = |actors: &mut Vec<Actor>, y: f32, text: String, rgba: [f32; 4]| {
        actors.push(act!(text:
            font("miso"): settext(text):
            align(0.5, 0.5): xy(cx, y): zoom(0.46): horizalign(center):
            maxwidth(panel_w - 40.0):
            diffuse(rgba[0], rgba[1], rgba[2], rgba[3]): z(Z_MODAL_TEXT)
        ));
    };
    let hint = |actors: &mut Vec<Actor>, text: &str| {
        actors.push(act!(text:
            font("miso"): settext(super::localization::text(text)):
            align(0.5, 0.5): xy(cx, top + panel_h - 18.0): zoom(0.5): horizalign(center):
            diffuse(FOOTER_RGBA[0], FOOTER_RGBA[1], FOOTER_RGBA[2], FOOTER_RGBA[3]):
            z(Z_MODAL_TEXT)
        ));
    };
    let songs = if dialog.songs == 1 {
        crate::i18n::tr("ContentBrowser", "Message1Song").to_string()
    } else {
        crate::i18n::tr_fmt("ContentBrowser", "MessageSongs", &[("arg0", &(dialog.songs).to_string())]).to_string()
    };

    match dialog.step {
        SyncStep::Working { .. } => {
            spinner::with_label(
                actors,
                cx - 70.0,
                top + 92.0,
                spinner::SMALL_PX,
                "Moving offsets",
                Z_MODAL_TEXT,
                accent,
            );
            body_line(
                actors,
                top + 124.0,
                crate::i18n::tr_fmt("ContentBrowser", "MessageSongsSHIFTMSMsWayEach", &[("songs", &(songs).to_string()), ("SHIFT_MS", &(SHIFT_MS).to_string()), ("way", &super::localization::text(&(way).to_string()).to_string())]).to_string(),
                [0.75, 0.75, 0.75, 1.0],
            );
            return;
        }
        SyncStep::ConfirmShift => {
            body_line(
                actors,
                top + 82.0,
                crate::i18n::tr_fmt("ContentBrowser", "MessageEveryOffsetInSongsMovesSHIFTMSMsWay", &[("songs", &(songs).to_string()), ("SHIFT_MS", &(SHIFT_MS).to_string()), ("way", &super::localization::text(&(way).to_string()).to_string())]).to_string(),
                [0.86, 0.86, 0.86, 1.0],
            );
            body_line(
                actors,
                top + 104.0,
                crate::i18n::tr_fmt("ContentBrowser", "MessageEachSimfileKeepsAOldCopyOfItselfAnd", &[("to", &(to).to_string())]).to_string(),
                [0.66, 0.66, 0.66, 1.0],
            );
            body_line(
                actors,
                top + 120.0,
                crate::i18n::tr("ContentBrowser", "MessageInItsPackIniSoTheSameShiftIs").to_string(),
                [0.66, 0.66, 0.66, 1.0],
            );
            hint(
                actors,
                if three_key(state) {
                    "START shift    LEFT+RIGHT go back"
                } else {
                    "START shift    BACK go back"
                },
            );
            return;
        }
        SyncStep::Choose => {}
    }

    // What the pack says about itself, and what the site says, both named:
    // a pack can declare NULL while the site says nothing about it.
    let declares = match dialog.declared {
        SyncPref::Itg => "its Pack.ini says ITG",
        SyncPref::Null => "its Pack.ini says NULL",
        SyncPref::Default => "it has no sync in a Pack.ini",
    };
    let smo = state
        .installed
        .iter()
        .find(|entry| entry.name == dialog.group)
        .map_or(SmoSync::Unknown, |entry| installed_smo_sync(state, entry));
    body_line(
        actors,
        top + 68.0,
        format!("{songs}   -   {}   -   {}", super::localization::text(declares), super::localization::text(smo.short())),
        [0.7, 0.7, 0.7, 1.0],
    );

    let row_w = panel_w - 40.0;
    let mut y = top + 88.0 + ROW_H * 0.5;
    for &offer in offered {
        let picked = offer == dialog.action;
        let (label, blurb) = match offer {
            SyncAction::Measure => (
                crate::i18n::tr("ContentBrowser", "MessageMEASUREWITHNULLORDIE").to_string(),
                crate::i18n::tr("ContentBrowser", "MessageMeasureEverySongAgainstItsMusicReviewTheOffsets").to_string(),
            ),
            SyncAction::Shift => (
                crate::i18n::tr_fmt("ContentBrowser", "MessageSHIFTFromTOTo01428e", &[("from", &(from).to_string()), ("to", &(to).to_string())]).to_string(),
                if to_null {
                    crate::i18n::tr_fmt("ContentBrowser", "MessageMoveEveryOffsetSHIFTMSMsLaterForA", &[("SHIFT_MS", &(SHIFT_MS).to_string())]).to_string()
                } else {
                    crate::i18n::tr_fmt("ContentBrowser", "MessageMoveEveryOffsetSHIFTMSMsEarlierAndRecord", &[("SHIFT_MS", &(SHIFT_MS).to_string())]).to_string()
                },
            ),
            SyncAction::PackIni => (
                crate::i18n::tr_fmt("ContentBrowser", "MessageRECORDINPACKINIONLY", &[("arg0", &(if dialog.record == SyncPref::Itg {
                        "< ITG >"
                    } else {
                        "< NULL >"
                    }).to_string())]).to_string(),
                "leave the simfiles alone; the engine applies it while Pack.ini Offsets is on"
                    .to_owned(),
            ),
        };
        let usable = dialog.usable();
        let plate = match (picked, usable) {
            (true, true) => [accent[0], accent[1], accent[2], 0.9],
            (true, false) => [1.0, 1.0, 1.0, 0.16],
            (false, _) => [1.0, 1.0, 1.0, 0.07],
        };
        let ink = if picked && usable {
            [0.08, 0.08, 0.08, 1.0]
        } else if usable {
            [0.78, 0.78, 0.78, 1.0]
        } else {
            [0.45, 0.45, 0.45, 1.0]
        };
        actors.push(act!(quad:
            align(0.5, 0.5): xy(cx, y): zoomto(row_w, ROW_H):
            diffuse(plate[0], plate[1], plate[2], plate[3]): z(Z_MODAL_PANEL + 2)
        ));
        actors.push(act!(text:
            font("miso"): settext(label):
            align(0.5, 0.5): xy(cx, y - 8.0): zoom(0.56): horizalign(center):
            maxwidth(row_w - 20.0):
            diffuse(ink[0], ink[1], ink[2], ink[3]): z(Z_MODAL_TEXT)
        ));
        actors.push(act!(text:
            font("miso"): settext(blurb):
            align(0.5, 0.5): xy(cx, y + 9.0): zoom(0.4): horizalign(center):
            maxwidth(row_w - 20.0):
            diffuse(ink[0], ink[1], ink[2], if picked { 0.8 } else { 0.6 }): z(Z_MODAL_TEXT)
        ));
        y += ROW_H + ROW_GAP;
    }

    // What the choice leaves behind -- or why there is no choice at all.
    let (note, rgba) = if let PackCheck::Refused(reason) = &dialog.check {
        (
            crate::i18n::tr_fmt("ContentBrowser", "MessageItsSyncCannotBeChangedHereReason", &[("reason", &(reason).to_string())]).to_string(),
            [0.97, 0.78, 0.30, 1.0],
        )
    } else if !dialog.usable() {
        (
            crate::i18n::tr("ContentBrowser", "MessageCheckingThePackSFolder").to_string(),
            [0.6, 0.6, 0.6, 1.0],
        )
    } else {
        let note = match dialog.action {
            SyncAction::Measure => {
                "Each saved simfile keeps a .old copy, and the pack is then recorded as NULL."
                    .to_owned()
            }
            SyncAction::Shift => {
                crate::i18n::tr_fmt("ContentBrowser", "MessageEachSimfileKeepsAOldCopyAndThePack", &[("to", &(to).to_string())]).to_string()
            }
            SyncAction::PackIni => crate::i18n::tr("ContentBrowser", "MessageOnlyThePackIniChanges").to_string(),
        };
        (note, [0.6, 0.6, 0.6, 1.0])
    };
    body_line(actors, y - ROW_GAP + 12.0, note, rgba);
    // A three-key cabinet's LEFT and RIGHT ring through every choice, the
    // Pack.ini row's two values among them.
    hint(
        actors,
        match (three_key(state), dialog.action == SyncAction::PackIni) {
            (false, true) => "UP/DOWN choose    LEFT/RIGHT ITG or NULL    START save    BACK close",
            (false, false) => "UP/DOWN choose    START go    BACK close",
            (true, true) => "LEFT/RIGHT choose    START save    LEFT+RIGHT close",
            (true, false) => "LEFT/RIGHT choose    START go    LEFT+RIGHT close",
        },
    );
}

/// The one thing here that cannot be undone, asked about plainly.
///
/// It names the pack and says what will happen to it in the words that
/// actually describe it -- files removed from the disk -- rather than
/// "remove", which sounds like it removes it from a list.
pub(super) fn push_remove_confirm(actors: &mut Vec<Actor>, state: &State, name: &str, w: f32, h: f32) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let panel_w = (w * 0.62).min(520.0);
    let panel_h = 150.0;

    actors.push(act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0): zoomto(w, h):
        diffuse(0.0, 0.0, 0.0, 0.62): z(Z_MODAL_SCRIM)
    ));
    // Red rather than the accent: this is the one dialog whose answer costs
    // something, and it should not look like every other one.
    push_bordered(
        actors,
        cx,
        cy,
        panel_w,
        panel_h,
        [0.30, 0.06, 0.08, 1.0],
        Z_MODAL_PANEL,
    );

    actors.push(act!(text:
        font("wendy"): settext(crate::i18n::tr("ContentBrowser", "DeletePackTitle")):
        align(0.5, 0.5): xy(cx, cy - 46.0): zoom(0.5): horizalign(center):
        diffuse(1.0, 0.62, 0.62, 1.0): z(Z_MODAL_TEXT)
    ));
    actors.push(act!(text:
        font("miso"): settext(name.to_owned()):
        align(0.5, 0.5): xy(cx, cy - 18.0): zoom(0.72): horizalign(center):
        maxwidth(panel_w - 40.0):
        diffuse(1.0, 1.0, 1.0, 1.0): z(Z_MODAL_TEXT)
    ));

    let songs = state
        .installed
        .get(state.installed_cursor)
        .map_or(0, |entry| entry.songs);
    actors.push(act!(text:
        font("miso"):
        settext(crate::i18n::tr_fmt("ContentBrowser", "MessageSongsSongFoldersWillBeDeletedFromThisMachine", &[("songs", &(songs).to_string())]).to_string()):
        align(0.5, 0.5): xy(cx, cy + 14.0): zoom(0.5): horizalign(center):
        maxwidth(panel_w - 40.0):
        diffuse(0.88, 0.88, 0.88, 1.0): z(Z_MODAL_TEXT)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr(
            "ContentBrowser",
            if three_key(state) { "DeletePackThreeKeyHint" } else { "DeletePackHint" },
        )):
        align(0.5, 0.5): xy(cx, cy + 48.0): zoom(0.55): horizalign(center):
        diffuse(FOOTER_RGBA[0], FOOTER_RGBA[1], FOOTER_RGBA[2], FOOTER_RGBA[3]):
        z(Z_MODAL_TEXT)
    ));
}
