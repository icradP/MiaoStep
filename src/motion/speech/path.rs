// SPDX-License-Identifier: AGPL-3.0-only
//! Movement captions use the screen-space trajectory, independent of the rig.
use crate::pose::Vec2;

#[derive(Default)]
pub(super) struct Path {
    // Keep up to 200 ms of speed samples at 144 Hz in a fixed ring.
    samples: [(Vec2, f32); 32],
    next: usize,
    count: usize,
    density: f32,
    points: [Vec2; 24],
    used: usize,
}

impl Path {
    pub(super) fn reset(&mut self) {
        self.count = 0;
        self.used = 0;
    }

    // Physical coordinates are rounded at *both* ends of a mouse stroke.
    // One component can gain almost a pixel from rounding alone. Test the
    // shortest possible displacement over progressively longer intervals,
    // so a real fast flick can still reach the threshold in a single frame.
    pub(super) fn fast(&mut self, delta: Vec2, dt: f32, density: f32, limit: f32) -> bool {
        if self.density != density {
            self.reset();
            self.density = density;
        }
        let n = self.samples.len();
        self.samples[self.next] = (delta, dt);
        self.next = (self.next + 1) % n;
        self.count = (self.count + 1).min(n);
        if delta.length() <= limit * dt {
            return false;
        }
        let mut net = Vec2::ZERO;
        let mut elapsed = 0.;
        for i in 1..=self.count {
            let (d, t) = self.samples[(self.next + n - i) % n];
            elapsed += t;
            if elapsed > 0.201 {
                break;
            }
            net += d;
            let rounding = 1. / density;
            let dx = (net.x.abs() - rounding).max(0.);
            let dy = (net.y.abs() - rounding).max(0.);
            let threshold = limit * elapsed + 0.0001;
            if dx * dx + dy * dy > threshold * threshold {
                return true;
            }
        }
        false
    }

    // A straight diagonal can arrive as alternating horizontal and
    // vertical pixels. Compare adjacent chords instead of isolated ticks.
    // Try longer chords too: a corner sometimes lies inside one packet.
    pub(super) fn turns(&mut self, delta: Vec2, angle: f32) -> bool {
        if delta == Vec2::ZERO {
            return false;
        }
        if self.used == self.points.len() {
            self.points.copy_within(1.., 0);
            self.used -= 1;
        }
        self.points[self.used] = delta;
        self.used += 1;
        let mut new = Vec2::ZERO;
        let cosine = angle.to_radians().cos();
        for (i, &step) in self.points[..self.used].iter().enumerate().rev() {
            new += step;
            let distance = new.length();
            if distance * self.density < 3. - 1e-4 {
                continue;
            }
            let mut old = Vec2::ZERO;
            for &d in self.points[..i].iter().rev() {
                old += d;
                if old.length() * self.density >= 8. {
                    break;
                }
            }
            if old.length() * self.density >= 3. - 1e-4
                && old.dot(new) < old.length() * distance * cosine
            {
                self.points[0] = new;
                self.used = 1;
                return true;
            }
            if distance * self.density >= 12. {
                break;
            }
        }
        false
    }
}
