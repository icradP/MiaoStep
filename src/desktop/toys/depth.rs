// SPDX-License-Identifier: AGPL-3.0-only
//! Depth is measured at the floor, independently of the height of the
//! visible ball. Only a free ball exchanges momentum with the body.
use super::*;

impl Toy {
    /// Sweep the cursor sphere across this physics step. A fast mouse can
    /// cross an entire toy between frames. Resolve the first contact, not
    /// the far side of the ball, and never move the system cursor.
    pub(super) fn cursor_contact(
        &mut self,
        from: Vec2,
        to: Vec2,
        radius: f32,
        dt: f32,
        board: Board,
    ) {
        if radius <= 0. {
            return;
        }
        let span = to - from;
        let start = self.pos - from;
        let gap = radius + self.radius;
        let length = span.length();
        let dir = span.normalize_or_zero();
        let along = start.dot(dir);
        let side = start - dir * along;
        let chord = gap * gap - side.length_squared();
        if chord <= 0. {
            return;
        }
        let enter = along - chord.sqrt();
        if enter > length || along + chord.sqrt() < 0. {
            return;
        }
        let delta = start - dir * enter.max(0.);
        let normal = if delta.length_squared() > 0.0001 {
            delta.normalize_or_zero()
        } else if length > 0. {
            dir
        } else {
            vec2(1., 0.)
        };
        // Cap the transferred speed, not the per-step impulse. Resting
        // contact must not accumulate energy at high pointer speeds.
        let speed = self.velocity.dot(normal);
        let approach = (span / dt).dot(normal).min(520.) - speed;
        if approach > 0. {
            self.velocity += normal * (approach + (-speed).max(0.) * 0.58);
        }
        let overlap = gap - (self.pos - to).dot(normal);
        if overlap > 0. && (self.pos - to).length() < gap {
            self.pos = board.limit(self.pos + normal * overlap, self.radius + 2.);
        }
    }

    pub(super) fn body_contact(&mut self, feet: Vec2, speed: Vec2, n: f32, dt: f32, board: Board) {
        // The ground projects into a shallow ellipse. A ball can pass
        // behind the head without colliding with the face in screen space.
        let x = n * 0.145 + self.radius;
        let y = n * 0.070 + self.radius * 0.63;
        let delta = self.pos + vec2(0., self.radius * crate::motion::GROUND_HEIGHT) - feet;
        let scaled = vec2(delta.x / x, delta.y / y);
        let dist = scaled.length();
        if dist >= 1. || self.lift > 0. {
            return;
        }
        let normal = if dist > 0.001 {
            vec2(scaled.x / x, scaled.y / y).normalize_or_zero()
        } else if (self.velocity - speed).length() > 1. {
            (speed - self.velocity).normalize_or_zero()
        } else {
            vec2(0., 1.)
        };
        let closing = (speed - self.velocity).dot(normal);
        if closing > 0. {
            let bounce = if closing > n * 0.25 { 0.58 } else { 0. };
            self.velocity += normal * (closing * (1. + bounce));
        }
        // Ease out a ball set down inside the footprint. Never kick the
        // hand or translate the pet to solve an intersection.
        let depth = (1. - dist) * y;
        let corrected = self.pos + normal * depth.min(n * 2.3 * dt);
        self.pos = board.limit(corrected, self.radius + 2.);
    }

    pub(in crate::desktop) fn foreground(&self, ground: Vec2, n: f32) -> f32 {
        smooth(
            (self.pos.y + self.radius * crate::motion::GROUND_HEIGHT - ground.y + n * 0.025)
                / (n * 0.055),
        )
    }
}

// Toy surfaces already sit behind the cat. On overlapping pixels the
// premultiplied correction B.rgb*A.a - A.rgb*B.a changes A-over-B to
// B-over-A without painting the toy twice or changing either opacity.
fn in_front(cat: u32, ball: u32, amount: f32) -> u32 {
    let mut a = cat.to_be_bytes();
    let b = ball.to_be_bytes();
    for channel in 1..4 {
        let delta = b[channel] as f32 * a[0] as f32 - a[channel] as f32 * b[0] as f32;
        a[channel] = (a[channel] as f32 + delta * (amount / 255.))
            .round()
            .clamp(0., a[0] as f32) as u8;
    }
    u32::from_be_bytes(a)
}

impl World {
    pub(in crate::desktop) fn depth(
        &self,
        pixels: &mut [u32],
        size: usize,
        ground: Vec2,
        n: f32,
        render: &Renderer,
    ) {
        if self.balls.is_empty() || self.behavior.carried || size == 0 {
            return;
        }
        let scale = size as f32 / n;
        let foot = vec2(0.5, 126. / 190.) * size as f32;
        let origin = ground * scale - foot;
        for (index, b) in self.balls.iter().enumerate() {
            let k = b.foreground(ground, n);
            let side = b.art.side;
            let mid = side as f32 * 0.5;
            let pos = b.origin(Vec2::ZERO) * scale;
            let dx = (pos.x.round() - origin.x.round()) as i32;
            let dy = (pos.y.round() - origin.y.round()) as i32;
            let radius = b.radius * scale + 1.5;
            let left = (mid - radius).floor().max(0.) as i32;
            let right = ((mid + radius).ceil() as i32).min(side as i32);
            let paw = self.action.filter(|_| self.which == index);
            let grip = paw.map_or(0., |a| a.pose);
            let hug = paw.map_or(0., |a| a.hug);
            for y in left.max(-dy)..right.min(size as i32 - dy) {
                for x in left.max(-dx)..right.min(size as i32 - dx) {
                    let pixel = vec2(x as f32 + 0.5, y as f32 + 0.5);
                    if (pixel - Vec2::splat(mid)).length_squared() > radius * radius {
                        continue;
                    }
                    let at = (y + dy) as usize * size + (x + dx) as usize;
                    let cat = pixels[at];
                    if cat >> 24 == 0 {
                        continue;
                    }
                    // At a shared screen pixel the higher surface along
                    // the tilted camera ray is closer. This lets the ball
                    // cover a rear foot while a near paw stays in front.
                    let q = pixel - Vec2::splat(mid);
                    let r = b.radius * scale;
                    let z = (r * r - q.length_squared()).max(0.).sqrt();
                    let height = r + b.lift * scale / crate::motion::GROUND_HEIGHT
                        - q.y * crate::motion::GROUND_HEIGHT
                        + z * GROUND_Y;
                    let fur = render.toy_depth((x + dx) as usize, (y + dy) as usize, size);
                    let cover = if fur.is_finite() && fur.abs() < size as f32 {
                        smooth(0.5 + (height - fur) / (1.0 + 0.09 * r))
                    } else {
                        k
                    };
                    let mut amount = cover * (1. - hug);
                    if grip > 0. {
                        // During a push the forepaws are above the near
                        // hemisphere, even when the ball hides the belly.
                        let p = pixel + vec2(dx as f32, dy as f32);
                        for &(px, py) in &render.forepaws {
                            let d = (p - vec2(px, py)).length() / size as f32;
                            amount *= 1. - grip * smooth((0.079 - d) / 0.026);
                        }
                    }
                    let ball = b.art.pixels[y as usize * side + x as usize];
                    pixels[at] = in_front(cat, ball, amount);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_ball_replaces_only_the_overlap_without_a_second_alpha_blend() {
        assert_eq!(in_front(0xff000000, 0xffffaa44, 1.), 0xffffaa44);
        assert_eq!(in_front(0xff000000, 0xffffaa44, 0.), 0xff000000);
        assert_eq!(in_front(0x80800000, 0x80000080, 1.), 0x80400040);
        assert_eq!(in_front(0, 0x80400000, 1.), 0);
    }
}
