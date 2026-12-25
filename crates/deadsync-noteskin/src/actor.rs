use deadlib_collection::SmallVec;
use deadlib_text::contains_ignore_ascii_case;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use crate::itg as noteskin_itg;
use crate::load_files;
use crate::lua::{ItgCallArgs, itg_call_args, itg_quoted_strings};
use crate::script::{
    ScriptActorMod, parse_linear_frames_expr, parse_script_actor_mod, parse_script_sleep,
    parse_script_tween, split_script_token,
};

pub const ITG_ARG0_TOKEN: &str = "__ITG_ARG0__";
pub const ITG_ACTOR_UPDATE_COMMAND: &str = "__deadsync_actor_update";
pub const ITG_BEAT_FADE_GLOW_UPDATE: &str = "beat_fade_glow";
pub const ITG_BEAT_RECEPTOR_UPDATE: &str = "beat_receptor";
pub const ITG_ACTOR_FRAME_CHILD: &str = "__deadsync_actor_frame_child";
pub const ITG_PARENT_COMMANDS: &str = "__deadsync_parent_commands";
pub const ITG_FRAME_ROTATION_Z: &str = "__deadsync_frame_rotation_z";
pub const ITG_HOLD_EMITTER: &str = "__deadsync_hold_emitter";
pub const ITG_ROLL_EMITTER: &str = "__deadsync_roll_emitter";
pub const MAX_HOLD_FLASHES: usize = 16;

const STACK_LOWERCASE_KEY_CAPACITY: usize = 128;
type Arg0Aliases<'a> = SmallVec<[&'a str; 4]>;
const BEAT_UPDATE_MARKER: &[u8] = b"setupdatefunction,";
const BEAT_FADE_GLOW_SIGNATURES: [&[u8]; 4] = [
    b"part=beat%1",
    b"part=clamp(part,0,0.5)",
    b"eff=scale(part,0,0.5,1,0)",
    b".glow:diffusealpha(eff)",
];

#[derive(Debug, Default)]
struct CommandContext {
    colors: HashMap<String, String>,
    numbers: HashMap<String, String>,
    functions: HashMap<String, LocalFunction>,
    aliases: HashMap<String, String>,
    scope: HashMap<String, String>,
}

#[derive(Debug)]
struct LocalFunction {
    params: Vec<String>,
    body: String,
}

bincode::wire_struct! {
    #[derive(Debug, Default, Clone)]
    pub struct ItgLuaSpriteDecl {
        pub texture_expr: String,
        pub frame0: usize,
        pub frame_count: usize,
        pub frame_indices: Option<Vec<usize>>,
        pub frame_delays: Option<Vec<f32>>,
        pub commands: HashMap<String, String>,
    }
}

bincode::wire_struct! {
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct ItgLuaModelDecl {
        pub meshes_expr: Option<String>,
        pub materials_expr: Option<String>,
        pub bones_expr: Option<String>,
        pub texture_expr: Option<String>,
        pub frame0: usize,
        pub commands: HashMap<String, String>,
    }
}

bincode::wire_struct! {
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct ItgLuaRefDecl {
        pub button_override: Option<String>,
        pub element: String,
        pub wrapper_expr: Option<String>,
        pub frame_override: Option<usize>,
        pub condition_expr: Option<String>,
        pub commands: HashMap<String, String>,
    }
}

bincode::wire_struct! {
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct ItgLuaPathRefDecl {
        pub path_expr: String,
        pub arg_expr: Option<String>,
        pub frame_override: Option<usize>,
        pub commands: HashMap<String, String>,
    }
}

bincode::wire_struct! {
    #[derive(Debug, Default, Clone)]
    pub struct ItgLuaActorDecl {
        pub sprites: Vec<ItgLuaSpriteDecl>,
        pub models: Vec<ItgLuaModelDecl>,
        pub refs: Vec<ItgLuaRefDecl>,
        pub path_refs: Vec<ItgLuaPathRefDecl>,
    }
}

#[must_use]
pub fn parse_actor_decl(content: &str, metrics: &noteskin_itg::IniData) -> ItgLuaActorDecl {
    parse_actor_for_button(content, metrics, None)
}

pub fn parse_actor_for_button(
    content: &str,
    metrics: &noteskin_itg::IniData,
    button: Option<&str>,
) -> ItgLuaActorDecl {
    let content = strip_lua_comments(content);
    // Select the ITGmania compatibility branch before resolving local callbacks.
    let content = if content.contains("ProductFamily") {
        Cow::Owned(resolve_lua_conditionals(&content, &HashMap::new()))
    } else {
        content
    };
    let content = content.as_ref();
    let mut decl = ItgLuaActorDecl::default();
    let arg0_aliases = parse_arg0_aliases(content);
    let mut command_context = command_context(content);
    if let Some(button) = button {
        for line in content.lines() {
            if let Some((name, value)) = parse_local_assignment(line.trim())
                && value.starts_with("Var")
                && itg_quoted_strings(value).next() == Some("Button")
            {
                command_context
                    .scope
                    .insert(name.to_ascii_lowercase(), format!("{button:?}"));
            }
        }
    }
    collect_actor_aliases(content, metrics, &mut command_context);

    let mut cursor = 0usize;
    while let Some(rel) = content[cursor..].find("Def.Sprite") {
        let start = cursor + rel;
        let Some(open_rel) = content[start..].find('{') else {
            break;
        };
        let open = start + open_rel;
        let Some(close) = find_matching(content, open, '{', '}') else {
            break;
        };
        if let Some(mut sprite) =
            parse_sprite_block(&content[open + 1..close], metrics, &command_context)
        {
            let mut rotation = 0.0;
            for (frame, _) in content[..start].match_indices("Def.ActorFrame") {
                let Some(open) = content[frame..].find('{').map(|offset| frame + offset) else {
                    continue;
                };
                let Some(end) = find_matching(content, open, '{', '}').filter(|end| *end > close)
                else {
                    continue;
                };
                sprite
                    .commands
                    .insert(ITG_ACTOR_FRAME_CHILD.to_owned(), String::new());
                rotation +=
                    actor_frame_rotation(&content[open + 1..end], metrics, &command_context);
            }
            if rotation != 0.0 {
                sprite
                    .commands
                    .insert(ITG_FRAME_ROTATION_Z.to_owned(), rotation.to_string());
            }
            decl.sprites.push(sprite);
        }
        cursor = close + 1;
    }

    cursor = 0usize;
    while let Some(rel) = content[cursor..].find("Def.Model") {
        let start = cursor + rel;
        let Some(open_rel) = content[start..].find('{') else {
            break;
        };
        let open = start + open_rel;
        let Some(close) = find_matching(content, open, '{', '}') else {
            break;
        };
        if let Some(model) = parse_model_block(&content[open + 1..close], metrics, &command_context)
        {
            decl.models.push(model);
        }
        cursor = close + 1;
    }

    cursor = 0usize;
    while let Some(rel) = content[cursor..].find("LoadActor(") {
        let call_start = cursor + rel;
        if content
            .as_bytes()
            .get(call_start.saturating_sub(1))
            .is_some_and(|b| *b == b':')
        {
            cursor = call_start + 1;
            continue;
        }
        let open = call_start + "LoadActor".len();
        let Some(close) = find_matching(content, open, '(', ')') else {
            break;
        };
        let args = parse_path_loadactor_args(&content[open + 1..close], &arg0_aliases);
        let (commands, next_cursor) =
            find_post_call_commands(content, close, metrics, &command_context);
        let frame_override = find_post_call_frame_override(content, close);
        if let Some((path_expr, arg_expr)) = args {
            decl.path_refs.push(ItgLuaPathRefDecl {
                path_expr,
                arg_expr,
                frame_override,
                commands,
            });
        }
        cursor = next_cursor;
    }

    cursor = 0usize;
    while let Some(rel) = content[cursor..].find("NOTESKIN:LoadActor(") {
        let call_start = cursor + rel;
        let open = call_start + "NOTESKIN:LoadActor".len();
        let Some(close) = find_matching(content, open, '(', ')') else {
            break;
        };
        let Some((button_override, element)) =
            parse_loadactor_args(&content[open + 1..close], &command_context)
        else {
            cursor = close + 1;
            continue;
        };
        let mut wrapper_expr = None;
        let (mut commands, mut next_cursor) =
            find_post_call_commands(content, close, metrics, &command_context);
        let mut frame_override = find_post_call_frame_override(content, close);
        let mut condition_expr = find_post_call_property(content, close, "Condition");
        if commands.is_empty()
            && let Some((wrapper, outer_close)) =
                find_enclosing_loadactor_for_noteskin(content, call_start, close)
        {
            wrapper_expr = Some(wrapper.to_string());
            let (outer_commands, outer_next_cursor) =
                find_post_call_commands(content, outer_close, metrics, &command_context);
            let outer_frame_override = find_post_call_frame_override(content, outer_close);
            if outer_commands.is_empty() {
                next_cursor = outer_close + 1;
            } else {
                commands = outer_commands;
                next_cursor = outer_next_cursor;
                frame_override = outer_frame_override;
                condition_expr = find_post_call_property(content, outer_close, "Condition");
            }
        }
        if let Some(name) = find_post_call_property(content, close, "Name") {
            mark_hold_emitter(content, &name, &mut commands);
        }
        decl.refs.push(ItgLuaRefDecl {
            button_override,
            element,
            wrapper_expr,
            frame_override,
            condition_expr,
            commands,
        });
        cursor = next_cursor;
    }

    if has_beat_fade_glow_update(content, &command_context) {
        let mark = |commands: &mut HashMap<String, String>| {
            commands.insert(
                ITG_ACTOR_UPDATE_COMMAND.to_string(),
                ITG_BEAT_FADE_GLOW_UPDATE.to_string(),
            );
        };
        decl.sprites
            .iter_mut()
            .for_each(|sprite| mark(&mut sprite.commands));
        decl.models
            .iter_mut()
            .for_each(|model| mark(&mut model.commands));
        decl.refs
            .iter_mut()
            .for_each(|reference| mark(&mut reference.commands));
        decl.path_refs
            .iter_mut()
            .for_each(|reference| mark(&mut reference.commands));
    }

    // Compile the three-state DDR receptor callback into bounded frame
    // selection. Unknown update functions are not mistaken for this program.
    let beat_receptor = [
        b"start=song:GetFirstBeat()-8".as_slice(),
        b"range=(beat*10)%10",
        b"ifbeat>=startthen",
        b"ifrange>=1andrange<9then",
        b"receptor:setstate(1)",
        b"receptor:setstate(0)",
        b"receptor:setstate(2)",
        b"SetUpdateFunction,update",
    ]
    .iter()
    .all(|signature| find_compact_ascii_case_insensitive(content, signature).is_some());
    if beat_receptor {
        for reference in &mut decl.path_refs {
            reference.commands.insert(
                ITG_ACTOR_UPDATE_COMMAND.to_owned(),
                ITG_BEAT_RECEPTOR_UPDATE.to_owned(),
            );
        }
    }

    decl
}

// Compile the classic named-child ring emitter, whose queued Emit command
// survives HoldingOff once. Keep this recognition strict: an unrelated Flash
// child must never turn into a continuously visible fallback explosion.
fn mark_hold_emitter(content: &str, name: &str, commands: &mut HashMap<String, String>) {
    if !commands.contains_key("flashcommand") {
        return;
    }
    let name = name.trim_matches(['\'', '"']);
    let Some(init) = command_body(content, "InitCommand", Some("self.emissions=")) else {
        return;
    };
    if !init.contains("self.emitting=false")
        || !init.contains("self.emitnumber=1")
        || ![
            format!("self:GetChild(\"{name}\")"),
            format!("self:GetChild('{name}')"),
        ]
        .iter()
        .any(|call| init.contains(call))
    {
        return;
    }
    let Some(emit) = command_body(content, "EmitCommand", None) else {
        return;
    };
    let prefix = "self.emissions[self.emitnumber]:finishtweening():playcommand(";
    let Some(after) = emit.strip_prefix(prefix) else {
        return;
    };
    let Some((flash, after)) = after.split_once(')') else {
        return;
    };
    if flash.trim_matches(['\'', '"']) != "Flash" {
        return;
    }
    let Some(after) = after.strip_prefix("ifself.emitnumber==") else {
        return;
    };
    let Some((count, after)) = after.split_once("thenself.emitnumber=1elseself.emitnumber=self.emitnumber+1endifself.emittingthenself:sleep(") else { return; };
    let Ok(count) = count.parse::<usize>() else {
        return;
    };
    let Some((delay, tail)) = after.split_once(')') else {
        return;
    };
    let Some(interval) = crate::script::parse_script_number(delay) else {
        return;
    };
    if !(1..=MAX_HOLD_FLASHES).contains(&count)
        || !interval.is_finite()
        || interval <= 0.0
        || !matches!(
            tail,
            ":queuecommand(\"Emit\")end" | ":queuecommand('Emit')end"
        )
    {
        return;
    }
    for (on, off, key) in [
        ("HoldingOnCommand", "HoldingOffCommand", ITG_HOLD_EMITTER),
        ("RollOnCommand", "RollOffCommand", ITG_ROLL_EMITTER),
    ] {
        let on = command_body(content, on, None);
        if on.is_some_and(|body| {
            matches!(
                body.as_str(),
                "self.emitting=trueself:finishtweening():playcommand(\"Emit\")"
                    | "self.emitting=trueself:finishtweening():playcommand('Emit')"
            )
        }) && command_body(content, off, None).as_deref() == Some("self.emitting=false")
        {
            commands.insert(key.to_owned(), format!("{interval},{count}"));
        }
    }
}

fn command_body(content: &str, key: &str, contains: Option<&str>) -> Option<String> {
    for (start, _) in content.match_indices(key) {
        let mut cursor = skip_ws(content, start + key.len());
        if content.as_bytes().get(cursor) != Some(&b'=') {
            continue;
        }
        cursor = skip_ws(content, cursor + 1);
        if !content[cursor..].starts_with("function") {
            continue;
        }
        let open = skip_ws(content, cursor + "function".len());
        if content.as_bytes().get(open) != Some(&b'(') {
            continue;
        }
        let close = find_matching(content, open, '(', ')')?;
        if content[open + 1..close].trim() != "self" {
            continue;
        }
        let end = find_function_end(content, close + 1)?;
        let body: String = content[close + 1..end]
            .chars()
            .filter(|c| !c.is_whitespace() && *c != ';')
            .collect();
        if contains.is_none_or(|needle| body.contains(needle)) {
            return Some(body);
        }
    }
    None
}

fn has_beat_fade_glow_update(content: &str, context: &CommandContext) -> bool {
    let Some(update_start) = find_compact_ascii_case_insensitive(content, BEAT_UPDATE_MARKER)
    else {
        return false;
    };
    let Some(function) =
        with_compact_ascii_identifier(&content[update_start..], |name| context.functions.get(name))
            .flatten()
    else {
        return false;
    };
    has_beat_fade_glow_signature(&function.body)
}

/// Where the first match ends, skipping whitespace inside it.
fn find_compact_ascii_case_insensitive(content: &str, needle: &[u8]) -> Option<usize> {
    let Some(first) = needle.first() else {
        return Some(0);
    };
    let (lower, upper) = (first.to_ascii_lowercase(), first.to_ascii_uppercase());
    // An ASCII byte is always a whole character.
    deadlib_text::bytes::matches2(lower, upper, content.as_bytes())
        .find_map(|start| compact_ascii_match_end(content, start, needle))
}

fn compact_ascii_match_end(content: &str, start: usize, needle: &[u8]) -> Option<usize> {
    let mut chars = content[start..].char_indices();
    let mut end = start;
    for expected in needle {
        let (offset, ch) = chars.find(|(_, ch)| !ch.is_whitespace())?;
        if !ch.is_ascii() || !(ch as u8).eq_ignore_ascii_case(expected) {
            return None;
        }
        end = start + offset + ch.len_utf8();
    }
    Some(end)
}

fn with_compact_ascii_identifier<T>(content: &str, use_key: impl FnOnce(&str) -> T) -> Option<T> {
    let mut start = None;
    let mut end = 0usize;
    let mut gap = false;
    let mut internal_gap = false;
    for (idx, ch) in content.char_indices() {
        if ch.is_whitespace() {
            if start.is_some() {
                gap = true;
            }
            continue;
        }
        if !ch.is_ascii() || !is_lua_ident(ch as u8) {
            break;
        }
        start.get_or_insert(idx);
        internal_gap |= gap;
        gap = false;
        end = idx + ch.len_utf8();
    }
    let start = start?;
    if !internal_gap {
        return Some(with_ascii_lowercase_key(&content[start..end], use_key));
    }

    let mut normalized = [0_u8; STACK_LOWERCASE_KEY_CAPACITY];
    let mut len = 0usize;
    for ch in content[start..end].chars().filter(|ch| !ch.is_whitespace()) {
        if len == normalized.len() {
            let key = content[start..end]
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .map(|ch| ch.to_ascii_lowercase())
                .collect::<String>();
            return Some(use_key(&key));
        }
        normalized[len] = ch.to_ascii_lowercase() as u8;
        len += 1;
    }
    let key =
        std::str::from_utf8(&normalized[..len]).expect("Lua identifiers contain only ASCII bytes");
    Some(use_key(key))
}

fn has_beat_fade_glow_signature(body: &str) -> bool {
    BEAT_FADE_GLOW_SIGNATURES
        .iter()
        .all(|signature| find_compact_ascii_case_insensitive(body, signature).is_some())
}

pub(crate) fn strip_lua_comments(content: &str) -> Cow<'_, str> {
    if !content.contains("--") {
        return Cow::Borrowed(content);
    }
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut copy_start = 0usize;
    let mut idx = 0usize;
    let mut quote = 0u8;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if quote != 0 {
            if byte == b'\\' && idx + 1 < bytes.len() {
                idx += 1;
            } else if byte == quote {
                quote = 0;
            }
            idx += 1;
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quote = byte;
            idx += 1;
            continue;
        }
        if byte != b'-' || bytes.get(idx + 1) != Some(&b'-') {
            idx += 1;
            continue;
        }

        // Only actual comments require an owned buffer. Copy unchanged source
        // in spans, preserving quoted text and the original padding semantics.
        if out.capacity() == 0 {
            out.reserve(content.len());
        }
        out.extend_from_slice(&bytes[copy_start..idx]);
        let mut body = idx + 2;
        let mut equals = 0usize;
        if bytes.get(body) == Some(&b'[') {
            body += 1;
            while bytes.get(body) == Some(&b'=') {
                equals += 1;
                body += 1;
            }
        }
        let long_comment = bytes.get(body) == Some(&b'[');
        if long_comment {
            idx = body + 1;
            while idx < bytes.len() {
                let equals_end = idx + 1 + equals;
                let closing = bytes[idx] == b']'
                    && equals_end < bytes.len()
                    && bytes[idx + 1..equals_end].iter().all(|byte| *byte == b'=')
                    && bytes[equals_end] == b']';
                if closing {
                    idx += equals + 2;
                    break;
                }
                out.push(if bytes[idx] == b'\n' { b'\n' } else { b' ' });
                idx += 1;
            }
        } else {
            idx += 2;
            while idx < bytes.len() && bytes[idx] != b'\n' {
                out.push(b' ');
                idx += 1;
            }
        }
        copy_start = idx;
    }
    if copy_start == 0 {
        Cow::Borrowed(content)
    } else {
        out.extend_from_slice(&bytes[copy_start..]);
        Cow::Owned(String::from_utf8(out).expect("comment removal preserves valid UTF-8"))
    }
}

#[must_use]
pub fn parse_wrapper_commands(
    content: &str,
    metrics: &noteskin_itg::IniData,
) -> Option<HashMap<String, String>> {
    let content = strip_lua_comments(content);
    let content = resolve_lua_conditionals(&content, &HashMap::new());
    let content = content.as_str();
    let marker = ".. {";
    let marker_idx = content.find(marker)?;
    let open = marker_idx + marker.len() - 1;
    let close = find_matching(content, open, '{', '}')?;
    let mut context = command_context(content);
    collect_actor_aliases(content, metrics, &mut context);
    Some(parse_commands_block(
        &content[open + 1..close],
        metrics,
        &context,
    ))
}

#[must_use]
pub fn parse_wrapper_commands_from_file(
    path: &Path,
    metrics: &noteskin_itg::IniData,
) -> Option<HashMap<String, String>> {
    if !is_lua_path(path) {
        return None;
    }
    parse_wrapper_commands(&load_files::text(path).ok()?, metrics)
}

#[must_use]
pub fn is_lua_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lua"))
}

#[must_use]
pub fn element_contains_hint(element: &str, hint: &str) -> bool {
    contains_ignore_ascii_case(element.as_bytes(), hint.as_bytes())
}

fn parse_arg0_aliases(content: &str) -> Arg0Aliases<'_> {
    let mut out = SmallVec::new();
    for raw in content.lines() {
        let line = raw.trim().trim_end_matches(';').trim();
        if !line.starts_with("local ") {
            continue;
        }
        let rest = line[6..].trim();
        let Some((lhs, rhs)) = rest.split_once('=') else {
            continue;
        };
        if rhs.trim() != "..." {
            continue;
        }
        let name = lhs.trim();
        if name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out
}

fn rewrite_arg0_expr(expr: &str, arg0_aliases: &[&str]) -> String {
    let trimmed = expr.trim();
    if trimmed == "..." || arg0_aliases.contains(&trimmed) {
        ITG_ARG0_TOKEN.to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_path_loadactor_args(raw: &str, arg0_aliases: &[&str]) -> Option<(String, Option<String>)> {
    let mut args = itg_call_args(raw);
    let path_expr = rewrite_arg0_expr(args.next()?, arg0_aliases);
    let arg_expr = args.next().map(|arg| rewrite_arg0_expr(arg, arg0_aliases));
    Some((path_expr, arg_expr))
}

fn command_context(content: &str) -> CommandContext {
    let mut context = CommandContext::default();
    for raw in content.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with("--") {
            continue;
        }
        if let Some((prefix, _)) = line.split_once("--") {
            line = prefix.trim();
        }
        if let Some((name, value)) = parse_local_assignment(line)
            && let Some(color) = parse_lua_color_expr(value)
        {
            context.colors.insert(name.to_ascii_lowercase(), color);
        }
    }
    context.functions = parse_local_functions(content);
    context
}

// Fold command and string bindings before actor construction.
// Function bodies and unresolved branches must not reassign those bindings.
fn collect_actor_aliases(
    content: &str,
    metrics: &noteskin_itg::IniData,
    context: &mut CommandContext,
) {
    let mut cursor = 0;
    while cursor < content.len() {
        cursor = skip_ws(content, cursor);
        let end = content[cursor..]
            .find('\n')
            .map_or(content.len(), |rel| cursor + rel);
        let line = content[cursor..end].trim().trim_end_matches(';').trim();
        if line.starts_with("return ") || line.contains("Def.") || line.contains("LoadActor(") {
            break;
        }
        if line.starts_with("local function ") || line.starts_with("function ") {
            let Some(open) = content[cursor..].find('(').map(|rel| cursor + rel) else {
                break;
            };
            let Some(close) = find_matching(content, open, '(', ')') else {
                break;
            };
            let Some(close) = find_function_end(content, close + 1) else {
                break;
            };
            cursor = close + 3;
            continue;
        }
        if line.starts_with("if") && token_boundary(line.as_bytes(), 0, 2) {
            let Some(then) = find_lua_keyword(content, cursor, "then") else {
                break;
            };
            let Some((_, close)) = find_lua_if_close(content, then + 4) else {
                break;
            };
            cursor = close + 3;
            continue;
        }
        let Some((name, value)) = line.strip_prefix("local ").unwrap_or(line).split_once('=')
        else {
            cursor = end;
            continue;
        };
        let name = name.trim();
        let mut value = value.trim();
        if name.is_empty() || !name.bytes().all(is_lua_ident) {
            cursor = end;
            continue;
        }
        let value_start = cursor
            + content[cursor..end]
                .find('=')
                .expect("assignment has equals")
            + 1;
        let value_start = skip_ws(content, value_start);
        cursor = end;
        if let Some(number) =
            crate::lua::parse_float_expr(value, &mut |name| context.numbers.get(name)?.parse().ok())
        {
            context.numbers.insert(name.to_owned(), number.to_string());
            continue;
        }
        context.numbers.remove(name);
        if value.starts_with("function") {
            let Some(open) = content[value_start..]
                .find('(')
                .map(|rel| value_start + rel)
            else {
                break;
            };
            let Some(close) = find_matching(content, open, '(', ')') else {
                break;
            };
            let Some(close) = find_function_end(content, close + 1) else {
                break;
            };
            cursor = close + 3;
            value = &content[value_start..cursor];
        } else if value.starts_with("cmd(") || value.starts_with("NOTESKIN:GetMetricA(") {
            let open = value_start + value.find('(').expect("command call has parentheses");
            let Some(close) = find_matching(content, open, '(', ')') else {
                break;
            };
            cursor = close + 1;
            value = &content[value_start..cursor];
        } else if !context.aliases.contains_key(value)
            && get_ascii_lowercase(&context.functions, value).is_none()
            && !split_lua_call(value)
                .is_some_and(|(name, _)| get_ascii_lowercase(&context.functions, name).is_some())
            && parse_lua_quoted(value).is_none()
        {
            context.aliases.remove(name);
            continue;
        }
        if let Some(command) = resolve_command_expr(value, metrics, context) {
            context.aliases.insert(name.to_owned(), command);
        } else {
            context.aliases.remove(name);
        }
    }
}

/// Actor files are parsed into native commands. Resolve their player-option
/// guards before collecting sprites, so only the selected branch is retained.
pub(crate) fn resolve_player_guards(
    content: &str,
    mut evaluate: impl FnMut(&str) -> Option<bool>,
) -> Option<String> {
    if !content.contains("GetPlayerOptionsString") {
        return None;
    }
    let content = strip_lua_comments(content);
    let mut scope = HashMap::new();
    for line in content.lines().map(str::trim) {
        if line.starts_with("return ") || line.contains("Def.") {
            break;
        }
        if let Some((name, value)) = parse_local_assignment(line)
            && value.starts_with("string.find")
            && value.contains("GetPlayerOptionsString")
            && let Some(found) = evaluate(value)
        {
            scope.insert(name.to_ascii_lowercase(), found.to_string());
        }
    }
    (!scope.is_empty()).then(|| resolve_lua_conditionals(&content, &scope))
}

fn parse_local_assignment(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("local ")?;
    let (lhs, rhs) = rest.split_once('=')?;
    let name = lhs.trim();
    if name.is_empty() || !name.as_bytes().iter().all(|b| is_lua_ident(*b)) {
        return None;
    }
    Some((
        name,
        rhs.trim()
            .trim_end_matches(',')
            .trim_end_matches(';')
            .trim(),
    ))
}

fn parse_lua_color_expr(raw: &str) -> Option<String> {
    let value = raw.trim();
    let inner = if value
        .as_bytes()
        .get(.."color(".len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"color("))
        && value.ends_with(')')
    {
        value[6..value.len().saturating_sub(1)]
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
    } else {
        value.trim_matches('"').trim_matches('\'')
    };
    parse_hex_color(inner)
        .or_else(|| parse_color_list(inner))
        .map(format_color)
}

fn parse_hex_color(raw: &str) -> Option<[f32; 4]> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let byte = |idx: usize| u8::from_str_radix(&hex[idx..idx + 2], 16).ok();
    Some([
        f32::from(byte(0)?) / 255.0,
        f32::from(byte(2)?) / 255.0,
        f32::from(byte(4)?) / 255.0,
        if hex.len() == 8 {
            f32::from(byte(6)?) / 255.0
        } else {
            1.0
        },
    ])
}

fn parse_color_list(raw: &str) -> Option<[f32; 4]> {
    let mut values = raw.split(',').filter_map(parse_lua_float_expr);
    Some([
        values.next()?,
        values.next()?,
        values.next()?,
        values.next()?,
    ])
}

fn format_color(color: [f32; 4]) -> String {
    format!("{},{},{},{}", color[0], color[1], color[2], color[3])
}

fn parse_local_functions(content: &str) -> HashMap<String, LocalFunction> {
    let mut functions = HashMap::new();
    let mut cursor = 0usize;
    while let Some(rel) = content[cursor..].find("local function ") {
        let start = cursor + rel;
        if start > 0 && is_lua_ident(content.as_bytes()[start - 1]) {
            cursor = start + 1;
            continue;
        }
        let name_start = start + "local function ".len();
        let mut name_end = name_start;
        while content
            .as_bytes()
            .get(name_end)
            .is_some_and(|b| is_lua_ident(*b))
        {
            name_end += 1;
        }
        let name = content[name_start..name_end].trim();
        if name.is_empty() {
            cursor = name_end;
            continue;
        }
        let open = skip_ws(content, name_end);
        if content.as_bytes().get(open).is_none_or(|b| *b != b'(') {
            cursor = name_end;
            continue;
        }
        let Some(close) = find_matching(content, open, '(', ')') else {
            cursor = name_end;
            continue;
        };
        let Some(end_idx) = find_function_end(content, close + 1) else {
            cursor = close + 1;
            continue;
        };
        let params = parse_local_function_params(&content[open + 1..close]);
        functions.insert(
            name.to_ascii_lowercase(),
            LocalFunction {
                params,
                body: content[close + 1..end_idx].to_string(),
            },
        );
        cursor = end_idx + "end".len();
    }
    functions
}

fn parse_local_function_params(raw: &str) -> Vec<String> {
    itg_call_args(raw)
        .filter(|param| param.as_bytes().iter().all(|b| is_lua_ident(*b)))
        .map(str::to_owned)
        .collect()
}

fn find_post_call_commands(
    content: &str,
    call_close: usize,
    metrics: &noteskin_itg::IniData,
    command_context: &CommandContext,
) -> (HashMap<String, String>, usize) {
    let mut after = skip_ws(content, call_close + 1);
    if !content
        .get(after..)
        .is_some_and(|tail| tail.starts_with(".."))
    {
        return (HashMap::new(), call_close + 1);
    }
    after += 2;
    after = skip_ws(content, after);
    if content.as_bytes().get(after).is_none_or(|ch| *ch != b'{') {
        return (HashMap::new(), call_close + 1);
    }
    let Some(end) = find_matching(content, after, '{', '}') else {
        return (HashMap::new(), call_close + 1);
    };
    (
        parse_commands_block(&content[after + 1..end], metrics, command_context),
        end + 1,
    )
}

fn find_post_call_frame_override(content: &str, call_close: usize) -> Option<usize> {
    let mut after = skip_ws(content, call_close + 1);
    if !content
        .get(after..)
        .is_some_and(|tail| tail.starts_with(".."))
    {
        return None;
    }
    after += 2;
    after = skip_ws(content, after);
    if content.as_bytes().get(after).is_none_or(|ch| *ch != b'{') {
        return None;
    }
    let end = find_matching(content, after, '{', '}')?;
    parse_frame_override_block(&content[after + 1..end])
}

fn find_post_call_property(content: &str, call_close: usize, property: &str) -> Option<String> {
    let mut after = skip_ws(content, call_close + 1);
    if !content
        .get(after..)
        .is_some_and(|tail| tail.starts_with(".."))
    {
        return None;
    }
    after += 2;
    after = skip_ws(content, after);
    if content.as_bytes().get(after).is_none_or(|ch| *ch != b'{') {
        return None;
    }
    let end = find_matching(content, after, '{', '}')?;
    for raw in content[after + 1..end].lines() {
        let line = raw
            .split_once("--")
            .map_or(raw, |(prefix, _)| prefix)
            .trim()
            .trim_end_matches(',')
            .trim_end_matches(';')
            .trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case(property) {
            return Some(value.trim().to_string());
        }
    }
    None
}

#[must_use]
pub fn actor_condition_matches(condition: &str, button: &str, steps_type: &str) -> bool {
    condition
        .split(" and ")
        .all(|term| actor_condition_term(term, button, steps_type).unwrap_or(true))
}

fn actor_condition_term(term: &str, button: &str, steps_type: &str) -> Option<bool> {
    let term = term.trim();
    let (lhs, rhs, equal) = if let Some((lhs, rhs)) = term.split_once("~=") {
        (lhs, rhs, false)
    } else if let Some((lhs, rhs)) = term.split_once("==") {
        (lhs, rhs, true)
    } else {
        return match term {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
    };
    let lhs = lhs.trim();
    let actual = if lhs.contains("Var \"Button\"") || lhs.contains("Var 'Button'") {
        button
    } else if lhs.contains("GetCurrentStyle") && lhs.contains("GetStepsType") {
        steps_type
    } else {
        return None;
    };
    let expected = parse_lua_quoted(rhs.trim())?;
    Some(actual.eq_ignore_ascii_case(&expected) == equal)
}

fn parse_frame_override_block(block: &str) -> Option<usize> {
    let marker_idx = block.find("Frames")?;
    let tail = &block[marker_idx + "Frames".len()..];
    let eq_idx = tail.find('=')?;
    let after_eq = marker_idx + "Frames".len() + eq_idx + 1;
    let bytes = block.as_bytes();
    let mut open = after_eq;
    while open < bytes.len() && bytes[open].is_ascii_whitespace() {
        open += 1;
    }
    if bytes.get(open).is_none_or(|b| *b != b'{') {
        return None;
    }
    let close = find_matching(block, open, '{', '}')?;
    let frames = &block[open + 1..close];
    let frame_key_idx = frames.find("Frame")?;
    let frame_tail = &frames[frame_key_idx + "Frame".len()..];
    let frame_eq = frame_tail.find('=')?;
    let digits = frame_tail[frame_eq + 1..].trim_start();
    let end = digits
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    digits[..end].parse::<usize>().ok()
}

fn find_enclosing_loadactor_for_noteskin(
    content: &str,
    call_start: usize,
    call_close: usize,
) -> Option<(&str, usize)> {
    let mut search_end = call_start;
    while let Some(pos) = content[..search_end].rfind("LoadActor(") {
        if content
            .as_bytes()
            .get(pos.saturating_sub(1))
            .is_some_and(|b| *b == b':')
        {
            search_end = pos;
            continue;
        }
        let open = pos + "LoadActor".len();
        let Some(outer_close) = find_matching(content, open, '(', ')') else {
            search_end = pos;
            continue;
        };
        if pos < call_start && outer_close >= call_close {
            let mut args = itg_call_args(&content[open + 1..outer_close]);
            let wrapper = args.next()?;
            args.next()?;
            return Some((wrapper, outer_close));
        }
        search_end = pos;
    }
    None
}

fn parse_sprite_block(
    block: &str,
    metrics: &noteskin_itg::IniData,
    command_context: &CommandContext,
) -> Option<ItgLuaSpriteDecl> {
    let mut texture_expr = None;
    let mut frame0 = 0usize;
    let mut frame_count = 1usize;
    let mut frame_state_max = 0usize;
    let mut frame_seen = false;
    let mut frame_indices = HashMap::<usize, usize>::new();
    let mut frame_delays = HashMap::<usize, f32>::new();
    let mut commands = HashMap::new();
    for raw in block.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with("--") {
            continue;
        }
        if let Some((prefix, _)) = line.split_once("--") {
            line = prefix.trim();
        }
        let line = line.trim_end_matches(',').trim_end_matches(';').trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let value = v.trim();
        if key.eq_ignore_ascii_case("Texture") {
            texture_expr = Some(resolve_resource_expr(value, command_context));
            continue;
        }
        if key.eq_ignore_ascii_case("Frames")
            && let Some((linear_count, linear_delays)) = parse_linear_frames_expr(value)
        {
            frame_count = linear_count.max(1);
            frame_delays = linear_delays.into_iter().enumerate().collect();
            continue;
        }
        if let Some(idx) = parse_numbered_actor_key(key, b"frame") {
            if let Ok(parsed) = value
                .split(';')
                .next()
                .unwrap_or(value)
                .trim()
                .parse::<usize>()
            {
                frame_seen = true;
                frame_state_max = frame_state_max.max(idx);
                if idx == 0 {
                    frame0 = parsed;
                }
                frame_indices.insert(idx, parsed);
            }
            continue;
        }
        if let Some(idx) = parse_numbered_actor_key(key, b"delay") {
            if let Some(delay) = parse_lua_float_token(value) {
                frame_delays.insert(idx, delay.max(0.0));
            }
            continue;
        }
        if has_command_suffix(key)
            && let Some(cmd) = resolve_command_expr(value, metrics, command_context)
        {
            commands.insert(key.to_ascii_lowercase(), cmd);
        }
    }
    for (k, v) in parse_function_commands(block, command_context) {
        commands.insert(k, v);
    }
    if frame_seen {
        frame_count = frame_state_max.saturating_add(1).max(1);
    }
    let frame_indices = if frame_indices.is_empty() {
        None
    } else {
        let mut indices = vec![0usize; frame_count];
        let mut last_frame = 0usize;
        for (idx, out) in indices.iter_mut().enumerate() {
            if let Some(frame) = frame_indices.get(&idx).copied() {
                last_frame = frame;
            }
            *out = last_frame;
        }
        Some(indices)
    };
    let frame_delays = if frame_delays.is_empty() {
        None
    } else {
        let mut delays = vec![frame_delays.get(&0).copied().unwrap_or(1.0); frame_count];
        for (idx, delay) in frame_delays {
            if idx < delays.len() {
                delays[idx] = delay.max(0.0);
            }
        }
        Some(delays)
    };
    Some(ItgLuaSpriteDecl {
        texture_expr: texture_expr?,
        frame0,
        frame_count,
        frame_indices,
        frame_delays,
        commands,
    })
}

fn strip_wrapped_parens(raw: &str) -> &str {
    let mut value = raw.trim();
    loop {
        if !(value.starts_with('(') && value.ends_with(')')) {
            break;
        }
        let Some(close) = find_matching(value, 0, '(', ')') else {
            break;
        };
        if close + 1 != value.len() {
            break;
        }
        value = value[1..value.len() - 1].trim();
    }
    value
}

fn parse_lua_float_expr(raw: &str) -> Option<f32> {
    let value = strip_wrapped_parens(raw.trim().trim_end_matches(';'));
    if let Some(v) = parse_lua_float_token(value) {
        return Some(v);
    }
    let bytes = value.as_bytes();
    let mut depth = 0usize;
    for (idx, b) in bytes.iter().enumerate() {
        match *b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'/' if depth == 0 => {
                let lhs = value[..idx].trim();
                let rhs = value[idx + 1..].trim();
                let denom = parse_lua_float_expr(rhs)?;
                if denom.abs() <= f32::EPSILON {
                    return None;
                }
                return Some(parse_lua_float_expr(lhs)? / denom);
            }
            _ => {}
        }
    }
    None
}

fn parse_model_block(
    block: &str,
    metrics: &noteskin_itg::IniData,
    command_context: &CommandContext,
) -> Option<ItgLuaModelDecl> {
    let mut meshes_expr = None;
    let mut materials_expr = None;
    let mut bones_expr = None;
    let mut texture_expr = None;
    let mut frame0 = 0usize;
    let mut commands = HashMap::new();
    for raw in block.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with("--") {
            continue;
        }
        if let Some((prefix, _)) = line.split_once("--") {
            line = prefix.trim();
        }
        let line = line.trim_end_matches(',').trim_end_matches(';').trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let value = v.trim();
        if key.eq_ignore_ascii_case("Meshes") {
            meshes_expr = Some(value.to_string());
            continue;
        }
        if key.eq_ignore_ascii_case("Materials") {
            materials_expr = Some(value.to_string());
            continue;
        }
        if key.eq_ignore_ascii_case("Bones") {
            bones_expr = Some(value.to_string());
            continue;
        }
        if key.eq_ignore_ascii_case("Texture") {
            texture_expr = Some(value.to_string());
            continue;
        }
        if key.eq_ignore_ascii_case("frame0000") {
            if let Ok(parsed) = value.parse::<usize>() {
                frame0 = parsed;
            }
            continue;
        }
        if has_command_suffix(key)
            && let Some(cmd) = resolve_command_expr(value, metrics, command_context)
        {
            commands.insert(key.to_ascii_lowercase(), cmd);
        }
    }
    for (k, v) in parse_function_commands(block, command_context) {
        commands.insert(k, v);
    }
    if meshes_expr.is_none() && materials_expr.is_none() && texture_expr.is_none() {
        return None;
    }
    Some(ItgLuaModelDecl {
        meshes_expr,
        materials_expr,
        bones_expr,
        texture_expr,
        frame0,
        commands,
    })
}

fn parse_loadactor_args(args: &str, context: &CommandContext) -> Option<(Option<String>, String)> {
    let mut args = itg_call_args(args);
    let button = args.next()?;
    let element = args.next()?;
    Some((
        resolve_string_expr(button, context),
        resolve_string_expr(element, context)?,
    ))
}

fn resolve_string_expr(mut expr: &str, context: &CommandContext) -> Option<String> {
    let mut out = String::new();
    loop {
        expr = expr.trim_start();
        let first = *expr.as_bytes().first()?;
        let end = if matches!(first, b'\'' | b'"') {
            let mut end = 1;
            while let Some(&byte) = expr.as_bytes().get(end) {
                if byte == first {
                    break;
                }
                end += if byte == b'\\' { 2 } else { 1 };
            }
            let value = parse_lua_quoted(expr.get(..end + 1)?)?;
            out.push_str(&value);
            end + 1
        } else {
            let end = expr.bytes().take_while(|byte| is_lua_ident(*byte)).count();
            out.push_str(context.aliases.get(&expr[..end])?);
            end
        };
        expr = expr[end..].trim_start();
        if expr.is_empty() {
            return Some(out);
        }
        expr = expr.strip_prefix("..")?;
    }
}

fn resolve_resource_expr(expr: &str, context: &CommandContext) -> String {
    if let Some(args) = expr.strip_prefix("NOTESKIN:GetPath")
        && let Some(args) = args
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
    {
        let mut args = itg_call_args(args);
        if let (Some(button), Some(element)) = (args.next(), args.next())
            && (parse_lua_quoted(button).is_none() || parse_lua_quoted(element).is_none())
            && let (Some(button), Some(element)) = (
                resolve_string_expr(button, context),
                resolve_string_expr(element, context),
            )
        {
            return format!("NOTESKIN:GetPath({button:?},{element:?})");
        }
    } else if parse_lua_quoted(expr).is_none()
        && let Some(path) = resolve_string_expr(expr, context)
    {
        return format!("{path:?}");
    }
    expr.to_owned()
}

fn actor_frame_rotation(
    block: &str,
    metrics: &noteskin_itg::IniData,
    context: &CommandContext,
) -> f32 {
    // Read this frame's commands, excluding child tables. Skip whole functions
    // so tables inside an Init callback remain part of the callback.
    let bytes = block.as_bytes();
    let mut own = String::with_capacity(block.len());
    let mut cursor = 0;
    let mut start = 0;
    let mut quote = 0;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if quote != 0 {
            if b == b'\\' {
                cursor += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
        } else if b == b'\'' || b == b'"' {
            quote = b;
        } else if bytes[cursor..].starts_with(b"function")
            && token_boundary(bytes, cursor, 8)
            && let Some(end) = find_function_end(block, cursor + 8)
        {
            cursor = end + 3;
            continue;
        } else if b == b'{'
            && let Some(end) = find_matching(block, cursor, '{', '}')
        {
            own.push_str(&block[start..cursor]);
            own.push_str("{}");
            cursor = end + 1;
            start = cursor;
            continue;
        }
        cursor += 1;
    }
    own.push_str(&block[start..]);
    let commands = parse_commands_block(&own, metrics, context);
    let mut rotation = 0.0;
    for token in commands
        .get("initcommand")
        .into_iter()
        .flat_map(|script| script.split(';'))
    {
        let Some(token) = split_script_token(token.trim()) else {
            continue;
        };
        if parse_script_tween(token.command(), token.args()).is_some()
            || parse_script_sleep(token.command(), token.args()).is_some()
        {
            break;
        }
        match parse_script_actor_mod(token.command(), token.args()) {
            Some(ScriptActorMod::RotationZ(value)) => rotation = value,
            Some(ScriptActorMod::AddRotationZ(value)) => rotation += value,
            _ => {}
        }
    }
    rotation
}

fn parse_commands_block(
    block: &str,
    metrics: &noteskin_itg::IniData,
    command_context: &CommandContext,
) -> HashMap<String, String> {
    let mut commands = HashMap::new();
    for raw in block.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with("--") {
            continue;
        }
        if let Some((prefix, _)) = line.split_once("--") {
            line = prefix.trim();
        }
        let line = line.trim_end_matches(',').trim_end_matches(';').trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if !has_command_suffix(key) {
            continue;
        }
        if let Some(cmd) = resolve_command_expr(v.trim(), metrics, command_context) {
            commands.insert(key.to_ascii_lowercase(), cmd);
        }
    }
    for (k, v) in parse_function_commands(block, command_context) {
        commands.insert(k, v);
    }
    commands
}

fn parse_function_commands(
    block: &str,
    command_context: &CommandContext,
) -> HashMap<String, String> {
    let mut commands = HashMap::new();
    let scope = HashMap::new();
    let bytes = block.as_bytes();
    let mut cursor = 0usize;
    while let Some(eq_rel) = block[cursor..].find('=') {
        let eq = cursor + eq_rel;
        let key_start = block[..eq]
            .rfind(['\n', '\r', '{', ';', ','])
            .map_or(0, |idx| idx + 1);
        let key = block[key_start..eq].trim();
        if !has_command_suffix(key) {
            cursor = eq + 1;
            continue;
        }
        let mut rhs = skip_ws(block, eq + 1);
        if !block.get(rhs..).is_some_and(|s| s.starts_with("function")) {
            cursor = eq + 1;
            continue;
        }
        rhs += "function".len();
        let Some(param_open_rel) = block[rhs..].find('(') else {
            cursor = eq + 1;
            continue;
        };
        let param_open = rhs + param_open_rel;
        let Some(param_close) = find_matching(block, param_open, '(', ')') else {
            cursor = eq + 1;
            continue;
        };
        let body_start = param_close + 1;
        let Some(end_idx) = find_function_end(block, body_start) else {
            cursor = eq + 1;
            continue;
        };
        if let Some(receiver) = actor_parameter(&block[param_open + 1..param_close])
            && let Some(cmd) = parse_actor_chain_commands_scoped(
                &block[body_start..end_idx],
                receiver,
                command_context,
                &scope,
            )
        {
            commands.insert(key.to_ascii_lowercase(), cmd);
        }
        cursor = end_idx + 3;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
    }
    commands
}

fn find_function_end(content: &str, mut cursor: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut depth = 1usize;
    let mut quote = 0u8;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            cursor += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            cursor += 1;
            continue;
        }
        if content[cursor..].starts_with("function")
            && token_boundary(bytes, cursor, "function".len())
        {
            depth += 1;
            cursor += "function".len();
            continue;
        }
        if content[cursor..].starts_with("if") && token_boundary(bytes, cursor, "if".len()) {
            depth += 1;
            cursor += "if".len();
            continue;
        }
        if content[cursor..].starts_with("end") && token_boundary(bytes, cursor, "end".len()) {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(cursor);
            }
            cursor += "end".len();
            continue;
        }
        cursor += 1;
    }
    None
}

const fn token_boundary(bytes: &[u8], start: usize, len: usize) -> bool {
    let prev_ok = start == 0 || !is_lua_ident(bytes[start - 1]);
    let end = start + len;
    let next_ok = end >= bytes.len() || !is_lua_ident(bytes[end]);
    prev_ok && next_ok
}

const fn is_lua_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn resolve_command_expr(
    raw: &str,
    metrics: &noteskin_itg::IniData,
    command_context: &CommandContext,
) -> Option<String> {
    let value = raw
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(';')
        .trim();
    if let Some(command) = command_context.aliases.get(value) {
        return Some(command.clone());
    }
    if let Some(function) = get_ascii_lowercase(&command_context.functions, value) {
        return Some(
            function
                .params
                .first()
                .and_then(|receiver| {
                    parse_actor_chain_commands_scoped(
                        &function.body,
                        receiver,
                        command_context,
                        &HashMap::new(),
                    )
                })
                .unwrap_or_default(),
        );
    }
    if value.starts_with("function") {
        return Some(resolve_lua_function_command(value, command_context).unwrap_or_default());
    }
    if let Some(metric) = resolve_metric_command_expr(value, metrics) {
        return metric;
    }
    if value.starts_with("cmd(") && value.ends_with(')') {
        return Some(value[4..value.len() - 1].trim().to_string());
    }
    if let Some(command) = resolve_helper_command(value, command_context) {
        return Some(command);
    }
    if let Some(q) = parse_lua_quoted(value) {
        return Some(q);
    }
    Some(value.to_string())
}

fn resolve_metric_command_expr(
    value: &str,
    metrics: &noteskin_itg::IniData,
) -> Option<Option<String>> {
    if !value.starts_with("NOTESKIN:GetMetricA(") {
        return None;
    }
    let mut args = itg_quoted_strings(value);
    let section = args.next()?;
    let key = args.next()?;
    Some(metrics.get(section, key).map(str::to_string))
}

fn resolve_lua_function_command(value: &str, context: &CommandContext) -> Option<String> {
    let mut rhs = value.find("function")? + "function".len();
    rhs = skip_ws(value, rhs);
    let param_open = *value.as_bytes().get(rhs)?;
    if param_open != b'(' {
        return None;
    }
    let param_close = find_matching(value, rhs, '(', ')')?;
    let receiver = actor_parameter(&value[rhs + 1..param_close])?;
    let body_start = param_close + 1;
    let end_idx = find_function_end(value, body_start)?;
    parse_actor_chain_commands_scoped(
        &value[body_start..end_idx],
        receiver,
        context,
        &HashMap::new(),
    )
    .or_else(|| Some(String::new()))
}

fn resolve_helper_command(value: &str, context: &CommandContext) -> Option<String> {
    let (name, args) = split_lua_call(value)?;
    let function = get_ascii_lowercase(&context.functions, name)?;
    let scope = function
        .params
        .iter()
        .zip(args)
        .map(|(param, arg)| {
            (
                param.to_ascii_lowercase(),
                context
                    .resolve_command_arg(arg, &HashMap::new())
                    .into_owned(),
            )
        })
        .collect::<HashMap<_, _>>();
    let Some((receiver, body)) = return_function_body(&function.body) else {
        return Some(String::new());
    };
    let body = resolve_lua_conditionals(body, &scope);
    Some(parse_actor_chain_commands_scoped(&body, receiver, context, &scope).unwrap_or_default())
}

impl CommandContext {
    fn resolve_command_arg<'a>(
        &'a self,
        raw: &'a str,
        scope: &'a HashMap<String, String>,
    ) -> Cow<'a, str> {
        let key = raw.trim().trim_matches('"').trim_matches('\'');
        get_ascii_lowercase_from_two(scope, &self.colors, key)
            .map(|value| Cow::Borrowed(value.as_str()))
            .or_else(|| parse_lua_color_expr(raw).map(Cow::Owned))
            .unwrap_or_else(|| {
                let raw = raw.trim();
                let mut out = String::new();
                let bytes = raw.as_bytes();
                let mut start = 0;
                let mut cursor = 0;
                let mut quote = 0;
                while cursor < bytes.len() {
                    let b = bytes[cursor];
                    if quote != 0 {
                        if b == b'\\' {
                            cursor += 2;
                            continue;
                        }
                        if b == quote {
                            quote = 0;
                        }
                    } else if b == b'\'' || b == b'"' {
                        quote = b;
                    } else if b.is_ascii_alphabetic() || b == b'_' {
                        let name_start = cursor;
                        while bytes.get(cursor).is_some_and(|b| is_lua_ident(*b)) {
                            cursor += 1;
                        }
                        if let Some(value) = self.numbers.get(&raw[name_start..cursor]) {
                            out.push_str(&raw[start..name_start]);
                            out.push_str(value);
                            start = cursor;
                        }
                        continue;
                    }
                    cursor += 1;
                }
                if out.is_empty() {
                    Cow::Borrowed(raw)
                } else {
                    out.push_str(&raw[start..]);
                    Cow::Owned(out)
                }
            })
    }
}

fn get_ascii_lowercase<'a, V>(map: &'a HashMap<String, V>, key: &str) -> Option<&'a V> {
    with_ascii_lowercase_key(key, |normalized| map.get(normalized))
}

fn get_ascii_lowercase_from_two<'a, V>(
    first: &'a HashMap<String, V>,
    second: &'a HashMap<String, V>,
    key: &str,
) -> Option<&'a V> {
    with_ascii_lowercase_key(key, |normalized| {
        first.get(normalized).or_else(|| second.get(normalized))
    })
}

fn with_ascii_lowercase_key<T>(key: &str, use_key: impl FnOnce(&str) -> T) -> T {
    if !key.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return use_key(key);
    }
    if key.len() <= STACK_LOWERCASE_KEY_CAPACITY {
        let mut normalized = [0_u8; STACK_LOWERCASE_KEY_CAPACITY];
        normalized[..key.len()].copy_from_slice(key.as_bytes());
        normalized[..key.len()].make_ascii_lowercase();
        // SAFETY: `normalized` starts as valid UTF-8 copied from `key`, and
        // ASCII case conversion cannot change UTF-8 byte structure.
        let normalized = unsafe { std::str::from_utf8_unchecked(&normalized[..key.len()]) };
        return use_key(normalized);
    }
    let normalized = key.to_ascii_lowercase();
    use_key(&normalized)
}

fn parse_numbered_actor_key(key: &str, prefix: &[u8]) -> Option<usize> {
    let (key_prefix, digits) = key.as_bytes().split_at_checked(prefix.len())?;
    if !key_prefix.eq_ignore_ascii_case(prefix)
        || digits.is_empty()
        || !digits.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn has_command_suffix(key: &str) -> bool {
    key.as_bytes()
        .get(key.len().saturating_sub("command".len())..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"command"))
}

fn actor_parameter(params: &str) -> Option<&str> {
    let receiver = params.split(',').next()?.trim();
    (receiver
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && receiver.bytes().all(is_lua_ident))
    .then_some(receiver)
}

fn return_function_body(body: &str) -> Option<(&str, &str)> {
    let return_idx = body.find("return")?;
    let mut cursor = return_idx + "return".len();
    cursor = skip_ws(body, cursor);
    if !body.get(cursor..).is_some_and(|tail| {
        tail.starts_with("function") && token_boundary(body.as_bytes(), cursor, "function".len())
    }) {
        return None;
    }
    cursor += "function".len();
    cursor = skip_ws(body, cursor);
    if body.as_bytes().get(cursor).is_none_or(|b| *b != b'(') {
        return None;
    }
    let params_close = find_matching(body, cursor, '(', ')')?;
    let receiver = actor_parameter(&body[cursor + 1..params_close])?;
    let body_start = params_close + 1;
    let body_end = find_function_end(body, body_start)?;
    Some((receiver, &body[body_start..body_end]))
}

fn parse_actor_chain_commands_scoped(
    body: &str,
    receiver: &str,
    context: &CommandContext,
    scope: &HashMap<String, String>,
) -> Option<String> {
    let resolved;
    let body = if context.scope.is_empty() {
        body
    } else {
        resolved = resolve_lua_conditionals(body, &context.scope);
        &resolved
    };
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut read_aux = false;
    while let Some(mut name_start) = find_actor_method(body, cursor, receiver) {
        loop {
            let Some((name, args, next)) = parse_lua_method_call(body, name_start) else {
                cursor = name_start;
                break;
            };
            // GetAux returns a number, not the actor. A read in a condition
            // is not an animation command or the start of an actor chain.
            if name.eq_ignore_ascii_case("getaux") {
                read_aux = true;
                cursor = next;
                break;
            }
            if out.capacity() == 0 {
                out.reserve(body.len());
            }
            if !out.is_empty() {
                out.push(';');
            }
            out.push_str(name);
            for arg in args {
                out.push(',');
                out.push_str(&context.resolve_command_arg(arg, scope));
            }
            cursor = next;

            let chain = skip_ws(body, next);
            if body.as_bytes().get(chain).is_some_and(|b| *b == b':') {
                name_start = skip_ws(body, chain + 1);
                continue;
            }
            break;
        }
    }
    (!out.is_empty() || read_aux).then_some(out)
}

fn find_actor_method(body: &str, mut cursor: usize, receiver: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    while cursor < bytes.len() {
        if matches!(bytes[cursor], b'\'' | b'"') {
            let quote = bytes[cursor];
            cursor += 1;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\\' {
                    cursor += 2;
                    continue;
                }
                let end = bytes[cursor] == quote;
                cursor += 1;
                if end {
                    break;
                }
            }
            continue;
        }
        if bytes[cursor..].starts_with(receiver.as_bytes())
            && token_boundary(bytes, cursor, receiver.len())
            && !cursor
                .checked_sub(1)
                .is_some_and(|prev| matches!(bytes[prev], b'.' | b':'))
        {
            let colon = skip_ws(body, cursor + receiver.len());
            if bytes.get(colon) == Some(&b':') {
                return Some(skip_ws(body, colon + 1));
            }
        }
        cursor += 1;
    }
    None
}

fn parse_lua_method_call(body: &str, name_start: usize) -> Option<(&str, ItgCallArgs<'_>, usize)> {
    let bytes = body.as_bytes();
    let mut name_end = name_start;
    while name_end < bytes.len() && is_lua_ident(bytes[name_end]) {
        name_end += 1;
    }
    if name_end == name_start {
        return None;
    }
    let open = skip_ws(body, name_end);
    if bytes.get(open).is_none_or(|b| *b != b'(') {
        return None;
    }
    let close = find_matching(body, open, '(', ')')?;
    Some((
        body[name_start..name_end].trim(),
        itg_call_args(&body[open + 1..close]),
        close + 1,
    ))
}

fn resolve_lua_conditionals(body: &str, scope: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    while let Some(if_idx) = find_lua_keyword(body, cursor, "if") {
        out.push_str(&body[cursor..if_idx]);
        let condition_start = skip_ws(body, if_idx + "if".len());
        let Some(then_idx) = find_lua_keyword(body, condition_start, "then") else {
            out.push_str(&body[if_idx..]);
            return out;
        };
        let Some((else_idx, end_idx)) = find_lua_if_close(body, then_idx + "then".len()) else {
            out.push_str(&body[if_idx..]);
            return out;
        };
        let condition = body[condition_start..then_idx].trim();
        let then_body = &body[then_idx + "then".len()..else_idx.unwrap_or(end_idx)];
        let Some(take_then) = eval_lua_condition(condition, scope) else {
            out.push_str(&body[if_idx..end_idx + 3]);
            cursor = end_idx + 3;
            continue;
        };
        if take_then {
            out.push_str(&resolve_lua_conditionals(then_body, scope));
        } else if let Some(idx) = else_idx {
            let rest = &body[idx + 4..end_idx];
            if rest.starts_with("if") {
                out.push_str(&resolve_lua_conditionals(&format!("{rest} end"), scope));
            } else {
                out.push_str(&resolve_lua_conditionals(rest, scope));
            }
        }
        cursor = end_idx + "end".len();
    }
    out.push_str(&body[cursor..]);
    out
}

fn find_lua_keyword(content: &str, mut cursor: usize, keyword: &str) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut quote = 0u8;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            cursor += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            cursor += 1;
            continue;
        }
        if content[cursor..].starts_with(keyword) && token_boundary(bytes, cursor, keyword.len()) {
            return Some(cursor);
        }
        cursor += 1;
    }
    None
}

fn find_lua_if_close(content: &str, mut cursor: usize) -> Option<(Option<usize>, usize)> {
    let bytes = content.as_bytes();
    let mut quote = 0u8;
    let mut depth = 1usize;
    let mut else_idx = None;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            cursor += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            cursor += 1;
            continue;
        }
        if content[cursor..].starts_with("function")
            && token_boundary(bytes, cursor, "function".len())
        {
            depth += 1;
            cursor += "function".len();
            continue;
        }
        if content[cursor..].starts_with("if") && token_boundary(bytes, cursor, "if".len()) {
            depth += 1;
            cursor += "if".len();
            continue;
        }
        if (content[cursor..].starts_with("elseif") && token_boundary(bytes, cursor, 6)
            || content[cursor..].starts_with("else") && token_boundary(bytes, cursor, 4))
            && depth == 1
        {
            else_idx.get_or_insert(cursor);
            cursor += if content[cursor..].starts_with("elseif") {
                6
            } else {
                4
            };
            continue;
        }
        if content[cursor..].starts_with("end") && token_boundary(bytes, cursor, "end".len()) {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some((else_idx, cursor));
            }
            cursor += "end".len();
            continue;
        }
        cursor += 1;
    }
    None
}

fn eval_lua_condition(condition: &str, scope: &HashMap<String, String>) -> Option<bool> {
    eval_lua_condition_inner(condition, scope, 0)
}

/// Find operators only outside string literals and nested expressions. In
/// particular, a button comparison followed by "or button == ..." must not
/// be consumed as one quoted comparison value.
fn condition_operator(condition: &str, operator: &str, keyword: bool) -> Option<usize> {
    let bytes = condition.as_bytes();
    let mut cursor = 0;
    let mut depth = 0usize;
    let mut quote = 0;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if quote != 0 {
            if byte == b'\\' {
                cursor += 2;
                continue;
            }
            if byte == quote {
                quote = 0;
            }
        } else {
            if depth == 0
                && bytes[cursor..].starts_with(operator.as_bytes())
                && (!keyword || token_boundary(bytes, cursor, operator.len()))
            {
                return Some(cursor);
            }
            match byte {
                b'\'' | b'"' => quote = byte,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        cursor += 1;
    }
    None
}

fn eval_lua_condition_inner(
    condition: &str,
    scope: &HashMap<String, String>,
    depth: usize,
) -> Option<bool> {
    if depth > 32 {
        return None;
    }
    let condition = condition.trim();
    let eval = |term| eval_lua_condition_inner(term, scope, depth + 1);
    if let Some(group) = condition.strip_prefix('(')
        && condition_operator(group, ")", false) == Some(group.len().saturating_sub(1))
    {
        return eval(&group[..group.len() - 1]);
    }
    // Lua's and binds more tightly than or; both short-circuit. Keep unknown
    // operands unknown rather than choosing an unsupported callback branch.
    if let Some(pos) = condition_operator(condition, "or", true) {
        return Some(eval(&condition[..pos])? || eval(&condition[pos + 2..])?);
    }
    if let Some(pos) = condition_operator(condition, "and", true) {
        return Some(eval(&condition[..pos])? && eval(&condition[pos + 3..])?);
    }
    if let Some(rest) = condition.strip_prefix("not ") {
        return eval(rest).map(|value| !value);
    }
    for (operator, equal) in [("==", true), ("~=", false)] {
        if let Some(pos) = condition_operator(condition, operator, false) {
            let (left, right) = (&condition[..pos], &condition[pos + operator.len()..]);
            let value = |term: &str| {
                if split_lua_call(term.trim()).is_some_and(|(name, mut args)| {
                    name == "ProductFamily" && args.next().is_none()
                }) {
                    return Some("ITGmania".to_owned());
                }
                parse_lua_quoted(term.trim()).or_else(|| {
                    get_ascii_lowercase(scope, term.trim())
                        .and_then(|value| parse_lua_quoted(value))
                })
            };
            return Some((value(left)? == value(right)?) == equal);
        }
    }
    let key = condition.trim_matches('"').trim_matches('\'');
    get_ascii_lowercase(scope, key)
        .map(|value| parse_lua_bool(value))
        .or_else(|| {
            matches!(condition, "true" | "false" | "nil").then(|| parse_lua_bool(condition))
        })
}

fn split_lua_call(value: &str) -> Option<(&str, ItgCallArgs<'_>)> {
    let open = value.find('(')?;
    let name = value[..open].trim();
    if name.is_empty() || !name.as_bytes().iter().all(|b| is_lua_ident(*b)) {
        return None;
    }
    let close = find_matching(value, open, '(', ')')?;
    if close + 1 != value.len() {
        return None;
    }
    Some((name, itg_call_args(&value[open + 1..close])))
}

fn parse_lua_bool(raw: &str) -> bool {
    let value = raw.trim().trim_matches('"').trim_matches('\'');
    value.eq_ignore_ascii_case("true") || value == "1"
}

fn parse_lua_quoted(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(';')
        .trim();
    if trimmed.len() < 2 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let quote = bytes[0];
    ((quote == b'"' || quote == b'\'') && bytes[trimmed.len() - 1] == quote)
        .then(|| trimmed[1..trimmed.len() - 1].to_string())
}

fn find_matching(content: &str, open_idx: usize, open: char, close: char) -> Option<usize> {
    crate::lua::itg_find_matching(content, open_idx, open, close)
}

const fn skip_ws(content: &str, mut idx: usize) -> usize {
    let bytes = content.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn parse_lua_float_token(raw: &str) -> Option<f32> {
    let value = raw.trim().trim_matches('"').trim_matches('\'');
    if value.is_empty() {
        return None;
    }
    if let Ok(v) = value.parse::<f32>() {
        return Some(v);
    }
    (value.contains(',') && !value.contains('.'))
        .then(|| value.replace(',', "."))
        .and_then(|patched| patched.parse::<f32>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aux_reads_are_not_actor_commands() {
        let read = "function(self) if self:getaux() > 0 then Other:Notify() end end";
        let script = format!(
            r#"return Def.Sprite {{
            Texture="particle.png";
            BrightCommand={read};
            JudgmentCommand=function(self)
                local value = self:getaux()
                self:finishtweening():rotationz(math.random() * 360)
            end;
        }}"#
        );
        let actor = parse_actor_decl(&script, &noteskin_itg::IniData::default());
        let commands = &actor.sprites[0].commands;
        assert_eq!(commands["brightcommand"], "");
        assert_eq!(
            commands["judgmentcommand"],
            "finishtweening;rotationz,math.random() * 360"
        );
        assert_eq!(crate::script::normalized_script_command(read), "");
        assert_eq!(
            crate::script::normalized_script_command(
                "local value = self:getaux(); self:rotationz(90)"
            ),
            "rotationz,90"
        );
    }

    #[test]
    fn named_hold_emitter_preserves_interval_and_child_count() {
        let script = r#"
local flash = NOTESKIN:LoadActor(Var "Button", "Flash Dim")..{
    Name="held",
    InitCommand=function(self) self:blend(Blend.Add):diffuse(0,0,0,0) end,
    FlashCommand=function(self) self:diffuse(1,1,0,0.9):linear(9/60):diffuse(0,0,0,1) end,
}
return Def.ActorFrame {
    InitCommand=function(self)
        self.emitting=false
        self.emitnumber=1
        self.emissions=self:GetChild("held")
    end,
    HoldingOnCommand=function(self) self.emitting=true; self:finishtweening():playcommand("Emit") end,
    HoldingOffCommand=function(self) self.emitting=false end,
    RollOnCommand=function(self) self.emitting=true; self:finishtweening():playcommand("Emit") end,
    RollOffCommand=function(self) self.emitting=false end,
    EmitCommand=function(self)
        self.emissions[self.emitnumber]:finishtweening():playcommand("Flash")
        if self.emitnumber==3 then self.emitnumber=1 else self.emitnumber=self.emitnumber+1 end
        if self.emitting then self:sleep(4/60):queuecommand("Emit") end
    end,
    flash, flash, flash,
}
"#;
        let metrics = noteskin_itg::IniData::default();
        let decl = parse_actor_decl(script, &metrics);
        for key in [ITG_HOLD_EMITTER, ITG_ROLL_EMITTER] {
            let (delay, count) = decl.refs[0].commands[key].split_once(',').unwrap();
            assert_eq!(count, "3");
            assert!((delay.parse::<f32>().unwrap() - 4.0 / 60.0).abs() < 1e-6);
        }
        // A named Flash sprite alone does not establish the looping protocol.
        for changed in [
            script.replace("self:GetChild(\"held\")", "self:GetChild(\"unrelated\")"),
            script.replace("self:sleep(4/60)", "self:sleep(0)"),
            script.replace("self.emitnumber==3", "self.emitnumber==1000"),
            script.replace("self.emitting=false end", "self.emitting=true end"),
        ] {
            let decl = parse_actor_decl(&changed, &metrics);
            assert!(!decl.refs[0].commands.contains_key(ITG_HOLD_EMITTER));
            assert!(!decl.refs[0].commands.contains_key(ITG_ROLL_EMITTER));
        }
    }

    #[test]
    fn numeric_bindings_survive_nested_effect_expressions() {
        let script = r#"
local Scale = 10 * 10
return Def.Sprite {
    Texture="note.png";
    InitCommand=function(self)
        self:pulse():effectmagnitude(math.random(0.75*Scale,0.85*Scale)/Scale,1,1)
            :effectoffset(PREFSMAN:GetPreference("GlobalOffsetSeconds"))
    end;
}
"#;
        let decl = parse_actor_decl(script, &noteskin_itg::IniData::default());
        let command = &decl.sprites[0].commands["initcommand"];
        assert!(
            command.contains("math.random(0.75*100,0.85*100)/100"),
            "{command}"
        );
        assert!(command.contains("PREFSMAN:GetPreference(\"GlobalOffsetSeconds\")"));
    }

    #[test]
    fn frame_rotation_excludes_children_and_combines_ancestors() {
        let script = r#"
local root = Def.Sprite { Texture="root.png", InitCommand=cmd(rotationz,8) }
return Def.ActorFrame {
    Def.Sprite {
        Texture="child.png";
        InitCommand=cmd(rotationz,15);
    };
    Def.ActorFrame {
        InitCommand=cmd(rotationz,-30;rotationz,-45;addrotationz,5);
        Def.Sprite {
            Texture="nested.png";
            InitCommand=cmd(rotationz,180);
        };
    };
    InitCommand=function(self) self:rotationz(90) end;
}
"#;
        let decl = parse_actor_decl(script, &noteskin_itg::IniData::default());
        assert!(!decl.sprites[0].commands.contains_key(ITG_FRAME_ROTATION_Z));
        assert_eq!(decl.sprites[1].commands[ITG_FRAME_ROTATION_Z], "90");
        assert_eq!(decl.sprites[2].commands[ITG_FRAME_ROTATION_Z], "50");
        assert_eq!(decl.sprites[1].commands["initcommand"], "rotationz,15");
        assert_eq!(decl.sprites[2].commands["initcommand"], "rotationz,180");
    }

    #[test]
    fn frame_children_keep_independent_animation() {
        let script = r#"
local root = Def.Sprite { Texture="root.png" }
return Def.ActorFrame {
    Def.Sprite { Texture="child.png" },
    Def.ActorFrame { Def.Sprite { Texture="nested.png" } },
}
"#;
        let decl = parse_actor_decl(script, &noteskin_itg::IniData::default());
        assert_eq!(decl.sprites.len(), 3);
        assert!(!decl.sprites[0].commands.contains_key(ITG_ACTOR_FRAME_CHILD));
        assert!(decl.sprites[1].commands.contains_key(ITG_ACTOR_FRAME_CHILD));
        assert!(decl.sprites[2].commands.contains_key(ITG_ACTOR_FRAME_CHILD));
    }

    #[test]
    fn button_commands_select_one_conditional_branch() {
        let script = r#"
local sButton = Var "Button"
return Def.Sprite {
    Texture="spark.png";
    InitCommand=function(self)
        self:zoom(1.2)
        if sButton == "Left" then self:setstate(0):rotationz(90)
        elseif sButton == "Down" then self:setstate(5):rotationz(0)
        elseif sButton == "Up" then self:setstate(8):rotationz(180)
        else self:setstate(13):rotationz(90) end
    end;
}
"#;
        for (button, expected) in [
            ("Left", "0;rotationz,90"),
            ("Down", "5;rotationz,0"),
            ("Up", "8;rotationz,180"),
            ("Right", "13;rotationz,90"),
        ] {
            let decl =
                parse_actor_for_button(script, &noteskin_itg::IniData::default(), Some(button));
            assert_eq!(
                decl.sprites[0].commands["initcommand"],
                format!("zoom,1.2;setstate,{expected}")
            );
        }
    }

    #[test]
    fn starspark_spark_rotation_uses_combined_button_condition() {
        let script = r#"
local button = Var "Button"
return Def.ActorFrame {
    Def.Sprite {
        Texture="spark 4x4.png";
        InitCommand=function(self)
            self:zoom(1.2):effectclock("timer"):SetAllStateDelays(0.05)
            if button == "Left" or button == "Right" then
                self:rotationz(90)
            end
        end;
    },
}
"#;
        for (button, rotation) in [
            ("Left", true),
            ("Down", false),
            ("Up", false),
            ("Right", true),
        ] {
            let decl =
                parse_actor_for_button(script, &noteskin_itg::IniData::default(), Some(button));
            let command = &decl.sprites[0].commands["initcommand"];
            assert_eq!(
                command.contains("rotationz,90"),
                rotation,
                "{button}: {command}"
            );
        }
    }

    #[test]
    fn lua_condition_boolean_operators_respect_precedence_quotes_and_short_circuit() {
        let scope = HashMap::from([
            ("button".into(), "\"Left\"".into()),
            ("label".into(), "\"a or b and c\"".into()),
        ]);
        for (condition, expected) in [
            (
                r#"button == "Left" or button == "Right" and false"#,
                Some(true),
            ),
            (
                r#"(button == "Left" or button == "Right") and false"#,
                Some(false),
            ),
            (r#"button == "Left" or unsupported()"#, Some(true)),
            (r#"button == "Right" and unsupported()"#, Some(false)),
            (r#"button == "Right" or unsupported()"#, None),
            (r#"label == "a or b and c""#, Some(true)),
            (
                r#"not (button == "Left" or button == "Right")"#,
                Some(false),
            ),
        ] {
            assert_eq!(
                eval_lua_condition(condition, &scope),
                expected,
                "{condition}"
            );
        }
    }

    #[test]
    fn pump_receptor_conditions_follow_button_and_steps_type() {
        let center_condition = "Var \"Button\" == \"Center\" and \
            GAMESTATE:GetCurrentStyle():GetStepsType() ~= 'StepsType_Pump_Halfdouble'";
        let halfdouble_condition = "Var \"Button\" == \"DownLeft\" and \
            GAMESTATE:GetCurrentStyle():GetStepsType() == 'StepsType_Pump_Halfdouble'";

        assert!(actor_condition_matches(
            center_condition,
            "Center",
            "StepsType_Pump_Single"
        ));
        assert!(!actor_condition_matches(
            center_condition,
            "UpLeft",
            "StepsType_Pump_Single"
        ));
        assert!(!actor_condition_matches(
            halfdouble_condition,
            "DownLeft",
            "StepsType_Pump_Single"
        ));
    }

    #[test]
    fn actor_refs_preserve_condition_expression() {
        let content = r#"
return Def.ActorFrame {
    NOTESKIN:LoadActor("Center", "Outline Receptor")..{
        Condition=Var "Button" == "Center" and GAMESTATE:GetCurrentStyle():GetStepsType() ~= 'StepsType_Pump_Halfdouble';
    };
}
"#;

        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());

        assert_eq!(decl.refs.len(), 1);
        assert_eq!(
            decl.refs[0].condition_expr.as_deref(),
            Some(
                "Var \"Button\" == \"Center\" and GAMESTATE:GetCurrentStyle():GetStepsType() ~= 'StepsType_Pump_Halfdouble'"
            )
        );
    }

    #[test]
    fn actor_parser_ignores_commented_receptor_layers() {
        let content = r#"
return Def.ActorFrame {
    NOTESKIN:LoadActor(Var "Button", "Ready Receptor")..{
        Name="Base";
        Frames={{ Frame = 0 }};
    };
    --[[
    NOTESKIN:LoadActor(Var "Button", "Ready Receptor")..{
        Name="Tap";
        Frames={{ Frame = 2 }};
    };
    ]]
    -- NOTESKIN:LoadActor(Var "Button", "Ready Receptor")..{ Frames={{ Frame = 2 }}; };
    NOTESKIN:LoadActor(Var "Button", "Ready Receptor")..{
        Name="Glow";
        Frames={{ Frame = 1 }};
    };
}
"#;

        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());

        assert_eq!(
            decl.refs
                .iter()
                .map(|reference| reference.frame_override)
                .collect::<Vec<_>>(),
            [Some(0), Some(1)]
        );
    }

    #[test]
    fn self_chain_commands_append_in_call_order() {
        let commands = parse_actor_chain_commands_scoped(
            "self:zoom(1):xy(2,3):stoptweening()",
            "self",
            &CommandContext::default(),
            &HashMap::new(),
        );
        assert_eq!(commands.as_deref(), Some("zoom,1;xy,2,3;stoptweening"));
    }

    #[test]
    fn actor_callbacks_use_the_declared_receiver_instead_of_self() {
        let content = r#"
local function press(player)
    return function(receptor) receptor:finishtweening():zoom(0.9):sleep(1/60):linear(4/60):zoom(1) end
end
local function reset(sprite)
    sprite:setstate(0)
end
return Def.Sprite {
    Texture="Receptor 3x1.png";
    OnCommand=function(s) s:animate(false):setstate(2) end;
    PressCommand=press(player);
    LiftCommand=reset;
}
"#;
        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());
        let commands = &decl.sprites[0].commands;
        assert_eq!(commands["oncommand"], "animate,false;setstate,2");
        assert_eq!(commands["liftcommand"], "setstate,0");
        let press = &commands["presscommand"];
        assert!(
            press.starts_with("finishtweening;zoom,0.9;sleep,"),
            "{press}"
        );
        assert!(press.ends_with(";zoom,1"), "{press}");
        assert_eq!(
            parse_actor_chain_commands_scoped(
                r#"other_actor:zoom(4); Trace("this_actor:zoom(6)"); this_actor:zoom(0.9); that_this_actor:zoom(5)"#,
                "this_actor",
                &CommandContext::default(),
                &HashMap::new(),
            ).as_deref(),
            Some("zoom,0.9"),
        );
    }

    #[test]
    fn color_list_uses_first_four_valid_components() {
        assert_eq!(
            parse_color_list("bad, 0.75, 0.5, 0.25, 1, 0"),
            Some([0.75, 0.5, 0.25, 1.0])
        );
        assert_eq!(parse_color_list("1, bad, 0.5, 0.25"), None);
    }

    #[test]
    fn mixed_case_actor_keys_helpers_and_arguments_retain_behavior() {
        let content = r##"
local Accent = color("#ff0000")
local function Pulse(Tint, Scale)
    return function(self)
        self:diffuse(Tint):zoom(Scale)
    end
end

return Def.Sprite {
    Texture = "arrow.png",
    FrAmE0 = 3,
    fRaMe1 = 5,
    DeLaY0 = 0.25,
    dElAy1 = 0.75,
    InItCoMmAnD = PuLsE(ACCENT, 1.25),
    PrEsScOmMaNd = function(self)
        self:diffuse(Accent):zoom(0.9)
    end,
    UnrelatedValue = "ignored",
}

Def.Model {
    Meshes = "arrow.txt",
    FrAmE0000 = 7,
    OnCommand = PuLsE("ACCENT", 1.5),
}
"##;

        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());

        assert_eq!(decl.sprites.len(), 1);
        let sprite = &decl.sprites[0];
        assert_eq!(sprite.texture_expr, "\"arrow.png\"");
        assert_eq!(sprite.frame0, 3);
        assert_eq!(sprite.frame_count, 2);
        assert_eq!(sprite.frame_indices.as_deref(), Some([3, 5].as_slice()));
        assert_eq!(
            sprite.frame_delays.as_deref(),
            Some([0.25, 0.75].as_slice())
        );
        assert_eq!(
            sprite.commands.get("initcommand").map(String::as_str),
            Some("diffuse,1,0,0,1;zoom,1.25")
        );
        assert_eq!(
            sprite.commands.get("presscommand").map(String::as_str),
            Some("diffuse,1,0,0,1;zoom,0.9")
        );

        assert_eq!(decl.models.len(), 1);
        let model = &decl.models[0];
        assert_eq!(model.frame0, 7);
        assert_eq!(
            model.commands.get("oncommand").map(String::as_str),
            Some("diffuse,1,0,0,1;zoom,1.5")
        );
    }

    #[test]
    fn local_command_aliases_capture_callbacks_and_reassignments() {
        let content = r#"
local Flash = function(self)
    self:visible(true):diffusealpha(1):linear(0.2):diffusealpha(0)
end
local Copy = Flash
Flash = function(self) self:visible(false) end
if UnknownFlag then
    Copy = cmd(visible,false)
end
local function Uncalled(self)
    Copy = cmd(visible,false)
end
local function Reset(self) self:zoom(1) end
return Def.Sprite {
    Texture="flash.png";
    InitCommand=Reset;
    BrightCommand=Copy;
    DimCommand=Flash;
}
"#;
        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());
        let commands = &decl.sprites[0].commands;
        assert_eq!(commands["initcommand"], "zoom,1");
        assert_eq!(
            commands["brightcommand"],
            "visible,true;diffusealpha,1;linear,0.2;diffusealpha,0"
        );
        assert_eq!(commands["dimcommand"], "visible,false");
    }

    #[test]
    fn loadactor_refs_resolve_local_names_without_splitting_quoted_dots() {
        let content = r#"
local Direction = "Left"
local Suffix = "Bright..W1"
return Def.ActorFrame {
    NOTESKIN:LoadActor(Direction, "Tap Explosion " .. Suffix) .. {
        BrightCommand=cmd(visible,true);
    };
}
"#;
        let decl = parse_actor_decl(content, &noteskin_itg::IniData::default());
        assert_eq!(decl.refs.len(), 1);
        assert_eq!(decl.refs[0].button_override.as_deref(), Some("Left"));
        assert_eq!(decl.refs[0].element, "Tap Explosion Bright..W1");
    }

    #[test]
    fn command_aliases_select_itgmania_branch() {
        let content = r#"
local Flash = function(self) self:visible(true) end
if ProductFamily() == "OutFox" then
    if UnknownFlag then
        Flash = function(self) self:zoom(9) end
    end
else
    if ProductFamily() == "ITGmania" then
        Flash = cmd(diffusealpha,1;linear,0.2;diffusealpha,0)
    else
        Flash = function(self) self:visible(false) end
    end
end
return LoadActor("flash.png") .. {
    BrightCommand=Flash;
}
"#;
        let metrics = noteskin_itg::IniData::default();
        let expected = "diffusealpha,1;linear,0.2;diffusealpha,0";
        let decl = parse_actor_decl(content, &metrics);
        assert_eq!(decl.path_refs[0].commands["brightcommand"], expected);
        let wrapper = parse_wrapper_commands(content, &metrics).expect("wrapper commands");
        assert_eq!(wrapper["brightcommand"], expected);
    }

    #[test]
    fn wrapper_commands_parse_metric_cmd_and_function_forms() {
        let path = std::env::temp_dir().join(format!(
            "deadsync-noteskin-wrapper-test-{}.ini",
            std::process::id()
        ));
        std::fs::write(&path, "[ReceptorArrow]\nNoneCommand=diffusealpha,0.5\n")
            .expect("write test metrics");
        let metrics = noteskin_itg::IniData::parse_file(&path).expect("parse test metrics");
        let _ = std::fs::remove_file(&path);
        let content = r#"
return Def.ActorFrame .. {
    InitCommand=cmd(diffusealpha,0);
    NoneCommand=NOTESKIN:GetMetricA("ReceptorArrow", "NoneCommand");
    PressCommand=function(self)
        if true then
            self:zoom(1.2)
        end
        self:diffusealpha(1)
    end;
}
"#;

        let commands = parse_wrapper_commands(content, &metrics).expect("wrapper commands");

        assert_eq!(
            commands.get("initcommand").map(String::as_str),
            Some("diffusealpha,0")
        );
        assert_eq!(
            commands.get("nonecommand").map(String::as_str),
            Some("diffusealpha,0.5")
        );
        assert_eq!(
            commands.get("presscommand").map(String::as_str),
            Some("zoom,1.2;diffusealpha,1")
        );
    }

    #[test]
    fn wrapper_commands_ignore_non_wrapper_content() {
        let metrics = noteskin_itg::IniData::default();

        assert!(parse_wrapper_commands("return Def.ActorFrame {}", &metrics).is_none());
    }

    #[test]
    fn lua_path_detection_is_case_insensitive() {
        assert!(is_lua_path(Path::new("Down Receptor.LUA")));
        assert!(!is_lua_path(Path::new("Down Receptor.png")));
        assert!(!is_lua_path(Path::new("Down Receptor")));
    }
}
