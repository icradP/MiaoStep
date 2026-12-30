// SPDX-License-Identifier: AGPL-3.0-only
//! Suppress the two strokes at a shared boundary without changing either
//! sprite. The desktop, toy previews and cursor use the same compositor.
use super::{Design, Pointer, Vec2, rim_width, surface, vec3};
use crate::{desktop::appearance::fade, model::Renderer, raster::clamp};

impl Pointer {
    // Invalidate a resting sphere only when another rim comes into
    // contact, moves along it, or separates. Keep the cached art otherwise.
    pub(crate) fn contacts(
        &mut self,
        (center, radius): (Vec2, f32),
        scale: f32,
        others: impl Iterator<Item = (Vec2, f32)>,
    ) {
        let mut count = 0;
        for (p, r) in others {
            let offset = (p - center) * scale;
            let reach = (radius + r) * scale + rim_width(radius * scale) + rim_width(r * scale);
            if offset.length_squared() >= reach * reach {
                continue;
            }
            let neighbor = (offset, r * scale);
            if self.neighbors.get(count) != Some(&neighbor) {
                self.neighbors.truncate(count);
                self.neighbors.push(neighbor);
                self.cached = None;
            }
            count += 1;
        }
        if self.neighbors.len() != count {
            self.neighbors.truncate(count);
            self.cached = None;
        }
    }
}

pub(crate) struct Contact<'a> {
    pub render: &'a Renderer,
    pub size: usize,
    pub opacity: u8,
    pub art: &'a Pointer,
    pub model: &'a Design,
    pub radius: f32,
}

impl Contact<'_> {
    pub fn extent(&self) -> f32 {
        self.radius + rim_width(self.radius) + 0.5
    }

    pub fn composite(&self, at: usize, cat: u32, ball: u32, q: Vec2, front: f32) -> u32 {
        let r = self.radius;
        let d = q.length();
        let coverage = clamp(r + 0.5 - d);
        // Reveal the toy under the actual coat contour, keeping painted
        // white markings intact. Only the part over the disk loses its ink.
        let mut fur = cat;
        if coverage > 0.
            && let Some(mut fill) = self.render.contact_fill(at, self.size)
        {
            fade(std::slice::from_mut(&mut fill), self.opacity);
            let a = cat.to_be_bytes();
            let b = fill.to_be_bytes();
            let k = coverage * self.model.opacity as f32 * 0.01;
            fur = u32::from_be_bytes(std::array::from_fn(|i| {
                (a[i] as f32 + (b[i] as f32 - a[i] as f32) * k).round() as u8
            }));
        }
        if front <= 0. || coverage == 0. || fur == 0 {
            return fur;
        }
        // The ball's exterior rim is already in its own layer. Within
        // the coat, sample just the sphere material at its true radius.
        let paint = if d > r - rim_width(r) {
            let xy = q / d.max(r);
            let z = (1. - xy.length_squared()).max(0.).sqrt();
            let mut c = 0xff000000
                | surface(
                    self.model,
                    &self.art.map,
                    self.art.orientation,
                    vec3(xy.x, xy.y, z),
                    r,
                );
            if self.art.ambient.active() {
                let shader = self.art.ambient.shader();
                if let Some(pt) = crate::desktop::light::Surface::sphere(xy, self.art.lift) {
                    c = shader.surface(c, pt);
                }
            }
            fade(std::slice::from_mut(&mut c), self.model.opacity);
            c
        } else {
            ball
        };
        in_front(fur, paint, front * coverage)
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

    #[test]
    fn shared_contour_uses_fur_coverage_and_leaves_the_exterior_intact() {
        let cat = crate::cat::parse(include_str!("../../cats/01-Black.json")).unwrap();
        let mut render = Renderer::live_preview();
        let model = Design::default();
        let mut art = Pointer::default();
        art.set_model(&model);
        for size in [80, 154, 330] {
            let original = render.draw(&cat, &crate::pose::stand(), 1., 0., 0., size, true, false);
            let contact = Contact {
                render: &render,
                size,
                opacity: 100,
                art: &art,
                model: &model,
                radius: 20.,
            };
            let mut edges = 0;
            for (at, &pixel) in original.iter().enumerate() {
                if pixel == 0 {
                    continue;
                }
                let outside =
                    contact.composite(at, pixel, 0xfffff9df, crate::pose::vec2(1., 0.) * 21., 1.);
                assert_eq!(outside, pixel);
                let inside = contact.composite(at, pixel, 0xfffff9df, Vec2::ZERO, 0.);
                if let Some(fill) = render.contact_fill(at, size) {
                    assert_eq!(inside, fill);
                    if fill == 0 && pixel >> 24 > 64 {
                        edges += 1;
                    }
                } else {
                    assert_eq!(inside, pixel);
                }
            }
            assert!(edges > 10);
        }
    }

    #[test]
    fn foreground_ball_uses_its_material_without_the_rim() {
        let render = Renderer::new();
        let model = Design::default().preset(super::super::Style::Star);
        let mut art = Pointer::default();
        art.set_model(&model);
        let contact = Contact {
            render: &render,
            size: 200,
            opacity: 100,
            art: &art,
            model: &model,
            radius: 20.,
        };
        let q = crate::pose::vec2(1., 0.) * 19.5;
        let xy = q / 20.;
        let z = (1. - xy.length_squared()).sqrt();
        let material = surface(&model, &art.map, art.orientation, vec3(xy.x, xy.y, z), 20.);
        let white = 0xfffff9df;
        assert_eq!(
            contact.composite(0, 0xff111111, white, q, 1.),
            0xff000000 | material
        );
        assert_eq!(contact.composite(0, 0xff111111, white, q, 0.), 0xff111111);
    }

    #[test]
    fn touching_toy_rims_change_only_at_the_join_and_recover_after_separation() {
        let model = Design::default().preset(super::super::Style::Star);
        let mut art = Pointer::default();
        art.set_model(&model);
        art.raster_on_floor(&model, 30., Some(0.));
        let original = art.pixels.clone();
        let row = art.side / 2;
        let center = row * art.side + row;
        let other = (crate::pose::vec2(1., 0.) * 50., 20.);
        let repaint = |art: &mut Pointer, neighbor| {
            art.contacts((Vec2::ZERO, 30.), 1., std::iter::once(neighbor));
            art.raster_on_floor(&model, 30., Some(0.));
        };
        repaint(&mut art, other);
        assert_ne!(art.pixels[center + 30], original[center + 30]);
        assert_eq!(art.pixels[center - 31], original[center - 31]);
        let revision = art.revision;
        repaint(&mut art, other);
        assert_eq!(art.revision, revision);
        repaint(&mut art, (crate::pose::vec2(1., 0.) * 80., 20.));
        assert!(art.pixels == original);
    }
}
