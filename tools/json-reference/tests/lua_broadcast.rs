#![cfg(feature = "lua-broadcast")]

use deadlib_lua::{Error, HostCall, Value, Vm, compile_named};
use std::cell::RefCell;

#[path = "../../../crates/deadsync-song-lua/src/actors/live_sources/json.rs"]
mod native;

// The preceding Lua stack-to-Serde tree conversion, from 1a69e3f2d.
mod old {
    use deadlib_lua::{NativeDebugFrame, NativeStack, Value};
    use serde_json::{Value as Json, json};
    fn number(n: f64) -> Json {
        if n == (n as u32) as f64 {
            json!(n as u32)
        } else if n == (n as i32) as f64 {
            json!(n as i32)
        } else {
            json!(n)
        }
    }
    pub fn encode(
        s: &mut NativeStack<'_, '_>,
        depth: usize,
        seen: &mut Vec<usize>,
    ) -> Result<Json, String> {
        let value = s.value(-1).unwrap();
        let index = s.top_offset();
        Ok(match value {
            Value::Nil => Json::Null,
            Value::Boolean(b) => json!(b),
            Value::Number(n) if n.is_finite() => number(n),
            Value::String(_) => Json::String(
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
                json!({"type":"function","source":String::from_utf8_lossy(source).replace('\\',"/"),"line":line,"last_line":last})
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
    fn table_json(
        s: &mut NativeStack<'_, '_>,
        index: isize,
        depth: usize,
        seen: &mut Vec<usize>,
    ) -> Result<Json, String> {
        let mut entries = Vec::new();
        let mut array = true;
        let mut max = 0;
        s.push(Value::Nil).map_err(|e| e.to_string())?;
        while s.next_table(index).map_err(|e| e.to_string())? {
            if entries.len() == 256 {
                return Err("broadcast table exceeds native trace entry limit".into());
            }
            let (name, ix) = match s.value(-2).unwrap() {
                Value::String(_) => (
                    std::str::from_utf8(s.to_bytes(-2).map_err(|e| e.to_string())?.unwrap())
                        .map_err(|e| e.to_string())?
                        .to_owned(),
                    None,
                ),
                Value::Boolean(b) => (b.to_string(), None),
                Value::Number(n) if n.is_finite() && n.fract() == 0. => {
                    (n.to_string(), (n > 0. && n <= 256.).then_some(n as usize))
                }
                _ => return Err("broadcast table key representation remains pending".into()),
            };
            array &= ix.is_some();
            max = max.max(ix.unwrap_or(0));
            entries.push((name, ix, encode(s, depth + 1, seen)?));
            s.set_top(s.top() - 1).map_err(|e| e.to_string())?;
        }
        if array && max == entries.len() {
            let mut a = vec![Json::Null; entries.len()];
            for (_, i, v) in entries {
                a[i.unwrap() - 1] = v;
            }
            Ok(Json::Array(a))
        } else {
            let mut map = serde_json::Map::new();
            for (k, _, v) in entries {
                if map.insert(k, v).is_some() {
                    return Err("broadcast table has colliding stringified keys".into());
                }
            }
            Ok(Json::Object(map))
        }
    }
}

thread_local! {
    static RESULT: RefCell<Option<Result<String, String>>> = const { RefCell::new(None) };
}

fn old_call(call: &mut HostCall<'_>) -> Result<(), Error> {
    let mut stack = call.native_stack()?;
    let value = old::encode(&mut stack, 0, &mut Vec::new())
        .map(|value| serde_json::to_string(&value).unwrap());
    RESULT.with(|slot| *slot.borrow_mut() = Some(value));
    stack.set_top(0)?;
    Ok(())
}

fn new_call(call: &mut HostCall<'_>) -> Result<(), Error> {
    let mut stack = call.native_stack()?;
    let value = native::encode(&mut stack, 0, &mut Vec::new())
        .map(|value| deadlib_serialize::json::to_string(&value));
    RESULT.with(|slot| *slot.borrow_mut() = Some(value));
    stack.set_top(0)?;
    Ok(())
}

fn encode(vm: &mut Vm, callback: Value, value: Value) -> Result<String, String> {
    vm.call(callback, &[value]).unwrap();
    RESULT.with(|slot| slot.borrow_mut().take().unwrap())
}

fn callbacks(vm: &mut Vm) -> (Value, Value) {
    let old = vm.new_host_function(old_call, &[]).unwrap();
    vm.set_global(b"old_capture", old).unwrap();
    let new = vm.new_host_function(new_call, &[]).unwrap();
    vm.set_global(b"new_capture", new).unwrap();
    (old, new)
}

fn compare(vm: &mut Vm, old: Value, new: Value, source: &str) -> Result<String, String> {
    let value = vm
        .execute(&compile_named(source.as_bytes(), b"@fixture.lua").unwrap())
        .unwrap()[0];
    vm.set_global(b"captured_fixture", value).unwrap();
    let expected = encode(vm, old, value);
    assert_eq!(encode(vm, new, value), expected, "source: {source}");
    expected
}

#[test]
fn lua_broadcast_snapshot_keeps_exact_bytes_and_errors() {
    let mut vm = Vm::new();
    let (old, new) = callbacks(&mut vm);
    let success = [
        "return nil",
        "return true",
        "return false",
        "return -0.0",
        "return 4294967295",
        "return 4294967296",
        "return -2147483648",
        "return -2147483649",
        "return 63^9",
        "return 0.5",
        r#"return "Songs\\Pack\\Track""#,
        r#"return "\195\169\240\159\142\181\0""#,
        "return {}",
        "return {1,2,true,'text',5}",
        "local t={} for i=1,64 do t[i]=i end return t",
        "local t={} for i=256,1,-1 do t[i]=i end return t",
        "return {[1]='one',[5]='five',[300]=true,[-2]=3}",
        "return {name='Alice',ready=true,score=99.15,[1]='one',[true]=42}",
        "local t={} for i=1,16 do t['key'..i]=i end return t",
        "local t={} for i=1,128 do t['key'..i]=i end return t",
        "return {a={1,2,{x='hello',y=false}},b={name='Track',score=99.15},c={{1,2},{3,4}}}",
        "return function() return 1 end",
        "return {callback=function() return 1 end, nested={function() return 2 end}}",
    ];
    for source in success {
        assert!(compare(&mut vm, old, new, source).is_ok(), "{source}");
    }
    for (source, error) in [
        (
            "return {[1]=true,['1']=false}",
            "colliding stringified keys",
        ),
        ("return {[true]=1,['true']=2}", "colliding stringified keys"),
        ("local t={}; t.self=t; return t", "cycle"),
        ("return {{{{{{true}}}}}}", "depth"),
        (
            "local t={} for i=1,257 do t[i]=i end return t",
            "entry limit",
        ),
        ("return 0/0", "number trace"),
        ("return 1/0", "number trace"),
        (r#"return '\255'"#, "invalid utf-8"),
        ("return {[0.5]=true}", "key representation"),
        ("return {[{}]=true}", "key representation"),
        ("return {GetName=function() end}", "actor identity"),
        ("return {GetParent=function() end}", "actor identity"),
    ] {
        let result = compare(&mut vm, old, new, source).unwrap_err();
        assert!(result.contains(error), "{source}: {result}");
    }
}

#[test]
fn lua_broadcast_generated_tables_keep_order_array_shape_and_numbers() {
    let mut vm = Vm::new();
    let (old, new) = callbacks(&mut vm);
    for size in 0..=256 {
        let dense = format!("local t={{}} for i={size},1,-1 do t[i]=i/7 end return t");
        assert!(compare(&mut vm, old, new, &dense).is_ok());
        let mixed = format!(
            "local t={{}} for i=1,{size} do if i%3==0 then t[i]=i/7 else t['k'..i]=i*3 end end return t"
        );
        assert!(compare(&mut vm, old, new, &mixed).is_ok());
    }
    // A later invalid child still takes precedence over string-key collisions,
    // because the preceding encoder visited every child before building the map.
    let source = "return {[1]=true,['1']=false,bad=0/0}";
    assert!(
        compare(&mut vm, old, new, source)
            .unwrap_err()
            .contains("number trace")
    );
}
