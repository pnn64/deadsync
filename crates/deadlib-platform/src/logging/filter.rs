use deadlib_log::{Directive, Filter, Level, LevelFilter, RecordFilter};

const LOG_FILTER: Filter = Filter::new(
    LevelFilter::Trace,
    &[
        // Suppress protocol dumps at every level, even when Trace is enabled.
        // They may contain sensitive request headers.
        Directive::new("ureq_proto::util", LevelFilter::Off),
        // Keep window-loop internals quiet.
        Directive::new("calloop", LevelFilter::Warn),
        // Prefix matches also cover ureq_proto (except the override above).
        Directive::new("ureq", LevelFilter::Debug),
    ],
);

#[inline]
pub(crate) fn platform_target_enabled(level: Level, target: &str) -> bool {
    LOG_FILTER.enabled(level, target)
}

pub(crate) struct PlatformFilter;
impl RecordFilter for PlatformFilter {
    #[inline]
    fn enabled(&self, level: Level, target: &str) -> bool {
        platform_target_enabled(level, target)
    }
}
