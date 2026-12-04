//! Exact geometric predicates on an integer grid.
//!
//! Input coordinates are integers with |c| < 2^27. Points created by
//! intersecting a segment with a plane are kept exactly as homogeneous
//! rationals (`HP`: numerators `n` and positive denominator `w`). Every
//! predicate first tries a floating-point evaluation with a conservative
//! error bound and falls back to exact 512-bit integer arithmetic.

use std::cmp::Ordering;

/// Signed 512-bit integer (sign + magnitude), enough for every predicate here.
#[derive(Clone, Copy, Debug)]
pub struct Wide {
    neg: bool,
    mag: [u64; 8],
}

impl Wide {
    pub const ZERO: Wide = Wide { neg: false, mag: [0; 8] };

    pub fn from_i128(v: i128) -> Wide {
        let m = v.unsigned_abs();
        let mut mag = [0u64; 8];
        mag[0] = m as u64;
        mag[1] = (m >> 64) as u64;
        Wide { neg: v < 0, mag }
    }
    fn is_zero(&self) -> bool {
        self.mag.iter().all(|&x| x == 0)
    }
    pub fn signum(&self) -> i32 {
        if self.is_zero() {
            0
        } else if self.neg {
            -1
        } else {
            1
        }
    }
    fn cmp_mag(a: &[u64; 8], b: &[u64; 8]) -> Ordering {
        for i in (0..8).rev() {
            match a[i].cmp(&b[i]) {
                Ordering::Equal => continue,
                o => return o,
            }
        }
        Ordering::Equal
    }
    fn add_mag(a: &[u64; 8], b: &[u64; 8]) -> [u64; 8] {
        let mut r = [0u64; 8];
        let mut carry = 0u128;
        for i in 0..8 {
            let s = a[i] as u128 + b[i] as u128 + carry;
            r[i] = s as u64;
            carry = s >> 64;
        }
        debug_assert!(carry == 0, "Wide overflow");
        r
    }
    /// a - b with a >= b.
    fn sub_mag(a: &[u64; 8], b: &[u64; 8]) -> [u64; 8] {
        let mut r = [0u64; 8];
        let mut borrow = 0i128;
        for i in 0..8 {
            let d = a[i] as i128 - b[i] as i128 - borrow;
            if d < 0 {
                r[i] = (d + (1i128 << 64)) as u64;
                borrow = 1;
            } else {
                r[i] = d as u64;
                borrow = 0;
            }
        }
        r
    }
    pub fn add(&self, o: &Wide) -> Wide {
        if self.neg == o.neg {
            Wide { neg: self.neg, mag: Self::add_mag(&self.mag, &o.mag) }
        } else {
            match Self::cmp_mag(&self.mag, &o.mag) {
                Ordering::Less => Wide { neg: o.neg, mag: Self::sub_mag(&o.mag, &self.mag) },
                _ => Wide { neg: self.neg, mag: Self::sub_mag(&self.mag, &o.mag) },
            }
        }
    }
    pub fn neg(&self) -> Wide {
        Wide { neg: !self.neg, mag: self.mag }
    }
    pub fn sub(&self, o: &Wide) -> Wide {
        self.add(&o.neg())
    }
    pub fn mul(&self, o: &Wide) -> Wide {
        let la = self.mag.iter().rposition(|&x| x != 0).map_or(0, |p| p + 1);
        let lb = o.mag.iter().rposition(|&x| x != 0).map_or(0, |p| p + 1);
        let mut r = [0u64; 8];
        if la == 0 || lb == 0 {
            return Wide::ZERO;
        }
        debug_assert!(la + lb <= 9, "Wide overflow in mul");
        for i in 0..la {
            let mut carry = 0u128;
            for j in 0..lb {
                if i + j >= 8 {
                    break;
                }
                let cur = r[i + j] as u128 + (self.mag[i] as u128) * (o.mag[j] as u128) + carry;
                r[i + j] = cur as u64;
                carry = cur >> 64;
            }
            if i + lb < 8 {
                r[i + lb] = carry as u64;
            }
        }
        Wide { neg: self.neg != o.neg, mag: r }
    }
    pub fn mul_i(&self, v: i128) -> Wide {
        self.mul(&Wide::from_i128(v))
    }
}

#[inline]
fn w(v: i128) -> Wide {
    Wide::from_i128(v)
}

/// A point with exact rational coordinates `n / w` (w > 0).
#[derive(Clone, Copy, Debug)]
pub struct HP {
    pub n: [i128; 3],
    pub w: i128,
    /// Floating-point approximations of `n` and `w` (each within half an ulp).
    pub nf: [f64; 3],
    pub wf: f64,
}

impl HP {
    pub fn explicit(p: [i64; 3]) -> HP {
        HP { n: [p[0] as i128, p[1] as i128, p[2] as i128], w: 1, nf: [p[0] as f64, p[1] as f64, p[2] as f64], wf: 1.0 }
    }
    pub fn is_explicit(&self) -> bool {
        self.w == 1
    }
    /// Approximate Cartesian coordinates.
    pub fn approx(&self) -> [f64; 3] {
        [self.nf[0] / self.wf, self.nf[1] / self.wf, self.nf[2] / self.wf]
    }
    /// Nearest integer grid point (ties resolved deterministically).
    pub fn round(&self) -> [i64; 3] {
        if self.w == 1 {
            return [self.n[0] as i64, self.n[1] as i64, self.n[2] as i64];
        }
        let mut r = [0i64; 3];
        for (k, out) in r.iter_mut().enumerate() {
            // Exact floor division then compare remainder.
            let q = self.n[k].div_euclid(self.w);
            let rem = self.n[k].rem_euclid(self.w);
            *out = if rem * 2 >= self.w { q + 1 } else { q } as i64;
        }
        r
    }
}

/// Exact orient3d on integer points: sign of det[b-a, c-a, d-a].
/// Positive when d lies on the positive side of the plane (a, b, c) with
/// normal (b-a)x(c-a)... i.e. "above" a counter-clockwise triangle.
pub fn orient3d(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3], d: &[i64; 3]) -> i32 {
    let v = orient3d_val(a, b, c, d);
    v.signum() as i32
}

/// Exact value of det[b-a, c-a, d-a] (|coords| < 2^27 keeps it within i128).
pub fn orient3d_val(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3], d: &[i64; 3]) -> i128 {
    let ba = [(b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128];
    let ca = [(c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128];
    let da = [(d[0] - a[0]) as i128, (d[1] - a[1]) as i128, (d[2] - a[2]) as i128];
    // d . (ba x ca)
    let nx = ba[1] * ca[2] - ba[2] * ca[1];
    let ny = ba[2] * ca[0] - ba[0] * ca[2];
    let nz = ba[0] * ca[1] - ba[1] * ca[0];
    da[0] * nx + da[1] * ny + da[2] * nz
}

/// Integer normal (b-a)x(c-a).
pub fn normal_i(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3]) -> [i128; 3] {
    let ba = [(b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128];
    let ca = [(c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128];
    [ba[1] * ca[2] - ba[2] * ca[1], ba[2] * ca[0] - ba[0] * ca[2], ba[0] * ca[1] - ba[1] * ca[0]]
}

/// Exact 2D orientation of integer points projected on axes (i, j).
pub fn orient2d_i(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3], i: usize, j: usize) -> i32 {
    let v = (b[i] - a[i]) as i128 * (c[j] - a[j]) as i128 - (b[j] - a[j]) as i128 * (c[i] - a[i]) as i128;
    v.signum() as i32
}

/// Intersection of segment (p, q) with the plane through (a, b, c).
/// Requires p and q strictly on opposite sides of the plane.
pub fn lpi(p: &[i64; 3], q: &[i64; 3], a: &[i64; 3], b: &[i64; 3], c: &[i64; 3]) -> HP {
    let op = orient3d_val(a, b, c, p);
    let oq = orient3d_val(a, b, c, q);
    debug_assert!(op != 0 && oq != 0 && (op > 0) != (oq > 0));
    // X = (q*op - p*oq) / (op - oq)
    let mut n = [0i128; 3];
    for k in 0..3 {
        n[k] = q[k] as i128 * op - p[k] as i128 * oq;
    }
    let mut d = op - oq;
    if d < 0 {
        d = -d;
        for v in n.iter_mut() {
            *v = -*v;
        }
    }
    HP { n, w: d, nf: [n[0] as f64, n[1] as f64, n[2] as f64], wf: d as f64 }
}

const EPS: f64 = 1.0e-14;

/// Orientation of three exact points projected on axes (i, j).
pub fn orient2d(p: &HP, q: &HP, r: &HP, i: usize, j: usize) -> i32 {
    if p.w == 1 && q.w == 1 && r.w == 1 {
        let v = (q.n[i] - p.n[i]) * (r.n[j] - p.n[j]) - (q.n[j] - p.n[j]) * (r.n[i] - p.n[i]);
        return v.signum() as i32;
    }
    // Homogeneous determinant |p_i p_j p_w; q_i q_j q_w; r_i r_j r_w| (w > 0).
    let (pi, pj, pw) = (p.nf[i], p.nf[j], p.wf);
    let (qi, qj, qw) = (q.nf[i], q.nf[j], q.wf);
    let (ri, rj, rw) = (r.nf[i], r.nf[j], r.wf);
    let m1 = qj * rw - rj * qw;
    let m2 = qi * rw - ri * qw;
    let m3 = qi * rj - ri * qj;
    let d = pi * m1 - pj * m2 + pw * m3;
    let perm = pi.abs() * ((qj * rw).abs() + (rj * qw).abs()) + pj.abs() * ((qi * rw).abs() + (ri * qw).abs()) + pw.abs() * ((qi * rj).abs() + (ri * qj).abs());
    if d.abs() > EPS * perm {
        return if d > 0.0 { 1 } else { -1 };
    }
    let m1 = w(q.n[j]).mul_i(r.w).sub(&w(r.n[j]).mul_i(q.w));
    let m2 = w(q.n[i]).mul_i(r.w).sub(&w(r.n[i]).mul_i(q.w));
    let m3 = w(q.n[i]).mul_i(r.n[j]).sub(&w(r.n[i]).mul_i(q.n[j]));
    let d = m1.mul_i(p.n[i]).sub(&m2.mul_i(p.n[j])).add(&m3.mul_i(p.w));
    d.signum()
}

/// Side of an exact point r relative to the plane of integer triangle (a, b, c).
pub fn orient3d_h(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3], r: &HP) -> i32 {
    if r.w == 1 {
        let rp = [r.n[0] as i64, r.n[1] as i64, r.n[2] as i64];
        return orient3d(a, b, c, &rp);
    }
    let nrm = normal_i(a, b, c);
    // sign( nrm . (r.n - r.w * a) )
    let mut df = 0.0;
    let mut perm = 0.0;
    for k in 0..3 {
        let t = nrm[k] as f64 * (r.nf[k] - r.wf * a[k] as f64);
        df += t;
        perm += (nrm[k] as f64).abs() * (r.nf[k].abs() + (r.wf * a[k] as f64).abs());
    }
    if df.abs() > EPS * perm {
        return if df > 0.0 { 1 } else { -1 };
    }
    let mut acc = Wide::ZERO;
    for k in 0..3 {
        let diff = r.n[k] - r.w * a[k] as i128; // fits: < 2^117
        acc = acc.add(&w(nrm[k]).mul_i(diff));
    }
    acc.signum()
}

/// Orientation of four exact points: sign of det[b-a, c-a, d-a] in homogeneous form.
pub fn orient3d_hp(a: &HP, b: &HP, c: &HP, d: &HP) -> i32 {
    // det of the 4x4 matrix with rows (x, y, z, w); for w > 0 its sign equals
    // the orientation sign (up to the fixed sign convention below).
    let rows = [a, b, c, d];
    let f = |r: &HP, k: usize| if k < 3 { r.nf[k] } else { r.wf };
    // Laplace expansion along rows (0,1) x (2,3) with 2x2 minors.
    let pairs = [(0usize, 1usize), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    let comp = |p: (usize, usize)| -> (usize, usize) {
        let all = [0usize, 1, 2, 3];
        let mut it = all.iter().copied().filter(|x| *x != p.0 && *x != p.1);
        (it.next().unwrap(), it.next().unwrap())
    };
    let sgn = |p: (usize, usize)| -> f64 {
        // Sign of the permutation (p.0, p.1, c.0, c.1).
        let c = comp(p);
        let perm = [p.0, p.1, c.0, c.1];
        let mut inv = 0;
        for i in 0..4 {
            for j in i + 1..4 {
                if perm[i] > perm[j] {
                    inv += 1;
                }
            }
        }
        if inv % 2 == 0 {
            1.0
        } else {
            -1.0
        }
    };
    let mut df = 0.0;
    let mut perm = 0.0;
    for &p in &pairs {
        let c = comp(p);
        let m1 = f(rows[0], p.0) * f(rows[1], p.1) - f(rows[0], p.1) * f(rows[1], p.0);
        let m1a = (f(rows[0], p.0) * f(rows[1], p.1)).abs() + (f(rows[0], p.1) * f(rows[1], p.0)).abs();
        let m2 = f(rows[2], c.0) * f(rows[3], c.1) - f(rows[2], c.1) * f(rows[3], c.0);
        let m2a = (f(rows[2], c.0) * f(rows[3], c.1)).abs() + (f(rows[2], c.1) * f(rows[3], c.0)).abs();
        df += sgn(p) * m1 * m2;
        perm += m1a * m2a;
    }
    // det[[a 1],[b 1],[c 1],[d 1]] = -det[b-a, c-a, d-a] for explicit points.
    let res = if df.abs() > EPS * perm {
        if df > 0.0 {
            1
        } else {
            -1
        }
    } else {
        let g = |r: &HP, k: usize| if k < 3 { r.n[k] } else { r.w };
        let mut acc = Wide::ZERO;
        for &p in &pairs {
            let c = comp(p);
            let m1 = w(g(rows[0], p.0)).mul_i(g(rows[1], p.1)).sub(&w(g(rows[0], p.1)).mul_i(g(rows[1], p.0)));
            let m2 = w(g(rows[2], c.0)).mul_i(g(rows[3], c.1)).sub(&w(g(rows[2], c.1)).mul_i(g(rows[3], c.0)));
            let t = m1.mul(&m2);
            acc = if sgn(p) > 0.0 { acc.add(&t) } else { acc.sub(&t) };
        }
        acc.signum()
    };
    -res
}

/// Compare coordinate k of two exact points.
pub fn cmp_coord(p: &HP, q: &HP, k: usize) -> Ordering {
    if p.w == 1 && q.w == 1 {
        return p.n[k].cmp(&q.n[k]);
    }
    let a = p.nf[k] * q.wf;
    let b = q.nf[k] * p.wf;
    let d = a - b;
    if d.abs() > EPS * (a.abs() + b.abs()) {
        return if d > 0.0 { Ordering::Greater } else { Ordering::Less };
    }
    let a = w(p.n[k]).mul_i(q.w);
    let b = w(q.n[k]).mul_i(p.w);
    match a.sub(&b).signum() {
        0 => Ordering::Equal,
        1 => Ordering::Greater,
        _ => Ordering::Less,
    }
}

/// Compare the projections d·p and d·q (d: exact direction).
pub fn cmp_dir(p: &HP, q: &HP, d: &[i128; 3]) -> Ordering {
    let df = [d[0] as f64, d[1] as f64, d[2] as f64];
    let a = (df[0] * p.nf[0] + df[1] * p.nf[1] + df[2] * p.nf[2]) * q.wf;
    let b = (df[0] * q.nf[0] + df[1] * q.nf[1] + df[2] * q.nf[2]) * p.wf;
    let pa = (df[0] * p.nf[0]).abs() + (df[1] * p.nf[1]).abs() + (df[2] * p.nf[2]).abs();
    let pb = (df[0] * q.nf[0]).abs() + (df[1] * q.nf[1]).abs() + (df[2] * q.nf[2]).abs();
    let bound = EPS * (pa * q.wf.abs() + pb * p.wf.abs());
    let diff = a - b;
    if diff.abs() > bound {
        return if diff > 0.0 { Ordering::Greater } else { Ordering::Less };
    }
    let mut sa = Wide::ZERO;
    let mut sb = Wide::ZERO;
    for k in 0..3 {
        sa = sa.add(&w(d[k]).mul_i(p.n[k]));
        sb = sb.add(&w(d[k]).mul_i(q.n[k]));
    }
    let a = sa.mul_i(q.w);
    let b = sb.mul_i(p.w);
    match a.sub(&b).signum() {
        0 => Ordering::Equal,
        1 => Ordering::Greater,
        _ => Ordering::Less,
    }
}

/// Exact equality of two points.
pub fn same_point(p: &HP, q: &HP) -> bool {
    (0..3).all(|k| cmp_coord(p, q, k) == Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Rng;

    #[test]
    fn wide_arith_matches_i128() {
        let mut r = Rng::new(7);
        for _ in 0..10000 {
            let a = (r.next_u64() as i64 >> 2) as i128;
            let b = (r.next_u64() as i64 >> 2) as i128;
            let c = (r.next_u64() as i64 >> 3) as i128;
            let x = w(a).mul_i(b).add(&w(c));
            let y = a * b + c;
            assert_eq!(x.signum(), y.signum() as i32);
            let z = w(a).sub(&w(b)).mul_i(c);
            assert_eq!(z.signum(), ((a - b) * c).signum() as i32);
        }
    }

    #[test]
    fn wide_large_products() {
        // (2^100 + 1) * (2^100 - 1) - 2^200 = -1
        let a = w((1i128 << 100) + 1);
        let b = w((1i128 << 100) - 1);
        let p = a.mul(&b);
        let big = w(1i128 << 100).mul(&w(1i128 << 100));
        assert_eq!(p.sub(&big).signum(), -1);
        assert_eq!(p.sub(&big).add(&w(1)).signum(), 0);
    }

    #[test]
    fn orient3d_hp_matches_integer() {
        let mut r = Rng::new(11);
        for _ in 0..5000 {
            let mut p = [[0i64; 3]; 4];
            for q in p.iter_mut() {
                for c in q.iter_mut() {
                    *c = r.below(21) as i64 - 10;
                }
            }
            let h = p.map(HP::explicit);
            assert_eq!(orient3d_hp(&h[0], &h[1], &h[2], &h[3]), orient3d(&p[0], &p[1], &p[2], &p[3]));
        }
    }

    #[test]
    fn lpi_lies_on_plane_and_segment() {
        let mut r = Rng::new(3);
        let rnd =
            |r: &mut Rng| -> [i64; 3] { [(r.below(2001) as i64 - 1000) * 1000, (r.below(2001) as i64 - 1000) * 1000, (r.below(2001) as i64 - 1000) * 1000] };
        for _ in 0..2000 {
            let (a, b, c) = (rnd(&mut r), rnd(&mut r), rnd(&mut r));
            let (p, q) = (rnd(&mut r), rnd(&mut r));
            let op = orient3d(&a, &b, &c, &p);
            let oq = orient3d(&a, &b, &c, &q);
            if op == 0 || oq == 0 || op == oq {
                continue;
            }
            let x = lpi(&p, &q, &a, &b, &c);
            assert_eq!(orient3d_h(&a, &b, &c, &x), 0);
            // Collinear with p, q in every projection.
            let hp = HP::explicit(p);
            let hq = HP::explicit(q);
            for (i, j) in [(0, 1), (1, 2), (0, 2)] {
                assert_eq!(orient2d(&hp, &hq, &x, i, j), 0);
            }
        }
    }
}
