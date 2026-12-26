use chrono::{Duration, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Timer {
    pub id: u64,
    pub alarm: bool,
    pub label: String,
    /// Epoch milliseconds.
    pub fire_at: i64,
    /// Total length in ms (timers only), for the progress ring.
    pub total: i64,
    /// Remaining ms while paused.
    pub paused: Option<i64>,
    /// "HH:MM" for alarms.
    pub at: Option<String>,
    pub daily: bool,
    #[serde(default)]
    pub ringing: bool,
    /// Pomodoro step 0 to 7: even is focus, odd is a break, 7 is the long break.
    #[serde(default)]
    pub pomo: Option<u32>,
}

pub fn now() -> i64 {
    Local::now().timestamp_millis()
}

/// Next time the wall clock reads `hhmm`, strictly after `after` (epoch ms).
pub fn next_at(hhmm: &str, after: i64) -> Option<i64> {
    let t = NaiveTime::parse_from_str(hhmm, "%H:%M").ok()?;
    let from = Local.timestamp_millis_opt(after).single()?;
    // Extra days cover a time skipped by a daylight-saving change.
    (0..4).find_map(|d| {
        let day = from.date_naive() + Duration::days(d);
        let ms = Local.from_local_datetime(&day.and_time(t)).earliest()?.timestamp_millis();
        (ms > after).then_some(ms)
    })
}

impl Timer {
    /// Marks the timer as ringing if it is due. True only on the transition.
    pub fn check(&mut self, now: i64) -> bool {
        let due = !self.ringing && self.paused.is_none() && now >= self.fire_at;
        self.ringing |= due;
        due
    }

    /// Dismiss: a daily alarm is re-armed, anything else is finished (false).
    pub fn dismiss(&mut self, now: i64) -> bool {
        self.ringing = false;
        if !self.daily {
            return false;
        }
        match self.at.as_deref().and_then(|a| next_at(a, now)) {
            Some(t) => {
                self.fire_at = t;
                true
            }
            None => false,
        }
    }

    /// Starts the next pomodoro step.
    pub fn next_step(&mut self, now: i64, minutes: impl Fn(u32) -> i64) {
        let Some(step) = self.pomo else { return };
        let step = (step + 1) % 8;
        self.pomo = Some(step);
        self.total = minutes(step) * 60_000;
        self.fire_at = now + self.total;
        self.paused = None;
        self.ringing = false;
    }

    pub fn toggle_pause(&mut self, now: i64) {
        if self.alarm || self.ringing {
            return;
        }
        match self.paused.take() {
            Some(left) => self.fire_at = now + left,
            None => self.paused = Some((self.fire_at - now).max(0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer(fire_at: i64) -> Timer {
        Timer { id: 1, alarm: false, label: String::new(), fire_at, total: 1000, paused: None, at: None, daily: false, ringing: false, pomo: None }
    }

    #[test]
    fn rings_once() {
        let mut t = timer(1000);
        assert!(!t.check(999));
        assert!(t.check(1000));
        assert!(!t.check(1001));
        assert!(!t.dismiss(1002));
    }

    #[test]
    fn pomodoro_steps() {
        let len = |s: u32| if s == 7 { 15 } else if s % 2 == 1 { 5 } else { 25 };
        let mut t = Timer { pomo: Some(0), ringing: true, ..timer(0) };
        let mut seen = vec![];
        for _ in 0..8 {
            t.next_step(1_000, len);
            assert!(!t.ringing);
            assert_eq!(t.fire_at, 1_000 + t.total);
            seen.push(t.total / 60_000);
        }
        assert_eq!(seen, [5, 25, 5, 25, 5, 25, 15, 25]);
        assert_eq!(t.pomo, Some(0));
    }

    #[test]
    fn pause_keeps_remaining() {
        let mut t = timer(10_000);
        t.toggle_pause(4_000);
        assert_eq!(t.paused, Some(6_000));
        assert!(!t.check(50_000));
        t.toggle_pause(100_000);
        assert_eq!(t.fire_at, 106_000);
    }

    #[test]
    fn next_alarm_is_in_the_future_and_within_a_day_or_so() {
        let n = now();
        for a in ["00:00", "07:30", "12:00", "23:59"] {
            let t = next_at(a, n).unwrap();
            assert!(t > n && t - n <= 25 * 3_600_000);
            assert_eq!(Local.timestamp_millis_opt(t).unwrap().format("%H:%M").to_string(), a);
        }
        assert!(next_at("25:00", n).is_none());
    }

    #[test]
    fn daily_alarm_rearms() {
        let n = now();
        let mut t = timer(n);
        t.alarm = true;
        t.daily = true;
        t.at = Some("07:30".into());
        assert!(t.check(n));
        assert!(t.dismiss(n));
        assert!(t.fire_at > n && !t.ringing);
    }
}
