// SPDX-License-Identifier: AGPL-3.0-only
// Adapted from Mars-Sea/cat-cursor (src/pose.rs), revision 0ab3c7dc27e9372a9ccd04d651ee9c006cde1974.
// https://github.com/Mars-Sea/cat-cursor
// Modified 2026-12-27: local vector math, safe joint iteration, numerical safeguards and tests.
#![allow(dead_code)]
//! How the cat holds itself: the joints it moves, the springs they hang on,
//! the poses it strikes, and the gaits and full-body actions it performs.
//!
//! Cat-local space follows the 3D rig convention:
//! - `x`: to the cat's left (`+x` left, `-x` right)
//! - `y`: up from the ground (`y = 0` is ground)
//! - `z`: ahead toward the nose (`+z` forward, `-z` tail)

use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

macro_rules! vector {
    ($name:ident, $ctor:ident, $($axis:ident),+) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name { $(pub $axis: f32),+ }
        pub const fn $ctor($($axis:f32),+) -> $name { $name { $($axis),+ } }
        impl $name {
            pub const ZERO: Self = Self::splat(0.);
            pub const fn new($($axis:f32),+) -> Self { $ctor($($axis),+) }
            pub const fn splat(v:f32) -> Self { Self { $($axis:v),+ } }
            pub fn lerp(self, to:Self, t:f32) -> Self { self + (to - self)*t }
            pub fn dot(self, b:Self) -> f32 { 0.0 $(+ self.$axis * b.$axis)+ }
            pub fn length_squared(self) -> f32 { self.dot(self) }
            pub fn length(self) -> f32 { self.length_squared().sqrt() }
            pub fn normalize_or_zero(self) -> Self {
                let n = self.length();
                if n > 0. && n.is_finite() { self/n } else { Self::ZERO }
            }
        }
        impl Add for $name {
            type Output = Self;
            fn add(self,b:Self) -> Self { $ctor($(self.$axis+b.$axis),+) }
        }
        impl Sub for $name {
            type Output = Self;
            fn sub(self,b:Self) -> Self { $ctor($(self.$axis-b.$axis),+) }
        }
        impl Neg for $name {
            type Output = Self;
            fn neg(self) -> Self { $ctor($(-self.$axis),+) }
        }
        impl Mul<f32> for $name {
            type Output = Self;
            fn mul(self,v:f32) -> Self { $ctor($(self.$axis*v),+) }
        }
        impl Mul<$name> for f32 {
            type Output = $name;
            fn mul(self,v:$name) -> $name { v*self }
        }
        impl Div<f32> for $name {
            type Output = Self;
            fn div(self,v:f32) -> Self { $ctor($(self.$axis/v),+) }
        }
        impl AddAssign for $name { fn add_assign(&mut self,b:Self) { *self = *self + b; } }
        impl SubAssign for $name { fn sub_assign(&mut self,b:Self) { *self = *self - b; } }
        impl MulAssign<f32> for $name { fn mul_assign(&mut self,b:f32) { *self = *self * b; } }
    }
}
vector!(Vec2, vec2, x, y);
vector!(Vec3, vec3, x, y, z);
impl Vec3 {
    pub const X: Self = vec3(1., 0., 0.);
    pub const Y: Self = vec3(0., 1., 0.);
    pub const Z: Self = vec3(0., 0., 1.);
    pub fn cross(self, b: Self) -> Self {
        vec3(
            self.y * b.z - self.z * b.y,
            self.z * b.x - self.x * b.z,
            self.x * b.y - self.y * b.x,
        )
    }
}
use std::f32::consts::{PI, TAU};

/// How high the middle of a planted paw is above the ground.
pub const FOOT: f32 = 4.8;

/// Tail segment count and total length in cat units.
pub const TAIL: usize = 12;
pub const TAIL_LENGTH: f32 = 52.0;

#[inline]
pub const fn deg(d: f32) -> f32 {
    d * PI / 180.0
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Whole-body twist / tumble / belly-up roll offsets (radians).
    pub root_yaw: f32,
    pub root_pitch: f32,
    pub root_roll: f32,
    /// Volume-preserving vertical squash-and-stretch factor (`1.0` = neutral).
    pub squash: f32,

    /// Torso spine anchors & roll.
    pub pelvis: Vec3,
    pub pelvis_roll: f32,
    pub chest: Vec3,
    pub chest_roll: f32,

    /// Head anchor target (pulled smoothly from chest) & orientation.
    pub head: Vec3,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub head_roll: f32,

    /// Left and right ear pitch (back) and outward splay.
    pub ear_pitch: [f32; 2],
    pub ear_splay: [f32; 2],

    /// Four paws on/above ground in cat-local space: FL, FR, BL, BR.
    pub paws: [Vec3; 4],
    /// Paw curl during swing / anticipation (`0..1`).
    pub paw_curl: [f32; 4],

    /// Tail base elevation, progressive upward curl, base side angle,
    /// progressive side curl, and traveling wave amplitude.
    pub tail_lift: f32,
    pub tail_curl_up: f32,
    pub tail_side: f32,
    pub tail_curl_side: f32,
    pub tail_wave: f32,

    /// Gaze pupil offset (`look.x` right/left, `look.y` up/down) and eyelids.
    pub look: Vec2,
    pub eye_delta: [f32; 2],
    pub eye_open: f32,
    pub eye_happy: f32,

    /// Local ribcage compression. Positive on impact, negative on rebound.
    pub chest_load: f32,
    /// Rise of the middle of the spine above the hip-to-shoulder line.
    pub spine_arch: f32,

    /// Ground shadow scale & alpha modulation (shrinks when airborne).
    pub shadow_scale: f32,
    pub shadow_alpha: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            root_yaw: 0.0,
            root_pitch: 0.0,
            root_roll: 0.0,
            squash: 1.0,
            pelvis: Vec3::ZERO,
            pelvis_roll: 0.0,
            chest: Vec3::ZERO,
            chest_roll: 0.0,
            head: Vec3::ZERO,
            head_yaw: 0.0,
            head_pitch: 0.0,
            head_roll: 0.0,
            ear_pitch: [0.0; 2],
            ear_splay: [0.0; 2],
            paws: [Vec3::ZERO; 4],
            paw_curl: [0.0; 4],
            tail_lift: 0.0,
            tail_curl_up: 0.0,
            tail_side: 0.0,
            tail_curl_side: 0.0,
            tail_wave: 0.0,
            look: Vec2::ZERO,
            eye_delta: [0.; 2],
            eye_open: 1.0,
            eye_happy: 0.0,
            chest_load: 0.,
            spine_arch: 0.,
            shadow_scale: 1.0,
            shadow_alpha: 1.0,
        }
    }
}

// Binding a Pose by value produces f32 channels. Binding &mut Pose produces
// independent &mut f32 channels in the same order, without relying on casts,
// padding or alignment. Adding a field to Pose requires updating this pattern.
const JOINTS: usize = 53;
macro_rules! channels {
    ($pose:expr) => {{
        let Pose {
            root_yaw,
            root_pitch,
            root_roll,
            squash,
            pelvis:
                Vec3 {
                    x: px,
                    y: py,
                    z: pz,
                },
            pelvis_roll,
            chest:
                Vec3 {
                    x: cx,
                    y: cy,
                    z: cz,
                },
            chest_roll,
            head:
                Vec3 {
                    x: hx,
                    y: hy,
                    z: hz,
                },
            head_yaw,
            head_pitch,
            head_roll,
            ear_pitch: [ep0, ep1],
            ear_splay: [es0, es1],
            paws:
                [
                    Vec3 {
                        x: x0,
                        y: y0,
                        z: z0,
                    },
                    Vec3 {
                        x: x1,
                        y: y1,
                        z: z1,
                    },
                    Vec3 {
                        x: x2,
                        y: y2,
                        z: z2,
                    },
                    Vec3 {
                        x: x3,
                        y: y3,
                        z: z3,
                    },
                ],
            paw_curl: [c0, c1, c2, c3],
            tail_lift,
            tail_curl_up,
            tail_side,
            tail_curl_side,
            tail_wave,
            look: Vec2 { x: lx, y: ly },
            eye_delta: [e0, e1],
            eye_open,
            eye_happy,
            chest_load,
            spine_arch,
            shadow_scale,
            shadow_alpha,
        } = $pose;
        [
            root_yaw,
            root_pitch,
            root_roll,
            squash,
            px,
            py,
            pz,
            pelvis_roll,
            cx,
            cy,
            cz,
            chest_roll,
            hx,
            hy,
            hz,
            head_yaw,
            head_pitch,
            head_roll,
            ep0,
            ep1,
            es0,
            es1,
            x0,
            y0,
            z0,
            x1,
            y1,
            z1,
            x2,
            y2,
            z2,
            x3,
            y3,
            z3,
            c0,
            c1,
            c2,
            c3,
            tail_lift,
            tail_curl_up,
            tail_side,
            tail_curl_side,
            tail_wave,
            lx,
            ly,
            e0,
            e1,
            eye_open,
            eye_happy,
            chest_load,
            spine_arch,
            shadow_scale,
            shadow_alpha,
        ]
    }};
}

impl Pose {
    fn zeroed() -> Self {
        let mut p = Self::default();
        for joint in p.joints_mut() {
            *joint = 0.;
        }
        p
    }
    fn joints(&self) -> [f32; JOINTS] {
        channels!(*self)
    }
    fn joints_mut(&mut self) -> [&mut f32; JOINTS] {
        channels!(self)
    }
    pub fn lerp(&self, to: &Pose, t: f32) -> Pose {
        let mut pose = *self;
        for (a, b) in pose.joints_mut().into_iter().zip(to.joints()) {
            *a += (b - *a) * t;
        }
        pose
    }

    /// Adds `(other - base) * weight` onto `self`.
    pub fn add_delta(&self, other: &Pose, base: &Pose, weight: f32) -> Pose {
        let mut pose = *self;
        for ((a, o), b) in pose
            .joints_mut()
            .into_iter()
            .zip(other.joints())
            .zip(base.joints())
        {
            *a += (o - b) * weight;
        }
        pose
    }

    /// Moves every joint by what `change` has for it.
    pub fn plus(&self, change: &Pose) -> Pose {
        let mut pose = *self;
        for (a, c) in pose.joints_mut().into_iter().zip(change.joints()) {
            *a += c;
        }
        pose
    }
}

/// Per-joint natural frequency (rad/s) and damping ratio.
/// Paws & eyes are snappy; head, ears, and tail trail with organic secondary motion.
fn springs() -> (Pose, Pose) {
    let all = Vec3::splat;
    let speed = Pose {
        root_yaw: 24.0,
        root_pitch: 24.0,
        root_roll: 20.0,
        squash: 28.0,
        pelvis: all(25.0),
        pelvis_roll: 22.0,
        chest: all(27.0),
        chest_roll: 23.0,
        head: all(22.0),
        head_yaw: 19.0,
        head_pitch: 20.0,
        head_roll: 18.0,
        ear_pitch: [24.0; 2],
        ear_splay: [24.0; 2],
        paws: [all(48.0); 4],
        paw_curl: [36.0; 4],
        tail_lift: 14.0,
        tail_curl_up: 11.0,
        tail_side: 12.0,
        tail_curl_side: 10.0,
        tail_wave: 10.0,
        look: Vec2::splat(26.0),
        eye_delta: [34.; 2],
        eye_open: 34.0,
        eye_happy: 22.0,
        chest_load: 60.,
        spine_arch: 27.,
        shadow_scale: 20.0,
        shadow_alpha: 20.0,
    };
    let damping = Pose {
        root_yaw: 0.72,
        root_pitch: 0.76,
        root_roll: 0.74,
        squash: 0.42,
        pelvis: all(0.72),
        pelvis_roll: 0.68,
        chest: all(0.68),
        chest_roll: 0.66,
        head: all(0.60),
        head_yaw: 0.70,
        head_pitch: 0.60,
        head_roll: 0.60,
        ear_pitch: [0.38; 2],
        ear_splay: [0.42; 2],
        paws: [all(0.84); 4],
        paw_curl: [0.75; 4],
        tail_lift: 0.48,
        tail_curl_up: 0.45,
        tail_side: 0.50,
        tail_curl_side: 0.46,
        tail_wave: 0.70,
        look: Vec2::splat(0.82),
        eye_delta: [0.85; 2],
        eye_open: 0.85,
        eye_happy: 0.80,
        chest_load: 0.66,
        spine_arch: 0.7,
        shadow_scale: 0.85,
        shadow_alpha: 0.85,
    };
    (speed, damping)
}

/// A pose driven by per-joint second-order damped springs substepped at >= 240 Hz.
#[derive(Clone)]
pub struct Body {
    pub pose: Pose,
    going: Pose,
    speed: Pose,
    damping: Pose,
}

impl Body {
    pub fn new(pose: Pose) -> Self {
        let (speed, damping) = springs();
        Body {
            pose,
            going: Pose::zeroed(),
            speed,
            damping,
        }
    }

    /// Snaps the pose immediately with zero velocity.
    pub fn hold(&mut self, pose: Pose) {
        (self.pose, self.going) = (pose, Pose::zeroed());
    }

    /// Integrates all joint springs toward `goal` with frequency multiplier `haste`.
    pub fn toward(&mut self, goal: &Pose, haste: f32, dt: f32) {
        if !(dt.is_finite() && dt > 0. && haste.is_finite() && haste > 0.) {
            return;
        }
        // After system sleep or a blocked event loop, snap to the new goal.
        if dt > 2. {
            self.hold(*goal);
            return;
        }
        let steps = ((dt * 240.0).ceil() as usize).max(1);
        let h = dt / steps as f32;
        let speed = self.speed.joints();
        let damping = self.damping.joints();
        let target = goal.joints();
        let position = self.pose.joints_mut();
        let velocity = self.going.joints_mut();
        for i in 0..JOINTS {
            let w = speed[i] * haste;
            let mut x = *position[i];
            let mut v = *velocity[i];
            for _ in 0..steps {
                let pull = (target[i] - x) * w * w;
                v = (v + pull * h) / (1.0 + 2.0 * damping[i] * w * h);
                x += v * h;
            }
            *position[i] = x;
            *velocity[i] = v;
        }
    }

    /// Follow a timed landing exactly. A second spring on a planted
    /// joint would carry its last running velocity into the next step.
    pub(crate) fn plant(&mut self, p: &Pose, support: [bool; 4]) {
        self.pose.pelvis = p.pelvis;
        self.going.pelvis = Vec3::ZERO;
        self.pose.pelvis_roll = p.pelvis_roll;
        self.going.pelvis_roll = 0.;
        self.pose.squash = p.squash;
        self.going.squash = 0.;
        for (i, planted) in support.into_iter().enumerate() {
            if planted {
                self.pose.paws[i] = p.paws[i];
                self.going.paws[i] = Vec3::ZERO;
                self.pose.paw_curl[i] = p.paw_curl[i];
                self.going.paw_curl[i] = 0.;
            }
        }
    }

    /// Injects a velocity impulse into selected joints for snappy anticipation/impact.
    pub fn kick(&mut self, change: impl FnOnce(&mut Pose)) {
        let mut blow = Pose::zeroed();
        change(&mut blow);
        for (v, d) in self.going.joints_mut().into_iter().zip(blow.joints()) {
            *v += d;
        }
    }
}

/// Standing alert pose matching the 3D ellipsoid cat proportions.
pub fn stand() -> Pose {
    Pose {
        pelvis: vec3(0.0, 28.0, -16.5),
        chest: vec3(0.0, 29.5, 14.0),
        head: vec3(0.0, 53.0, 23.0),
        paws: [
            vec3(10.0, 0.0, 17.0),   // FL
            vec3(-10.0, 0.0, 17.0),  // FR
            vec3(10.0, 0.0, -17.0),  // BL
            vec3(-10.0, 0.0, -17.0), // BR
        ],
        tail_lift: deg(50.0),
        tail_curl_up: deg(55.0),
        tail_wave: 0.05,
        ..Pose::default()
    }
}

/// Upright sitting pose with tail wrapped neatly beside the haunches.
pub fn sit(side: f32) -> Pose {
    Pose {
        pelvis: vec3(0.0, 14.5, -7.0),
        chest: vec3(0.0, 33.5, 3.5),
        head: vec3(0.0, 61.5, 12.0),
        head_pitch: deg(-2.0),
        paws: [
            vec3(7.6, 0.0, 14.0),
            vec3(-7.6, 0.0, 14.0),
            vec3(11.5, 0.0, -4.5),
            vec3(-11.5, 0.0, -4.5),
        ],
        tail_lift: deg(-10.0),
        tail_curl_up: deg(12.0),
        tail_side: side * 1.45,
        tail_curl_side: side * 2.35,
        tail_wave: 0.04,
        ..Pose::default()
    }
}

/// Reuse the paw wipe on the scheduled rest clock and between outings.
pub(crate) fn wash(p: &mut Pose, time: f32, sign: f32, clean: f32) {
    let wave = (time * 11.).cos() * clean;

    let i = usize::from(sign < 0.);
    p.paws[i] = p.paws[i].lerp(vec3(sign * 9., 32. + 4.5 * wave, 23.), clean);
    p.paw_curl[i] = 0.75 * clean;
    p.head.x += sign * 3. * clean;
    p.head.y -= 6. * clean + 1.2 * wave;
    p.head_pitch += 0.29 * clean + 0.12 * wave;
    p.head_roll += 0.14 * sign * clean;
    p.eye_happy = clean * 0.89;
}

/// Gather the paws under a stationary body before lowering the hips.
/// The forward feet never slide across the floor to make room for the sit.
pub(crate) fn settle_at_rest(p: &mut Pose, age: f32, sit: bool, lie: bool) {
    let ease = |t: f32| {
        let u = t.clamp(0., 1.);
        u * u * (3. - 2. * u)
    };
    let gather = ease((age - 0.075) / 0.38);
    let fold = ease((age - 0.27) / 0.58);
    let mut rest = if sit {
        self::sit(1.)
    } else if lie {
        loaf(1.)
    } else {
        // Both rest gestures can be explicitly disabled.
        let mut watch = stand();
        watch.pelvis.y -= 5.;
        watch.chest.y -= 4.;
        watch.head.y -= 3.;
        watch.head_roll = 0.065;
        watch.tail_lift -= 0.33;
        watch
    };
    rest.eye_open = p.eye_open;
    rest.look = p.look;
    rest.ear_pitch = p.ear_pitch;
    let source = *p;
    *p = source.lerp(&rest, fold);
    let shift = (std::f32::consts::PI * gather).sin();
    p.chest.z += 1.3 * shift;
    p.head.y -= 1.8 * shift;
    p.head_pitch += 0.045 * shift;
    p.tail_lift =
        source.tail_lift + (rest.tail_lift - source.tail_lift) * ease((age - 0.18) / 0.72);
    for i in 0..2 {
        let back = i + 2;
        let t = ease((age - 0.09 - i as f32 * 0.145) / 0.35);
        let lift = 4. * t * (1. - t);
        let side = if i == 0 { 1. } else { -1. };
        p.paws[back] = source.paws[back].lerp(rest.paws[back], t);
        p.paws[back].y += 3.2 * lift;
        p.pelvis.x -= side * 0.95 * lift;
        p.pelvis_roll += side * 0.04 * lift;
    }
    let land = (age - 0.71).max(0.);
    let give = (land * 14.).sin() * (-land * 8.).exp() * ease(land / 0.07);
    p.pelvis.y -= 1.25 * give;
    p.chest.y -= 0.55 * give;
}

/// Lying down (loaf) pose, transitioning from sit toward sleep.
pub fn loaf(side: f32) -> Pose {
    Pose {
        pelvis: vec3(0.0, 14.0, -15.5),
        chest: vec3(0.0, 15.0, 7.5),
        head: vec3(0.0, 30.0, 20.5),
        head_pitch: deg(-2.0),
        paws: [
            vec3(8.8, 0.0, 17.5),
            vec3(-8.8, 0.0, 17.5),
            vec3(11.2, 0.0, -10.0),
            vec3(-11.2, 0.0, -10.0),
        ],
        tail_lift: deg(-12.0),
        tail_curl_up: deg(8.0),
        tail_side: side * 1.25,
        tail_curl_side: side * 1.85,
        tail_wave: 0.03,
        ..Pose::default()
    }
}

/// Curled asleep pose with chin resting low and eyes closed.
pub fn sleep(side: f32) -> Pose {
    Pose {
        pelvis: vec3(5.0 * side, 13.0, -15.0),
        chest: vec3(-2.0 * side, 13.5, 5.5),
        head: vec3(4.0 * side, 16.5, 22.0),
        head_yaw: 0.55 * side,
        head_pitch: deg(-10.0),
        head_roll: 0.16 * side,
        ear_pitch: [deg(10.0); 2],
        paws: [
            vec3(9.0 * side, 0.0, 14.0),
            vec3(-8.0 * side, 0.0, 13.0),
            vec3(10.0 * side, 0.0, -10.0),
            vec3(-8.0 * side, 0.0, -10.0),
        ],
        tail_lift: deg(-12.0),
        tail_curl_up: deg(6.0),
        tail_side: side * 1.35,
        tail_curl_side: side * 2.05,
        eye_open: 0.0,
        ..Pose::default()
    }
}

/// Deep feline bow stretch: hips high, chest low, forepaws far forward.
pub fn stretch() -> Pose {
    Pose {
        pelvis: vec3(0.0, 35.5, -20.5),
        chest: vec3(0.0, 14.5, 16.0),
        head: vec3(0.0, 29.0, 29.5),
        head_pitch: deg(16.0),
        ear_pitch: [deg(14.0); 2],
        paws: [
            vec3(9.0, 0.0, 35.0),
            vec3(-9.0, 0.0, 35.0),
            vec3(10.0, 0.0, -20.5),
            vec3(-10.0, 0.0, -20.5),
        ],
        tail_lift: deg(76.0),
        tail_curl_up: deg(32.0),
        eye_happy: 1.0,
        ..Pose::default()
    }
}

/// Shift weight onto the extended front legs while the hind feet stay
/// under the raised pelvis. Keep the strike's contact, gaze and eyelids.
pub(crate) fn press_stretch(hit: &mut Pose, target: Vec3, extension: f32) {
    let mut bow = stretch();
    // Leave enough space for the pads under the round cheeks.
    bow.head.y += 4.5;
    bow.head.z -= 9.5;
    bow.chest.z -= 5.;
    bow.chest.y += 2.5;
    bow.head_pitch *= 0.62;
    bow.pelvis.z += 1.;
    bow.pelvis.y += 1.5;
    // The base rises with the hips. Let the tip follow in a soft hook.
    bow.tail_lift = deg(57.);
    bow.tail_curl_up = deg(95.);
    bow.paws[2..].copy_from_slice(&hit.paws[2..]);
    let reach = target.z.clamp(22., 46.);
    for (i, side) in [1., -1.].into_iter().enumerate() {
        bow.paws[i] = vec3(target.x.clamp(-24., 24.) + side * 5.5, 0., reach);
    }
    bow.look = hit.look;
    bow.eye_open = hit.eye_open;
    bow.eye_happy = hit.eye_happy;
    *hit = hit.lerp(&bow, extension);
}

/// Compact furball tucked tight for scroll-wheel rolling.
pub fn ball() -> Pose {
    Pose {
        pelvis: vec3(0.0, 20.0, -6.5),
        chest: vec3(0.0, 21.0, 6.5),
        head: vec3(0.0, 25.0, 9.0),
        head_pitch: deg(34.0),
        ear_pitch: [deg(86.0); 2],
        paws: [
            vec3(8.0, 12.0, 6.0),
            vec3(-8.0, 12.0, 6.0),
            vec3(8.0, 12.0, -6.0),
            vec3(-8.0, 12.0, -6.0),
        ],
        paw_curl: [0.9; 4],
        tail_lift: deg(-22.0),
        tail_curl_up: deg(32.0),
        tail_side: 1.45,
        tail_curl_side: 2.35,
        tail_wave: 0.0,
        eye_open: 0.0,
        shadow_scale: 0.85,
        shadow_alpha: 0.78,
        ..Pose::default()
    }
}

/// Roll the skeleton over its spine. Legs stay on the belly side in local
/// coordinates. Mirror the roll and the head turn together for a left landing.
pub fn fallen_toward(side: f32, phase: impl Fn(f32) -> f32) -> Pose {
    let kick = |i: f32| (phase(7.5) + i * 1.9).sin();
    Pose {
        root_roll: -side * deg(176.0),
        pelvis: vec3(0.0, 29.5, -14.5),
        chest: vec3(0.0, 29.5, 11.5),
        head: vec3(-side * 4.0, 25.0, 36.0),
        head_pitch: deg(24.0),
        head_yaw: side * deg(73.0),
        head_roll: side * (deg(70.0) + 0.07 * phase(2.8).sin()),
        ear_pitch: [deg(7.0); 2],
        ear_splay: [deg(8.0); 2],
        paws: [
            vec3(9.0, -4.0 + 2.5 * kick(0.5), 9.0 + 3.0 * kick(0.0)),
            vec3(-9.0, -4.0 + 2.5 * kick(1.5), 9.0 + 3.0 * kick(1.0)),
            vec3(10.0, -5.0 + 2.0 * kick(2.5), -16.0 + 3.0 * kick(2.0)),
            vec3(-10.0, -5.0 + 2.0 * kick(3.5), -16.0 + 3.0 * kick(3.0)),
        ],
        paw_curl: [0.55; 4],
        tail_lift: deg(14.0),
        tail_curl_up: deg(-20.0) + deg(4.0) * phase(2.4).sin(),
        tail_side: side * deg(-22.0),
        tail_curl_side: side * (deg(-18.0) + deg(14.0) * phase(2.1).cos()),
        tail_wave: 0.0,
        shadow_scale: 1.35,
        ..Pose::default()
    }
}

pub fn fallen(phase: impl Fn(f32) -> f32) -> Pose {
    fallen_toward(1.0, phase)
}

/// Cubic-Hermite foot cycle matching official walk & gallop dynamics:
/// linear stance pull back on ground, asymmetric snappy lift & paw curl during swing,
/// and subtle inward catwalk placement toward the centerline.
fn foot_cycle(
    phase: f32,
    offset: f32,
    duty: f32,
    half_stride: f32,
    lift_h: f32,
    base_x: f32,
    is_run: bool,
) -> (Vec3, f32) {
    let q = (phase - offset).rem_euclid(1.0);
    if q < duty {
        let u = q / duty;
        let z = half_stride * (1.0 - 2.0 * u);
        (vec3(base_x, 0.0, z), 0.0)
    } else {
        let u = (q - duty) / (1.0 - duty);
        let h = u * u * (3.0 - 2.0 * u);
        let z = half_stride * (-1.0 + 2.0 * h);
        let y = lift_h * (PI * u.powf(0.85)).sin().max(0.).powf(1.25);
        let curl = (if is_run { 0.9 } else { 0.8 }) * (PI * u.powf(0.7)).sin().powi(2);
        let x = base_x.signum() * (base_x.abs() - 1.4 * (PI * u).sin());
        (vec3(x, y, z), curl)
    }
}

/// Full lateral-sequence cat walk (`duty = 0.62`, phase-lagged spine wave,
/// gyroscopic head stabilization, curled inward-stepping paws, swaying tail).
pub fn walk(phase: f32, stride_scale: f32) -> Pose {
    let mut p = stand();
    let w = phase * TAU;
    p.pelvis = vec3(
        1.6 * (w - 0.31).cos(),
        27.4 + 1.3 * (2.0 * w - 0.62).cos(),
        -16.5,
    );
    p.pelvis_roll = deg(6.0) * (w - 0.31).cos();
    p.chest = vec3(
        1.4 * (w - 0.56).cos(),
        29.0 + 1.3 * (2.0 * w - 1.12).cos(),
        14.0,
    );
    p.chest_roll = deg(5.0) * (w - 0.56).cos();
    p.head = vec3(
        0.4 * (w - 0.6).cos(),
        52.0 + 1.2 * (2.0 * w - 1.28).cos(),
        24.5 + 0.8 * (2.0 * w - 0.3).cos(),
    );
    p.head_pitch = deg(3.0) + deg(2.2) * (2.0 * w - 0.2).cos();
    p.head_roll = -deg(2.0) * (w - 0.6).cos();
    p.ear_pitch = [
        deg(3.0) + deg(2.5) * (2.0 * w - 1.4).cos(),
        deg(3.0) + deg(2.5) * (2.0 * w - 1.6).cos(),
    ];
    p.tail_lift = deg(48.0) + deg(4.0) * (2.0 * w - 1.5).cos();
    p.tail_curl_up = deg(62.0) + deg(9.0) * (2.0 * w - 2.0).cos();
    p.tail_side = deg(12.0) * (w - 1.0).cos();
    p.tail_curl_side = deg(30.0) * (w - 1.6).cos();
    p.tail_wave = 0.05;

    let half_stride = 12.4 * stride_scale;
    // Lateral sequence: BL=0, FL=0.25, BR=0.50, FR=0.75
    for (i, off, lift, bx, bz) in [
        (0usize, 0.25f32, 10.5f32, 8.6f32, 17.0f32),
        (1, 0.75, 10.5, -8.6, 17.0),
        (2, 0.00, 9.0, 8.6, -17.0),
        (3, 0.50, 9.0, -8.6, -17.0),
    ] {
        let (rel, curl) = foot_cycle(phase, off, 0.62, half_stride, lift, bx, false);
        p.paws[i] = vec3(rel.x, rel.y, bz + rel.z);
        p.paw_curl[i] = curl;
    }
    p
}

/// Rotary feline gallop (`duty = 0.27`, `±9.5` spine accordion, double suspension bounce,
/// predator head lock, swept-back ears, streaming tail, and airborne shadow shrinkage).
pub fn gallop(phase: f32, stride_scale: f32) -> Pose {
    let mut p = stand();
    let w = phase * TAU;
    let air = 0.5 + 0.5 * (2.0 * w - 0.74).cos();
    p.pelvis = vec3(
        0.0,
        26.0 + 4.0 * air + 4.5 * (w - 0.86).cos(),
        -16.0 - 4.5 * (w - 0.36).cos(),
    );
    p.chest = vec3(
        0.0,
        27.0 + 4.0 * air + 4.0 * (w - 0.30).cos(),
        14.0 + 5.0 * (w - 0.36).cos(),
    );
    p.head = vec3(
        0.0,
        47.0 + 4.0 * air + 2.6 * (w - 0.36).cos(),
        27.0 + 5.0 * (w - 0.36).cos(),
    );
    p.head_pitch = deg(7.0) - deg(6.0) * (w - 0.42).cos();
    p.ear_pitch = [deg(18.0) + deg(7.0) * (w - 0.62).cos(); 2];
    p.ear_splay = [deg(6.0); 2];
    p.tail_lift = deg(20.0) + deg(13.0) * (w - 1.2).cos();
    p.tail_curl_up = deg(12.0) + deg(28.0) * (w - 1.9).cos();
    p.tail_wave = 0.10;
    p.shadow_scale = 1.0 - 0.10 * air;
    p.shadow_alpha = 1.0 - 0.15 * air;

    let half_stride = 20.0 * stride_scale;
    // Rotary gallop: BL=0, BR=0.07, FR=0.43, FL=0.51
    for (i, off, lift, bx, bz) in [
        (0usize, 0.51f32, 13.0f32, 8.6f32, 17.0f32),
        (1, 0.43, 13.0, -8.6, 17.0),
        (2, 0.00, 12.0, 8.6, -17.0),
        (3, 0.07, 12.0, -8.6, -17.0),
    ] {
        let (rel, curl) = foot_cycle(phase, off, 0.27, half_stride, lift, bx, true);
        p.paws[i] = vec3(rel.x, rel.y, bz + rel.z);
        p.paw_curl[i] = curl;
    }
    p
}

/// One hop of a pet that hops: the hind legs push off together, the forepaws
/// land first, and the hind legs swing up beside them for the next one.
pub fn hop(phase: f32, stride_scale: f32, run: bool) -> Pose {
    let mut p = stand();
    let w = phase * TAU;
    let power = if run { 1.0 } else { 0.62 };
    let air = (0.5 + 0.5 * (w - 1.35).cos()).powi(2) * power;
    let rear = (w - 0.6).cos() * power;
    let reach = (w - 0.3).cos() * power;
    p.pelvis += vec3(0.0, -2.5 + 13.0 * air - 3.2 * rear, -3.0 * reach);
    p.chest += vec3(0.0, -2.5 + 13.0 * air + 4.2 * rear, 3.5 * reach);
    p.head += vec3(0.0, -3.0 + 12.0 * air + 3.0 * rear, 2.0 + 3.0 * reach);
    p.head_pitch = deg(4.0) - deg(8.0) * rear;
    p.ear_pitch = [deg(12.0) + deg(16.0) * (w - 2.3).cos() * power; 2];
    p.tail_lift += deg(10.0) * (w - 1.4).cos() * power;
    p.squash = 1.0 + 0.05 * (w - 0.9).cos() * power;
    p.shadow_scale = 1.0 - 0.16 * air;
    p.shadow_alpha = 1.0 - 0.25 * air;

    let half_stride = if run { 17.0 } else { 9.5 } * stride_scale;
    for (i, off, duty, lift, bx, bz) in [
        (0usize, 0.40f32, 0.30f32, 12.0f32, 7.6f32, 17.0f32),
        (1, 0.42, 0.30, 12.0, -7.6, 17.0),
        (2, 0.62, 0.38, 14.0, 9.6, -15.0),
        (3, 0.62, 0.38, 14.0, -9.6, -15.0),
    ] {
        let (rel, curl) = foot_cycle(phase, off, duty, half_stride, lift * power.sqrt(), bx, run);
        p.paws[i] = vec3(rel.x, rel.y, bz + rel.z);
        p.paw_curl[i] = curl;
    }
    p
}

/// Piecewise cubic Hermite spline supporting explosive `"hit"` keyframes
/// (accelerating `2*slope` entry into impact, dead-stop `0` exit tangent).
pub(crate) fn hermite(keys: &[(f32, f32, bool)], t: f32) -> f32 {
    if t <= keys[0].0 {
        return keys[0].1;
    }
    for w in keys.windows(2) {
        let (t0, v0, hit0) = w[0];
        let (t1, v1, hit1) = w[1];
        if t <= t1 {
            let dt = (t1 - t0).max(1e-5);
            let u = (t - t0) / dt;
            let slope = (v1 - v0) / dt;
            let m0 = if hit0 { 0.0 } else { slope * 0.5 };
            let m1 = if hit1 { 2.0 * slope } else { slope * 0.5 };
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            return h00 * v0 + h10 * dt * m0 + h01 * v1 + h11 * dt * m1;
        }
    }
    keys.last().map_or(0.0, |k| k.1)
}

/// Normalized reach progress `0..1` of a paw slap at normalized clip time `u` (`0..1`).
pub fn tap_reach(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    if u < 0.24 {
        0.35 * (u / 0.24)
    } else if u < 0.40 {
        let k = (u - 0.24) / 0.16;
        0.35 + 0.65 * k * k
    } else if u < 0.68 {
        1.0
    } else {
        1.0 - ((u - 0.68) / 0.32).clamp(0.0, 1.0)
    }
}

/// Full-body energetic paw slap aimed directly at `target` (in cat-local `(left, 0, fwd)` space):
/// - `mask`: bit 0 = left forepaw (FL), bit 1 = right forepaw (FR), `0b11` = both paws pounce.
/// - `u`: normalized clip time in `0..1` (hit lands explosively at `u = 0.40`).
pub fn paw_slap(mask: u8, u: f32, target: Vec3) -> Pose {
    let mut p = stand();
    let t = u.clamp(0.0, 1.0);
    let t_ear = (t - 0.03).clamp(0.0, 1.0);
    let t_tail = (t - 0.07).clamp(0.0, 1.0);

    // Clamp target within natural cat reach so the arm never disconnects.
    let aim = vec3(target.x.clamp(-24.0, 24.0), 0.0, target.z.clamp(22.0, 46.0));
    let both = (mask & 0b11) == 0b11;

    if both {
        // Two-paw pounce: quick crouch (0.07) -> high rear (0.27) -> slam onto dot (0.40)!
        p.pelvis.y = hermite(
            &[
                (0.0, 28.0, false),
                (0.09, 21.0, false),
                (0.27, 23.0, false),
                (0.40, 24.0, true),
                (0.58, 24.5, false),
                (1.0, 28.0, false),
            ],
            t,
        );
        p.pelvis.z = hermite(
            &[
                (0.0, -16.5, false),
                (0.27, -20.0, false),
                (0.40, -12.0, true),
                (0.58, -12.5, false),
                (1.0, -16.5, false),
            ],
            t,
        );
        p.chest.y = hermite(
            &[
                (0.0, 29.5, false),
                (0.09, 25.0, false),
                (0.27, 42.0, false),
                (0.40, 19.5, true),
                (0.58, 19.0, false),
                (0.78, 27.5, false),
                (1.0, 29.5, false),
            ],
            t,
        );
        p.chest.z = hermite(
            &[
                (0.0, 14.0, false),
                (0.27, 5.0, false),
                (0.40, 20.0, true),
                (0.58, 19.5, false),
                (1.0, 14.0, false),
            ],
            t,
        );
        p.head.y = hermite(
            &[
                (0.0, 53.0, false),
                (0.09, 47.0, false),
                (0.27, 63.0, false),
                (0.40, 38.0, true),
                (0.58, 37.5, false),
                (0.78, 50.0, false),
                (1.0, 53.0, false),
            ],
            t,
        );
        p.head.z = hermite(
            &[
                (0.0, 23.0, false),
                (0.27, 13.0, false),
                (0.40, 28.0, true),
                (0.58, 27.5, false),
                (1.0, 23.0, false),
            ],
            t,
        );
        p.head_pitch = hermite(
            &[
                (0.0, 0.0, false),
                (0.27, deg(-12.0), false),
                (0.40, deg(18.0), true),
                (0.58, deg(18.0), false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.eye_open = hermite(
            &[
                (0.0, 1.0, false),
                (0.27, 1.14, false),
                (0.40, 0.96, true),
                (1.0, 1.0, false),
            ],
            t,
        );
        p.squash = hermite(
            &[
                (0.0, 1.0, false),
                (0.09, 0.94, false),
                (0.27, 1.08, false),
                (0.40, 0.89, true),
                (0.58, 0.93, false),
                (1.0, 1.0, false),
            ],
            t,
        );
        p.look = vec2(0.0, -0.35);

        for (i, sx) in [(0usize, 1.0f32), (1, -1.0)] {
            let hit_x = aim.x + sx * 6.0;
            p.paws[i].x = hermite(
                &[
                    (0.0, sx * 10.0, false),
                    (0.27, sx * 18.0, false),
                    (0.40, hit_x, true),
                    (0.58, hit_x, false),
                    (0.80, sx * 9.5, false),
                    (1.0, sx * 10.0, false),
                ],
                t,
            );
            p.paws[i].y = hermite(
                &[
                    (0.0, 0.0, false),
                    (0.09, 2.0, false),
                    (0.27, 50.0, false),
                    (0.40, 0.0, true),
                    (0.58, 0.0, false),
                    (0.78, 5.0, false),
                    (1.0, 0.0, false),
                ],
                t,
            );
            p.paws[i].z = hermite(
                &[
                    (0.0, 17.0, false),
                    (0.27, 16.0, false),
                    (0.40, aim.z, true),
                    (0.58, aim.z, false),
                    (0.80, 21.0, false),
                    (1.0, 17.0, false),
                ],
                t,
            );
            p.paw_curl[i] = hermite(
                &[
                    (0.0, 0.0, false),
                    (0.27, 0.35, false),
                    (0.40, 0.0, true),
                    (1.0, 0.0, false),
                ],
                t,
            );
        }
    } else {
        // Single-paw explosive windup & slam!
        // sx = +1 for Left paw (index 0), -1 for Right paw (index 1).
        let idx = usize::from((mask & 0b01) == 0);
        let sx = if idx == 0 { 1.0f32 } else { -1.0 };

        let twist = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(24.0) * sx, false),
                (0.40, deg(-6.0) * sx, true),
                (0.55, deg(-8.0) * sx, false),
                (0.76, deg(-2.0) * sx, false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.root_yaw = twist;
        p.pelvis.y = hermite(
            &[
                (0.0, 28.0, false),
                (0.24, 21.0, false),
                (0.40, 25.5, true),
                (0.55, 25.0, false),
                (0.76, 27.5, false),
                (1.0, 28.0, false),
            ],
            t,
        );
        p.pelvis.z = hermite(
            &[
                (0.0, -16.5, false),
                (0.24, -19.0, false),
                (0.40, -13.0, true),
                (0.55, -13.5, false),
                (0.76, -16.0, false),
                (1.0, -16.5, false),
            ],
            t,
        );

        p.chest.x = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, -4.0 * sx, false),
                (0.40, 2.5 * sx + aim.x * 0.2, true),
                (0.55, 2.0 * sx + aim.x * 0.18, false),
                (0.76, 0.4 * sx, false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.chest.y = hermite(
            &[
                (0.0, 29.5, false),
                (0.24, 36.5, false),
                (0.40, 20.5, true),
                (0.55, 19.6, false),
                (0.76, 27.5, false),
                (1.0, 29.5, false),
            ],
            t,
        );
        p.chest.z = hermite(
            &[
                (0.0, 14.0, false),
                (0.24, 7.0, false),
                (0.40, 18.5, true),
                (0.55, 18.0, false),
                (0.76, 15.0, false),
                (1.0, 14.0, false),
            ],
            t,
        );
        p.chest_roll = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(10.0) * sx, false),
                (0.40, deg(-7.0) * sx, true),
                (0.55, deg(-6.0) * sx, false),
                (1.0, 0.0, false),
            ],
            t,
        );

        p.head.x = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, -9.0 * sx, false),
                (0.40, 3.0 * sx + aim.x * 0.15, true),
                (0.55, 2.5 * sx + aim.x * 0.15, false),
                (0.76, 0.5 * sx, false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.head.y = hermite(
            &[
                (0.0, 53.0, false),
                (0.24, 57.5, false),
                (0.40, 39.0, true),
                (0.55, 38.0, false),
                (0.76, 50.0, false),
                (1.0, 53.0, false),
            ],
            t,
        );
        p.head.z = hermite(
            &[
                (0.0, 23.0, false),
                (0.24, 14.0, false),
                (0.40, 26.0, true),
                (0.55, 25.5, false),
                (0.76, 23.5, false),
                (1.0, 23.0, false),
            ],
            t,
        );
        p.head_pitch = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(-8.0), false),
                (0.40, deg(16.0), true),
                (0.55, deg(18.0), false),
                (0.76, deg(4.0), false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.head_roll = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(-16.0) * sx, false),
                (0.40, deg(6.0) * sx, true),
                (0.55, deg(5.0) * sx, false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.head_yaw = -twist * 0.72;
        p.look = vec2((-twist * 1.1).clamp(-0.8, 0.8), -0.35);
        p.squash = hermite(
            &[
                (0.0, 1.0, false),
                (0.24, 1.04, false),
                (0.40, 0.91, true),
                (0.55, 0.94, false),
                (0.76, 1.01, false),
                (1.0, 1.0, false),
            ],
            t,
        );

        p.paws[idx].x = hermite(
            &[
                (0.0, 10.0 * sx, false),
                (0.24, 25.0 * sx, false),
                (0.40, aim.x, true),
                (0.55, aim.x, false),
                (0.76, 8.5 * sx, false),
                (1.0, 10.0 * sx, false),
            ],
            t,
        );
        p.paws[idx].y = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, 46.0, false),
                (0.40, 0.0, true),
                (0.55, 0.0, false),
                (1.0, 0.0, false),
            ],
            t,
        );
        p.paws[idx].z = hermite(
            &[
                (0.0, 17.0, false),
                (0.24, 19.0, false),
                (0.40, aim.z, true),
                (0.55, aim.z, false),
                (0.76, 22.0, false),
                (1.0, 17.0, false),
            ],
            t,
        );
        p.paw_curl[idx] = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, 0.25, false),
                (0.40, 0.0, true),
                (1.0, 0.0, false),
            ],
            t,
        );

        // Counter-whip tail!
        p.tail_side = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(-12.0) * sx, false),
                (0.40, deg(8.0) * sx, true),
                (1.0, 0.0, false),
            ],
            t_tail,
        );
        p.tail_curl_side = hermite(
            &[
                (0.0, 0.0, false),
                (0.24, deg(-26.0) * sx, false),
                (0.40, deg(14.0) * sx, true),
                (1.0, 0.0, false),
            ],
            t_tail,
        );
    }

    // Phase-lagged aggressive ear pin & tail pop at impact!
    let ep = hermite(
        &[
            (0.0, 0.0, false),
            (0.24, deg(4.0), false),
            (0.40, deg(26.0), true),
            (0.55, deg(22.0), false),
            (0.80, deg(4.0), false),
            (1.0, 0.0, false),
        ],
        t_ear,
    );
    let es = hermite(
        &[
            (0.0, 0.0, false),
            (0.40, deg(8.0), true),
            (0.60, deg(6.0), false),
            (1.0, 0.0, false),
        ],
        t_ear,
    );
    p.ear_pitch = [ep, ep];
    p.ear_splay = [es, es];
    p.tail_lift = hermite(
        &[
            (0.0, deg(50.0), false),
            (0.24, deg(38.0), false),
            (0.40, deg(64.0), true),
            (0.62, deg(58.0), false),
            (1.0, deg(50.0), false),
        ],
        t_tail,
    );
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pose_channels_are_distinct_and_in_order() {
        let mut p = Pose::zeroed();
        for (i, joint) in p.joints_mut().into_iter().enumerate() {
            *joint = (i + 1) as f32;
        }
        assert_eq!(p.joints(), std::array::from_fn(|i| (i + 1) as f32));
        assert_eq!(p.head, vec3(13., 14., 15.));
        assert_eq!(p.shadow_alpha, JOINTS as f32);
        assert_eq!(
            p.lerp(&Pose::zeroed(), 0.5).plus(&p).joints(),
            p.joints().map(|v| v * 1.5)
        );
    }
    #[test]
    fn gait_cycles_are_finite_and_grounded() {
        for gait in [walk, gallop] {
            for i in -100..1000 {
                let phase = i as f32 / 1000.;
                let p = gait(phase, 1.);
                let next = gait(phase + 1., 1.);
                assert!(p.joints().iter().all(|v| v.is_finite()));
                assert!(p.paws.iter().all(|paw| paw.y >= 0.));
                for (a, b) in p.joints().into_iter().zip(next.joints()) {
                    assert!((a - b).abs() < 0.0001);
                }
            }
        }
    }
    #[test]
    fn slap_reaches_target_and_clamps_distance() {
        let target = vec3(-4., 0., 35.);
        for i in 0..2 {
            let p = paw_slap(1 << i, 0.4, target);
            assert_eq!(p.paws[i], target);
            assert_eq!(p.paws[1 - i], stand().paws[1 - i]);
        }
        let p = paw_slap(3, 0.4, vec3(0., 0., 900.));
        assert_eq!(p.paws[0], vec3(6., 0., 46.));
        assert_eq!(p.paws[1], vec3(-6., 0., 46.));
    }
    #[test]
    fn joint_springs_converge_and_hold() {
        let mut b = Body::new(stand());
        let goal = sleep(1.);
        b.kick(|p| p.head.x = 6.);
        for _ in 0..150 {
            b.toward(&goal, 1., 1. / 60.);
        }
        for (a, b) in b.pose.joints().into_iter().zip(goal.joints()) {
            assert!((a - b).abs() < 0.001);
        }
        b.hold(stand());
        b.toward(&stand(), 1., 1. / 60.);
        assert_eq!(b.pose, stand());
    }
}
