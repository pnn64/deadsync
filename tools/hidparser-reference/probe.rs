use super::hid_report_cache::HidReportRoute;
pub struct Probe(Vec<ReportSpec>, HidReportRoute);

impl Probe {
    pub fn parse(desc: &[u8]) -> Result<Self, String> {
        parse_reports(desc)
            .map(|reports| {
                let route = HidReportRoute::new(reports.iter().map(|r| r.report_id));
                Self(reports, route)
            })
            .map_err(|e| format!("{e:?}"))
    }

    pub fn layout(&self) -> Vec<super::Layout> {
        self.0
            .iter()
            .map(|r| {
                let fields = r
                    .fields
                    .iter()
                    .map(|f| {
                        let (kind, code, v) = match f {
                            FieldSpec::Button(b) => (0, b.code, &b.field),
                            FieldSpec::Axis(a) => (1, a.code, &a.field),
                            FieldSpec::Hat(h) => (2, h.code, &h.field),
                            FieldSpec::Dpad(d) => (3 + d.dir.ix(), d.code, &d.field),
                        };
                        (
                            kind,
                            code.0,
                            v.bits.clone(),
                            i32::from(v.logical_minimum),
                            i32::from(v.logical_maximum),
                        )
                    })
                    .collect();
                (r.report_id, r.payload_bytes, fields)
            })
            .collect()
    }

    pub fn values(&self, index: usize, payload: &[u8]) -> Vec<Option<i64>> {
        self.0[index]
            .fields
            .iter()
            .map(|f| match f {
                FieldSpec::Button(b) => b.field.field_value(payload),
                FieldSpec::Axis(a) => a.field.field_value(payload),
                FieldSpec::Hat(h) => h.field.field_value(payload),
                FieldSpec::Dpad(d) => d.field.field_value(payload),
            })
            .collect()
    }

    pub fn feed(&mut self, data: &[u8], host: BackendHost, emit: impl FnMut(PadEvent)) -> bool {
        self.feed_len(data, data.len(), host, emit)
    }

    pub fn feed_len(
        &mut self,
        data: &[u8],
        len: usize,
        host: BackendHost,
        mut emit: impl FnMut(PadEvent),
    ) -> bool {
        let event = (PadId(7), [11; 16], host);
        if self.1.needs_fallback() {
            self.0
                .iter_mut()
                .any(|r| process_matching_report(event, (data, len), &mut emit, r))
        } else {
            self.1.direct_index(data.first().copied()).is_some_and(|i| {
                process_known_report(event, (data, len), &mut emit, &mut self.0[i])
            })
        }
    }
}
