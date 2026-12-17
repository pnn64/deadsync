//! Hard Tech Arena. All point values, including penalties, are hundredths.
use deadlib_os::calendar::CivilDateTime;
use std::time::{Duration, Instant};

pub const PACK: &str = "Hard Tech Arena";
pub const SET_SECONDS: u64 = 7200;

pub fn active(date: CivilDateTime) -> bool {
    (date.year(), date.month(), date.day()) <= (2027, 2, 9)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Set {
    pub score: u32,
    pub passes: Vec<Pass>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    pub hash: String,
    pub title: String,
    pub points: u32,
}

impl Set {
    fn insert(&mut self, pass: &Pass) {
        if let Some(i) = self.passes.iter().position(|p| p.hash == pass.hash) {
            if self.passes[i].points >= pass.points {
                return;
            }
            self.passes.remove(i);
        }
        // Keep the older pass first on ties, including at the cutoff.
        let i = self.passes.partition_point(|p| p.points >= pass.points);
        if i < 5 {
            self.passes.insert(i, pass.clone());
            self.passes.truncate(5);
            self.score = self.passes.iter().map(|p| p.points).sum();
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub ends: Option<Instant>,
    pub next: Option<Instant>,
    pub start_date: String,
    pub current: Set,
    pub best: Set,
    pub overall: Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Ready,
    Playing(u64),
    Cooldown(u64),
}

impl State {
    pub fn timer(&self, now: Instant) -> Timer {
        if let Some(end) = self.ends.filter(|&t| t > now) {
            Timer::Playing((end - now).as_secs())
        } else if let Some(next) = self.next.filter(|&t| t > now) {
            Timer::Cooldown((next - now).as_secs())
        } else {
            Timer::Ready
        }
    }

    /// The start response only says whether the chart counts. Estimate the
    /// deadlines until the next authoritative state response.
    pub fn accepted(&mut self, started: Instant, local: CivilDateTime) {
        if matches!(self.timer(started), Timer::Playing(_)) {
            return;
        }
        self.current = Set::default();
        self.start_date = format!("{}-{}-{}", local.year(), local.month(), local.day());
        self.ends = Some(started + Duration::from_secs(SET_SECONDS));
        let midnight =
            86400 - u64::from(local.hour() * 3600 + local.minute() * 60 + local.second());
        self.next = Some(started + Duration::from_secs(midnight.max(SET_SECONDS + 3600)));
    }

    pub fn record(&mut self, play: &mut Play) {
        let before = [self.current.score, self.best.score, self.overall.score];
        self.current.insert(&play.pass);
        if self.current.score > self.best.score {
            self.best = self.current.clone();
        }
        self.overall.insert(&play.pass);
        play.gains = [
            self.current.score.saturating_sub(before[0]),
            self.best.score.saturating_sub(before[1]),
            self.overall.score.saturating_sub(before[2]),
        ];
    }
}

pub fn cmod_penalty(hash: &str) -> Option<u32> {
    Some(match hash {
        "82decce07d4995cc" => 30,
        "474400beb18c3d25" | "f186c495d84ba9c6" => 0,
        "78d5ab39e32bba5e" => 1390,
        "dafcda00d5239b9a" | "1d5c6c4235bd41f3" | "35cf89a2c73ecc18" => 10,
        "b437e2b8272efecf" | "f91ceed52af7f295" => 30,
        "32a9757aedfb6f13" => 20,
        "8a7c6fb9a550a3c8" => 50,
        _ => return None,
    })
}

#[derive(Debug, Clone)]
pub struct Play {
    pub pass: Pass,
    pub difficulty: u32,
    pub penalty: Option<u32>,
    pub ex: f64,
    pub bonus: u32,
    pub gains: [u32; 3],
}

pub fn score(title: &str, hash: &str, cmod: bool, ex: f64) -> Option<Play> {
    let (rating, title) = title.strip_prefix('[')?.split_once(']')?;
    let (whole, tenth) = rating.split_once('.')?;
    if tenth.len() != 1 || whole.len() > 3 || !ex.is_finite() || !(0.0..=100.0).contains(&ex) {
        return None;
    }
    let difficulty = whole.parse::<u32>().ok()? * 100 + tenth.parse::<u32>().ok()? * 10;
    let penalty = cmod.then(|| cmod_penalty(hash)).flatten();
    let base = difficulty.checked_sub(penalty.unwrap_or(0))?;
    // Preserve the Lua order of operations. Combining the constants changes
    // rounding at half-cent boundaries (e.g. 17.5 CMod, 68.75 EX).
    let adjusted = f64::from(difficulty) / 100.0 - f64::from(penalty.unwrap_or(0)) / 100.0;
    let bonus = (adjusted * ex / 100.0 * 0.2 * 100.0 + 0.5).floor() as u32;
    Some(Play {
        pass: Pass {
            title: title.trim_start().to_owned(),
            hash: hash.to_owned(),
            points: base + bonus,
        },
        difficulty,
        penalty,
        ex,
        bonus,
        gains: [0; 3],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hard_tech_arena_points() {
        let play = score("[17.5] Not Too Long", "b437e2b8272efecf", true, 95.0).unwrap();
        assert_eq!((play.pass.points, play.bonus), (2047, 327));
        assert_eq!(
            score("[17.5] Song", "b437e2b8272efecf", false, 95.0)
                .unwrap()
                .pass
                .points,
            2083
        );
        assert_eq!(
            score("[13.9] Song", "78d5ab39e32bba5e", true, 100.0)
                .unwrap()
                .pass
                .points,
            0
        );
        assert_eq!(
            score("[17.5] Not Too Long", "b437e2b8272efecf", true, 68.75)
                .unwrap()
                .bonus,
            236
        );
        assert!(score("Song", "test", false, 90.0).is_none());
    }
    #[test]
    fn hard_tech_arena_penalties_match_the_module() {
        for (hash, penalty) in [
            ("82decce07d4995cc", 30),
            ("474400beb18c3d25", 0),
            ("78d5ab39e32bba5e", 1390),
            ("f186c495d84ba9c6", 0),
            ("dafcda00d5239b9a", 10),
            ("1d5c6c4235bd41f3", 10),
            ("b437e2b8272efecf", 30),
            ("32a9757aedfb6f13", 20),
            ("8a7c6fb9a550a3c8", 50),
            ("35cf89a2c73ecc18", 10),
            ("f91ceed52af7f295", 30),
        ] {
            assert_eq!(cmod_penalty(hash), Some(penalty));
        }
        assert_eq!(cmod_penalty("unknown"), None);
    }

    #[test]
    fn hard_tech_arena_top_five_and_snapshot() {
        let mut state = State::default();
        for hash in ["a", "b", "c", "d", "e", "f", "a"] {
            state.record(&mut score("[15.0] Song", hash, false, 0.0).unwrap());
        }
        assert_eq!(state.current.score, 7500);
        assert_eq!(state.current.passes.last().unwrap().hash, "e");
        let mut improved = score("[15.0] Song", "b", false, 100.0).unwrap();
        state.record(&mut improved);
        assert_eq!(improved.gains, [300; 3]);
        state.current = Set::default();
        state.record(&mut improved);
        assert_eq!(improved.gains, [1800, 0, 0]);
        assert_eq!(state.best.score, 7800);
    }
    #[test]
    fn hard_tech_arena_cutoff_and_cooldown() {
        let date = |day| {
            CivilDateTime::new(
                deadlib_os::calendar::Date::new(2027, 2, day).unwrap(),
                23,
                0,
                0,
                0,
            )
            .unwrap()
        };
        assert!(active(date(9)));
        assert!(!active(date(10)));
        let mut s = State::default();
        let now = Instant::now();
        s.accepted(now, date(8));
        assert_eq!(s.timer(now), Timer::Playing(7200));
        assert_eq!(
            s.timer(now + Duration::from_secs(7200)),
            Timer::Cooldown(3600)
        );
        assert_eq!(s.timer(now + Duration::from_secs(10800)), Timer::Ready);
    }
}
