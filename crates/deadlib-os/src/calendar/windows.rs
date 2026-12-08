use super::{CivilDateTime, Date, UtcDateTime, month_days};
use std::{ffi::c_void, mem::MaybeUninit, ptr};

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}
#[repr(C)]
struct TimeZoneInformation {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SystemTime,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SystemTime,
    daylight_bias: i32,
}
#[cfg_attr(
    target_arch = "x86",
    link(
        name = "kernel32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    not(target_arch = "x86"),
    link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    fn GetLocalTime(result: *mut SystemTime);
    fn GetTimeZoneInformationForYear(
        year: u16,
        dynamic: *const c_void,
        result: *mut TimeZoneInformation,
    ) -> i32;
}

#[inline]
pub(super) fn current_civil() -> Option<CivilDateTime> {
    let mut time = MaybeUninit::<SystemTime>::uninit();
    // SAFETY: GetLocalTime always writes the complete SYSTEMTIME.
    unsafe { GetLocalTime(time.as_mut_ptr()) };
    let time = unsafe { time.assume_init() };
    // The old UTC-based lookup deliberately used the UTC year's rules. In
    // the only interval where the local and UTC years can differ, retain
    // that exact lookup instead of relying on the current local-year rule.
    if (time.month == 1 && time.day == 1) || (time.month == 12 && time.day == 31) {
        return None;
    }
    let date = Date::new(time.year.into(), time.month.into(), time.day.into())?;
    CivilDateTime::new(
        date,
        time.hour.into(),
        time.minute.into(),
        time.second.into(),
        u32::from(time.millis) * 1_000_000,
    )
}

// A transition's civil time is measured using the offset in force immediately
// before the transition. Convert both boundaries to UTC once per query.
#[derive(Clone, Copy)]
struct Rules {
    standard: i32,
    daylight: i32,
    end: Option<UtcDateTime>,
    start: Option<UtcDateTime>,
}

#[inline]
fn transition(st: SystemTime, year: i32, preceding_offset: i32) -> Option<Option<UtcDateTime>> {
    if st.year == 0 && st.month == 0 {
        return Some(None);
    }
    let month = u32::from(st.month);
    let days = if st.year != 0 {
        Date::new(i32::from(st.year), month, u32::from(st.day))?.days()
    } else {
        if st.weekday >= 7 || !(1..=5).contains(&st.day) {
            return None;
        }
        let first = Date::new(year, month, 1)?;
        let first_day = first.days();
        let weekday = (first_day + 4).rem_euclid(7) as u32;
        let mut day = 1 + (u32::from(st.weekday) + 7 - weekday) % 7 + 7 * (u32::from(st.day) - 1);
        if day > month_days(year, month) {
            day -= 7;
        }
        first_day + day as i32 - 1
    };
    // The weekday computation already found the first day's epoch index.
    // Avoid rebuilding the date and converting it to an epoch a second time.
    if st.hour >= 24 || st.minute >= 60 || st.second >= 60 || st.millis >= 1000 {
        return None;
    }
    let seconds = i64::from(days) * super::DAY
        + i64::from(st.hour) * 3600
        + i64::from(st.minute) * 60
        + i64::from(st.second);
    Some(Some(UtcDateTime::from_parts(
        seconds - i64::from(preceding_offset),
        u32::from(st.millis) * 1_000_000,
    )))
}

impl Rules {
    #[inline]
    fn for_year(year: i32) -> Option<Self> {
        let mut output = MaybeUninit::<TimeZoneInformation>::uninit();
        // SAFETY: writes a complete TIME_ZONE_INFORMATION on success; null
        // selects the system's current dynamic timezone configuration.
        if unsafe {
            GetTimeZoneInformationForYear(
                year.clamp(1601, 30827) as u16,
                ptr::null(),
                output.as_mut_ptr(),
            )
        } == 0
        {
            return None;
        }
        let info = unsafe { output.assume_init() };
        let standard = info
            .bias
            .checked_add(info.standard_bias)?
            .checked_mul(-60)?;
        let daylight = info
            .bias
            .checked_add(info.daylight_bias)?
            .checked_mul(-60)?;
        if standard.unsigned_abs() >= 86_400 || daylight.unsigned_abs() >= 86_400 {
            return None;
        }
        Some(Self {
            standard,
            daylight,
            end: transition(info.standard_date, year, daylight)?,
            start: transition(info.daylight_date, year, standard)?,
        })
    }
    #[inline]
    fn offset(self, utc: UtcDateTime) -> i32 {
        let dst = match (self.start, self.end) {
            (Some(start), Some(end)) if start < end => utc >= start && utc < end,
            (Some(start), Some(end)) => utc < end || utc >= start,
            (Some(start), None) => utc >= start,
            (None, Some(end)) => utc < end,
            (None, None) => false,
        };
        if dst { self.daylight } else { self.standard }
    }
}

#[inline]
pub(super) fn offset_at(utc: UtcDateTime) -> Option<i32> {
    Some(Rules::for_year(utc.date().year())?.offset(utc))
}

pub(super) fn from_local(civil: CivilDateTime) -> Option<UtcDateTime> {
    let rules = Rules::for_year(civil.date.year())?;
    let wall = civil.utc();
    // The former Windows mapper treats both fold endpoints as ambiguous and
    // preserves the preceding offset at the first instant of a gap. This
    // differs from the OS's normal round-trip validation, so match it here.
    let transition_offset = |t: UtcDateTime, before: i32, after: i32| {
        let low = UtcDateTime::from_parts(
            t.timestamp() + i64::from(before.min(after)),
            t.subsec_nanos(),
        );
        let high = UtcDateTime::from_parts(
            t.timestamp() + i64::from(before.max(after)),
            t.subsec_nanos(),
        );
        if wall < low {
            Some(Some(before))
        } else if wall > high {
            None
        } else if after <= before || wall == low {
            Some(Some(before))
        } else if wall == high {
            Some(Some(after))
        } else {
            Some(None)
        }
    };
    let std = rules.standard;
    let dst = rules.daylight;
    let offset = match (rules.start, rules.end) {
        (Some(start), Some(end)) if start == end => Some(std),
        (Some(start), Some(end)) if start < end => transition_offset(start, std, dst)
            .or_else(|| transition_offset(end, dst, std))
            .unwrap_or(Some(std)),
        (Some(start), Some(end)) => transition_offset(end, dst, std)
            .or_else(|| transition_offset(start, std, dst))
            .unwrap_or(Some(dst)),
        (Some(start), None) => transition_offset(start, std, dst).unwrap_or(Some(dst)),
        (None, Some(end)) => transition_offset(end, dst, std).unwrap_or(Some(std)),
        (None, None) => Some(std),
    }?;
    UtcDateTime::from_timestamp(wall.timestamp() - i64::from(offset), wall.subsec_nanos())
}
