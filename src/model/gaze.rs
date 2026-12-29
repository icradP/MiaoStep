// SPDX-License-Identifier: AGPL-3.0-only
//! Screen-space fixation. The eye and neck controllers never feed back
//! into the walk, the contact point or the body heading.
use super::{Frame, V, ry, smooth, v};
use crate::{
    Cat,
    cat::Style,
    pose::{Vec2, vec2},
};

struct Target {
    cursor: Vec2,
    top: f32,
    dt: f32,
    attention: f32,
    parked: bool,
}

#[derive(Default)]
pub(crate) struct Gaze {
    pending: Option<Target>,
    pub(crate) pivot: f32,
    settling: bool,
    turn: f32,
    pitch: f32,
    lift: f32,
    eyes: [Vec2; 2],
    pub(crate) forward: V,
    pub(crate) toy_yaw: Option<f32>,
    #[cfg(test)]
    pub(crate) projection: [(Vec2, Vec2, f32); 2],
}

impl Gaze {
    /// All distances are backing pixels on the same canvas, y increasing down.
    pub fn track(&mut self, cursor: Vec2, top: f32, dt: f32, attention: f32, parked: bool) {
        self.pending = Some(Target {
            cursor,
            top,
            dt,
            attention: attention.clamp(0., 1.),
            parked,
        });
    }

    pub fn turning_in_place(&self) -> bool {
        self.settling
    }

    pub(super) fn apply(
        &mut self,
        head: Frame,
        cat: &Cat,
        ground: f32,
        span: f32,
        n: usize,
        tuck: f32,
    ) -> (Frame, Option<[Vec2; 2]>) {
        let Some(input) = self.pending.take() else {
            return (head, None);
        };
        let pixels = n as f32 / span;
        let cursor = vec2(
            input.cursor.x / pixels - span * 0.5,
            ground - input.cursor.y / pixels,
        );
        let top = smooth(1. - input.top / (n as f32 * 0.28));
        let active = input.attention * (1. - smooth(tuck * 2.));
        // The grounded target is generally a little below the chin. At
        // the upper rim it is above the ears. No corresponding bottom pose.
        let dx = cursor.x - head.o.x;
        let dy = cursor.y - head.o.y;
        let heading = head.z.x.atan2(head.z.z);
        let face = smooth((head.z.z + 0.65) / 0.94);
        let turn = if let Some(goal) = self.toy_yaw.take() {
            // The toy sits on the desk, possibly *behind* the cat. Keep
            // the neck inside its range while the feet catch up.
            let pitch = crate::motion::GROUND_Y;
            let chest = head
                .z
                .x
                .atan2(head.z.z * (1. - pitch * pitch).sqrt() - head.z.y * pitch);
            crate::motion::wrap(goal - chest).clamp(-0.91, 0.91)
        } else if input.parked {
            // A stationary torso cannot turn to share the movement. Let
            // the head look across the chest without twisting behind it.
            let aim = dx.atan2(52. + 0.42 * dy.abs()).clamp(-0.94, 0.94);
            (aim - heading).clamp(-1.20, 1.20) * face
        } else {
            let bearing = dx.atan2(15. + 0.19 * dy.abs()).clamp(-1.05, 1.05);
            (bearing - heading).clamp(-0.70, 0.70) * 0.52 * face
        };
        let rise = dy.atan2(22. + dx.abs() * 0.5);
        let above = top * smooth((dy + 16.) / 25.);
        let base = head.z.y.clamp(-1., 1.).asin();
        let normal = (rise * 0.23).clamp(-0.16, 0.29);
        let follow = if normal < 0. {
            (normal - base).min(0.)
        } else {
            normal - base
        };
        let columbia = cat.style == Style::Columbia;
        let slope = dy.max(0.) / dx.hypot(dy).max(1.);
        let high = if columbia {
            0.245 + 0.072 * slope
        } else {
            0.36 + 0.12 * slope
        };
        // Some skins carry the nose up even at full stride. Allow the
        // gaze to cancel this bias before adding a gentle downward look.
        let down = 0.165 + 0.90 * base.clamp(0., 0.34);
        let pitch = (follow + (high - base - follow) * above).clamp(-down, 0.64);
        let rate = if input.parked { 11. } else { 18. };
        let neck = 1. - (-rate * input.dt).exp();
        self.turn += (turn * active - self.turn) * neck;
        self.pitch += (pitch * active - self.pitch) * neck;
        self.lift += (above * active - self.lift) * neck;
        self.settling = input.parked
            && active > 0.01
            && ((turn * active - self.turn).abs() > 0.035
                || (pitch * active - self.pitch).abs() > 0.035);
        let open = 1. - smooth(tuck * 2.);
        // As the torso passes across the old support, aim the face
        // at the actual cursor independently of the chest rotation.
        let target = dx.atan2(12. + 0.20 * dy.abs()).clamp(-1.31, 1.31);
        let correction = crate::motion::wrap(target - heading - self.turn);
        let turn = (self.turn + correction * self.pivot * active) * open;
        let pitch = self.pitch * open;
        let up = self.lift * open;
        // Pitch around the horizontal axis across the cheeks, not around
        // the screen X axis. This raises the nose on either side profile.
        let axis = ry(V::X, heading + turn);
        let (s, c) = (-pitch).sin_cos();
        // Keep Columbia's head nestled into the shoulders when she looks up.
        let height = if columbia { -0.8 } else { 4.8 };
        // During a wide neck turn, rotate about the projected vertical
        // rather than rolling the head with the camera.
        let tilt = crate::motion::GROUND_Y * self.pivot;
        let vertical = v(0., (1. - tilt * tilt).sqrt(), tilt);
        let (sn, cs) = turn.sin_cos();
        let aimed = Frame::new(head.o + V::Y * (height * up), |q| {
            let local = head.dir(q);
            let d = if tilt > 0. {
                local * cs
                    + vertical.cross(local) * sn
                    + vertical * (vertical.dot(local) * (1. - cs))
            } else {
                ry(local, turn)
            };
            d * c + axis.cross(d) * s + axis * (axis.dot(d) * (1. - c))
        });
        // Track each iris independently. The head is curved, so a local
        // movement along an eyelid also changes the depth of that eye.
        self.forward = aimed.z;
        let [spacing, level, ..] = cat.eyes;
        let [width, height, depth] = cat.head;
        let z = depth
            * (1. - (spacing / width).powi(2) - (level / height).powi(2))
                .max(0.04)
                .sqrt();
        let xy = |v: V| vec2(v.x, v.y);
        let look = std::array::from_fn(|i| {
            let x = if i == 0 { spacing } else { -spacing };
            let origin = xy(aimed.pos(v(x, level, z)));
            let delta = cursor - origin;
            let target = delta / (delta.length_squared() + 12. * 12.).sqrt();
            self.eyes[i] = self.eyes[i].lerp(target, 1. - (-76. * input.dt).exp());
            let right = aimed.dir(v(1., 0., -x * depth * depth / (width * width * z)));
            let up = aimed.dir(v(0., 1., -level * depth * depth / (height * height * z)));
            let nominal = Self::local(self.eyes[i], xy(right), xy(up));
            let offset = match cat.style {
                Style::Columbia => vec2(1.6 * nominal.x, 1.35 * nominal.y),
                Style::Black => vec2(
                    0.29 * cat.eyes[2] * nominal.x,
                    0.3 * cat.eyes[2] * nominal.y,
                ),
                Style::Sesame => nominal * (0.246 * cat.eyes[2]),
                Style::Classic => nominal * 1.6,
            } * active;
            #[cfg(test)]
            {
                let center = vec2(
                    (origin.x + span * 0.5) * pixels,
                    (ground - origin.y) * pixels,
                );
                let shift = xy(right) * offset.x + xy(up) * offset.y;
                self.projection[i] = (center, vec2(shift.x, -shift.y), right.cross(up).z);
            }
            // Convert eye units to each skin's existing look controls.
            match cat.style {
                Style::Columbia => vec2(offset.x / 0.75, offset.y / 0.43),
                Style::Black | Style::Sesame => vec2(
                    offset.x / (cat.eyes[2] * 0.14),
                    offset.y / (cat.eyes[2] * 0.12),
                ),
                Style::Classic => vec2(offset.x / 1.28, offset.y / 1.05),
            }
        });
        (aimed, Some(look))
    }

    // Regularized inverse of the tangent plane's screen projection.
    // It stays bounded even when the far eye turns out of sight.
    fn local(direction: Vec2, x: Vec2, y: Vec2) -> Vec2 {
        let (a, b, c) = (x.dot(x) + 0.046, x.dot(y), y.dot(y) + 0.046);
        let (u, w) = (direction.dot(x), direction.dot(y));
        let local = vec2(c * u - b * w, a * w - b * u) / (a * c - b * b);
        local / local.length().max(1.)
    }
}
