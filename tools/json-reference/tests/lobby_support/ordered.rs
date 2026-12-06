use deadlib_serialize::json::OrderedValue;
use serde_json::Value;

pub fn native_value(value: &Value) -> OrderedValue<'_> {
    match value {
        Value::Null => OrderedValue::Null,
        Value::Bool(value) => (*value).into(),
        Value::Number(value) => {
            if let Some(value) = value.as_u64() {
                value.into()
            } else if let Some(value) = value.as_i64() {
                value.into()
            } else {
                value.as_f64().unwrap().into()
            }
        }
        Value::String(value) => value.as_str().into(),
        Value::Array(values) => OrderedValue::Array(values.iter().map(native_value).collect()),
        Value::Object(values) => OrderedValue::object(
            values
                .iter()
                .map(|(key, value)| (key.as_str(), native_value(value))),
        ),
    }
}
