// SPDX-License-Identifier: AGPL-3.0-only
//! Screen-space motion for the painted cat only. The OS pointer and input
//! deltas always stay at the real mouse coordinates.

#[derive(Default)]
pub struct Chase {
    delay_ms: Option<u32>,
    previous: Option<[f64; 2]>,
    position: [f64; 2],
    velocity: [f64; 2],
    contact_left: f64,
    still: f64,
}

impl Chase {
    /// Change tracking delay live without losing the current position.
    pub fn delay(&mut self, millis: u32) {
        self.delay_ms = Some(millis.min(140));
    }

    /// Keep the origin at the previous input sample. Relative coordinates
    /// make the simulation safe across monitor changes and long uptimes.
    pub fn displacement(
        &mut self,
        delta: crate::pose::Vec2,
        n: usize,
        dt: f32,
        contact: bool,
    ) -> crate::pose::Vec2 {
        let old = self.position;
        self.previous = Some([0.; 2]);
        let target = [delta.x as f64, delta.y as f64];
        self.integrate(target, n, dt, contact);
        let change = crate::pose::vec2(
            (self.position[0] - old[0]) as f32,
            (self.position[1] - old[1]) as f32,
        );
        self.position[0] -= target[0];
        self.position[1] -= target[1];
        change
    }

    pub(crate) fn logical_offset(&self) -> crate::pose::Vec2 {
        crate::pose::vec2(self.position[0] as f32, self.position[1] as f32)
    }

    pub fn offset(&self, x: i32, y: i32) -> (i32, i32) {
        self.scaled_offset(x, y, 1.)
    }

    pub fn scaled_offset(&self, x: i32, y: i32, density: f32) -> (i32, i32) {
        (
            x + (self.position[0] * f64::from(density)).round() as i32,
            y + (self.position[1] * f64::from(density)).round() as i32,
        )
    }

    #[cfg(test)]
    fn sample(&mut self, x: i32, y: i32, n: usize, dt: f32, contact: bool) -> (i32, i32) {
        self.integrate([f64::from(x), f64::from(y)], n, dt, contact);
        self.offset(0, 0)
    }

    fn integrate(&mut self, target: [f64; 2], n: usize, dt: f32, contact: bool) {
        let dt = f64::from(dt);
        let delay_ms = self.delay_ms.unwrap_or(64);
        let prev = self.previous.replace(target);
        let Some(prev) = prev.filter(|_| delay_ms != 0 && dt > 0. && dt <= 0.15) else {
            self.position = target;
            self.velocity = [0.; 2];
            self.contact_left = 0.;
            self.still = 0.;
            return;
        };

        // A down and up can both occur within a frame. Keep the faster
        // response through the approach even if the button is already up.
        self.contact_left = if contact {
            0.08
        } else {
            (self.contact_left - dt).max(0.)
        };
        self.still = if prev == target {
            (self.still + dt).min(0.04)
        } else {
            0.
        };
        // Critical damping has a steady tracking delay of 2 / omega. Tighten
        // the spring on stopping so the last few pixels settle promptly.
        let nominal = 2000. / f64::from(delay_ms);
        let omega = if self.contact_left > 0. {
            nominal.max(135.)
        } else {
            nominal + (60. - nominal).max(0.) * (self.still / 0.04)
        };
        let decay = (-omega * dt).exp();
        for i in 0..2 {
            // Exact solution over a linearly moving target. Sample-rate
            // changes do not add one frame of lag or destabilize the spring.
            let delta = (target[i] - prev[i]) / dt;
            let offset = self.position[i] - prev[i];
            let mut velocity = self.velocity[i];
            if delta == 0. {
                // A sudden stop after reversing must not carry the cat
                // past the resting point on either axis.
                let limit = -omega * offset;
                velocity = velocity.clamp(limit.min(0.), limit.max(0.));
            }
            let step = (velocity + delta + omega * offset) * dt;
            self.position[i] =
                target[i] + (offset + step) * decay - (2. * delta / omega) * (1. - decay);
            self.velocity[i] = delta + (velocity - delta - omega * step) * decay;
        }

        let dx = target[0] - self.position[0];
        let dy = target[1] - self.position[1];
        let distance = dx.hypot(dy);
        // Leave room for rounding both axes to integer screen coordinates.
        // During a press, keep the body within one additional paw's reach.
        // A warp and click in the same sample must not display a cat a whole
        // cursor bitmap behind the target, then shoot past it on the next tick.
        let span = if self.contact_left > 0. { 0.19 } else { 1.2 };
        let leash = (span * n as f64 - 0.71).max(0.);
        if distance > leash {
            let ratio = leash / distance;
            for (i, residual) in [dx * ratio, dy * ratio].into_iter().enumerate() {
                self.position[i] = target[i] - residual;
                self.velocity[i] = residual * omega * 0.5;
            }
        } else if self.still > 0. && distance < 0.45 {
            self.position = target;
            self.velocity = [0.; 2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Chase;

    #[test]
    fn changing_delay_live_can_disable_tracking_or_limit_it_to_140_ms() {
        let mut c = Chase::default();
        let dt = 1. / 120.;
        let mut x = 0;
        for (delay, lag) in [(32, 19), (140, 84), (500, 84), (0, 0), (64, 38)] {
            for _ in 0..180 {
                c.delay(delay);
                x += 5;
                let pos = c.sample(x, 0, 152, dt, false);
                if delay == 0 {
                    assert_eq!(pos, (x, 0));
                }
            }
            assert_eq!(x - c.sample(x + 5, 0, 152, dt, false).0 + 5, lag);
            x += 5;
        }
    }

    #[test]
    fn constant_speed_has_the_same_delay_across_refresh_rates() {
        for hz in [30, 60, 90, 120, 144, 240] {
            let mut c = Chase::default();
            let dt = 1. / hz as f32;
            for frame in 0..=hz {
                let x = -2000 + 720 * frame / hz;
                let (cx, cy) = c.sample(x, -900, 152, dt, false);
                assert_eq!(cy, -900);
                if frame >= hz / 2 {
                    assert!((45..=47).contains(&(x - cx)), "{hz} Hz, lag {}", x - cx);
                }
            }
        }
    }

    #[test]
    fn slow_creep_stays_close_and_stationary_jitter_does_not_accumulate() {
        for hz in [30, 60, 120, 144] {
            let dt = 1. / hz as f32;
            let mut c = Chase::default();
            for frame in 0..hz * 5 {
                let x = frame * 15 / hz;
                let (cx, _) = c.sample(x, 0, 112, dt, false);
                assert!((0..=2).contains(&(x - cx)));
            }
            for frame in 0..hz * 2 {
                let (cx, _) = c.sample(75 + frame % 2, 0, 112, dt, false);
                assert!((73..=76).contains(&cx));
            }
        }
    }

    #[test]
    fn diagonal_flick_and_reversal_settle_without_overshoot() {
        for hz in [30, 60, 120, 144, 240] {
            let dt = 1. / hz as f32;
            let mut c = Chase::default();
            assert_eq!(c.sample(0, 0, 152, dt, false), (0, 0));
            let mut previous = f64::MAX;
            for frame in 0..=hz / 4 {
                let (x, y) = match frame {
                    0 => (-3700, 1100),
                    1 => (2300, -1800),
                    _ => (2120, -1760),
                };
                let (cx, cy) = c.sample(x, y, 152, dt, false);
                let gap = f64::from(cx - x).hypot(f64::from(cy - y));
                assert!(gap <= 1.2 * 152.);
                if frame >= 2 {
                    assert!(gap <= previous);
                    previous = gap;
                }
            }
            assert_eq!(previous, 0.);
        }
    }

    #[test]
    fn even_a_one_frame_click_catches_the_hotspot_before_impact() {
        for hz in [30, 60, 120, 144, 240] {
            let dt = 1. / hz as f32;
            let mut c = Chase::default();
            c.sample(-3000, 0, 320, dt, false);
            let mut pos = c.sample(1000, 0, 320, dt, false);
            assert!(pos.0 < 700);
            for frame in 0..(hz + 9) / 10 {
                pos = c.sample(1000, 0, 320, dt, frame == 0);
            }
            assert_eq!(pos, (1000, 0), "{hz} Hz");
        }
    }

    #[test]
    fn held_contact_tracks_movement_and_a_long_pause_resets() {
        let mut c = Chase::default();
        for i in 0..=120 {
            let (x, _) = c.sample(i * 5, -600, 152, 1. / 120., true);
            assert!((0..=10).contains(&(i * 5 - x)));
        }
        assert_eq!(c.sample(-400, 800, 152, 0.3, false), (-400, 800));
        assert_eq!(c.sample(-400, 800, 152, 0.01, false), (-400, 800));
    }
}
