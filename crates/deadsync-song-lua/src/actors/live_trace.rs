//! Existing selected live observations over the shared Rust host API.
use super::*;
use deadlib_lua::{NativeDebugFrame, NativeStack};
mod json;
use json::{Json, number};

const ROOTS: &[u8] = b"live_trace_roots";

#[derive(Default)]
pub(super) struct State {
    pub(super) scene: Option<u64>,
    pub(super) generation: u64,
    depth: usize,
    callback_depth: usize,
    // Reserve attempts before entering a binding, then fill their results.
    // Native SongLuaTrace keeps nested events in this same entry order and
    // defers flushing until the outer binding has completed.
    pending_calls: usize,
    pending_events: Vec<Json>,
    // Every identity here is retained in the helpers table, like the native
    // observer's owned Table handles. Rust maps alone never trace Lua values.
    objects: HashMap<TableId, Json>,
    hooks: HashSet<(TableId, String)>,
}

fn enabled(store: &mut Store) -> bool {
    deadlib_log::log_enabled!(target: "deadsync_song_lua::trace", deadlib_log::Level::Trace)
        && store.trace.scene.is_some()
}
fn emit(event: Json) {
    #[cfg(feature = "test-support")]
    let Some(event) = crate::trace_capture::emit(event) else {
        return;
    };
    deadlib_log::trace!(target: "deadsync_song_lua::trace", "{}", json::text(&event));
}

fn observing(store: &Store) -> bool {
    store.trace.depth == 0 || store.song_callback_depth > store.trace.callback_depth
}

fn enter_binding(store: &mut Store) -> (usize, usize) {
    let previous = (store.trace.depth, store.trace.callback_depth);
    store.trace.depth += 1;
    store.trace.callback_depth = store.song_callback_depth;
    previous
}

fn leave_binding(store: &mut Store, previous: (usize, usize)) {
    (store.trace.depth, store.trace.callback_depth) = previous;
}

fn record(trace: &mut State, event: Json) {
    if trace.pending_calls == 0 {
        emit(event);
    } else {
        trace.pending_events.push(event);
    }
}

fn reserve(trace: &mut State, event: Json) -> usize {
    let index = trace.pending_events.len();
    trace.pending_events.push(event);
    trace.pending_calls += 1;
    index
}

fn complete(trace: &mut State, index: usize, details: Option<Json>) {
    if let Some(details @ Json::Object(_)) = details {
        json::merge(&mut trace.pending_events[index], details);
    }
    trace.pending_calls -= 1;
    if trace.pending_calls == 0 {
        for event in trace.pending_events.drain(..) {
            emit(event);
        }
    }
}

impl Actors {
    pub(crate) fn install_live_trace(&self, vm: &mut Vm) -> Result<(), Error> {
        if !vm
            .store()
            .clock
            .live
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(());
        }
        if !deadlib_log::log_enabled!(target: "deadsync_song_lua::trace", deadlib_log::Level::Trace) {
            let store = vm.store();
            store.trace.scene = Some(store.trace.generation);
            return Ok(());
        }
        let captures = [Value::Table(self.registry), Value::Table(self.helpers)];
        let remember = vm.new_host_function(remember, &captures)?;
        let pin = vm.pin(remember)?;
        let result = (|| {
            let hook = vm.new_host_function(hook, &captures)?;
            let pin = vm.pin(hook)?;
            let result = (|| {
                let code =
                    compile_named(include_bytes!("live_trace.lua"), b"=DeadSync live observer")?;
                let install = vm.execute(&code)?[0];
                let previous = {
                    let store = vm.store();
                    store.trace.objects.clear();
                    enter_binding(store)
                };
                let result = vm.call(install, &[remember, hook]).map(|_| ());
                leave_binding(vm.store(), previous);
                result
            })();
            vm.unpin(pin)?;
            result
        })();
        vm.unpin(pin)?;
        result?;
        let store = vm.store();
        store.trace.scene = Some(store.trace.generation);
        Ok(())
    }
}

fn retain(call: &mut HostCall<'_>, owner: TableId) -> Result<(), Error> {
    let helpers = table(call, call.captures()[1])?;
    let key = call.try_intern(ROOTS)?;
    let roots = call.with_roots(&[key], |call| match call.raw_table_get(helpers, key)? {
        Value::Nil => {
            let roots = call.try_new_table()?;
            call.raw_table_set(helpers, key, Value::Table(roots))?;
            Ok(roots)
        }
        value => table(call, value),
    })?;
    call.raw_table_set(roots, Value::Table(owner), Value::Boolean(true))
}
fn text(call: &mut HostCall<'_>, value: Value) -> Result<String, Error> {
    let value = bytes(call, value)?;
    String::from_utf8(value).map_err(|e| call.error(e.to_string().as_bytes()))
}
fn remember(call: &mut HostCall<'_>) -> Result<(), Error> {
    let owner = table(call, arg(call, 0))?;
    retain(call, owner)?;
    let kind = text(call, arg(call, 1))?;
    let label = match kind.as_str() {
        "Song" => json::fixed([
            ("type", kind.into()),
            ("song_dir", text(call, arg(call, 2))?.into()),
        ]),
        "Style" => json::fixed([
            ("type", kind.into()),
            (
                "name",
                crate::song_lua_style_info(&text(call, arg(call, 2))?)
                    .name
                    .into(),
            ),
        ]),
        "StageStats" | "PlayerStageStats" | "PlayerState" | "PlayerOptions" => {
            json::label(kind, text(call, arg(call, 2))?)
        }
        "Steps" => json::fixed([
            ("type", kind.into()),
            ("song_dir", text(call, arg(call, 2))?.into()),
            ("index", (call.number(3)? as usize).into()),
            ("steps_type", text(call, arg(call, 4))?.into()),
            ("difficulty", text(call, arg(call, 5))?.into()),
            ("description", text(call, arg(call, 6))?.into()),
            ("meter", (call.number(7)? as i64).into()),
        ]),
        _ => json::fixed([("type", kind.into())]),
    };
    call.store().trace.objects.insert(owner, label);
    Ok(())
}

#[derive(Clone)]
struct Query {
    class: String,
    name: String,
}
fn hook(call: &mut HostCall<'_>) -> Result<(), Error> {
    let mut owner = table(call, arg(call, 0))?;
    let class = text(call, arg(call, 1))?;
    let name = text(call, arg(call, 2))?;
    if class == "GameState" {
        let methods = get_static(call, owner, b"__songlua_class_methods")?;
        if methods != Value::Nil {
            owner = table(call, methods)?;
        }
    }
    retain(call, owner)?;
    if call.store().trace.hooks.contains(&(owner, name.clone())) {
        return Ok(());
    }
    let key = call.try_intern(name.as_bytes())?;
    let original = call.table_get(Value::Table(owner), key)?;
    if !matches!(original, Value::Function(_) | Value::Native(_)) {
        return Err(
            call.error(format!("missing native observer binding {class}.{name}").as_bytes())
        );
    }
    call.with_roots(&[original, key], |call| {
        let function = wrap(call, class, name.clone(), original)?;
        call.raw_table_set(owner, key, function)
    })?;
    call.store().trace.hooks.insert((owner, name));
    Ok(())
}

fn wrap(
    call: &mut HostCall<'_>,
    class: String,
    name: String,
    original: Value,
) -> Result<Value, Error> {
    let captures = [call.captures()[0], call.captures()[1]];
    let left = call.new_host_function(
        |call| {
            let actor = table(call, arg(call, 0))?;
            let left = lifecycle::time_left(call, actor)?;
            call.push(Value::Number(f64::from(left)))
        },
        &captures,
    )?;
    call.with_roots(&[left], |call| {
        call.new_host_function_with_data(
            query,
            &[captures[0], captures[1], original, left],
            Query { class, name },
        )
    })
}

// The authenticated forward remains the publicly selected closure. Only its
// existing call to the captured bound setter goes through this observer.
pub(super) fn scalar_forward(
    call: &mut HostCall<'_>,
    name: &str,
    original: Value,
    args: &[Value],
) -> Result<(), Error> {
    if !enabled(call.store()) {
        return call.call_and_return(original, args);
    }
    let wrapped = call.with_roots(&[original], |call| {
        wrap(call, "Actor".into(), name.into(), original)
    })?;
    call.call_and_return(wrapped, args)
}

#[derive(Clone)]
struct Command {
    name: String,
    entering: bool,
}
pub(super) fn command(call: &mut HostCall<'_>, function: Value, name: &[u8], entering: bool) {
    if !enabled(call.store()) {
        return;
    }
    let _ = (|| -> Result<(), Error> {
        let f = call.new_host_function_with_data(
            command_event,
            &[call.captures()[0], call.captures()[1], function],
            Command {
                name: String::from_utf8_lossy(name).into_owned(),
                entering,
            },
        )?;
        call.call(f, &[]).map(|_| ())
    })();
}
fn command_event(call: &mut HostCall<'_>) -> Result<(), Error> {
    let data = call.function_data::<Command>().unwrap().clone();
    let globals = helper(call, 5)?;
    let function = call.captures()[2];
    let mut s = call.native_stack()?;
    s.push(function)?;
    let info = s.get_info(NativeDebugFrame::from_index(s.thread_id(), 0), b">S")?;
    let Some(source) = info.source.and_then(|source| s.debug_bytes(source)) else {
        return Ok(());
    };
    let source = source.strip_suffix(&[0]).unwrap_or(source);
    if source.starts_with(b"@theme:") {
        return Ok(());
    }
    let source = String::from_utf8_lossy(source).into_owned();
    let [beat, seconds] = clock(&mut s, globals)?;
    let Some(scene) = s.store_ref().trace.scene else {
        return Ok(());
    };
    let line = if info.what == Some(b"C\0".as_slice()) {
        None
    } else {
        info.defined.map(|v| v[0])
    };
    record(
        &mut s.store().trace,
        json::command(scene, data.entering, data.name, source, line, beat, seconds),
    );
    Ok(())
}

fn query(call: &mut HostCall<'_>) -> Result<(), Error> {
    let data = call.function_data::<Query>().unwrap().clone();
    let original = call.captures()[2];
    let left = call.captures()[3];
    if !enabled(call.store()) {
        let args = call.arguments().to_vec();
        let result = call.call(original, &args)?.to_vec();
        for value in result {
            call.push(value)?;
        }
        return Ok(());
    }
    let globals = helper(call, 5)?;
    let mut s = call.native_stack()?;
    let count = s.top();
    let special = data.class == "Actor" && matches!(data.name.as_str(), "sleep" | "queuecommand");
    let observed = observing(s.store_ref());
    let modifier = matches!(data.class.as_str(), "PlayerOptions" | "SongOptions");
    let kind = if [
        "Get", "get", "Is", "is", "Has", "has", "Can", "can", "Supports", "supports",
    ]
    .iter()
    .any(|prefix| data.name.starts_with(prefix))
        || modifier && count == 1
    {
        "query"
    } else if modifier || data.class == "PlayerState" && data.name == "SetPlayerOptions" {
        "modifier"
    } else {
        "call"
    };
    // SongLuaTrace.lua records the attempted operation and its original args
    // before invoking the native binding. A caught lifetime/argument error is
    // still that call, not a failure of the observer. Results and tween details
    // exist only after a successful binding invocation.
    let attempted = if observed && !special {
        let event = method_event(
            &mut s,
            globals,
            kind,
            format!("{}.{}", data.class, data.name),
            |s| {
                let mut args = Vec::new();
                for index in 2..=count {
                    let value = s.value(index as isize).unwrap();
                    args.push(encode(s, value, 0)?);
                }
                Ok(json::args(args))
            },
        );
        // Argument encoding can use temporary stack slots even when it fails.
        // Restore the original arguments before executing the authored call.
        s.set_top(count)?;
        event.ok().flatten()
    } else {
        None
    };
    s.push(original)?;
    for index in 1..=count {
        s.push(s.value(index as isize).unwrap())?;
    }
    // Stack preparation above can fail without entering the binding. Reserve
    // only once its protected call is guaranteed to reach the completion path.
    let attempted = attempted.map(|event| reserve(&mut s.store().trace, event));
    let previous = (!special).then(|| enter_binding(s.store()));
    let result = s.call(count, None);
    let result_top = s.top();
    if let Some(previous) = previous {
        leave_binding(s.store(), previous);
    }
    if data.class == "PlayerState" && data.name == "GetPlayerOptions" {
        let _ = option_path(&mut s, count, result.as_ref().ok().copied());
    }
    if let Some(index) = attempted {
        let details = if let Ok(results) = &result {
            Some(
                (|| -> Result<Json, Error> {
                    let mut values = Vec::new();
                    for index in count + 1..=count + results {
                        let value = s.value(index as isize).unwrap();
                        values.push(encode(&mut s, value, 0)?);
                    }
                    let tween = if kind == "call"
                        && matches!(
                            data.class.as_str(),
                            "Actor" | "ActorFrame" | "Sprite" | "ActorProxy" | "ActorFrameTexture"
                        ) {
                        let actor = s.value(1);
                        Some(tween_left(&mut s, left, actor)?)
                    } else {
                        None
                    };
                    Ok(json::results(values, tween))
                })()
                .unwrap_or_else(|error| json::trace_error(error.to_string())),
            )
        } else {
            None
        };
        complete(&mut s.store().trace, index, details);
    } else if observed && special && result.is_ok() {
        let event = method_event(
            &mut s,
            globals,
            kind,
            format!("{}.{}", data.class, data.name),
            |s| {
                let argument = s.value(2).unwrap_or(Value::Nil);
                let argument = match argument {
                    Value::String(_) | Value::Number(_) => encode(s, argument, 0)?,
                    _ => Json::Null,
                };
                let actor = s.value(1);
                Ok(json::special(argument, tween_left(s, left, actor)?))
            },
        );
        if let Ok(Some(event)) = event {
            record(&mut s.store().trace, event);
        }
    }
    let restored = s.set_top(result_top);
    match result {
        Ok(count) => {
            restored?;
            s.finish(count)
        }
        Err(error) => Err(error),
    }
}

fn option_path(
    s: &mut NativeStack<'_, '_>,
    count: usize,
    results: Option<usize>,
) -> Result<(), Error> {
    if results.unwrap_or(0) == 0 || count < 2 {
        return Ok(());
    }
    let (Some(Value::Table(state)), Some(Value::Table(options))) =
        (s.value(1), s.value((count + 1) as isize))
    else {
        return Ok(());
    };
    let level = s.value(2).unwrap();
    s.push(level)?;
    let level = s
        .to_bytes(-1)?
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| "nil".into());
    s.set_top(s.top() - 1)?;
    let store = s.store();
    let path = store
        .trace
        .objects
        .get(&state)
        .and_then(|v| json::get_string(v, "path"))
        .unwrap_or("player-state")
        .to_owned();
    if let Some(label) = store.trace.objects.get_mut(&options) {
        json::set_field(label, "path", format!("{path}/options:{level}").into());
    }
    Ok(())
}

fn tween_left(
    s: &mut NativeStack<'_, '_>,
    function: Value,
    actor: Option<Value>,
) -> Result<Json, Error> {
    let Some(actor @ Value::Table(_)) = actor else {
        return Ok(Json::Null);
    };
    let before = s.top();
    s.push(function)?;
    s.push(actor)?;
    s.call(1, Some(1))?;
    let left = s.number(-1)?;
    s.set_top(before)?;
    Ok(number(left))
}

fn method_event(
    s: &mut NativeStack<'_, '_>,
    globals: Value,
    kind: &'static str,
    operation: String,
    details: impl FnOnce(&mut NativeStack<'_, '_>) -> Result<Json, Error>,
) -> Result<Option<Json>, Error> {
    let (scene, observed, callback) = {
        let g = s.store();
        (g.trace.scene, observing(g), g.song_callback_depth != 0)
    };
    let Some(scene) = scene else {
        return Ok(None);
    };
    if !observed {
        return Ok(None);
    }
    let mut caller = None;
    for level in 1..32 {
        let Some(frame) = s.get_stack(s.thread_id(), level)? else {
            break;
        };
        let info = s.get_info(frame, b"S")?;
        if info.what != Some(b"C\0".as_slice()) {
            caller = info
                .source
                .and_then(|source| s.debug_bytes(source))
                .map(|source| {
                    let source = source.strip_suffix(&[0]).unwrap_or(source);
                    (
                        String::from_utf8_lossy(source).into_owned(),
                        info.defined.map(|v| v[0]),
                    )
                });
            break;
        }
    }
    let Some((source, line)) = caller else {
        return Ok(None);
    };
    let [beat, seconds] = clock(s, globals)?;
    if source.starts_with("@theme:") && !callback {
        return Ok(None);
    }
    // Match the native observer: ineligible callers never evaluate details,
    // and diagnostic failures cannot replace the authored return values.
    let details = details(s).unwrap_or_else(|error| json::trace_error(error.to_string()));
    Ok(Some(json::method(
        scene, kind, operation, source, line, callback, beat, seconds, details,
    )))
}

fn field(s: &mut NativeStack<'_, '_>, owner: isize, key: &[u8]) -> Result<Value, Error> {
    s.push_bytes(key)?;
    s.get_table(owner, true)?;
    let value = s.value(-1).unwrap();
    s.set_top(s.top() - 1)?;
    Ok(value)
}
fn clock(s: &mut NativeStack<'_, '_>, globals: Value) -> Result<[f64; 2], Error> {
    let before = s.top();
    s.push(globals)?;
    let globals = s.top_offset();
    let runtime = field(s, globals, crate::SONG_LUA_RUNTIME_KEY.as_bytes())?;
    s.push(runtime)?;
    let runtime = s.top_offset();
    let mut output = [0.; 2];
    for (i, key) in [
        crate::SONG_LUA_RUNTIME_BEAT_KEY,
        crate::SONG_LUA_RUNTIME_SECONDS_KEY,
    ]
    .iter()
    .enumerate()
    {
        let value = field(s, runtime, key.as_bytes())?;
        s.push(value)?;
        output[i] = s.number(-1)?;
        s.set_top(s.top() - 1)?;
    }
    s.set_top(before)?;
    Ok(output)
}
fn string(s: &mut NativeStack<'_, '_>, value: Value) -> Result<String, Error> {
    s.push(value)?;
    let bytes = match s.to_bytes(-1)? {
        Some(bytes) => bytes.to_vec(),
        None => return Err(s.error(b"trace string expected")),
    };
    let result = String::from_utf8(bytes).map_err(|e| s.error(e.to_string().as_bytes()))?;
    s.set_top(s.top() - 1)?;
    Ok(result)
}
fn actor_name(s: &mut NativeStack<'_, '_>, index: isize) -> Result<String, Error> {
    let native = match s.value(index) {
        Some(Value::Table(id)) => s.store().actors.get(&id).and_then(|actor| {
            (!actor.raw_instance && !actor.pending_init && !actor.offline_instance)
                .then(|| actor.state.name.clone())
        }),
        _ => None,
    };
    if let Some(name) = native {
        return String::from_utf8(name).map_err(|error| s.error(error.to_string().as_bytes()));
    }
    for key in [
        b"__songlua_load_name".as_slice(),
        b"__songlua_native_name",
        b"Name",
    ] {
        let value = field(s, index, key)?;
        if value != Value::Nil {
            return string(s, value);
        }
    }
    Ok(String::new())
}
fn encode(s: &mut NativeStack<'_, '_>, value: Value, depth: usize) -> Result<Json, Error> {
    Ok(match value {
        Value::Nil => json::nil(),
        Value::Boolean(value) => json::boolean(value),
        Value::Number(value) => number(value),
        Value::String(_) => json::string(string(s, value)?),
        Value::Function(_) | Value::Native(_) => {
            s.push(value)?;
            let info = s.get_info(NativeDebugFrame::from_index(s.thread_id(), 0), b">S")?;
            let source = info
                .source
                .and_then(|source| s.debug_bytes(source))
                .unwrap_or_default();
            let source = source.strip_suffix(&[0]).unwrap_or(source);
            let [line, last] = info.defined.unwrap_or([-1, -1]);
            json::function_value(String::from_utf8_lossy(source).into_owned(), line, last)
        }
        Value::Table(id) => {
            let before = s.top();
            s.push(value)?;
            let index = s.top_offset();
            let kind = field(s, index, b"__songlua_actor_type")?;
            let label = { s.store().trace.objects.get(&id).cloned() };
            let result = if kind != Value::Nil {
                let name = actor_name(s, index)?;
                let identity = s.to_pointer(index).unwrap();
                let mut path = Vec::new();
                let mut seen = HashSet::new();
                let mut current = Some(value);
                for _ in 0..32 {
                    let Some(actor) = current.take() else {
                        break;
                    };
                    let Value::Table(actor_id) = actor else {
                        return Err(s.error(b"actor parent must be a table"));
                    };
                    if !seen.insert(actor_id) {
                        return Err(s.error(b"cycle in actor query ancestry"));
                    }
                    s.push(actor)?;
                    let actor = s.top_offset();
                    let name = actor_name(s, actor)?;
                    if !name.is_empty() {
                        path.push(name);
                    }
                    let native_parent = s
                        .store()
                        .actors
                        .get(&actor_id)
                        .map(|actor| actor.parent.map_or(Value::Nil, Value::Table));
                    let parent = match native_parent {
                        Some(parent) => parent,
                        None => field(s, actor, b"__songlua_parent")?,
                    };
                    if parent != Value::Nil {
                        current = Some(parent);
                    }
                    s.set_top(s.top() - 1)?;
                }
                if current.is_some() {
                    return Err(s.error(b"actor query ancestry exceeds capture depth"));
                }
                path.reverse();
                json::actor_value(identity, name, path.join("/"))
            } else {
                let kind = field(s, index, b"__songlua_native_type")?;
                if kind != Value::Nil {
                    json::fixed([("type", string(s, kind)?.into())])
                } else if let Some(label) = label {
                    label
                } else if depth >= 5 {
                    json::fixed([("type", "table".into()), ("truncated", "depth".into())])
                } else {
                    let mut values = Vec::new();
                    for i in 1..=s.object_len(index)? {
                        s.raw_get_integer(index, i as i32)?;
                        let value = s.value(-1).unwrap();
                        values.push(encode(s, value, depth + 1)?);
                        s.set_top(s.top() - 1)?;
                    }
                    json::array(values)
                }
            };
            s.set_top(before)?;
            result
        }
        value => json::fixed([("type", value.type_name().into())]),
    })
}

#[cfg(feature = "test-support")]
impl Actors {
    pub(crate) fn fixture_query_value(
        &self,
        vm: &mut Vm,
        value: Value,
        depth: usize,
    ) -> Result<Json, Error> {
        vm.with_native_stack(|stack| encode(stack, value, depth))
    }
    pub(crate) fn fixture_query_objects(&self, vm: &mut Vm, objects: Vec<(Value, Json)>) {
        let store = vm.store();
        store.trace.objects.clear();
        store.trace.hooks.clear();
        store.trace.depth = 0;
        store.trace.callback_depth = 0;
        store.trace.pending_calls = 0;
        store.trace.pending_events.clear();
        for (value, label) in objects {
            let Value::Table(id) = value else {
                panic!("query fixture table")
            };
            store.trace.objects.insert(id, label);
        }
    }
    pub(crate) fn fixture_query_hook(
        &self,
        vm: &mut Vm,
        owner: Value,
        class: &str,
        name: &str,
    ) -> Result<(), Error> {
        let class = vm.try_intern(class.as_bytes())?;
        let class_pin = vm.pin(class)?;
        let result = (|| {
            let name = vm.try_intern(name.as_bytes())?;
            let callback = vm.new_host_function(
                hook,
                &[
                    Value::Table(self.registry),
                    Value::Table(self.helpers),
                    owner,
                    class,
                    name,
                ],
            )?;
            vm.call(callback, &[owner, class, name]).map(|_| ())
        })();
        vm.unpin(class_pin)?;
        result
    }
    pub(crate) fn fixture_query_hooks(&self, vm: &Vm) -> Vec<(Value, String)> {
        vm.store_ref()
            .trace
            .hooks
            .iter()
            .map(|(owner, name)| (Value::Table(*owner), name.clone()))
            .collect()
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static EVENTS: RefCell<Vec<Json>> = const { RefCell::new(Vec::new()) };
    }

    fn sink(event: Json) {
        EVENTS.with_borrow_mut(|events| events.push(event));
    }

    #[test]
    fn native_trace_flushes_nested_attempts_in_entry_order() {
        crate::trace_capture::set_sink(Some(sink));
        EVENTS.with_borrow_mut(Vec::clear);
        let mut state = State::default();
        let outer = reserve(
            &mut state,
            json::method(
                1,
                "call",
                "Actor.xy".into(),
                "song.lua".into(),
                Some(1),
                true,
                0.0,
                0.0,
                json::args(vec![json::number(12.0)]),
            ),
        );
        record(
            &mut state,
            json::command(1, true, "On".into(), "song.lua".into(), Some(2), 0.0, 0.0),
        );
        let inner = reserve(
            &mut state,
            json::method(
                1,
                "query",
                "GameState.GetSongBeat".into(),
                "song.lua".into(),
                Some(3),
                true,
                0.0,
                0.0,
                json::args(Vec::new()),
            ),
        );
        complete(
            &mut state,
            inner,
            Some(json::results(vec![json::number(0.0)], None)),
        );
        assert!(EVENTS.with_borrow(Vec::is_empty));
        complete(&mut state, outer, Some(json::trace_error("caught".into())));
        let events = EVENTS.with_borrow_mut(std::mem::take);
        crate::trace_capture::set_sink(None);
        assert_eq!(events.len(), 3);
        assert_eq!(json::get_string(&events[0], "operation"), Some("Actor.xy"));
        assert_eq!(json::get_string(&events[0], "kind"), Some("trace-error"));
        assert_eq!(
            json::get_string(&events[1], "operation"),
            Some("command.begin")
        );
        assert_eq!(
            json::get_string(&events[2], "operation"),
            Some("GameState.GetSongBeat")
        );
        assert_eq!(
            json::text(&events[0]),
            r#"{"scene":1,"kind":"trace-error","operation":"Actor.xy","source":"song.lua","line":1,"phase":"callback","beat":0.0,"seconds":0.0,"args":[12],"error":"caught"}"#
        );
        assert!(json::text(&events[2]).ends_with(r#""args":[],"results":[0]}"#));
        assert!(state.pending_events.is_empty());
        assert_eq!(state.pending_calls, 0);
    }
}
