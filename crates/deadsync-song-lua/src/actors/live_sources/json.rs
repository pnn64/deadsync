//! Snapshot Lua broadcast values without constructing a Serde tree.
use deadlib_lua::{NativeDebugFrame, NativeStack, Value};
use deadlib_serialize::json::OrderedValue;
use std::{borrow::Cow, collections::HashSet};

type Json = OrderedValue<'static>;

fn number(n: f64) -> Json {
    if n == (n as u32) as f64 {
        Json::from(n as u32)
    } else if n == (n as i32) as f64 {
        Json::from(n as i32)
    } else {
        Json::from(n)
    }
}
pub(super) fn encode(
    s: &mut NativeStack<'_, '_>,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Result<Json, String> {
    let value = s.value(-1).unwrap();
    let index = s.top_offset();
    Ok(match value {
        Value::Nil => Json::Null,
        Value::Boolean(b) => Json::Bool(b),
        Value::Number(n) if n.is_finite() => number(n),
        Value::String(_) => Json::from(
            std::str::from_utf8(s.to_bytes(-1).map_err(|e| e.to_string())?.unwrap())
                .map_err(|e| e.to_string())?
                .replace('\\', "/"),
        ),
        Value::Native(_) | Value::Function(_) => {
            s.push(value).map_err(|e| e.to_string())?;
            let info = s
                .get_info(NativeDebugFrame::from_index(s.thread_id(), 0), b">S")
                .map_err(|e| e.to_string())?;
            let source = info
                .source
                .and_then(|source| s.debug_bytes(source))
                .unwrap_or_default();
            let source = source.strip_suffix(&[0]).unwrap_or(source);
            let [line, last] = info.defined.unwrap_or([-1, -1]);
            Json::object([
                ("type", "function".into()),
                (
                    "source",
                    String::from_utf8_lossy(source).replace('\\', "/").into(),
                ),
                ("line", line.into()),
                ("last_line", last.into()),
            ])
        }
        Value::Table(_) => {
            let identity = s.to_pointer(-1).unwrap();
            if depth >= 5 {
                return Err("broadcast table exceeds native trace depth".into());
            }
            if seen.contains(&identity) {
                return Err("broadcast table contains a cycle".into());
            }
            for key in [b"GetName".as_slice(), b"GetParent"] {
                s.push_bytes(key).map_err(|e| e.to_string())?;
                s.get_table(index, true).map_err(|e| e.to_string())?;
                let actor = matches!(s.value(-1), Some(Value::Function(_) | Value::Native(_)));
                s.set_top(s.top() - 1).map_err(|e| e.to_string())?;
                if actor {
                    return Err("broadcast actor identity remains pending".into());
                }
            }
            seen.push(identity);
            let result = table_json(s, index, depth, seen);
            seen.pop();
            result?
        }
        Value::Number(_) => return Err("broadcast number trace remains pending".into()),
        value => {
            return Err(format!(
                "broadcast {} trace remains pending",
                value.type_name()
            ));
        }
    })
}
enum Key {
    Index(usize),
    Name(Cow<'static, str>),
}

impl Key {
    fn name(self) -> Cow<'static, str> {
        match self {
            Self::Index(index) => Cow::Owned(index.to_string()),
            Self::Name(name) => name,
        }
    }
}

fn table_json(
    s: &mut NativeStack<'_, '_>,
    index: isize,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Result<Json, String> {
    let mut entries = Vec::new();
    let mut array = true;
    let mut ascending = true;
    let mut max = 0;
    s.push(Value::Nil).map_err(|e| e.to_string())?;
    while s.next_table(index).map_err(|e| e.to_string())? {
        if entries.len() == 256 {
            return Err("broadcast table exceeds native trace entry limit".into());
        }
        let key = match s.value(-2).unwrap() {
            Value::String(_) => Key::Name(Cow::Owned(
                std::str::from_utf8(s.to_bytes(-2).map_err(|e| e.to_string())?.unwrap())
                    .map_err(|e| e.to_string())?
                    .to_owned(),
            )),
            Value::Boolean(b) => Key::Name(Cow::Borrowed(if b { "true" } else { "false" })),
            Value::Number(n) if n.is_finite() && n.fract() == 0. => {
                if n > 0. && n <= 256. {
                    Key::Index(n as usize)
                } else {
                    Key::Name(Cow::Owned(n.to_string()))
                }
            }
            _ => return Err("broadcast table key representation remains pending".into()),
        };
        if let Key::Index(ix) = &key {
            max = max.max(*ix);
            ascending &= *ix == entries.len() + 1;
        } else {
            array = false;
        }
        entries.push((key, encode(s, depth + 1, seen)?));
        s.set_top(s.top() - 1).map_err(|e| e.to_string())?;
    }
    if array && max == entries.len() {
        if ascending {
            // Lua normally traverses its dense array part in index order.
            // No key formatting, extra allocation, or indexed scatter.
            return Ok(Json::Array(
                entries.into_iter().map(|(_, value)| value).collect(),
            ));
        }
        let mut values = vec![Json::Null; entries.len()];
        for (key, value) in entries {
            let Key::Index(ix) = key else { unreachable!() };
            values[ix - 1] = value;
        }
        return Ok(Json::Array(values));
    }
    let fields: Vec<_> = entries
        .into_iter()
        .map(|(key, value)| (key.name(), value))
        .collect();
    // Preserve the preceding collision diagnostic, after all child values
    // have been visited. Tiny tables need no hash allocation; wider ones
    // index borrowed names without cloning their text.
    let unique = if fields.len() <= 16 {
        fields
            .iter()
            .enumerate()
            .all(|(index, (key, _))| !fields[..index].iter().any(|(previous, _)| previous == key))
    } else {
        let mut keys = HashSet::with_capacity(fields.len());
        fields.iter().all(|(key, _)| keys.insert(key.as_ref()))
    };
    if !unique {
        return Err("broadcast table has colliding stringified keys".into());
    }
    Ok(Json::Object(fields))
}
