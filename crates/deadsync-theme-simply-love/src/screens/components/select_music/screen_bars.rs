use crate::act;
use crate::fonts::machine_font_key;
use crate::i18n::tr;
use crate::screens::components::select_music::request_chip::{self, RequestChip};
use crate::screens::components::shared::screen_bar::{
    self, AvatarParams, ScreenBarParams, ScreenBarPosition, ScreenBarTitlePlacement,
};
use deadlib_assets::AssetView;
use deadlib_present::actors::{Actor, SizeSpec};
use deadlib_present::space::screen_center_x;
use deadsync_config::theme::MachineFont;
use deadsync_theme::FontRole;
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Player<'a> {
    pub joined: bool,
    pub guest: bool,
    pub display_name: &'a str,
    pub avatar_texture_key: Option<&'a str>,
}

impl Player<'_> {
    /// The profile name the footer shows for this side, if any: joined and
    /// not a guest.
    const fn footer_name(&self) -> Option<&str> {
        if self.joined && !self.guest {
            Some(self.display_name)
        } else {
            None
        }
    }
}

pub fn push(
    out: &mut Vec<Actor>,
    top_title: &str,
    players: [Player<'_>; 2],
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let [p1, p2] = players;
    let p1_avatar = p1
        .avatar_texture_key
        .map(|texture_key| AvatarParams { texture_key });
    let p2_avatar = p2
        .avatar_texture_key
        .map(|texture_key| AvatarParams { texture_key });

    // Resolve only the footer labels a side will show.
    let insert_card =
        ((p1.joined && p1.guest) || (p2.joined && p2.guest)).then(|| tr("Common", "InsertCard"));
    let press_start = (!p1.joined || !p2.joined).then(|| tr("Common", "PressStart"));
    let event_mode = tr("Common", "EventMode");

    let (footer_left, left_avatar) = match p1.footer_name() {
        Some(name) => (Some(name), p1_avatar),
        None if p1.joined => (insert_card.as_deref(), None),
        None => (press_start.as_deref(), None),
    };
    let (footer_right, right_avatar) = match p2.footer_name() {
        Some(name) => (Some(name), p2_avatar),
        None if p2.joined => (insert_card.as_deref(), None),
        None => (press_start.as_deref(), None),
    };

    out.push(screen_bar::build_select_music(ScreenBarParams {
        title: top_title,
        title_placement: ScreenBarTitlePlacement::Left,
        position: ScreenBarPosition::Top,
        transparent: false,
        fg_color: [1.0; 4],
        left_text: None,
        center_text: None,
        right_text: None,
        left_avatar: None,
        right_avatar: None,
        visual_policy,
    }));
    out.push(screen_bar::build_select_music(ScreenBarParams {
        title: event_mode.as_ref(),
        title_placement: ScreenBarTitlePlacement::Center,
        position: ScreenBarPosition::Bottom,
        transparent: false,
        fg_color: [1.0; 4],
        left_text: footer_left,
        center_text: None,
        right_text: footer_right,
        left_avatar,
        right_avatar,
        visual_policy,
    }));
}

/// Requestline's pending-requests chip, by the footer's name on the chip's
/// side. Nothing while that side shows no profile name.
pub fn push_request_chip(
    out: &mut Vec<Actor>,
    players: [Player<'_>; 2],
    chip: RequestChip,
    accent: [f32; 4],
    assets: &dyn AssetView,
) {
    let player = players[deadsync_profile::player_side_index(chip.side)];
    if let Some(name) = player.footer_name() {
        request_chip::push(out, name, chip, accent, assets);
    }
}

#[must_use]
pub fn build_stage_display(stage_number: usize, machine_font: MachineFont) -> Actor {
    STAGE_DISPLAY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let screen_center_x_bits = screen_center_x().to_bits();
        if let Some(cached) = cache.as_ref()
            && cached.stage_number == stage_number
            && cached.machine_font == machine_font
            && cached.screen_center_x_bits == screen_center_x_bits
        {
            return cached.actor.clone();
        }

        let actor = shared_stage_display(build_stage_display_uncached(stage_number, machine_font));
        *cache = Some(CachedStageDisplay {
            stage_number,
            machine_font,
            screen_center_x_bits,
            actor: actor.clone(),
        });
        actor
    })
}

struct CachedStageDisplay {
    stage_number: usize,
    machine_font: MachineFont,
    screen_center_x_bits: u32,
    actor: Actor,
}

thread_local! {
    static STAGE_DISPLAY_CACHE: RefCell<Option<CachedStageDisplay>> = const { RefCell::new(None) };
}

fn build_stage_display_uncached(stage_number: usize, machine_font: MachineFont) -> Actor {
    let text = crate::i18n::tr_fmt("UiMessages", "StageStageNumber", &[("stage_number", &(stage_number).to_string())]).to_string();
    Actor::Frame {
        align: [0.0, 0.0],
        offset: [screen_center_x(), 40.0],
        size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
        background: None,
        z: 124,
        children: vec![
            act!(quad:
                align(0.5, 0.5):
                xy(0.0, 0.0):
                zoomto(75.0, 22.5):
                diffuse(0.0, 0.0, 0.0, 0.4):
                fadeleft(0.2):
                faderight(0.2):
                z(0)
            ),
            act!(text:
                font(machine_font_key(machine_font, FontRole::Normal)):
                settext(text):
                align(0.5, 0.5):
                xy(0.0, -0.75):
                zoom(0.75):
                shadowlength(0.75):
                strokecolor(0.0, 0.0, 0.0, 1.0):
                diffuse(1.0, 1.0, 1.0, 1.0):
                z(1):
                horizalign(center)
            ),
        ],
    }
}

fn shared_stage_display(actor: Actor) -> Actor {
    let Actor::Frame {
        align,
        offset,
        size,
        children,
        background,
        z,
    } = actor
    else {
        unreachable!("stage display builder always returns a frame");
    };
    Actor::SharedFrame {
        align,
        offset,
        size,
        children: Arc::from(children),
        background,
        z,
        tint: [1.0; 4],
        blend: None,
    }
}
