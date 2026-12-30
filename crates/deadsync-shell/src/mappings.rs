use crate::mounted_service_screens::MappingsHostRuntime;
use deadsync_config as config;
use deadsync_input::{any_player_has_dedicated_menu_buttons_for_mode, get_keymap};
use deadsync_theme::app_requests::MappingsConfigRequest;

pub(crate) fn runtime_view() -> MappingsHostRuntime {
    let cfg = config::runtime::get();
    MappingsHostRuntime {
        keymap: get_keymap(),
        game: cfg.game_flag,
        input_debounce_seconds: cfg.input_debounce_seconds,
        dedicated_three_key_nav: cfg.three_key_navigation && cfg.only_dedicated_menu_buttons,
    }
}

pub(crate) fn execute(request: MappingsConfigRequest) {
    use MappingsConfigRequest as Request;

    let check_dedicated = match request {
        Request::BindKeyboard {
            action,
            index,
            code,
        } => {
            config::keybinds::update_keymap_binding_unique_keyboard_saved(action, index, code);
            true
        }
        Request::BindGamepad {
            action,
            index,
            binding,
        } => {
            config::keybinds::update_keymap_binding_unique_gamepad_saved(action, index, binding);
            true
        }
        Request::Clear { action, index } => {
            config::keybinds::clear_keymap_binding_saved(action, index)
        }
    };

    if check_dedicated {
        disable_unsupported_dedicated_nav();
    }
}

fn disable_unsupported_dedicated_nav() {
    let cfg = config::runtime::get();
    if cfg.only_dedicated_menu_buttons
        && !any_player_has_dedicated_menu_buttons_for_mode(cfg.three_key_navigation)
    {
        config::runtime_update::update_only_dedicated_menu_buttons(false);
    }
}
