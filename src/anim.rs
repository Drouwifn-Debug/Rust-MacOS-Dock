pub fn magnify(distance: f32, radius: f32) -> f32 {
    if distance.abs() >= radius { return 1.0; }
    1.0 + 0.35 * ((distance / radius * std::f32::consts::PI).cos() + 1.0)
}

#[derive(Clone, Copy)]
pub struct Spring { pub x: f32, v: f32 }

impl Spring {
    pub fn new(x: f32) -> Self { Spring { x, v: 0.0 } }
    /// Returns true while still moving.
    pub fn step(&mut self, target: f32, dt: f32) -> bool {
        self.v += ((target - self.x) * 320.0 - self.v * 30.0) * dt;
        self.x += self.v * dt;
        if (target - self.x).abs() < 0.002 && self.v.abs() < 0.02 {
            let moved = self.x != target;
            *self = Spring::new(target);
            return moved;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wave() {
        assert!(magnify(0.0, 100.0) > magnify(50.0, 100.0));
        assert_eq!(magnify(100.0, 100.0), 1.0);
    }
    #[test]
    fn spring_settles() {
        let mut s = Spring::new(1.0);
        for _ in 0..200 { s.step(1.7, 0.016); }
        assert_eq!(s.x, 1.7);
    }
}
