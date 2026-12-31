pub struct ScrollTracker {
    tick: f64,
    last: f64,
    acc: f64,
}

impl ScrollTracker {
    #[allow(clippy::new_without_default)]
    pub fn new(tick: i8) -> Self {
        Self {
            tick: f64::from(tick),
            last: 0.,
            acc: 0.,
        }
    }

    pub fn accumulate(&mut self, amount: f64) -> i8 {
        if amount == 0. {
            return 0;
        }

        let changed_direction = (self.last > 0. && amount < 0.) || (self.last < 0. && amount > 0.);
        if changed_direction {
            self.acc = 0.
        }

        self.last = amount;
        self.acc += amount;

        let mut ticks = 0;
        if self.acc.abs() >= self.tick {
            let clamped = self.acc.clamp(-127. * self.tick, 127. * self.tick);
            ticks = (clamped as i16 / self.tick as i16) as i8;
            self.acc %= self.tick;
        }

        ticks
    }

    pub fn reset(&mut self) {
        self.last = 0.;
        self.acc = 0.;
    }
}

#[cfg(test)]
mod tests {
    use super::ScrollTracker;

    #[test]
    fn zero_sample_does_not_hide_direction_change() {
        let mut tracker = ScrollTracker::new(120);
        assert_eq!(tracker.accumulate(60.), 0);
        assert_eq!(tracker.accumulate(0.), 0);
        assert_eq!(tracker.accumulate(-60.), 0);
        assert_eq!(tracker.accumulate(-60.), -1);
    }

    #[test]
    fn zero_sample_preserves_same_direction_remainder() {
        let mut tracker = ScrollTracker::new(120);
        assert_eq!(tracker.accumulate(60.), 0);
        assert_eq!(tracker.accumulate(0.), 0);
        assert_eq!(tracker.accumulate(60.), 1);
    }
}
