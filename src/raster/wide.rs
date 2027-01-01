// SPDX-License-Identifier: AGPL-3.0-only
//! Adjacent rays of a non-degenerate swept segment. Keep both widths in
//! the scalar operation order, including the depth roots and rounding.
use super::{Sample, V};
use std::arch::x86_64::{__m128, __m256};

mod sse2 {
    use std::arch::x86_64::*;
    pub(super) use std::arch::x86_64::{
        _mm_add_ps as add, _mm_and_ps as and, _mm_andnot_ps as and_not, _mm_cmpgt_ps as gt,
        _mm_cmple_ps as le, _mm_cmplt_ps as lt, _mm_div_ps as div, _mm_max_ps as max,
        _mm_min_ps as min, _mm_movemask_ps as mask, _mm_mul_ps as mul, _mm_set1_ps as splat,
        _mm_shuffle_ps as shuffle, _mm_sqrt_ps as sqrt, _mm_sub_ps as sub,
        _mm_unpackhi_ps as unpack_hi, _mm_unpacklo_ps as unpack_lo,
    };

    #[inline]
    #[target_feature(enable = "sse2")]
    pub(super) fn offsets() -> __m128 {
        _mm_setr_ps(0., 1., 2., 3.)
    }
    #[inline]
    #[target_feature(enable = "sse2")]
    pub(super) fn choose(mask: __m128, yes: __m128, no: __m128) -> __m128 {
        _mm_or_ps(_mm_and_ps(mask, yes), _mm_andnot_ps(mask, no))
    }
}

mod avx {
    use std::arch::x86_64::*;
    pub(super) use std::arch::x86_64::{
        _mm256_add_ps as add, _mm256_and_ps as and, _mm256_andnot_ps as and_not,
        _mm256_div_ps as div, _mm256_max_ps as max, _mm256_min_ps as min,
        _mm256_movemask_ps as mask, _mm256_mul_ps as mul, _mm256_set1_ps as splat,
        _mm256_shuffle_ps as shuffle, _mm256_sqrt_ps as sqrt, _mm256_sub_ps as sub,
        _mm256_unpackhi_ps as unpack_hi, _mm256_unpacklo_ps as unpack_lo,
    };

    // AVX shuffle and unpack operate on separate 128-bit halves.
    // Order the ray positions like the deinterleaved distance and depth
    // vectors so the final two unpack operations restore pixel order.
    #[inline]
    #[target_feature(enable = "avx")]
    pub(super) fn offsets() -> __m256 {
        _mm256_setr_ps(0., 1., 4., 5., 2., 3., 6., 7.)
    }
    #[inline]
    #[target_feature(enable = "avx")]
    pub(super) fn choose(mask: __m256, yes: __m256, no: __m256) -> __m256 {
        _mm256_blendv_ps(no, yes, mask)
    }
    #[inline]
    #[target_feature(enable = "avx")]
    pub(super) fn le(a: __m256, b: __m256) -> __m256 {
        _mm256_cmp_ps::<_CMP_LE_OQ>(a, b)
    }
    #[inline]
    #[target_feature(enable = "avx")]
    pub(super) fn lt(a: __m256, b: __m256) -> __m256 {
        _mm256_cmp_ps::<_CMP_LT_OQ>(a, b)
    }
    #[inline]
    #[target_feature(enable = "avx")]
    pub(super) fn gt(a: __m256, b: __m256) -> __m256 {
        _mm256_cmp_ps::<_CMP_GT_OQ>(a, b)
    }
}

macro_rules! kernel {
    ($name:ident, $feature:literal, $ops:ident, $vec:ty, $lanes:literal) => {
        #[allow(clippy::too_many_arguments)]
        #[target_feature(enable = $feature)]
        pub(super) fn $name(
            groups: &mut [[Sample; $lanes]],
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
            use $ops::*;
            let zero = splat(0.);
            let one = splat(1.);
            let two = splat(2.);
            let limit = splat(9.6);
            let yy = splat(y * y);
            let dy = splat(y * delta.y);
            let dx = splat(delta.x);
            let dz = splat(delta.z);
            let l2 = splat(l2);
            let il = splat(il);
            let tilt = splat(tilt);
            let slope = splat(slope);
            let az = splat(a.z);
            let c = splat(c);
            let rr = splat(ra * ra);
            let rd = splat(ra * dr);
            let ra = splat(ra);
            let dr = splat(dr);
            let k = splat(k);
            let origin = splat(ox);
            let off = splat(a.x);
            let inv = splat(inv);
            let mut ix = add(splat(start as f32), offsets());
            for samples in groups {
                let x = sub(mul(sub(ix, origin), inv), off);
                ix = add(ix, splat($lanes as f32));
                let p2 = add(mul(x, x), yy);
                let dot = add(mul(x, dx), dy);
                let cross = sub(mul(p2, l2), mul(dot, dot));
                let root = sqrt(max(cross, zero));
                let t = mul(add(dot, mul(tilt, root)), il);
                let t = max(zero, min(one, t));
                let dsq = add(p2, mul(t, sub(mul(l2, t), mul(two, dot))));
                let d = sub(sub(sqrt(max(dsq, zero)), ra), mul(dr, t));
                let valid = le(d, limit);
                if mask(valid) == 0 {
                    continue;
                }
                let inside = le(d, zero);
                let mut z = add(az, mul(dz, t));
                if mask(inside) != 0 {
                    let base = sub(rr, p2);
                    let bb = add(dot, rd);
                    let mid = div(bb, c);
                    let h2 = max(add(base, mul(mid, bb)), zero);
                    let u = add(mid, mul(slope, sqrt(h2)));
                    let u = max(zero, min(one, u));
                    let q = add(base, mul(u, sub(mul(two, bb), mul(u, c))));
                    let front = add(add(az, mul(dz, u)), sqrt(max(q, zero)));
                    z = choose(inside, front, z);
                }
                // SAFETY: a repr(C) Sample consists of two f32 values with no
                // padding. Two registers hold a group, and both types admit
                // every bit pattern. Transmute by value, not by aligned reference.
                let [lo, hi] =
                    unsafe { std::mem::transmute::<[Sample; $lanes], [$vec; 2]>(*samples) };
                let sd = shuffle::<0x88>(lo, hi);
                // A covered row outside the new segment cannot update
                // depth. Beyond the smooth-union band distance is fixed too.
                if mask(inside) == 0 && mask(lt(sub(d, sd), k)) == 0 {
                    continue;
                }
                let sz = shuffle::<0xdd>(lo, hi);
                let nearer = and(gt(sd, zero), lt(d, sd));
                let top = choose(nearer, z, choose(inside, max(sz, z), sz));
                let abs = and_not(splat(-0.), sub(sd, d));
                let h = max(sub(k, abs), zero);
                let correction = div(mul(mul(splat(0.25), h), h), k);
                let distance = choose(valid, sub(min(sd, d), correction), sd);
                let depth = choose(valid, top, sz);
                let pairs = [unpack_lo(distance, depth), unpack_hi(distance, depth)];
                // SAFETY: inverse of the conversion above.
                *samples = unsafe { std::mem::transmute::<[$vec; 2], [Sample; $lanes]>(pairs) };
            }
        }
    };
}

kernel!(sweep, "sse2", sse2, __m128, 4);
kernel!(sweep8, "avx", avx, __m256, 8);
