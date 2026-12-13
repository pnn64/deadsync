//! FreeBSD hidraw controller reports, independent of the device ioctls.
use super::hid_report_cache::{HidReportCache, HidReportTime};
use super::{BackendHost, emit_dir_edges};
use deadlib_platform::input::{PadCode, PadDir, PadEvent, PadId};
use std::ops::Range;

mod descriptor;
#[cfg(test)]
mod tests;
pub(super) use descriptor::parse_reports;

const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
const USAGE_PAGE_BUTTON: u16 = 0x09;

const USAGE_HAT: u16 = 0x39;
const USAGE_DPAD_UP: u16 = 0x90;
const USAGE_DPAD_DOWN: u16 = 0x91;
const USAGE_DPAD_RIGHT: u16 = 0x92;
const USAGE_DPAD_LEFT: u16 = 0x93;

pub(super) struct ReportSpec {
    pub(super) report_id: Option<u8>,
    pub(super) payload_bytes: usize,
    fields: Vec<FieldSpec>,
    cache: HidReportCache,
}

enum FieldSpec {
    Button(ButtonField),
    Axis(AxisField),
    Hat(HatField),
    Dpad(DpadField),
}

struct ButtonField {
    code: PadCode,
    field: VariableField,
    last_value: Option<i64>,
}

struct AxisField {
    code: PadCode,
    field: VariableField,
    last_value: Option<i64>,
}

struct HatField {
    code: PadCode,
    field: VariableField,
    last_value: Option<i64>,
    dir: [bool; 4],
}

struct DpadField {
    code: PadCode,
    dir: PadDir,
    field: VariableField,
    last_pressed: Option<bool>,
}

struct VariableField {
    bits: Range<u32>,
    logical_minimum: i32,
    logical_maximum: i32,
}

impl VariableField {
    #[inline]
    fn field_value(&self, payload: &[u8]) -> Option<i64> {
        let start = self.bits.start;
        let width = self.bits.end - start;
        let offset = start & 7;
        let bytes = payload.get((start / 8) as usize..self.bits.end.div_ceil(8) as usize)?;
        // Most controller fields fit in one or two bytes. A misaligned
        // 64-bit value can span nine, with at most seven bits in the last.
        let raw = match bytes {
            [a] => u64::from(*a >> offset),
            [a, b] => u64::from(u16::from_le_bytes([*a, *b]) >> offset),
            _ => wide_value(bytes, offset),
        };
        let min = self.logical_minimum;
        if width == 0 {
            return (min == 0).then_some(0);
        }
        let shift = 64u32.checked_sub(width)?;
        let aligned = raw << shift;
        let (value, max) = if min < 0 {
            ((aligned as i64) >> shift, i64::from(self.logical_maximum))
        } else {
            (
                (aligned >> shift) as i64,
                i64::from(self.logical_maximum as u32),
            )
        };
        (value >= i64::from(min) && value <= max).then_some(value)
    }
}

fn wide_value(bytes: &[u8], offset: u32) -> u64 {
    let mut word = [0; 8];
    let len = bytes.len().min(8);
    word[..len].copy_from_slice(&bytes[..len]);
    let low = u64::from_le_bytes(word) >> offset;
    match bytes.get(8) {
        Some(&high) if offset != 0 => low | (u64::from(high) << (64 - offset)),
        _ => low,
    }
}

#[inline(always)]
fn button_pressed(field: &VariableField, value: i64) -> bool {
    let min = i64::from(field.logical_minimum);
    let max = i64::from(field.logical_maximum);
    if min == 0 && max == 1 {
        value != 0
    } else {
        value > min
    }
}

#[inline(always)]
fn hat_dirs(field: &VariableField, raw_value: i64) -> [bool; 4] {
    let min = field.logical_minimum;
    let max = field.logical_maximum;
    let span = max.saturating_sub(min).saturating_add(1);
    let idx = (raw_value as i32).saturating_sub(min);
    if span == 4 {
        return [idx == 0, idx == 2, idx == 3, idx == 1];
    }
    [
        matches!(idx, 0 | 1 | 7),
        matches!(idx, 3..=5),
        matches!(idx, 5..=7),
        matches!(idx, 1..=3),
    ]
}

fn build_field_spec(usage: u32, field: VariableField) -> FieldSpec {
    let code = PadCode(usage);
    let usage_page = (usage >> 16) as u16;
    let usage_id = usage as u16;
    if usage_page == USAGE_PAGE_GENERIC_DESKTOP && usage_id == USAGE_HAT {
        return FieldSpec::Hat(HatField {
            code,
            field,
            last_value: None,
            dir: [false; 4],
        });
    }
    if usage_page == USAGE_PAGE_GENERIC_DESKTOP {
        let dir = match usage_id {
            USAGE_DPAD_UP => Some(PadDir::Up),
            USAGE_DPAD_DOWN => Some(PadDir::Down),
            USAGE_DPAD_LEFT => Some(PadDir::Left),
            USAGE_DPAD_RIGHT => Some(PadDir::Right),
            _ => None,
        };
        if let Some(dir) = dir {
            return FieldSpec::Dpad(DpadField {
                code,
                dir,
                field,
                last_pressed: None,
            });
        }
    }
    if usage_page == USAGE_PAGE_BUTTON
        || field.logical_maximum.wrapping_sub(field.logical_minimum) == 1
    {
        return FieldSpec::Button(ButtonField {
            code,
            field,
            last_value: None,
        });
    }
    FieldSpec::Axis(AxisField {
        code,
        field,
        last_value: None,
    })
}

#[inline(always)]
fn report_payload<'a>(report: &ReportSpec, buf: &'a [u8], len: usize) -> Option<&'a [u8]> {
    match report.report_id {
        Some(report_id) => {
            if len < report.payload_bytes + 1 || buf.first().copied()? != report_id {
                return None;
            }
            Some(&buf[1..1 + report.payload_bytes])
        }
        None => (len >= report.payload_bytes).then(|| &buf[..report.payload_bytes]),
    }
}

#[inline(always)]
fn known_report_payload<'a>(report: &ReportSpec, buf: &'a [u8], len: usize) -> Option<&'a [u8]> {
    let offset = usize::from(report.report_id.is_some());
    (len >= report.payload_bytes + offset).then(|| &buf[offset..offset + report.payload_bytes])
}

fn process_report(
    id: PadId,
    uuid: [u8; 16],
    payload: &[u8],
    host: BackendHost,
    emit_pad: &mut impl FnMut(PadEvent),
    fields: &mut [FieldSpec],
) {
    let mut event_time = HidReportTime::new();
    for field in fields {
        match field {
            FieldSpec::Button(field) => {
                let Some(value) = field.field.field_value(payload) else {
                    continue;
                };
                if field.last_value == Some(value) {
                    continue;
                }
                field.last_value = Some(value);
                let pressed = button_pressed(&field.field, value);
                let (timestamp, host_nanos) = event_time.sample(host);
                emit_pad(PadEvent::RawButton {
                    id,
                    timestamp,
                    host_nanos,
                    code: field.code,
                    uuid,
                    value: value as f32,
                    pressed,
                });
            }
            FieldSpec::Axis(field) => {
                let Some(value) = field.field.field_value(payload) else {
                    continue;
                };
                if field.last_value == Some(value) {
                    continue;
                }
                field.last_value = Some(value);
                let (timestamp, host_nanos) = event_time.sample(host);
                emit_pad(PadEvent::RawAxis {
                    id,
                    timestamp,
                    host_nanos,
                    code: field.code,
                    uuid,
                    value: value as f32,
                });
            }
            FieldSpec::Hat(field) => {
                let Some(value) = field.field.field_value(payload) else {
                    continue;
                };
                if field.last_value == Some(value) {
                    continue;
                }
                field.last_value = Some(value);
                let (timestamp, host_nanos) = event_time.sample(host);
                emit_pad(PadEvent::RawAxis {
                    id,
                    timestamp,
                    host_nanos,
                    code: field.code,
                    uuid,
                    value: value as f32,
                });
                let want = hat_dirs(&field.field, value);
                emit_dir_edges(emit_pad, id, &mut field.dir, timestamp, host_nanos, want);
            }
            FieldSpec::Dpad(field) => {
                let Some(value) = field.field.field_value(payload) else {
                    continue;
                };
                let pressed = button_pressed(&field.field, value);
                if field.last_pressed == Some(pressed) {
                    continue;
                }
                field.last_pressed = Some(pressed);
                let (timestamp, host_nanos) = event_time.sample(host);
                emit_pad(PadEvent::RawButton {
                    id,
                    timestamp,
                    host_nanos,
                    code: field.code,
                    uuid,
                    value: if pressed { 1.0 } else { 0.0 },
                    pressed,
                });
                emit_pad(PadEvent::Dir {
                    id,
                    timestamp,
                    host_nanos,
                    dir: field.dir,
                    pressed,
                });
            }
        }
    }
}

#[inline(always)]
fn accept_report_payload(
    event: (PadId, [u8; 16], BackendHost),
    payload: &[u8],
    emit_pad: &mut impl FnMut(PadEvent),
    report: &mut ReportSpec,
) {
    let (id, uuid, host) = event;
    if !report.cache.is_duplicate(payload) {
        process_report(id, uuid, payload, host, emit_pad, &mut report.fields);
        report.cache.remember(payload);
    }
}

#[inline]
pub(super) fn process_matching_report(
    event: (PadId, [u8; 16], BackendHost),
    message: (&[u8], usize),
    emit_pad: &mut impl FnMut(PadEvent),
    report: &mut ReportSpec,
) -> bool {
    let (buf, len) = message;
    let Some(payload) = report_payload(report, buf, len) else {
        return false;
    };
    accept_report_payload(event, payload, emit_pad, report);
    true
}

#[inline]
pub(super) fn process_known_report(
    event: (PadId, [u8; 16], BackendHost),
    message: (&[u8], usize),
    emit_pad: &mut impl FnMut(PadEvent),
    report: &mut ReportSpec,
) -> bool {
    let (buf, len) = message;
    let Some(payload) = known_report_payload(report, buf, len) else {
        return false;
    };
    accept_report_payload(event, payload, emit_pad, report);
    true
}
