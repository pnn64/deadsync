//! Ordered trace event construction. The schemas have distinct literal keys;
//! retain their order without a temporary hash map.
use deadlib_serialize::json::{self, OrderedValue};
use std::borrow::Cow;

pub(super) type Json = OrderedValue<'static>;

#[inline]
pub(super) fn fixed<const N: usize>(fields: [(&'static str, Json); N]) -> Json {
    Json::Object(
        fields
            .map(|(key, value)| (Cow::Borrowed(key), value))
            .into(),
    )
}

#[inline]
pub(super) fn string(value: String) -> Json {
    value.into()
}

#[inline]
pub(super) fn boolean(value: bool) -> Json {
    Json::Bool(value)
}

#[inline]
pub(super) fn array(values: Vec<Json>) -> Json {
    Json::Array(values)
}

#[inline]
pub(super) fn number(value: f64) -> Json {
    if value == (value as u32) as f64 {
        (value as u32).into()
    } else if value == (value as i32) as f64 {
        (value as i32).into()
    } else if value.is_finite() {
        value.into()
    } else {
        fixed([
            ("type", "number".into()),
            (
                "value",
                if value.is_nan() {
                    "nan"
                } else if value.is_sign_negative() {
                    "-infinity"
                } else {
                    "infinity"
                }
                .into(),
            ),
        ])
    }
}

#[inline]
pub(super) fn nil() -> Json {
    fixed([("type", "nil".into())])
}

#[inline]
pub(super) fn function_value(source: String, line: i32, last: i32) -> Json {
    fixed([
        ("type", "function".into()),
        ("source", source.into()),
        ("line", line.into()),
        ("last_line", last.into()),
    ])
}

#[inline]
pub(super) fn actor_value(identity: usize, name: String, path: String) -> Json {
    fixed([
        ("actor", format!("0x{identity:x}").into()),
        ("name", name.into()),
        ("path", path.into()),
    ])
}

#[inline]
pub(super) fn label(kind: String, path: String) -> Json {
    fixed([("type", kind.into()), ("path", path.into())])
}

#[inline]
pub(super) fn args(values: Vec<Json>) -> Json {
    fixed([("args", Json::Array(values))])
}

#[inline]
pub(super) fn results(values: Vec<Json>, tween: Option<Json>) -> Json {
    match tween {
        Some(tween) => fixed([("results", Json::Array(values)), ("tween_time_left", tween)]),
        None => fixed([("results", Json::Array(values))]),
    }
}

#[inline]
pub(super) fn special(argument: Json, tween: Json) -> Json {
    fixed([
        ("args", Json::Array(vec![argument])),
        ("tween_time_left", tween),
    ])
}

#[inline]
pub(super) fn trace_error(error: String) -> Json {
    fixed([("kind", "trace-error".into()), ("error", error.into())])
}

#[inline]
fn insert(fields: &mut Vec<(Cow<'static, str>, Json)>, key: Cow<'static, str>, value: Json) {
    if let Some((_, slot)) = fields.iter_mut().find(|(current, _)| *current == key) {
        *slot = value;
    } else {
        fields.push((key, value));
    }
}

/// Merge result/details fields at their original insertion positions.
/// Error details deliberately replace the earlier kind, not append a
/// duplicate or move that field to the end of the event.
pub(super) fn merge(event: &mut Json, details: Json) {
    if let Json::Object(details) = details {
        let Json::Object(fields) = event else {
            panic!("trace event must be an object")
        };
        for (key, value) in details {
            insert(fields, key, value);
        }
    }
}

pub(super) fn set_field(event: &mut Json, key: &'static str, value: Json) {
    if matches!(event, Json::Null) {
        *event = Json::empty_object();
    }
    let Json::Object(fields) = event else {
        panic!("trace label must be an object")
    };
    insert(fields, Cow::Borrowed(key), value);
}

#[inline]
pub(super) fn get_string<'a>(value: &'a Json, key: &str) -> Option<&'a str> {
    let Json::Object(fields) = value else {
        return None;
    };
    match &fields.iter().find(|(field, _)| field == key)?.1 {
        Json::String(text) => Some(text.as_ref()),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn method(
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
    // The common attempted event carries args followed by results and
    // optional tween time. Keep room for those later fields.
    let mut fields = Vec::with_capacity(11);
    fields.extend([
        (Cow::Borrowed("scene"), scene.into()),
        (Cow::Borrowed("kind"), kind.into()),
        (Cow::Borrowed("operation"), operation.into()),
        (Cow::Borrowed("source"), source.into()),
        (Cow::Borrowed("line"), line.map_or(Json::Null, Json::from)),
        (
            Cow::Borrowed("phase"),
            if callback { "callback" } else { "construction" }.into(),
        ),
        (Cow::Borrowed("beat"), beat.into()),
        (Cow::Borrowed("seconds"), seconds.into()),
    ]);
    let mut event = Json::Object(fields);
    merge(&mut event, details);
    event
}

#[inline]
pub(super) fn command(
    scene: u64,
    entering: bool,
    name: String,
    source: String,
    line: Option<i32>,
    beat: f64,
    seconds: f64,
) -> Json {
    fixed([
        ("scene", scene.into()),
        ("kind", "command".into()),
        (
            "operation",
            if entering {
                "command.begin"
            } else {
                "command.end"
            }
            .into(),
        ),
        ("command", name.into()),
        ("source", source.into()),
        ("line", line.map_or(Json::Null, Json::from)),
        ("beat", beat.into()),
        ("seconds", seconds.into()),
    ])
}

#[inline]
pub(super) fn text(value: &Json) -> String {
    json::to_string(value)
}
