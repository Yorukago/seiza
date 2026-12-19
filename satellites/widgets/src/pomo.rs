//! The pomodoro timer: focus, break, and a long break after the fourth round. Times are unix seconds.

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Focus,
    Break,
    Long,
}

impl Phase {
    pub fn secs(self) -> u64 {
        match self {
            Phase::Focus => 25 * 60,
            Phase::Break => 5 * 60,
            Phase::Long => 15 * 60,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Phase::Focus => "focus",
            Phase::Break => "break",
            Phase::Long => "long",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pomo {
    pub phase: Phase,
    pub round: u8,         // the focus round, 1 to 4; its break keeps it
    pub ends: Option<u64>, // set while running
    pub left: u64,         // what remains while stopped
}

impl Default for Pomo {
    fn default() -> Self {
        Pomo { phase: Phase::Focus, round: 1, ends: None, left: Phase::Focus.secs() }
    }
}

impl Pomo {
    pub fn remaining(&self, now: u64) -> u64 {
        self.ends.map_or(self.left, |e| e.saturating_sub(now).min(self.phase.secs()))
    }

    /// Start, or pause.
    pub fn toggle(&mut self, now: u64) {
        if self.ends.is_some() {
            (self.left, self.ends) = (self.remaining(now), None);
        } else {
            self.ends = Some(now + self.left);
        }
    }

    /// Move to the next phase, stopped.
    pub fn skip(&mut self) {
        (self.phase, self.round) = match (self.phase, self.round) {
            (Phase::Focus, 4) => (Phase::Long, 4),
            (Phase::Focus, r) => (Phase::Break, r),
            (Phase::Break, r) => (Phase::Focus, r + 1),
            (Phase::Long, _) => (Phase::Focus, 1),
        };
        (self.ends, self.left) = (None, self.phase.secs());
    }

    /// True once, when a running phase is over.
    pub fn tick(&mut self, now: u64) -> bool {
        let over = self.ends.is_some_and(|e| now >= e);
        if over {
            self.skip();
        }
        over
    }

    pub fn save(&self) -> String {
        let ends = self.ends.map_or("-".to_string(), |e| e.to_string());
        format!("{} {} {ends} {}\n", self.phase.word(), self.round, self.left)
    }

    /// What `save` wrote; anything else is a fresh timer.
    pub fn load(text: &str) -> Pomo {
        Self::parse(text).unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Pomo> {
        let mut f = text.split_whitespace();
        let word = f.next()?;
        let phase = [Phase::Focus, Phase::Break, Phase::Long].into_iter().find(|p| p.word() == word)?;
        let round = f.next()?.parse().ok().filter(|r| (1..=4).contains(r))?;
        let ends = match f.next()? {
            "-" => None,
            e => Some(e.parse().ok()?),
        };
        let left = f.next()?.parse::<u64>().ok()?.min(phase.secs());
        Some(Pomo { phase, round, ends, left })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_pause_resume_keeps_the_time() {
        let mut p = Pomo::default();
        p.toggle(100);
        assert_eq!(p.remaining(160), 1440);
        p.toggle(160);
        assert_eq!(p.remaining(9999), 1440);
        p.toggle(10_000);
        assert_eq!(p.remaining(10_040), 1400);
    }

    #[test]
    fn a_phase_ending_long_ago_rings_once_and_waits() {
        let mut p = Pomo::default();
        p.toggle(0);
        assert!(!p.tick(1499));
        assert!(p.tick(100_000));
        assert_eq!((p.phase, p.ends, p.left), (Phase::Break, None, 300));
        assert!(!p.tick(200_000));
    }

    #[test]
    fn the_fourth_round_gives_the_long_break() {
        let mut p = Pomo::default();
        for _ in 0..6 {
            p.skip();
        }
        assert_eq!((p.phase, p.round), (Phase::Focus, 4));
        p.skip();
        assert_eq!((p.phase, p.left), (Phase::Long, 900));
        p.skip();
        assert_eq!((p.phase, p.round), (Phase::Focus, 1));
    }

    #[test]
    fn a_clock_set_back_never_shows_more_than_the_phase() {
        let mut p = Pomo::default();
        p.toggle(5000);
        assert_eq!(p.remaining(0), 1500);
    }

    #[test]
    fn state_survives_a_restart_and_garbage_starts_fresh() {
        let mut p = Pomo::default();
        p.skip();
        p.toggle(42);
        assert_eq!(Pomo::load(&p.save()), p);
        for bad in ["", "nonsense", "focus 9 - 1500", "break 1 x 300"] {
            assert_eq!(Pomo::load(bad), Pomo::default());
        }
    }
}
