// SPDX-License-Identifier: AGPL-3.0-only
//! Four screen rays on Apple Silicon. Preserve the operation order of the
//! scalar path (in particular, avoid contracting multiply/add into FMA).
use super::{Sample, V};
use std::arch::aarch64::*;

#[allow(clippy::too_many_arguments)]
#[target_feature(enable = "neon")]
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
    let zero = vdupq_n_f32(0.);
    let one = vdupq_n_f32(1.);
    // SAFETY: the constant contains exactly four f32 lanes.
    let lanes = unsafe { vld1q_f32([0., 1., 2., 3.].as_ptr()) };
    let mut ix = vaddq_f32(vdupq_n_f32(start as f32), lanes);
    for samples in groups {
        let x = vsubq_f32(
            vmulq_n_f32(vsubq_f32(ix, vdupq_n_f32(ox)), inv),
            vdupq_n_f32(a.x),
        );
        ix = vaddq_f32(ix, vdupq_n_f32(4.));
        let p2 = vaddq_f32(vmulq_f32(x, x), vdupq_n_f32(y * y));
        let dot = vaddq_f32(vmulq_n_f32(x, delta.x), vdupq_n_f32(y * delta.y));
        let cross = vsubq_f32(vmulq_n_f32(p2, l2), vmulq_f32(dot, dot));
        let root = vsqrtq_f32(vmaxq_f32(cross, zero));
        let t = vmulq_n_f32(vaddq_f32(dot, vmulq_n_f32(root, tilt)), il);
        let t = vmaxq_f32(zero, vminq_f32(one, t));
        let dsq = vaddq_f32(
            p2,
            vmulq_f32(t, vsubq_f32(vmulq_n_f32(t, l2), vaddq_f32(dot, dot))),
        );
        let r = vsqrtq_f32(vmaxq_f32(dsq, zero));
        let d = vsubq_f32(vsubq_f32(r, vdupq_n_f32(ra)), vmulq_n_f32(t, dr));
        let valid = vcleq_f32(d, vdupq_n_f32(9.6));
        if vmaxvq_u32(valid) == 0 {
            continue;
        }
        let inside = vcleq_f32(d, zero);
        let mut z = vaddq_f32(vdupq_n_f32(a.z), vmulq_n_f32(t, delta.z));
        if vmaxvq_u32(inside) != 0 {
            let base = vsubq_f32(vdupq_n_f32(ra * ra), p2);
            let bb = vaddq_f32(dot, vdupq_n_f32(ra * dr));
            let mid = vdivq_f32(bb, vdupq_n_f32(c));
            let h2 = vmaxq_f32(vaddq_f32(base, vmulq_f32(mid, bb)), zero);
            let u = vaddq_f32(mid, vmulq_n_f32(vsqrtq_f32(h2), slope));
            let u = vmaxq_f32(zero, vminq_f32(one, u));
            let q = vaddq_f32(
                base,
                vmulq_f32(u, vsubq_f32(vaddq_f32(bb, bb), vmulq_n_f32(u, c))),
            );
            let front = vaddq_f32(vdupq_n_f32(a.z), vmulq_n_f32(u, delta.z));
            z = vbslq_f32(inside, vaddq_f32(front, vsqrtq_f32(vmaxq_f32(q, zero))), z);
        }
        // SAFETY: [Sample; 4] is four repr(C) pairs of f32, without padding.
        // NEON interleaved loads and stores accept f32-aligned pointers.
        let ptr = samples.as_mut_ptr().cast::<f32>();
        let float32x4x2_t(sd, sz) = unsafe { vld2q_f32(ptr) };
        let nearer = vandq_u32(vcgtq_f32(sd, zero), vcltq_f32(d, sd));
        let top = vbslq_f32(nearer, z, vbslq_f32(inside, vmaxq_f32(sz, z), sz));
        let h = vmaxq_f32(vsubq_f32(vdupq_n_f32(k), vabdq_f32(sd, d)), zero);
        let correction = vdivq_f32(vmulq_f32(vmulq_n_f32(h, 0.25), h), vdupq_n_f32(k));
        let distance = vbslq_f32(valid, vsubq_f32(vminq_f32(sd, d), correction), sd);
        let depth = vbslq_f32(valid, top, sz);
        // SAFETY: same four samples as the load above.
        unsafe { vst2q_f32(ptr, float32x4x2_t(distance, depth)) };
    }
}
