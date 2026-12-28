// SPDX-License-Identifier: AGPL-3.0-only
//! Four adjacent rays of a non-degenerate swept segment. Keep the order
//! of the scalar operations, including both depth roots and rounding.
use super::{Sample, V};
use std::arch::x86_64::*;

#[inline]
#[target_feature(enable = "sse2")]
fn choose(mask: __m128, yes: __m128, no: __m128) -> __m128 {
    _mm_or_ps(_mm_and_ps(mask, yes), _mm_andnot_ps(mask, no))
}

#[allow(clippy::too_many_arguments)]
#[target_feature(enable = "sse2")]
pub(super) fn sweep(
    groups: &mut [[Sample; 4]],
    start: usize,
    ox: f32,
    inv: f32,
    a: V,
    ra: f32,
    delta: V,
    dr: f32,
    y: f32,
    l2: f32,
    c: f32,
    il: f32,
    tilt: f32,
    slope: f32,
    k: f32,
) {
    let zero = _mm_setzero_ps();
    let one = _mm_set1_ps(1.);
    let two = _mm_set1_ps(2.);
    let limit = _mm_set1_ps(9.6);
    let yy = _mm_set1_ps(y * y);
    let dy = _mm_set1_ps(y * delta.y);
    let dx = _mm_set1_ps(delta.x);
    let dz = _mm_set1_ps(delta.z);
    let l2 = _mm_set1_ps(l2);
    let il = _mm_set1_ps(il);
    let tilt = _mm_set1_ps(tilt);
    let slope = _mm_set1_ps(slope);
    let az = _mm_set1_ps(a.z);
    let c = _mm_set1_ps(c);
    let rr = _mm_set1_ps(ra * ra);
    let rd = _mm_set1_ps(ra * dr);
    let ra = _mm_set1_ps(ra);
    let dr = _mm_set1_ps(dr);
    let k = _mm_set1_ps(k);
    let origin = _mm_set1_ps(ox);
    let off = _mm_set1_ps(a.x);
    let inv = _mm_set1_ps(inv);
    let mut ix = _mm_add_ps(_mm_set1_ps(start as f32), _mm_setr_ps(0., 1., 2., 3.));
    for samples in groups {
        let x = _mm_sub_ps(_mm_mul_ps(_mm_sub_ps(ix, origin), inv), off);
        ix = _mm_add_ps(ix, _mm_set1_ps(4.));
        let p2 = _mm_add_ps(_mm_mul_ps(x, x), yy);
        let dot = _mm_add_ps(_mm_mul_ps(x, dx), dy);
        let cross = _mm_sub_ps(_mm_mul_ps(p2, l2), _mm_mul_ps(dot, dot));
        let root = _mm_sqrt_ps(_mm_max_ps(cross, zero));
        let t = _mm_mul_ps(_mm_add_ps(dot, _mm_mul_ps(tilt, root)), il);
        let t = _mm_max_ps(zero, _mm_min_ps(one, t));
        let dsq = _mm_add_ps(
            p2,
            _mm_mul_ps(t, _mm_sub_ps(_mm_mul_ps(l2, t), _mm_mul_ps(two, dot))),
        );
        let d = _mm_sub_ps(
            _mm_sub_ps(_mm_sqrt_ps(_mm_max_ps(dsq, zero)), ra),
            _mm_mul_ps(dr, t),
        );
        let valid = _mm_cmple_ps(d, limit);
        if _mm_movemask_ps(valid) == 0 {
            continue;
        }
        let inside = _mm_cmple_ps(d, zero);
        let mut z = _mm_add_ps(az, _mm_mul_ps(dz, t));
        if _mm_movemask_ps(inside) != 0 {
            let base = _mm_sub_ps(rr, p2);
            let bb = _mm_add_ps(dot, rd);
            let mid = _mm_div_ps(bb, c);
            let h2 = _mm_max_ps(_mm_add_ps(base, _mm_mul_ps(mid, bb)), zero);
            let u = _mm_add_ps(mid, _mm_mul_ps(slope, _mm_sqrt_ps(h2)));
            let u = _mm_max_ps(zero, _mm_min_ps(one, u));
            let q = _mm_add_ps(
                base,
                _mm_mul_ps(u, _mm_sub_ps(_mm_mul_ps(two, bb), _mm_mul_ps(u, c))),
            );
            let front = _mm_add_ps(
                _mm_add_ps(az, _mm_mul_ps(dz, u)),
                _mm_sqrt_ps(_mm_max_ps(q, zero)),
            );
            z = choose(inside, front, z);
        }
        // SAFETY: a repr(C) Sample consists of two f32 values with no
        // padding. A group is four such samples, and both types admit
        // every bit pattern. Transmute by value, not by aligned reference.
        let [lo, hi] = unsafe { std::mem::transmute::<[Sample; 4], [__m128; 2]>(*samples) };
        let sd = _mm_shuffle_ps::<0x88>(lo, hi);
        let sz = _mm_shuffle_ps::<0xdd>(lo, hi);
        let nearer = _mm_and_ps(_mm_cmpgt_ps(sd, zero), _mm_cmplt_ps(d, sd));
        let top = choose(nearer, z, choose(inside, _mm_max_ps(sz, z), sz));
        let abs = _mm_andnot_ps(_mm_set1_ps(-0.), _mm_sub_ps(sd, d));
        let h = _mm_max_ps(_mm_sub_ps(k, abs), zero);
        let correction = _mm_div_ps(_mm_mul_ps(_mm_mul_ps(_mm_set1_ps(0.25), h), h), k);
        let distance = choose(valid, _mm_sub_ps(_mm_min_ps(sd, d), correction), sd);
        let depth = choose(valid, top, sz);
        let pairs = [
            _mm_unpacklo_ps(distance, depth),
            _mm_unpackhi_ps(distance, depth),
        ];
        // SAFETY: inverse of the conversion above.
        *samples = unsafe { std::mem::transmute::<[__m128; 2], [Sample; 4]>(pairs) };
    }
}
