//! Test-only conversion at the independent Serde comparison boundary.
#![allow(dead_code)]
pub fn reference_json(value: deadlib_serialize::json::OrderedValue<'static>) -> serde_json::Value {
    use deadlib_serialize::json::OrderedValue as Native;
    use serde_json::Value;
    match value {
        Native::Null => Value::Null,
        Native::Bool(value) => Value::Bool(value),
        Native::Number(value) => {
            if let Some(value) = value.as_u64() {
                Value::from(value)
            } else if let Some(value) = value.as_i64() {
                Value::from(value)
            } else {
                Value::from(value.as_f64().expect("finite JSON number"))
            }
        }
        Native::String(value) => Value::String(value.into_owned()),
        Native::Array(values) => Value::Array(values.into_iter().map(reference_json).collect()),
        Native::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.into_owned(), reference_json(value)))
                .collect(),
        ),
    }
}

pub fn native_reference_json(
    value: &serde_json::Value,
) -> deadlib_serialize::json::OrderedValue<'static> {
    use deadlib_serialize::json::OrderedValue as Native;
    use serde_json::Value;
    match value {
        Value::Null => Native::Null,
        Value::Bool(value) => (*value).into(),
        Value::Number(value) => {
            if let Some(value) = value.as_u64() {
                value.into()
            } else if let Some(value) = value.as_i64() {
                value.into()
            } else {
                value.as_f64().expect("finite JSON number").into()
            }
        }
        Value::String(value) => value.clone().into(),
        Value::Array(values) => Native::Array(values.iter().map(native_reference_json).collect()),
        Value::Object(fields) => Native::object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), native_reference_json(value))),
        ),
    }
}

pub fn reference_args(
    values: &[deadlib_serialize::json::OrderedValue<'static>],
) -> Vec<serde_json::Value> {
    values.iter().cloned().map(reference_json).collect()
}

pub fn as_str<'a>(value: &'a deadlib_serialize::json::OrderedValue<'_>) -> Option<&'a str> {
    match value {
        deadlib_serialize::json::OrderedValue::String(value) => Some(value.as_ref()),
        _ => None,
    }
}
