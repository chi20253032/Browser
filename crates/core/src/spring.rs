/// Damped spring, integrated in fixed sub-steps so it is stable at any frame rate.
#[derive(Clone, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        let t = crate::Tokens::default();
        Self { value, target: value, velocity: 0.0, stiffness: t.spring_stiffness, damping: t.spring_damping }
    }

    /// For what is held down: quick on the way in, and it swings back when let go.
    pub fn press(&mut self, held: bool) {
        let t = crate::Tokens::default();
        (self.target, self.stiffness, self.damping) =
            if held { (1.0, t.press_stiffness, t.press_damping) } else { (0.0, t.release_stiffness, t.release_damping) };
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn settled(&self) -> bool {
        (self.target - self.value).abs() < 0.002 && self.velocity.abs() < 0.02
    }

    /// Returns true while still moving.
    pub fn update(&mut self, dt: f32) -> bool {
        let mut left = dt.clamp(0.0, 0.1);
        while left > 0.0 {
            let h = left.min(1.0 / 240.0);
            self.velocity +=
                ((self.target - self.value) * self.stiffness - self.velocity * self.damping) * h;
            self.value += self.velocity * h;
            left -= h;
        }
        if self.settled() {
            self.snap(self.target);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_at_any_frame_rate() {
        for dt in [1.0 / 240.0, 1.0 / 60.0, 1.0 / 15.0, 5.0] {
            let mut s = Spring::new(0.0);
            s.target = 1.0;
            let mut peak = 0.0f32;
            for _ in 0..5000 {
                if !s.update(dt) {
                    break;
                }
                peak = peak.max(s.value);
            }
            assert_eq!(s.value, 1.0, "dt {dt}");
            assert!((1.0..1.3).contains(&peak), "dt {dt} peak {peak}");
        }
    }
}
