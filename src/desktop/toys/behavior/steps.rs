// SPDX-License-Identifier: AGPL-3.0-only
//! One continuous frame of a primitive. Only the composition pass below
//! the dispatcher turns a foot position and paw request into a rendered pose.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Tick<'a> {
    pub dt: f32,
    pub ground: Vec2,
    pub points: f32,
    pub board: Board<'a>,
    pub mouse: Vec2,
    pub cfg: &'a Settings,
    pub r: f32,
}

impl Tick<'_> {
    // Account for the ball's coast after release without hiding the cursor.
    fn coast_distance(self) -> f32 {
        0.67 * self.r.max(self.points * 0.10) + 4.
    }
    fn handoff(self, p: Vec2) -> Vec2 {
        let Self {
            r, mouse, board, ..
        } = self;
        // Leave the tip visible, with the nearest side of the ball
        // immediately beside it. Aim inward when the mouse is at a wall.
        let mut side = (p - mouse).normalize_or_zero();
        if side == Vec2::ZERO {
            side = vec2(-1., 0.);
        }
        let distance = 1.25 * r + 2. + self.coast_distance();
        let candidate = board.limit(mouse + side * distance, r + 3.);
        if (candidate - mouse).length() >= distance - 0.2 {
            candidate
        } else {
            let open = (board.limit(mouse, distance + r + 3.) - mouse).normalize_or_zero();
            board.limit(mouse + open * distance, r + 3.)
        }
    }
    fn chalk_scoop(self, ball: Vec2) -> Option<(Vec2, Vec2)> {
        let Self {
            board,
            ground,
            points,
            r,
            ..
        } = self;
        let fits = |p: Vec2| (board.stance(p, points) - p).length_squared() < 0.01;
        board.ink.scoop(ground, floor(ball, r), r, points, |p, d| {
            fits(p)
                && fits(p + d)
                && (board.limit(ball + d, r + 2.) - (ball + d)).length_squared() < 0.01
        })
    }

    fn stand(self, area: Board, p: Vec2, dir: Vec2) -> Vec2 {
        let Self { r, points, .. } = self;
        let yaw = dir.x.atan2(dir.y / GROUND_Y);
        area.stance(
            p + crate::yarn::stance(yaw, r, points, smooth(-yaw.cos())),
            points,
        )
    }
}

pub(super) struct Drive {
    pub at: Vec2,
    pub aim: Vec2,
    pub running: bool,
    pub paw: f32,
    pub paw_mask: u8,
    pub hug: f32,
    pub tilt: Vec2,
    pub weight: f32,
    pub bubble: f32,
    pub next: Option<Phase>,
}

impl Drive {
    pub fn new(t: Tick, ball: Vec2) -> Self {
        Self {
            at: t.ground,
            aim: ball + vec2(0., t.r * 0.9) - t.ground,
            running: false,
            paw: 0.,
            paw_mask: 3,
            hug: 0.,
            tilt: Vec2::ZERO,
            weight: 1.,
            bubble: 0.,
            next: None,
        }
    }
}

pub(super) fn advance(from: Vec2, to: Vec2, budget: f32) -> Vec2 {
    let delta = to - from;
    from + delta * (budget / delta.length().max(budget).max(0.001))
}

mod attention;
mod ball;
mod hunt;
mod movement;

impl World {
    pub(super) fn execute(&mut self, tick: Tick, rally: bool) -> Option<Drive> {
        let mut drive = Drive::new(tick, self.balls[self.which].pos);
        match self.phase {
            Phase::Notice | Phase::Align => self.notice(tick, &mut drive),
            Phase::Turn => self.turn_to_toy(tick, &mut drive),
            Phase::Flight => self.flight(tick, &mut drive),
            Phase::Track | Phase::Approach => self.approach(tick, &mut drive),
            Phase::Hook => self.hook(tick, &mut drive),
            Phase::Retreat => self.retreat(tick, &mut drive),
            Phase::Stalk => self.stalk(tick, &mut drive),
            Phase::Spring => self.spring(tick, &mut drive),
            Phase::Catch => self.hold_ball(tick, &mut drive),
            Phase::Swat | Phase::Toss => self.bat(tick, &mut drive),
            Phase::Reconsider => self.withdraw(tick, &mut drive),
            Phase::Reach => self.reach(tick, &mut drive),
            Phase::Carry
                if self.solo.game == Some(Game::Push)
                    && !tick
                        .board
                        .ink
                        .clear(tick.ground, floor(self.balls[self.which].pos, tick.r)) =>
            {
                // The feet must stop at the edge. Let the unrestrained
                // toy coast, then see whether it is still within reach.
                self.release_point = self.balls[self.which].pos;
                drive.aim = self.dir;
                drive.paw = 1.;
                drive.next = Some(Phase::Release);
            }
            Phase::Carry if rally || self.solo.rally.legs > 0 => self.roll(tick, &mut drive),
            Phase::Carry => self.carry(tick, &mut drive),
            Phase::Release => self.release(tick, &mut drive),
            Phase::Watch => self.watch(tick, &mut drive),
            Phase::Study => self.study(tick, &mut drive),
            Phase::Offer => self.offer(tick, &mut drive),
            Phase::Finish => self.finish(tick, &mut drive),
            Phase::Rest | Phase::Search | Phase::Next | Phase::Arrive => return None,
        }

        Some(drive)
    }
}

/// The landing stays immutable even if another action becomes more
/// attractive while airborne. Both a chase and a lure use this sampler.
pub(super) fn transit(
    portal: &mut Option<Portal>,
    flight: &mut Option<Pounce>,
    from: Vec2,
    to: Vec2,
    time: f32,
    duration: f32,
    brake: f32,
    n: f32,
) -> (Vec2, bool) {
    let (feet, done) = if let Some(opening) = portal {
        let ground = opening.toy_step(time, to, n);
        (ground.unwrap_or(to), ground.is_none())
    } else {
        let (jump, at, landed) = Pounce::for_toy(from, to, time, duration, brake);
        *flight = Some(jump);
        (at, landed)
    };
    if done {
        *portal = None;
        *flight = None;
    }
    (feet, done)
}
