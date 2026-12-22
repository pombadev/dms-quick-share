use std::time::{Duration, Instant};

const SAMPLE_TIME: Duration = Duration::from_millis(500);
/// How much a new sample counts against what was measured before
const WEIGHT: f64 = 0.3;

/// Smoothed, so the time left doesn't jump around
#[derive(Default)]
pub struct Speed {
    last: Option<(Instant, u64)>,
    average: Option<f64>,
}

impl Speed {
    pub fn update(&mut self, done: u64, now: Instant) -> u64 {
        let Some((time, before)) = self.last else {
            self.last = Some((now, done));
            return 0;
        };
        let elapsed = now.saturating_duration_since(time);
        if elapsed >= SAMPLE_TIME {
            let sample = done.saturating_sub(before) as f64 / elapsed.as_secs_f64();
            self.average = Some(self.average.map_or(sample, |it| it + (sample - it) * WEIGHT));
            self.last = Some((now, done));
        }
        self.average.unwrap_or_default() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_settles_on_the_real_speed_and_follows_changes() {
        let start = Instant::now();
        let mut speed = Speed::default();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(speed.update(0, at(0)), 0);
        assert_eq!(speed.update(100, at(100)), 0, "too early to tell");
        assert_eq!(speed.update(1000, at(1000)), 1000);
        assert_eq!(speed.update(1000, at(2000)), 700, "a pause slows it down gradually");
        for second in 3..30 {
            speed.update(1000 + second * 5000, at(second * 1000));
        }
        assert!((4900..=5100).contains(&speed.update(1000 + 30 * 5000, at(30_000))));
    }
}
