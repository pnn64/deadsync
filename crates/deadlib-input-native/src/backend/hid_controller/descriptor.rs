//! Compile HID short items directly into controller input fields. Outputs
//! and features consume local items but have independent bit positions.
use super::{FieldSpec, HidReportCache, ReportSpec, VariableField, build_field_spec};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DescriptorError {
    InvalidMainItem,
    InvalidGlobalItem,
    InvalidLocalItem,
    ReservedItemNotSupported,
    InvalidPop,
    DelimiterNotSupported,
}

#[derive(Default)]
struct Globals {
    page: u32,
    min: Option<i32>,
    max: Option<i32>,
    size: Option<u32>,
    count: Option<u32>,
    id: Option<u32>,
}

impl Globals {
    fn usage(&self, raw: u32) -> u32 {
        if raw <= 0xffff { self.page | raw } else { raw }
    }
}

#[derive(Default)]
struct Usages {
    ranges: Vec<(u32, u32)>,
    min: Option<u32>,
    max: Option<u32>,
}

impl Usages {
    fn clear(&mut self) {
        self.ranges.clear();
        self.min = None;
        self.max = None;
    }

    fn local(&mut self, tag: u8, value: u32) -> Result<(), DescriptorError> {
        match tag {
            0 => self.ranges.push((value, value)),
            1 => match self.max.take() {
                Some(max) => self.ranges.push((value, max)),
                None => self.min = Some(value),
            },
            2 => match self.min.take() {
                Some(min) => self.ranges.push((min, value)),
                None => self.max = Some(value),
            },
            3..=5 | 7..=9 => {} // Designator and string metadata.
            10 => return Err(DescriptorError::DelimiterNotSupported),
            _ => return Err(DescriptorError::InvalidLocalItem),
        }
        Ok(())
    }
}

#[derive(Default)]
struct Input {
    id: Option<u32>,
    bits: u32,
    fields: Vec<FieldSpec>,
    controller: bool,
    stopped: bool,
}

impl Input {
    // Invalid report data stops only this ID. Keep its valid prefix and
    // continue parsing other reports, just like hidparser 1.0.4.
    fn append(
        &mut self,
        g: &Globals,
        local: &Usages,
        attributes: u32,
        controller: bool,
    ) -> Option<()> {
        let count = g.count?;
        let size = g.size?;
        let end = self.bits.checked_add(count.checked_mul(size)?)?;
        if !local.ranges.is_empty() {
            let min = g.min?;
            let max = g.max?;
            let valid = if min < 0 {
                min < max
            } else {
                (min as u32) < (max as u32)
            };
            if !valid {
                return None;
            }
            if attributes & 2 != 0 {
                let mut usages = local.ranges.iter().flat_map(|&(lo, hi)| lo..=hi);
                let mut usage = usages.next()?;
                // Controller membership is a report-wide test. A constant
                // variable may qualify the report but emits no event itself.
                self.controller |= controller && count != 0;
                if attributes & 1 == 0 {
                    self.fields.reserve(count as usize);
                    let mut start = self.bits;
                    for _ in 0..count {
                        let field = VariableField {
                            bits: start..start + size,
                            logical_minimum: min,
                            logical_maximum: max,
                        };
                        self.fields.push(build_field_spec(g.usage(usage), field));
                        start += size;
                        // Missing trailing usages repeat the last one.
                        usage = usages.next().unwrap_or(usage);
                    }
                }
            }
        }
        // Padding, arrays and constants all contribute to the wire length.
        self.bits = end;
        Some(())
    }

    fn finish(self) -> Option<ReportSpec> {
        if !self.controller || self.fields.is_empty() {
            return None;
        }
        let payload_bytes = self.bits.div_ceil(8) as usize;
        Some(ReportSpec {
            report_id: self.id.map(|id| id as u8),
            payload_bytes,
            fields: self.fields,
            cache: HidReportCache::new(payload_bytes),
        })
    }
}

fn truncated(kind: u8) -> DescriptorError {
    match kind {
        0 => DescriptorError::InvalidMainItem,
        1 => DescriptorError::InvalidGlobalItem,
        2 => DescriptorError::InvalidLocalItem,
        _ => DescriptorError::ReservedItemNotSupported,
    }
}

pub(crate) fn parse_reports(mut bytes: &[u8]) -> Result<Vec<ReportSpec>, DescriptorError> {
    let mut reports = Vec::<Input>::new();
    let mut g = Globals::default();
    let mut local = Usages::default();
    let mut depth = 0usize;
    let mut controller_depth = None;
    let mut pushes = 0usize;

    while let Some((&header, rest)) = bytes.split_first() {
        let tag = header >> 4;
        let kind = (header >> 2) & 3;
        let len = [0, 1, 2, 4][(header & 3) as usize];
        let (data, tail) = rest.split_at_checked(len).ok_or_else(|| truncated(kind))?;
        bytes = tail;
        let (value, signed) = match data {
            [] => (0, 0),
            [a] => (*a as u32, *a as i8 as i32),
            [a, b] => {
                let v = u16::from_le_bytes([*a, *b]);
                (v as u32, v as i16 as i32)
            }
            _ => {
                let v = u32::from_le_bytes(data.try_into().unwrap());
                (v, v as i32)
            }
        };
        match kind {
            0 => {
                match tag {
                    8 => {
                        let index = reports
                            .binary_search_by_key(&g.id, |r| r.id)
                            .unwrap_or_else(|i| {
                                reports.insert(
                                    i,
                                    Input {
                                        id: g.id,
                                        ..Default::default()
                                    },
                                );
                                i
                            });
                        let report = &mut reports[index];
                        if !report.stopped {
                            report.stopped = report
                                .append(&g, &local, value, controller_depth.is_some())
                                .is_none();
                        }
                    }
                    9 | 11 => {} // Output or Feature.
                    10 => {
                        depth += 1;
                        let usage = g.usage(local.ranges.first().map_or(0, |r| r.0));
                        if matches!(usage, 0x10004 | 0x10005 | 0x10008) {
                            controller_depth.get_or_insert(depth);
                        }
                    }
                    12 => {
                        if controller_depth == Some(depth) {
                            controller_depth = None;
                        }
                        depth = depth.saturating_sub(1);
                    }
                    _ => return Err(DescriptorError::InvalidMainItem),
                }
                local.clear();
            }
            1 => match tag {
                0 if len <= 2 => g.page = value << 16,
                1 => g.min = Some(signed),
                2 => g.max = Some(signed),
                3..=6 => {} // Physical limits and units do not affect raw input.
                7 => g.size = Some(value),
                8 => g.id = Some(value),
                9 => g.count = Some(value),
                // The pinned parser always edits the first global state.
                // Push/pop validate nesting but do not roll those edits back.
                10 => pushes += 1,
                11 => pushes = pushes.checked_sub(1).ok_or(DescriptorError::InvalidPop)?,
                _ => return Err(DescriptorError::InvalidGlobalItem),
            },
            2 => local.local(tag, value)?,
            _ => return Err(DescriptorError::ReservedItemNotSupported),
        }
    }
    Ok(reports.into_iter().filter_map(Input::finish).collect())
}
