use super::*;

/// What the keymap has a keyboard key do, as far as the browser cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::screens::content_browser) struct Binding {
    /// Bound to a player's button: anything but the two system holds, which
    /// work everywhere and stop nothing else.
    pad: bool,
    /// Bound to a button that stays a button even in a text box: START,
    /// BACK, a dedicated menu direction, or a coin or service button. Without
    /// the first of these a cabinet whose buttons are all keys could type its
    /// way into the box and not out of it; a coin is never a character.
    keeps: bool,
}

impl Binding {
    pub(in crate::screens::content_browser) fn of(keymap: &Keymap, code: KeyCode) -> Self {
        Self {
            pad: keymap.keycode_has_action(code, |action| !action.is_system()),
            keeps: keymap.keycode_has_action(code, button_in_a_box),
        }
    }
}

pub(super) const fn button_in_a_box(action: VirtualAction) -> bool {
    matches!(
        action,
        VirtualAction::p1_start
            | VirtualAction::p2_start
            | VirtualAction::p1_back
            | VirtualAction::p2_back
            | VirtualAction::p1_menu_up
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_menu_left
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_menu_left
            | VirtualAction::p2_menu_right
            | VirtualAction::p1_coin
            | VirtualAction::p2_coin
            | VirtualAction::p1_operator
            | VirtualAction::p2_operator
    )
}

/// A key's press, paired with the character it typed.
///
/// The two reach the browser separately and in either order: on Windows a
/// stalled frame hands over a quick tap's press and release before its
/// character. So each press is remembered until its character has been
/// judged by what the press did -- a press that went to the keymap was a
/// button, and its character is not also typing, wherever the cursor has got
/// to since.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::screens::content_browser) struct KeyPress {
    code: KeyCode,
    /// Down right now.
    held: bool,
    /// The press went to the keymap, as the button the key is bound to.
    acted: bool,
    /// 1 while the press's character is still to come, -1 when the character
    /// came ahead of its press, 0 once the two are paired.
    owed: i8,
    /// Seconds spent waiting for the other half, once the key is up. A key
    /// that types nothing -- an arrow, or a letter with Alt held -- never
    /// sends one, and what never comes is not waited for long.
    waited: f32,
}

/// How long a press waits for its character, or a character for its press,
/// once the key is up. The two are a few milliseconds apart even across a
/// stalled frame.
pub(super) const KEY_PAIRING_WAIT: f32 = 0.5;

/// Forget the halves that have waited too long. Called from `update`.
pub(in crate::screens::content_browser) fn age_key_presses(state: &mut State, dt: f32) {
    state.key_presses.retain_mut(|press| {
        if press.held || press.owed == 0 {
            return press.held;
        }
        press.waited += dt;
        press.waited < KEY_PAIRING_WAIT
    });
}

pub(super) fn key_press(state: &State, code: KeyCode) -> Option<usize> {
    state
        .key_presses
        .iter()
        .position(|press| press.code == code)
}

/// A keyboard key going down or coming up. True when the browser took it, so
/// the keymap does not also make it a button.
///
/// A key bound to a button is that button, as it is everywhere else in
/// DeadSync. Only a text box -- the search box, with the cursor in its
/// results, or the rip tab's prompt -- takes the keys that type, so W/A/S/D or
/// the default Q/E/Z/C spell rather than scroll mid-word. Even there START,
/// BACK and the dedicated menu buttons stay buttons, and the box keeps
/// Backspace while it has something to take out.
///
/// Enter, Escape, Backspace, PageUp and PageDown do their own thing only when
/// the keymap has not given them a button to be.
pub fn handle_raw_key_event(
    state: &mut State,
    key: &RawKeyboardEvent,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let binding = deadsync_input::with_keymap(|keymap| Binding::of(keymap, key.code));
    raw_key(state, key, binding, effects)
}

/// Characters typed on the keyboard, the key that typed them where the
/// platform says, and whether they are the key repeating.
///
/// Typing searches, from anywhere but a pack's page and the dialogs: off the
/// SEARCH tab the first character carries the reader to it and lands in the
/// box. A key bound to a button never starts that -- it was that button --
/// and the press that carried the reader into a box is not also typed into it.
/// The rip tab is the exception: nothing there is a search, so typing goes
/// only into its prompt.
pub fn handle_text(
    state: &mut State,
    text: &str,
    typed_by: Option<KeyCode>,
    repeat: bool,
    effects: &mut Vec<ThemeEffect>,
) {
    let typed_by = typed_by.map(|code| {
        (
            code,
            deadsync_input::with_keymap(|keymap| Binding::of(keymap, code)),
        )
    });
    text_typed(state, text, typed_by, repeat, effects);
}

/// `handle_raw_key_event`, with the key's binding already looked up.
pub(in crate::screens::content_browser) fn raw_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let at = key_press(state, key.code);
    if !key.pressed {
        if let Some(at) = at {
            let press = &mut state.key_presses[at];
            press.held = false;
            // A character still to come is this press's, and is judged by it.
            if press.owed <= 0 {
                state.key_presses.swap_remove(at);
            }
        }
        return false;
    }
    // A key held down is what its first press made it: a button stays the
    // keymap's, even once the box it moved the cursor into would type it.
    // Some platforms report a held key again as a fresh press; that is the
    // key repeating too.
    let held = at
        .map(|at| state.key_presses[at])
        .filter(|press| press.held);
    if key.repeat || held.is_some() {
        if held.is_some_and(|press| press.acted) {
            return false;
        }
        let taken = take_key(state, key, binding, effects);
        if !taken
            && binding.pad
            && let Some(at) = key_press(state, key.code)
        {
            state.key_presses[at].acted = true;
        }
        return taken;
    }
    let text_came_first = at.is_some_and(|at| state.key_presses[at].owed < 0);
    let taken = take_key(state, key, binding, effects);
    let press = KeyPress {
        code: key.code,
        held: true,
        acted: !taken && binding.pad,
        owed: if text_came_first { 0 } else { 1 },
        waited: 0.0,
    };
    match key_press(state, key.code) {
        Some(at) => state.key_presses[at] = press,
        None => state.key_presses.push(press),
    }
    taken
}

/// What the key does here, if anything of its own.
pub(super) fn take_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    if rip_showing(state) && state.reload_prompt.is_none() {
        return state.rip.prompt.is_some() && prompt_key(state, key, binding, effects);
    }
    // A pack's page is read with the pad's buttons, not typed into, and so
    // are the dialogs.
    if state.zone == Zone::Detail
        || state.reload_prompt.is_some()
        || state.sync_dialog.is_some()
        || sync_dialog::overlay_visible(state)
    {
        return false;
    }
    if typing_search(state) {
        if search_box_key(state, key, binding, effects) {
            return true;
        }
    } else if search_field_showing(state) && !binding.pad {
        match key.code {
            // On the strip over the box there is nothing to confirm: Enter
            // just puts the reader on the answer, from its top.
            KeyCode::Enter | KeyCode::NumpadEnter if !key.repeat => {
                state.zone = Zone::List;
                state.cursor = 0;
                state.caret_elapsed = 0.0;
                return true;
            }
            KeyCode::Backspace => {
                if edit_query(state, |query| {
                    query.pop();
                }) {
                    effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
                }
                return true;
            }
            _ => {}
        }
    }
    // The list's own page keys, where the list is the thing the cursor is in.
    if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
        && !binding.pad
        && state.zone == Zone::List
    {
        state.nav_hold = None;
        let direction = if key.code == KeyCode::PageUp { -1 } else { 1 };
        if page(state, direction) == Outcome::Moved {
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
        }
        return true;
    }
    false
}

/// A key while the search box is typing.
pub(super) fn search_box_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    match key.code {
        // An empty box has nothing to take out, so the key is its button
        // again -- BACK, for someone who put BACK on it.
        KeyCode::Backspace => {
            if state.query.is_empty() {
                return false;
            }
            if edit_query(state, |query| {
                query.pop();
            }) {
                effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
            }
            true
        }
        // Escape leaves the box as BACK does, up to the strip with the
        // search kept -- and is BACK, where the keymap says so.
        KeyCode::Escape if !binding.pad => {
            state.zone = Zone::Tabs;
            state.nav_hold = None;
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
            true
        }
        // The character comes on its own, as text; the key is not also a
        // pad button. Bound to one -- W/A/S/D, or the default Q/E/Z/C -- it
        // walked the cursor off the results while a word was typed.
        code => box_takes(code, binding, false),
    }
}

/// A key while the rip tab's prompt is open: typed characters go in,
/// Backspace takes one out, and Enter and Escape take the answer or leave it
/// unless they are buttons of their own -- START and BACK, by default, which
/// do the same.
pub(super) fn prompt_key(
    state: &mut State,
    key: &RawKeyboardEvent,
    binding: Binding,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let numeric = rip::prompt_numeric(&state.rip);
    let heard = match key.code {
        // Not on a repeat: the Enter that opened the prompt, still held, must
        // not close it again.
        KeyCode::Enter | KeyCode::NumpadEnter if !binding.pad => {
            if key.repeat {
                rip::Heard::Nothing
            } else {
                rip::accept_prompt(&mut state.rip);
                rip::Heard::Start
            }
        }
        KeyCode::Escape if !binding.pad => {
            if key.repeat {
                rip::Heard::Nothing
            } else {
                rip::cancel_prompt(&mut state.rip);
                rip::Heard::Change
            }
        }
        KeyCode::Backspace => {
            if state
                .rip
                .prompt
                .as_ref()
                .is_none_or(|prompt| prompt.text.is_empty())
            {
                return false;
            }
            rip::prompt_backspace(&mut state.rip);
            rip::Heard::Change
        }
        code if box_takes(code, binding, numeric) => rip::Heard::Nothing,
        _ => return false,
    };
    if let Some(path) = heard.sfx() {
        effects.push(crate::effects::sfx(path));
    }
    true
}

/// Whether a text box takes a key as it goes down, leaving its character to
/// type: the keys that type, unless they are a button that stays one. A
/// box that wants a number takes the numpad's digits too, whoever plays on
/// them -- the second player's BACK is a 0 there.
pub(super) fn box_takes(code: KeyCode, binding: Binding, numeric: bool) -> bool {
    (numeric && numpad_digit(code)) || (types_text(code) && !binding.keeps)
}

pub(super) const fn numpad_digit(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Numpad0
            | KeyCode::Numpad1
            | KeyCode::Numpad2
            | KeyCode::Numpad3
            | KeyCode::Numpad4
            | KeyCode::Numpad5
            | KeyCode::Numpad6
            | KeyCode::Numpad7
            | KeyCode::Numpad8
            | KeyCode::Numpad9
    )
}

/// `handle_text`, with the typing key's binding already looked up. Whether
/// the text went anywhere.
pub(in crate::screens::content_browser) fn text_typed(
    state: &mut State,
    text: &str,
    typed_by: Option<(KeyCode, Binding)>,
    repeat: bool,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    // Pair the character with its press first, whatever it is: Enter's "\r"
    // is still Enter's.
    if let Some((code, _)) = typed_by
        && pressed_as_a_button(state, code, repeat)
    {
        return false;
    }
    let mut printable = text.chars().filter(|ch| !ch.is_control()).peekable();
    if printable.peek().is_none() {
        return false;
    }
    if rip_showing(state) && state.reload_prompt.is_none() {
        let numeric = rip::prompt_numeric(&state.rip);
        if state.rip.prompt.is_none() || !types_into_box(typed_by, numeric) {
            return false;
        }
        if rip::prompt_type(&mut state.rip, text) {
            effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
        }
        return true;
    }
    // Reading a pack is not searching for one.
    if state.zone == Zone::Detail
        || state.removing.is_some()
        || state.sync_dialog.is_some()
        || sync_dialog::overlay_visible(state)
        || state.reload_prompt.is_some()
    {
        return false;
    }
    if typing_search(state) {
        if !types_into_box(typed_by, false) {
            return false;
        }
    } else {
        // A button never starts a search; a key that is nothing else does.
        if typed_by.is_some_and(|(_, binding)| binding.pad) {
            return false;
        }
        focus_search(state);
    }
    if edit_query(state, |query| {
        let remaining = QUERY_MAX_CHARS.saturating_sub(query.chars().count());
        query.extend(printable.take(remaining));
    }) {
        effects.push(crate::effects::sfx("assets/sounds/change.ogg"));
    }
    true
}

/// Pair a character with the press of the key that typed it. True when that
/// press went to the keymap, so the character was a button's and is not
/// typing. A character ahead of its press is judged where the cursor is, and
/// the press, when it comes, knows its character has been.
pub(super) fn pressed_as_a_button(state: &mut State, code: KeyCode, repeat: bool) -> bool {
    let at = key_press(state, code);
    if repeat {
        return at.is_some_and(|at| {
            let press = state.key_presses[at];
            press.held && press.acted
        });
    }
    match at {
        Some(at) if state.key_presses[at].owed > 0 => {
            let press = &mut state.key_presses[at];
            press.owed = 0;
            let acted = press.acted;
            if !press.held {
                state.key_presses.swap_remove(at);
            }
            acted
        }
        // Its own character already in while it is still down: this is the
        // key repeating, whatever the platform says.
        Some(at) if state.key_presses[at].held && state.key_presses[at].owed == 0 => {
            state.key_presses[at].acted
        }
        Some(at) => {
            let press = &mut state.key_presses[at];
            press.owed = -1;
            press.waited = 0.0;
            false
        }
        None => {
            state.key_presses.push(KeyPress {
                code,
                held: false,
                acted: false,
                owed: -1,
                waited: 0.0,
            });
            false
        }
    }
}

/// Whether a text box takes what this key typed: what it took as the key
/// went down -- see `box_takes` -- and what an unbound key outside the main
/// block types, the numpad when nobody plays on it. Where the platform does
/// not say which key it was, the text is taken, as it always was.
pub(super) fn types_into_box(typed_by: Option<(KeyCode, Binding)>, numeric: bool) -> bool {
    typed_by.is_none_or(|(code, binding)| box_takes(code, binding, numeric) || !binding.pad)
}

/// Whether a key types a character: the letters, digits, space and
/// punctuation of the main block. The numpad is left out, because it is the
/// second player's pad, and with Num Lock off it types nothing at all.
pub(super) const fn types_text(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::KeyA
            | KeyCode::KeyB
            | KeyCode::KeyC
            | KeyCode::KeyD
            | KeyCode::KeyE
            | KeyCode::KeyF
            | KeyCode::KeyG
            | KeyCode::KeyH
            | KeyCode::KeyI
            | KeyCode::KeyJ
            | KeyCode::KeyK
            | KeyCode::KeyL
            | KeyCode::KeyM
            | KeyCode::KeyN
            | KeyCode::KeyO
            | KeyCode::KeyP
            | KeyCode::KeyQ
            | KeyCode::KeyR
            | KeyCode::KeyS
            | KeyCode::KeyT
            | KeyCode::KeyU
            | KeyCode::KeyV
            | KeyCode::KeyW
            | KeyCode::KeyX
            | KeyCode::KeyY
            | KeyCode::KeyZ
            | KeyCode::Digit0
            | KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5
            | KeyCode::Digit6
            | KeyCode::Digit7
            | KeyCode::Digit8
            | KeyCode::Digit9
            | KeyCode::Space
            | KeyCode::Minus
            | KeyCode::Equal
            | KeyCode::BracketLeft
            | KeyCode::BracketRight
            | KeyCode::Backslash
            | KeyCode::Semicolon
            | KeyCode::Quote
            | KeyCode::Backquote
            | KeyCode::Comma
            | KeyCode::Period
            | KeyCode::Slash
            | KeyCode::IntlBackslash
            | KeyCode::IntlRo
            | KeyCode::IntlYen
    )
}

