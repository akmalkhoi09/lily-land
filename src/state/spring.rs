#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    pub fn new(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 460.0,
            damping: 34.0,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 0.05 && self.velocity.abs() < 0.1
    }

    /// Advances the spring by `dt_secs` (clamped to `0.05s`) and returns `true` if still animating.
    pub fn step(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        if reduced_motion {
            self.snap(self.target);
            return false;
        }
        let dt = dt_secs.clamp(0.0, 0.05);
        if dt == 0.0 {
            return !self.is_settled();
        }
        let force = (self.target - self.value) * self.stiffness;
        let accel = force - self.velocity * self.damping;
        self.velocity += accel * dt;
        self.value += self.velocity * dt;

        if self.is_settled() {
            self.snap(self.target);
            false
        } else {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_smoothly_to_target() {
        let mut s = Spring::new(100.0);
        s.set_target(300.0);
        let mut steps = 0;
        while s.step(1.0 / 60.0, false) {
            steps += 1;
            assert!(steps < 240, "spring failed to settle in 4 seconds");
        }
        assert_eq!(s.value, 300.0);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn spring_clamps_large_dt_without_exploding() {
        let mut s = Spring::new(0.0);
        s.set_target(100.0);
        s.step(5.0, false);
        assert!(s.value.is_finite());
        assert!(s.value > 0.0 && s.value < 200.0);
    }

    #[test]
    fn reduced_motion_snaps_immediately() {
        let mut s = Spring::new(120.0);
        s.set_target(420.0);
        let moving = s.step(1.0 / 60.0, true);
        assert!(!moving);
        assert_eq!(s.value, 420.0);
        assert_eq!(s.velocity, 0.0);
    }
}
