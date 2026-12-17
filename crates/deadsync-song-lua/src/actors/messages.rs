//! MessageManager delivery over owned Rust actors and traced Lua parameters.
use super::*;
mod capture;
mod compilation;
pub(super) mod judgment;
mod probe;
pub(super) use capture::Deferred;

#[derive(Default)]
pub(super) struct ActorScanCache {
    mt: Option<(TableId, u32)>,
    type_safe: Option<(u32, bool)>,
}

const ACTIVE: &[u8] = b"__songlua_active_broadcast";
const MANAGER_HELPER: usize = 8;

#[derive(Clone, Copy)]
pub(super) enum MessageOp {
    Broadcast,
    Logging,
    Host,
}

pub(super) fn install(vm: &mut Vm, captures: &[Value]) -> Result<Root, Error> {
    let manager = vm.try_new_table()?;
    let Value::Table(helpers) = captures[1] else {
        unreachable!()
    };
    vm.raw_table_set(
        helpers,
        Value::Number(MANAGER_HELPER as f64),
        Value::Table(manager),
    )?;
    for (name, op) in [
        ("Broadcast", MessageOp::Broadcast),
        ("SetLogging", MessageOp::Logging),
    ] {
        install_method(vm, manager, name, Op::Message(op), captures)?;
    }
    vm.set_global(b"MESSAGEMAN", Value::Table(manager))?;
    vm.set_global(
        crate::SONG_LUA_SIDE_EFFECT_COUNT_KEY.as_bytes(),
        Value::Number(0.0),
    )?;
    let callback =
        vm.new_host_function_with_data(super::callback, captures, Op::Message(MessageOp::Host))?;
    vm.pin(callback)
}

fn global(call: &mut HostCall<'_>, key: &[u8], raw: bool) -> Result<Value, Error> {
    let globals = helper(call, 5)?;
    let key = call.try_intern(key)?;
    if raw {
        call.raw_table_get(table(call, globals)?, key)
    } else {
        call.table_get(globals, key)
    }
}

pub(super) fn side_effect(call: &mut HostCall<'_>) -> Result<(), Error> {
    let globals = helper(call, 5)?;
    let tonumber = helper(call, 6)?;
    super::super::managers::side_effect(call, globals, tonumber)
}

pub(super) fn record(
    call: &mut HostCall<'_>,
    message: &[u8],
    has_params: bool,
) -> Result<(), Error> {
    let history = global(call, crate::SONG_LUA_BROADCASTS_KEY.as_bytes(), false)?;
    if history == Value::Nil {
        return Ok(());
    }
    let history = table(call, history)?;
    call.with_roots(&[Value::Table(history)], |call| {
        let entry = call.try_new_table()?;
        let message = call.try_intern(message)?;
        call.with_roots(&[Value::Table(entry), message], |call| {
            judgment::set(call, entry, b"message", message)?;
            judgment::set(call, entry, b"has_params", Value::Boolean(has_params))?;
            let index = call.raw_table_len(history)? + 1;
            call.raw_table_set(history, Value::Number(index as f64), Value::Table(entry))
        })
    })
}

pub(super) fn callback(call: &mut HostCall<'_>, op: MessageOp) -> Result<(), Error> {
    if matches!(op, MessageOp::Host) {
        let name =
            command_name(call, arg(call, 0)).ok_or_else(|| call.error(b"message name expected"))?;
        // Internal manager bindings share the native guarded ScriptError path.
        if arg(call, 4) == Value::Boolean(true) {
            let text = String::from_utf8_lossy(&name);
            return framebuffers::report(call, &text);
        }
        let params = (arg(call, 1) == Value::Boolean(true)).then(|| arg(call, 2));
        return dispatch(call, &name, params, arg(call, 3) == Value::Boolean(true));
    }
    if matches!(op, MessageOp::Logging) {
        side_effect(call)?;
    } else {
        let offset = usize::from(matches!(arg(call, 0), Value::Table(_)));
        if let Some(name) = command_name(call, arg(call, offset)) {
            let params = call.arguments().get(offset + 1).copied();
            if let Some(value) = params
                && !matches!(value, Value::Table(_) | Value::Nil)
            {
                return Err(call.error(b"bad argument #2 to 'Broadcast' (table or nil expected)"));
            }
            side_effect(call)?;
            let has_params = matches!(params, Some(Value::Table(_)));
            record(call, &name, has_params)?;
            live_sources::capture(call, &name, params)?;
            let suppressed = global(
                call,
                crate::SONG_LUA_SUPPRESS_BROADCAST_KEY.as_bytes(),
                true,
            )?;
            if has_params || matches!(suppressed, Value::Nil | Value::Boolean(false)) {
                dispatch(call, &name, params, true)?;
            }
            #[cfg(feature = "test-support")]
            {
                let observations = call.store().observations.clone();
                let globals = helper(call, 5)?;
                observations.state_call(
                    call,
                    globals,
                    "MessageManager.Broadcast",
                    crate::observations::StateCallArgs::Broadcast(&name),
                )?;
            }
        }
    }
    call.push(helper(call, MANAGER_HELPER)?)
}

pub(super) fn queued(call: &mut HostCall<'_>, message: &[u8]) -> Result<(), Error> {
    record(call, message, true)?;
    let params = Value::Table(call.try_new_table()?);
    call.with_roots(&[params], |call| {
        dispatch(call, message, Some(params), true)
    })
}

pub(super) fn dispatch(
    call: &mut HostCall<'_>,
    message: &[u8],
    params: Option<Value>,
    normalize: bool,
) -> Result<(), Error> {
    if std::str::from_utf8(message).is_ok_and(|message| message.trim().is_empty()) {
        return Ok(());
    }
    song_capture::broadcast(call, message, params.is_some())?;
    let active_key = call.try_intern(ACTIVE)?;
    let globals = table(call, helper(call, 5)?)?;
    let previous = call.raw_table_get(globals, active_key)?;
    let name = call.try_intern(message)?;
    call.with_roots(
        &[active_key, previous, name, params.unwrap_or(Value::Nil)],
        |call| {
            call.raw_table_set(globals, active_key, name)?;
            let previous_message = std::mem::replace(
                &mut call.store().active_message,
                std::str::from_utf8(message).ok().map(str::to_owned),
            );
            let result = deliver(call, message, params, normalize);
            call.store().active_message = previous_message;
            // Raw restoration also works after a fatal instruction limit.
            call.raw_table_set(globals, active_key, previous)?;
            result
        },
    )
}

fn classes_lack_key(
    call: &mut HostCall<'_>,
    globals: TableId,
    key: Value,
) -> Result<Option<Value>, Error> {
    let Value::String(key_id) = key else {
        return Ok(None);
    };
    if call
        .string_bytes(key_id)
        .is_none_or(|bytes| std::str::from_utf8(bytes).is_err())
    {
        return Ok(None);
    }
    if call.raw_metatable(globals)?.is_some() {
        return Ok(None);
    }
    let Some((lookup_fn, class_keys)) = call.store_ref().scalar_methods.fast_lookup_info() else {
        return Ok(None);
    };
    let class_keys = *class_keys;
    for class_key in class_keys {
        let Value::Table(class) = call.raw_table_get(globals, class_key)? else {
            return Ok(None);
        };
        if call.peek_table_get(Value::Table(class), key)? != Some(Value::Nil) {
            return Ok(None);
        }
    }
    Ok(Some(lookup_fn))
}

fn deliver(
    call: &mut HostCall<'_>,
    message: &[u8],
    params: Option<Value>,
    normalize: bool,
) -> Result<(), Error> {
    let mut field_buf = [0u8; 128];
    let mut field_owned = Vec::new();
    let suffix = b"MessageCommand";
    let field_len = message.len() + suffix.len();
    let field: &[u8] = if field_len <= field_buf.len() {
        field_buf[..message.len()].copy_from_slice(message);
        field_buf[message.len()..field_len].copy_from_slice(suffix);
        &field_buf[..field_len]
    } else {
        field_owned.reserve_exact(field_len);
        field_owned.extend_from_slice(message);
        field_owned.extend_from_slice(suffix);
        &field_owned
    };
    let key = call.try_intern(field)?;
    call.with_roots(&[key], |call| {
        let globals = table(call, helper(call, 5)?)?;
        let fast_lookup = classes_lack_key(call, globals, key)?;
        let mut actors = Vec::new();
        if let Some(lookup_fn) = fast_lookup {
            let index_key = call.intern_static(b"__index")?;
            let actor_type_key = call.intern_static(b"__songlua_actor_type")?;
            let bound_methods_key = call.intern_static(b"__songlua_bound_methods")?;
            let order_len = call.store_ref().actor_order.len();
            let mut fallback_from = None;
            for idx in 0..order_len {
                let actor = call.store_ref().actor_order[idx];
                if !call.store_ref().actors.contains_key(&actor) {
                    continue;
                }
                let raw = call.raw_table_get(actor, key)?;
                if raw != Value::Nil {
                    if matches!(raw, Value::Function(_) | Value::Native(_)) {
                        let identity = call
                            .object_pointer(Value::Table(actor))
                            .expect("registry owns actor");
                        actors.push((identity, actor));
                    }
                    continue;
                }
                let Some(mt) = call.raw_metatable(actor)? else {
                    continue;
                };
                let mt_ver = call.raw_fields_version(mt)?;
                let cached_mt = call.store_ref().actors[&actor].message_scan.mt;
                let is_std_mt = if cached_mt == Some((mt, mt_ver)) {
                    true
                } else if call.raw_table_get(mt, index_key)? == lookup_fn {
                    call.store().actors.get_mut(&actor).unwrap().message_scan.mt =
                        Some((mt, mt_ver));
                    true
                } else {
                    false
                };
                if is_std_mt {
                    let actor_ver = call.raw_fields_version(actor)?;
                    let cached_type = call.store_ref().actors[&actor].message_scan.type_safe;
                    let safe = if let Some((ver, safe)) = cached_type
                        && ver == actor_ver
                    {
                        safe
                    } else {
                        let kind = call.raw_table_get(actor, actor_type_key)?;
                        let safe = match kind {
                            Value::Nil => true,
                            Value::String(sid) => {
                                if let Some(kind_str) = call
                                    .string_bytes(sid)
                                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                                {
                                    scalar_methods::is_core(kind_str)
                                        || call.raw_table_get(actor, bound_methods_key)?
                                            == Value::Nil
                                } else {
                                    false
                                }
                            }
                            _ => false,
                        };
                        call.store()
                            .actors
                            .get_mut(&actor)
                            .unwrap()
                            .message_scan
                            .type_safe = Some((actor_ver, safe));
                        safe
                    };
                    if safe {
                        continue;
                    }
                }
                fallback_from = Some(idx);
                break;
            }
            if let Some(start) = fallback_from {
                let remaining = call.store_ref().actor_order[start..].to_vec();
                for actor in remaining {
                    if !call.store_ref().actors.contains_key(&actor) {
                        continue;
                    }
                    let function = call.table_get(Value::Table(actor), key)?;
                    if matches!(function, Value::Function(_) | Value::Native(_)) {
                        let identity = call
                            .object_pointer(Value::Table(actor))
                            .expect("registry owns actor");
                        actors.push((identity, actor));
                    }
                }
            }
        } else {
            let order = call.store().actor_order.clone();
            for actor in order {
                if !call.store_ref().actors.contains_key(&actor) {
                    continue;
                }
                let function = call.table_get(Value::Table(actor), key)?;
                if matches!(function, Value::Function(_) | Value::Native(_)) {
                    let identity = call
                        .object_pointer(Value::Table(actor))
                        .expect("registry owns actor");
                    actors.push((identity, actor));
                }
            }
        }
        if actors.len() > 1 {
            actors.sort_unstable_by_key(|&(identity, _)| identity);
        }
        // Differential controls import allocator identities, just as the
        // existing production oracle does. Normal delivery uses VM identities.
        #[cfg(feature = "test-support")]
        if !actors.is_empty()
            && (!call.store_ref().message_ranks.is_empty()
                || !call.store_ref().message_paths.is_empty())
        {
            let (ranks, paths) = {
                let store = call.store();
                (store.message_ranks.clone(), store.message_paths.clone())
            };
            let mut known = Vec::new();
            let mut slots = Vec::new();
            for (slot, &(_, actor)) in actors.iter().enumerate() {
                let rank = if paths.is_empty() || actors.len() <= 1 {
                    ranks.get(&actor).copied()
                } else {
                    let path = live_visuals::actor_path(call, actor)?;
                    let rank = paths.get(&path).copied();
                    if rank.is_none() {
                        let gap = format!("missing captured subscriber identity for {path}");
                        let store = call.store();
                        if store.message_coverage_seen.insert(gap.clone()) {
                            store.message_coverage.push(gap);
                        }
                    }
                    rank
                };
                if let Some(rank) = rank {
                    slots.push(slot);
                    known.push((rank, actor));
                }
            }
            known.sort_unstable_by_key(|&(rank, _)| rank);
            for (slot, actor) in slots.into_iter().zip(known) {
                actors[slot] = actor;
            }
        }
        if normalize
            && message.eq_ignore_ascii_case(b"Judgment")
            && let Some(Value::Table(params)) = params
        {
            judgment::normalize(call, params)?;
        }
        if actors.is_empty() {
            return Ok(());
        }
        let mut name_buf = [0u8; 128];
        let mut name_owned = Vec::new();
        let name_suffix = b"Message";
        let name_len = message.len() + name_suffix.len();
        let name: &[u8] = if name_len <= name_buf.len() {
            name_buf[..message.len()].copy_from_slice(message);
            name_buf[message.len()..name_len].copy_from_slice(name_suffix);
            &name_buf[..name_len]
        } else {
            name_owned.reserve_exact(name_len);
            name_owned.extend_from_slice(message);
            name_owned.extend_from_slice(name_suffix);
            &name_owned
        };
        for (_, actor) in actors {
            // A broadcast is synchronous even when the same handler is already
            // active. Direct playcommand keeps its separate recursion guard.
            let Some(instance) = call.store().actors.get_mut(&actor) else {
                // Earlier subscribers may delete wrappers in this snapshot.
                continue;
            };
            let was_active = instance.active_commands.remove(field);
            let result = run_named(call, actor, name, params);
            if was_active && let Some(instance) = call.store().actors.get_mut(&actor) {
                instance.active_commands.insert(field.to_vec());
            }
            result?;
            let guard = call.store();
            if guard.replay_clock.is_some() {
                for entry in &mut guard.deferred_messages {
                    if entry.actor == actor && entry.command.as_bytes() == field {
                        entry.observed = true;
                    }
                }
            }
        }
        Ok(())
    })
}
