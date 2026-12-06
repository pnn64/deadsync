#![cfg(feature = "lua-trace")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-song-lua/src/actors/live_trace/json.rs"]
mod native;

// Trace JSON expressions from 8dacf3969, retained as the independent
// ordered Serde reference. Function boundaries correspond to the native
// builders; the original source snapshot is in the release harness.
mod old {
    use serde_json::{Value as Json, json};
    pub fn number(value: f64) -> Json {
        if value == (value as u32) as f64 {
            json!(value as u32)
        } else if value == (value as i32) as f64 {
            json!(value as i32)
        } else if value.is_finite() {
            json!(value)
        } else {
            json!({"type":"number","value":if value.is_nan(){"nan"}else if value.is_sign_negative(){"-infinity"}else{"infinity"}})
        }
    }
    pub fn nil() -> Json {
        json!({"type":"nil"})
    }
    pub fn function_value(source: String, line: i32, last: i32) -> Json {
        json!({"type":"function","source":source,"line":line,"last_line":last})
    }
    pub fn actor_value(identity: usize, name: String, path: String) -> Json {
        json!({"actor":format!("0x{identity:x}"),"name":name,"path":path})
    }
    pub fn label(kind: String, path: String) -> Json {
        json!({"type":kind,"path":path})
    }
    pub fn args(values: Vec<Json>) -> Json {
        json!({"args":values})
    }
    pub fn results(values: Vec<Json>, tween: Option<Json>) -> Json {
        let mut detail = json!({"results":values});
        if let Some(tween) = tween {
            detail["tween_time_left"] = tween;
        }
        detail
    }
    pub fn special(argument: Json, tween: Json) -> Json {
        json!({"args":[argument],"tween_time_left":tween})
    }
    pub fn trace_error(error: String) -> Json {
        json!({"kind":"trace-error","error":error})
    }
    pub fn merge(event: &mut Json, details: Json) {
        if let Json::Object(details) = details {
            event.as_object_mut().unwrap().extend(details);
        }
    }
    pub fn method(
        scene: u64,
        kind: &'static str,
        operation: String,
        source: String,
        line: Option<i32>,
        callback: bool,
        beat: f64,
        seconds: f64,
        details: Json,
    ) -> Json {
        let mut event = json!({"scene":scene,"kind":kind,"operation":operation.as_str(),"source":source,"line":line,
     "phase":if callback{"callback"}else{"construction"},"beat":beat,"seconds":seconds});
        merge(&mut event, details);
        event
    }
    pub fn command(
        scene: u64,
        entering: bool,
        name: String,
        source: String,
        line: Option<i32>,
        beat: f64,
        seconds: f64,
    ) -> Json {
        json!({"scene":scene,"kind":"command","operation":if entering{"command.begin"}else{"command.end"},"command":name,"source":source,"line":line,"beat":beat,"seconds":seconds})
    }
    pub fn text(value: &Json) -> String {
        value.to_string()
    }
    pub fn string(s: String) -> Json {
        json!(s)
    }
    pub fn boolean(b: bool) -> Json {
        json!(b)
    }
    pub fn array(values: Vec<Json>) -> Json {
        Json::Array(values)
    }
}

macro_rules! compare {
    ($old:expr, $new:expr) => {
        assert_eq!(old::text(&$old), native::text(&$new))
    };
}

#[test]
fn trace_scalar_markers_and_fixed_labels_keep_exact_bytes() {
    for number in [
        -0.0,
        0.0,
        1.0,
        -1.0,
        0.5,
        u32::MAX as f64,
        u32::MAX as f64 + 1.0,
        i32::MIN as f64,
        i32::MIN as f64 - 1.0,
        f64::MIN,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ] {
        compare!(old::number(number), native::number(number));
    }
    compare!(old::nil(), native::nil());
    for source in [
        "",
        "=[C]",
        "@Songs/Pack/Track/default.lua",
        "\"\\\u{e9}\u{1f3b5}\u{0}\n",
    ] {
        compare!(
            old::function_value(source.into(), -1, 24),
            native::function_value(source.into(), -1, 24)
        );
        compare!(
            old::actor_value(0x123456, source.into(), "Root/Layer/Actor".into()),
            native::actor_value(0x123456, source.into(), "Root/Layer/Actor".into())
        );
        compare!(
            old::label("PlayerOptions".into(), source.into()),
            native::label("PlayerOptions".into(), source.into())
        );
        for line in [None, Some(-1), Some(123)] {
            for entering in [false, true] {
                compare!(
                    old::command(7, entering, "On".into(), source.into(), line, 12.5, 20.25),
                    native::command(7, entering, "On".into(), source.into(), line, 12.5, 20.25)
                );
            }
        }
    }
    compare!(
        serde_json::json!({"type":"Steps","song_dir":"Songs/Pack/Track","index":3,"steps_type":"dance-single","difficulty":"Difficulty_Challenge","description":"Expert","meter":15}),
        native::fixed([
            ("type", "Steps".into()),
            ("song_dir", "Songs/Pack/Track".into()),
            ("index", 3usize.into()),
            ("steps_type", "dance-single".into()),
            ("difficulty", "Difficulty_Challenge".into()),
            ("description", "Expert".into()),
            ("meter", 15i64.into()),
        ])
    );
}

#[test]
fn trace_attempt_completion_and_error_replacement_preserve_order() {
    for kind in ["query", "call", "modifier"] {
        for callback in [false, true] {
            let mut old = old::method(
                7,
                kind,
                "Actor.xy".into(),
                "@song.lua".into(),
                Some(9),
                callback,
                12.5,
                20.25,
                old::args(vec![old::number(1.5), old::nil()]),
            );
            let mut new = native::method(
                7,
                kind,
                "Actor.xy".into(),
                "@song.lua".into(),
                Some(9),
                callback,
                12.5,
                20.25,
                native::args(vec![native::number(1.5), native::nil()]),
            );
            assert_eq!(old::text(&old), native::text(&new));
            old::merge(
                &mut old,
                old::results(vec![old::number(99.15)], Some(old::number(0.5))),
            );
            native::merge(
                &mut new,
                native::results(vec![native::number(99.15)], Some(native::number(0.5))),
            );
            assert_eq!(old::text(&old), native::text(&new));
            old::merge(&mut old, old::trace_error("caught \"failure\"".into()));
            native::merge(&mut new, native::trace_error("caught \"failure\"".into()));
            assert_eq!(old::text(&old), native::text(&new));
            assert!(
                native::text(&new)
                    .starts_with(r#"{"scene":7,"kind":"trace-error","operation":"Actor.xy""#)
            );
            old::merge(
                &mut old,
                old::results(vec![old::number(f64::NAN), old::nil()], None),
            );
            native::merge(
                &mut new,
                native::results(vec![native::number(f64::NAN), native::nil()], None),
            );
            assert_eq!(old::text(&old), native::text(&new));
        }
    }
    let mut label = native::label("PlayerOptions".into(), "state/options:old".into());
    native::set_field(&mut label, "path", "state/options:new".into());
    assert_eq!(
        native::get_string(&label, "path"),
        Some("state/options:new")
    );
    assert_eq!(
        native::text(&label),
        r#"{"type":"PlayerOptions","path":"state/options:new"}"#
    );
    native::set_field(&mut label, "extra", true.into());
    assert_eq!(
        native::text(&label),
        r#"{"type":"PlayerOptions","path":"state/options:new","extra":true}"#
    );
    assert_eq!(native::get_string(&label, "extra"), None);
    assert_eq!(native::get_string(&label, "missing"), None);
    let mut null = native::Json::Null;
    native::set_field(&mut null, "path", "state".into());
    assert_eq!(native::text(&null), r#"{"path":"state"}"#);
}

#[test]
fn trace_generated_float_bits_nested_arguments_and_events() {
    let mut bits = 0x9e3779b97f4a7c15u64;
    for i in 0..10000 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        let number = f64::from_bits(bits);
        compare!(old::number(number), native::number(number));
        let source = format!("@song/\"{}-\\\u{e9}\u{0}.lua", i);
        compare!(
            old::method(
                i,
                "query",
                "GameState.GetSongBeat".into(),
                source.clone(),
                None,
                i % 2 == 0,
                number,
                number,
                old::args(vec![old::array(vec![
                    old::number(number),
                    old::boolean(true),
                    old::string(source.clone())
                ])])
            ),
            native::method(
                i,
                "query",
                "GameState.GetSongBeat".into(),
                source.clone(),
                None,
                i % 2 == 0,
                number,
                number,
                native::args(vec![native::array(vec![
                    native::number(number),
                    native::boolean(true),
                    native::string(source)
                ])])
            )
        );
    }
}
