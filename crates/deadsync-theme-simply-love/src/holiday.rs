//! Simply Love's December Easter egg, using the machine's local calendar.
use deadlib_os::calendar::CivilDateTime;
use deadsync_config::{app_config::Config, theme::ThemeFlag};

pub const HAT_TEXTURE: &str = "holiday/hat.png";
pub const SNOWFLAKE_TEXTURE: &str = "holiday/snowflake.png";

/// Respect the global Easter Eggs switch as well as the independent opt-out.
#[must_use]
pub fn active(config: &Config) -> bool {
    enabled(config) && december(CivilDateTime::local_now().month())
}

const fn december(month: u32) -> bool {
    month == 12
}

const fn enabled(config: &Config) -> bool {
    config.christmas_mode
        && config.machine_easter_eggs
        && matches!(config.theme_flag, ThemeFlag::SimplyLove)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holiday_is_enabled_by_default_and_respects_both_switches_and_theme() {
        let mut config = Config::default();
        assert!(enabled(&config));
        config.christmas_mode = false;
        assert!(!enabled(&config));
        config.christmas_mode = true;
        config.machine_easter_eggs = false;
        assert!(!enabled(&config));
        config.machine_easter_eggs = true;
        config.theme_flag = ThemeFlag::OpenItg;
        assert!(!enabled(&config));
    }

    #[test]
    fn christmas_mode_runs_only_in_december() {
        for month in 1..=12 {
            assert_eq!(december(month), month == 12);
        }
    }
}
