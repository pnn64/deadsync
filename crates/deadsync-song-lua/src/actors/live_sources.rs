//! The existing observational source stream, separate from message delivery.
use super::*;
use deadlib_serialize::json::OrderedValue;
mod json;
type Json = OrderedValue<'static>;
type Output = Arc<Mutex<Option<(bool, Result<Option<Json>, String>)>>>;

pub(super) fn capture(
    call: &mut HostCall<'_>,
    name: &[u8],
    params: Option<Value>,
) -> Result<(), Error> {
    if call.store().live_sources.is_none() {
        return Ok(());
    }
    let in_song_callback = call.store().song_callback_depth != 0;
    let output: Output = Arc::new(Mutex::new(None));
    let run = call.new_host_function_with_data(
        |call| {
            let params = call.captures()[0];
            let omitted = call.captures()[1] == Value::Boolean(true);
            let in_song_callback = call.captures()[2] == Value::Boolean(true);
            let output = call.function_data::<Output>().unwrap().clone();
            let mut s = call.native_stack()?;
            let thread = s.thread_id();
            let mut eligible = true;
            // A nested theme call remains part of its enclosing song callback.
            if !in_song_callback {
                for level in 1..32 {
                    let Some(frame) = s.get_stack(thread, level)? else {
                        break;
                    };
                    let info = s.get_info(frame, b"S")?;
                    if info.what != Some(b"C\0".as_slice()) {
                        if let Some(source) = info.source.and_then(|source| s.debug_bytes(source)) {
                            eligible = !source.starts_with(b"@theme:");
                        }
                        break;
                    }
                }
            }
            if !eligible {
                *output.lock().unwrap() = Some((false, Ok(None)));
                return Ok(());
            }
            let result = if omitted {
                Ok(None)
            } else if params == Value::Nil {
                Ok(Some(Json::object([("type", "nil".into())])))
            } else {
                s.push(params)?;
                let value = json::encode(&mut s, 0, &mut Vec::new());
                s.set_top(0)?;
                value.map(Some)
            };
            *output.lock().unwrap() = Some((eligible, result));
            Ok(())
        },
        &[
            params.unwrap_or(Value::Nil),
            Value::Boolean(params.is_none()),
            Value::Boolean(in_song_callback),
        ],
        output.clone(),
    )?;
    call.call(run, &[])?;
    let (eligible, params) = output.lock().unwrap().take().unwrap();
    if !eligible {
        return Ok(());
    }
    let [beat, music] = effects::values(call, false).unwrap_or([0.; 2]);
    if let Some(rows) = &mut call.store().live_sources {
        rows.push(crate::SongLuaLiveBroadcast {
            beat,
            music_seconds: music as f64,
            name: String::from_utf8_lossy(name).into_owned(),
            params,
        });
    }
    Ok(())
}
