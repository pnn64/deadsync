//! Typed observations for the production column spline and zoom-hide outputs.
use super::super::song_column_output::{
    CachedSplineData, CachedUnpublishedSpline, Scratch, State,
};
use super::song_columns::{
    Numeric, SplineMode, note_field, numeric, optional_integer, point, raw_numeric_point,
    spline_mode, text, with_table,
};
use super::*;
use crate::SongLuaNoteHideWindow;
use deadsync_gameplay::{
    SongLuaColumnSplineFrame as Frame, SongLuaSplineCoefficients as Coefficients,
    SongLuaSplineData as Spline, SongLuaSplinePointCoefficients as PointCoefficients,
};

pub(super) struct CachedRead {
    callback: Root,
    pending: Option<(Arc<Mutex<Option<State>>>, f32)>,
}

fn capture_splines_cb(call: &mut HostCall<'_>) -> Result<(), Error> {
    let (state, second) = call
        .store()
        .column_splines_reader
        .as_mut()
        .unwrap()
        .pending
        .take()
        .unwrap();
    // No metadata or capture mutex is held across authored getters.
    let owned = state.lock().unwrap().take();
    let mut owned = owned.ok_or_else(|| call.error(b"column spline capture is already active"))?;
    let result = read_splines(call, &mut owned)
        .and_then(|()| owned.ingest(second).map_err(|e| call.error(e.as_bytes())));
    *state.lock().unwrap() = Some(owned);
    result
}

impl Actors {
    pub(crate) fn capture_column_splines(
        &self,
        vm: &mut Vm,
        state: Arc<Mutex<Option<State>>>,
        second: f32,
    ) -> Result<(), Error> {
        let callback = match &vm.store_ref().column_splines_reader {
            Some(reader) => reader.callback,
            None => {
                let function = vm.new_host_function(
                    capture_splines_cb,
                    &[Value::Table(self.registry), Value::Table(self.helpers)],
                )?;
                let callback = vm.pin(function)?;
                vm.store().column_splines_reader = Some(CachedRead {
                    callback,
                    pending: None,
                });
                callback
            }
        };
        let function = vm.rooted(callback)?;
        vm.store().column_splines_reader.as_mut().unwrap().pending = Some((state, second));
        let result = vm.call(function, &[]).map(|_| ());
        vm.store().column_splines_reader.as_mut().unwrap().pending = None;
        result
    }
    pub(crate) fn read_column_zoom_hides(
        &self,
        vm: &mut Vm,
    ) -> Result<Vec<SongLuaNoteHideWindow>, Error> {
        let output = Arc::new(Mutex::new(Vec::new()));
        let callback = vm.new_host_function_with_data(
            |call| {
                let output = call
                    .function_data::<Arc<Mutex<Vec<SongLuaNoteHideWindow>>>>()
                    .unwrap()
                    .clone();
                let mut rows = Vec::new();
                for player in 0..crate::LUA_PLAYERS {
                    let globals = helper(call, 5)?;
                    let actor = super::super::field(
                        call,
                        globals,
                        if player == 0 {
                            "__songlua_top_screen_player_1"
                        } else {
                            "__songlua_top_screen_player_2"
                        },
                    )?;
                    // This reader retains each player while processing its
                    // columns. Spline-track capture instead gathers fields first.
                    with_table(call, actor, |call, actor| {
                        let Some(actor) = actor else {
                            return Ok(());
                        };
                        let field = player_field(call, actor)?;
                        with_table(call, field, |call, field| {
                            if let Some(field) = field {
                                read_hides_field(call, field, player, &mut rows)?;
                            }
                            Ok(())
                        })
                    })?;
                }
                crate::sort_note_hide_windows(&mut rows);
                *output.lock().unwrap() = rows;
                Ok(())
            },
            &[Value::Table(self.registry), Value::Table(self.helpers)],
            output.clone(),
        )?;
        vm.call(callback, &[])?;
        Ok(std::mem::take(&mut *output.lock().unwrap()))
    }
}
fn player_field(call: &mut HostCall<'_>, actor: TableId) -> Result<Value, Error> {
    if call.raw_table_len(actor)? == 0 {
        let key = call.intern_static(b"__songlua_children")?;
        let children = call.raw_table_get(actor, key)?;
        if children != Value::Nil {
            return with_table(call, children, |call, children| {
                let key = call.intern_static(b"NoteField")?;
                call.raw_table_get(children.unwrap(), key)
            });
        }
    }
    native_children::named_child(call, actor, b"NoteField")
}
fn field(call: &mut HostCall<'_>, owner: TableId, key: &'static str) -> Result<Value, Error> {
    sprites::field(call, owner, key)
}
fn float_field(
    call: &mut HostCall<'_>,
    owner: TableId,
    key: &'static str,
    default: Option<f32>,
) -> Result<f32, Error> {
    let value = field(call, owner, key)?;
    if value == Value::Nil
        && let Some(default) = default
    {
        return Ok(default);
    }
    numeric(call, value, Numeric::Float).map(|n| n as f32)
}
fn unsigned_field(
    call: &mut HostCall<'_>,
    owner: TableId,
    key: &'static str,
) -> Result<usize, Error> {
    let value = field(call, owner, key)?;
    numeric(call, value, Numeric::Unsigned).map(|n| n as usize)
}
fn read_splines(call: &mut HostCall<'_>, state: &mut State) -> Result<(), Error> {
    state.sampled.clear();
    let mut fields = [Value::Nil; crate::LUA_PLAYERS];
    let mut count = 0usize;
    for player in 0..crate::LUA_PLAYERS {
        if let Some(field) = note_field(call, player)? {
            fields[count] = Value::Table(field);
            count += 1;
        }
    }
    for index in 0..count {
        let Value::Table(id) = fields[index] else {
            unreachable!()
        };
        call.with_roots(&fields[index..count], |call| {
            let columns = field(call, id, "__songlua_note_columns")?;
            with_table(call, columns, |call, columns| {
                let Some(columns) = columns else {
                    return Ok(());
                };
                for i in 1usize.. {
                    let value = call.raw_table_get(columns, Value::Number(i as f64))?;
                    if value == Value::Nil {
                        break;
                    }
                    let column = table(call, value)?;
                    call.with_roots(&[value], |call| {
                        let player = unsigned_field(call, column, "__songlua_player_index")?;
                        let local = unsigned_field(call, column, "__songlua_column_index")?;
                        let last = state
                            .lanes
                            .get(&(player, local))
                            .and_then(|l| l.last_raw.as_ref().or_else(|| l.frames.last()));
                        let [pos_scratch, rot_scratch, zoom_scratch] = &mut state.scratch;
                        let position = read_spline(
                            call,
                            column,
                            "__songlua_pos_handler",
                            last.and_then(|f| f.position.as_ref()),
                            pos_scratch,
                            &mut state.cached_unpublished,
                        )?;
                        let rotation = read_spline(
                            call,
                            column,
                            "__songlua_rot_handler",
                            last.and_then(|f| f.rotation.as_ref()),
                            rot_scratch,
                            &mut state.cached_unpublished,
                        )?;
                        let zoom = read_spline(
                            call,
                            column,
                            "__songlua_zoom_handler",
                            last.and_then(|f| f.zoom.as_ref()),
                            zoom_scratch,
                            &mut state.cached_unpublished,
                        )?;
                        state.sampled.push((
                            player,
                            local,
                            Frame {
                                second: 0.,
                                position,
                                rotation,
                                zoom,
                            },
                        ));
                        Ok(())
                    })?;
                }
                Ok(())
            })
        })?;
    }
    Ok(())
}
fn same_coefficients(a: &[[[f32; 4]; 3]], b: &[[[f32; 4]; 3]]) -> bool {
    a.len() == b.len()
        && a.as_flattened()
            .as_flattened()
            .iter()
            .zip(b.as_flattened().as_flattened())
            .all(|(a, b)| a.to_bits() == b.to_bits())
}

fn read_numeric_coefficients(
    call: &HostCall<'_>,
    entry: Value,
    values: [f32; 3],
) -> Result<Option<PointCoefficients>, Error> {
    let mut row = values.map(|a| [a, 0., 0., 0.]);
    if entry != Value::Nil {
        let entry = table(call, entry)?;
        let axes = call.raw_table_read_array::<3>(entry)?;
        for (axis, coefficients) in axes.into_iter().zip(&mut row) {
            let Some(axis_values) = raw_numeric_point(call, axis)? else {
                return Ok(None);
            };
            coefficients[1..].copy_from_slice(&axis_values);
        }
    }
    Ok(Some(row))
}

fn read_coefficients(
    call: &mut HostCall<'_>,
    entry: Value,
    values: [f32; 3],
) -> Result<PointCoefficients, Error> {
    if let Some(row) = read_numeric_coefficients(call, entry, values)? {
        return Ok(row);
    }
    let entry_id = table(call, entry)?;
    call.with_roots(&[entry], |call| {
        let mut row = values.map(|a| [a, 0., 0., 0.]);
        for (axis, coefficients) in row.iter_mut().enumerate() {
            coefficients[1..].copy_from_slice(&point(call, entry_id, axis + 1)?);
        }
        Ok(row)
    })
}

fn read_spline(
    call: &mut HostCall<'_>,
    column: TableId,
    key: &'static str,
    previous: Option<&Spline>,
    scratch: &mut Scratch,
    cached_unpublished: &mut FxHashMap<TableId, CachedUnpublishedSpline>,
) -> Result<Option<Spline>, Error> {
    let handler = notefields::active_handler(call, column, key)?;
    with_table(call, handler, |call, handler| {
        let Some(handler) = handler else {
            return Ok(None);
        };
        let mode = spline_mode(call, handler, false)?;
        let absolute = mode == SplineMode::Position;
        if !absolute && mode != SplineMode::Offset {
            return Ok(None);
        }
        let spline = field(call, handler, "__songlua_spline")?;
        let spline = table(call, spline)?;
        call.with_roots(&[Value::Table(spline)], |call| {
            let size = unsigned_field(call, spline, "__songlua_spline_size")?;
            if size > 65536 {
                return Err(call.error(b"Position spline exceeds 65536 points"));
            }
            let beats_per_t = float_field(call, handler, "__songlua_beats_per_t", None)?;
            let receptor_t = float_field(call, handler, "__songlua_receptor_t", None)?;
            if !beats_per_t.is_finite() || beats_per_t == 0. || !receptor_t.is_finite() {
                if !absolute {
                    return Ok(None);
                }
                return Err(call.error(b"Position spline has an invalid beat conversion"));
            }
            let points_key = call.intern_static(splines::POINTS.as_bytes())?;
            let coeffs_key = call.intern_static(b"__songlua_spline_coefficients")?;
            let points_ver = call.unpublished_triplets_version(spline, points_key);
            let coeffs_ver = call.unpublished_number_rows_version(spline, coeffs_key);
            let looping = field(call, spline, "__songlua_spline_loop")?.is_truthy();
            if let Some(pv) = points_ver
                && let Some(cached) = cached_unpublished.get(&spline)
                && cached.points_ver == pv
                && cached.size == size
                && cached.looping == looping
            {
                let hit = matches!(cached.data, CachedSplineData::NonFinite)
                    || match (cached.coeffs_ver, coeffs_ver) {
                        (Some(a), Some(b)) => a == b,
                        (None, None) => {
                            let encoded = call.raw_table_get(spline, coeffs_key)?;
                            match encoded {
                                Value::Nil => true,
                                Value::Table(t) => {
                                    call.raw_table_get(t, Value::Number(1.0))? == Value::Nil
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    };
                if hit {
                    return match &cached.data {
                        CachedSplineData::NonFinite => {
                            if !absolute {
                                Ok(None)
                            } else {
                                Err(call.error(b"Position spline contains a nonfinite point"))
                            }
                        }
                        CachedSplineData::Valid {
                            coefficients,
                            constant,
                        } => {
                            scratch.recent = Some(coefficients.clone());
                            Ok(Some(Spline {
                                absolute,
                                coefficients: Coefficients::Dense(coefficients.clone()),
                                constant: *constant,
                                looping,
                                beats_per_t,
                                receptor_t,
                                subtract_song_beat: field(
                                    call,
                                    handler,
                                    "__songlua_subtract_song_beat",
                                )?
                                .is_truthy(),
                            }))
                        }
                    };
                }
            }
            let points = if points_ver.is_some() {
                None
            } else {
                let points = field(call, spline, splines::POINTS)?;
                Some(table(call, points)?)
            };
            call.with_roots(points.map(Value::Table).as_slice(), |call| {
                scratch.points.clear();
                scratch.points.reserve_exact(size);
                if let Some(points) = points {
                    // Borrow only the plain numeric prefix. The first coercion may
                    // enter Lua, so process the remaining rows in their old order.
                    for &point in call.raw_table_array_values(points)?.iter().take(size) {
                        let Some(values) = raw_numeric_point(call, point)? else {
                            break;
                        };
                        if values.iter().any(|value| !value.is_finite()) {
                            break;
                        }
                        scratch.points.push(values);
                    }
                    for index in scratch.points.len() + 1..=size {
                        let values = point(call, points, index)?;
                        if values.iter().any(|v| !v.is_finite()) {
                            // Legacy Offset zoom uses -infinity as a binary note hide.
                            if !absolute {
                                return Ok(None);
                            }
                            return Err(call.error(b"Position spline contains a nonfinite point"));
                        }
                        scratch.points.push(values);
                    }
                } else {
                    let copied = call.copy_unpublished_triplets(spline, points_key, size, |row| {
                        scratch.points.push(row.map(|value| value as f32));
                    });
                    debug_assert!(copied);
                    if scratch
                        .points
                        .iter()
                        .flatten()
                        .any(|value| !value.is_finite())
                    {
                        if let Some(pv) = points_ver {
                            let cached_cv = if coeffs_ver.is_some() {
                                coeffs_ver
                            } else {
                                None
                            };
                            cached_unpublished.insert(
                                spline,
                                CachedUnpublishedSpline {
                                    points_ver: pv,
                                    coeffs_ver: cached_cv,
                                    size,
                                    looping,
                                    data: CachedSplineData::NonFinite,
                                },
                            );
                        }
                        if !absolute {
                            return Ok(None);
                        }
                        return Err(call.error(b"Position spline contains a nonfinite point"));
                    }
                }
                scratch.coefficients.clear();
                let copied = call.copy_unpublished_number_rows(
                    spline,
                    coeffs_key,
                    scratch.points.len(),
                    |index, coordinates| {
                        let mut row = scratch.points[index].map(|a| [a, 0., 0., 0.]);
                        for (axis, values) in row.iter_mut().zip(coordinates) {
                            axis[1..].copy_from_slice(&values.map(|value| value as f32));
                        }
                        scratch.coefficients.push(row);
                    },
                );
                let mut used_implicit_solver = false;
                if !copied {
                    let encoded = call.raw_table_get(spline, coeffs_key)?;
                    with_table(call, encoded, |call, encoded| {
                        if let Some(encoded) = encoded
                            && call.raw_table_get(encoded, Value::Number(1.0))? != Value::Nil
                        {
                            for (&entry, &values) in call
                                .raw_table_array_values(encoded)?
                                .iter()
                                .zip(&scratch.points)
                            {
                                let Some(coefficients) =
                                    read_numeric_coefficients(call, entry, values)?
                                else {
                                    break;
                                };
                                scratch.coefficients.push(coefficients);
                            }
                            for (index, values) in scratch
                                .points
                                .iter()
                                .enumerate()
                                .skip(scratch.coefficients.len())
                            {
                                let entry = call
                                    .raw_table_get(encoded, Value::Number((index + 1) as f64))?;
                                let coefficients = read_coefficients(call, entry, *values)?;
                                scratch.coefficients.push(coefficients);
                            }
                        } else {
                            // Keep the implicit fit for legacy curves that never called Solve.
                            used_implicit_solver = true;
                            scratch.coefficients.extend_from_slice(
                                scratch.solver.solve_with_loop(&scratch.points, looping),
                            );
                        }
                        Ok(())
                    })?;
                }
                let constant = scratch.coefficients.first().is_none_or(|first| {
                    scratch.coefficients.iter().all(|row| {
                        row.iter()
                            .zip(first)
                            .all(|(axis, initial)| axis[0] == initial[0] && axis[1..] == [0.; 3])
                    })
                });
                let coefficients = previous
                    .and_then(|s| match &s.coefficients {
                        Coefficients::Dense(points) => Some(points),
                        Coefficients::Paged(_) => None,
                    })
                    .into_iter()
                    .chain(&scratch.recent)
                    .find(|data| same_coefficients(data, &scratch.coefficients))
                    .cloned()
                    .unwrap_or_else(|| Arc::from(scratch.coefficients.as_slice()));
                if let Some(pv) = points_ver {
                    if copied {
                        if let Some(cv) = coeffs_ver {
                            cached_unpublished.insert(
                                spline,
                                CachedUnpublishedSpline {
                                    points_ver: pv,
                                    coeffs_ver: Some(cv),
                                    size,
                                    looping,
                                    data: CachedSplineData::Valid {
                                        coefficients: coefficients.clone(),
                                        constant,
                                    },
                                },
                            );
                        }
                    } else if used_implicit_solver {
                        cached_unpublished.insert(
                            spline,
                            CachedUnpublishedSpline {
                                points_ver: pv,
                                coeffs_ver: None,
                                size,
                                looping,
                                data: CachedSplineData::Valid {
                                    coefficients: coefficients.clone(),
                                    constant,
                                },
                            },
                        );
                    }
                }
                let result = Spline {
                    absolute,
                    coefficients: Coefficients::Dense(coefficients.clone()),
                    constant,
                    looping,
                    beats_per_t,
                    receptor_t,
                    subtract_song_beat: field(call, handler, "__songlua_subtract_song_beat")?
                        .is_truthy(),
                };
                scratch.recent = Some(coefficients);
                Ok(Some(result))
            })
        })
    })
}
fn read_hides_field(
    call: &mut HostCall<'_>,
    field_id: TableId,
    player: usize,
    out: &mut Vec<SongLuaNoteHideWindow>,
) -> Result<(), Error> {
    let columns = field(call, field_id, "__songlua_note_columns")?;
    with_table(call, columns, |call, columns| {
        let Some(columns) = columns else {
            return Ok(());
        };
        for i in 1usize.. {
            let value = call.raw_table_get(columns, Value::Number(i as f64))?;
            if value == Value::Nil {
                break;
            }
            let column = table(call, value)?;
            call.with_roots(&[value], |call| {
                let index = field(call, column, "__songlua_column_index")?;
                let Some(index) =
                    optional_integer(call, index)?.and_then(|n| usize::try_from(n).ok())
                else {
                    return Ok(());
                };
                read_hides(call, column, player, index, out)
            })?;
        }
        Ok(())
    })
}
fn read_hides(
    call: &mut HostCall<'_>,
    column: TableId,
    player: usize,
    index: usize,
    out: &mut Vec<SongLuaNoteHideWindow>,
) -> Result<(), Error> {
    let handler = notefields::active_handler(call, column, "__songlua_zoom_handler")?;
    with_table(call, handler, |call, handler| {
        let Some(handler) = handler else {
            return Ok(());
        };
        let value = field(call, handler, "__songlua_spline_mode")?;
        let mode = text(call, value, true)?;
        let subtract = field(call, handler, "__songlua_subtract_song_beat")?.is_truthy();
        let beats = float_field(call, handler, "__songlua_beats_per_t", Some(1.))?;
        let Some(beats) = crate::note_column_zoom_hide_beats_per_t(&mode, subtract, beats) else {
            return Ok(());
        };
        let spline = field(call, handler, "__songlua_spline")?;
        with_table(call, spline, |call, spline| {
            let Some(spline) = spline else {
                return Ok(());
            };
            let size = field(call, spline, "__songlua_spline_size")?;
            let size = optional_integer(call, size)?
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0);
            let key = call.intern_static(splines::POINTS.as_bytes())?;
            if call.unpublished_triplets(spline, key).is_some() {
                let mut hidden = Vec::with_capacity(size);
                let copied = call.copy_unpublished_triplets(spline, key, size, |row| {
                    hidden.push(row.into_iter().all(|point| {
                        let point = point as f32;
                        point.is_finite() && point <= -0.99
                    }));
                });
                debug_assert!(copied);
                out.extend(crate::note_hide_windows_from_flags(
                    player, index, beats, &hidden,
                ));
                return Ok(());
            }
            let points = field(call, spline, splines::POINTS)?;
            let points = table(call, points)?;
            call.with_roots(&[Value::Table(points)],|call| {
                let mut hidden=Vec::with_capacity(size);
                for i in 1..=size {
                    let value=call.raw_table_get(points,Value::Number(i as f64))?;
                    let hide=with_table(call,value,|call,point| {
                        let Some(point)=point else{return Ok(false);};
                        let mut values=[None;3];
                        for(axis,value)in values.iter_mut().enumerate(){*value=splines::optional_float(call,call.raw_table_get(point,Value::Number((axis+1)as f64))?);}
                        Ok(matches!(values,[Some(x),Some(y),Some(z)] if x<=-0.99&&y<=-0.99&&z<=-0.99))
                    })?;
                    hidden.push(hide);
                }
                out.extend(crate::note_hide_windows_from_flags(player,index,beats,&hidden));
                Ok(())
            })
        })
    })
}
