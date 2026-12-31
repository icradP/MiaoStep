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

impl World {
    pub(in crate::desktop) fn wrapped(&self, index: usize) -> bool {
        self.which == index && self.action.is_some_and(|a| a.hug > 0.)
    }

    pub(in crate::desktop) fn depth(
        &self,
        pixels: &mut [u32],
        body: &mut [u32],
        size: usize,
        ground: Vec2,
        n: f32,
        render: &Renderer,
        opacity: u8,
    ) {
        if self.balls.is_empty() || self.behavior.carried || size == 0 {
            return;
        }
        let scale = size as f32 / n;
        let foot = vec2(0.5, 126. / 190.) * size as f32;
        let origin = ground * scale - foot;
        for (index, b) in self.balls.iter().enumerate() {
            let k = b.foreground(ground, n);
            // A ball on the far side of the feet stays behind the entire
            // silhouette. The steeper camera used for an upward push must
            // not turn a high point on that sphere into a foreground pixel.
            let far = ground.y - b.pos.y - b.radius * crate::motion::GROUND_HEIGHT;
            let visible = 1. - smooth(far / (n * 0.070));
            let action = self.action.filter(|_| self.which == index);
            if visible <= 0. && action.is_none() && render.strike.is_none() {
                continue;
            }
            let pos = b.origin(Vec2::ZERO) * scale;
            Layer {
                art: &b.art,
                model: &b.model,
                offset: vec2(
                    pos.x.round() - origin.x.round(),
                    pos.y.round() - origin.y.round(),
                ),
                radius: b.radius * scale,
                lift: b.lift * scale,
                visible,
                foreground: k,
                action,
            }
            .apply(pixels, body, size, render, opacity);
        }
    }
}

// Resolve the sphere against the rendered fur on both the desktop and the
// preview stage. The far paws pass behind the ball as the near paws curl in.
pub(super) struct Layer<'a> {
    pub art: &'a Pointer,
    pub model: &'a Design,
    pub offset: Vec2,
    pub radius: f32,
    pub lift: f32,
    pub visible: f32,
    pub foreground: f32,
    pub action: Option<Action>,
}

impl Layer<'_> {
    pub fn apply(
        &self,
        pixels: &mut [u32],
        body: &mut [u32],
        size: usize,
        render: &Renderer,
        opacity: u8,
    ) {
        let side = self.art.side;
        let mid = side as f32 * 0.5;
        let dx = self.offset.x as i32;
        let dy = self.offset.y as i32;
        let contact = crate::yarn::Contact {
            render,
            size,
            opacity,
            art: self.art,
            model: self.model,
            radius: self.radius,
        };
        let radius = contact.extent();
        let left = (mid - radius).floor().max(0.) as i32;
        let right = ((mid + radius).ceil() as i32).min(side as i32);
        let hug = self.action.map_or(0., |a| a.hug);
        let pin = self.action.is_some_and(|a| a.pin && a.pose > 0.);
        let near_left = self.action.is_some_and(|a| a.yaw.sin() < 0.);
        let grip = self.action.map_or(0., |a| a.pose * (1. - hug));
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
                let r = self.radius;
                let z = (r * r - q.length_squared()).max(0.).sqrt();
                let height = r + self.lift / GROUND_HEIGHT - q.y * GROUND_HEIGHT + z * GROUND_Y;
                let fur = render.toy_depth((x + dx) as usize, (y + dy) as usize, size, hug);
                let cover = if fur.is_finite() && fur.abs() < size as f32 {
                    smooth(0.5 + (height - fur) / (1.0 + 0.09 * r))
                } else {
                    self.foreground
                };
                let mut amount = cover * self.visible;
                // A large sphere can extend past the normal wrist reach.
                // The near arm and haunch wrap around its visible surface.
                if hug > 0.
                    && amount > 0.
                    && render.near_leg((x + dx) as usize, (y + dy) as usize, size, near_left)
                {
                    amount *= 1. - hug;
                }
                if grip > 0. {
                    // During a push the forepaws are above the near
                    // hemisphere, even when the ball hides the belly.
                    let p = pixel + vec2(dx as f32, dy as f32);
                    for &(px, py) in &render.forepaws {
                        let d = (p - vec2(px, py)).length() / size as f32;
                        amount *= 1. - grip * smooth((0.079 - d) / 0.026);
                    }
                }
                // Only the two actual pad contacts cover the top of a
                // pinned toy. Even the smallest ball stays visible below.
                if pin {
                    let p = pixel + vec2(dx as f32, dy as f32);
                    let pad = (r * 0.43).min(size as f32 * 0.022);
                    let nearest = render
                        .forepaws
                        .iter()
                        .map(|&(px, py)| (p - vec2(px, py)).length())
                        .fold(f32::INFINITY, f32::min);
                    amount = amount.max(smooth(0.5 + (nearest - pad) / 1.25));
                }
                let ball = self.art.displayed()[y as usize * side + x as usize];
                // During a hug the ball and the cat share a floor point.
                // Reuse this exact visibility test for input. Exposed
                // yarn belongs to the toy, the near legs still to the cat.
                if hug > 0.
                    && amount >= 0.5
                    && ball >> 24 >= 48
                    && q.length_squared() <= r * r
                    && let Some(covered) = body.get_mut(at)
                {
                    *covered = 0;
                }
                pixels[at] = contact.composite(at, cat, ball, q, amount);
            }
        }
    }
}
