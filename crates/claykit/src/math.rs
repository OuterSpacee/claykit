//! Small vector and transform helpers.
//!
//! All transcendental functions go through the pure-Rust `libm` crate so that
//! results are bit-identical on every platform (native and WASM).

pub type V3 = [f64; 3];

/// Deterministic math functions (pure Rust, identical on every target).
pub mod m {
    pub fn sin(x: f64) -> f64 {
        libm::sin(x)
    }
    pub fn cos(x: f64) -> f64 {
        libm::cos(x)
    }
    pub fn tan(x: f64) -> f64 {
        libm::tan(x)
    }
    pub fn asin(x: f64) -> f64 {
        libm::asin(x)
    }
    pub fn acos(x: f64) -> f64 {
        libm::acos(x)
    }
    pub fn atan(x: f64) -> f64 {
        libm::atan(x)
    }
    pub fn atan2(y: f64, x: f64) -> f64 {
        libm::atan2(y, x)
    }
    pub fn sqrt(x: f64) -> f64 {
        libm::sqrt(x)
    }
    pub fn pow(x: f64, y: f64) -> f64 {
        libm::pow(x, y)
    }
    pub fn exp(x: f64) -> f64 {
        libm::exp(x)
    }
    pub fn ln(x: f64) -> f64 {
        libm::log(x)
    }
    pub fn log10(x: f64) -> f64 {
        libm::log10(x)
    }
    pub fn floor(x: f64) -> f64 {
        libm::floor(x)
    }
    pub fn ceil(x: f64) -> f64 {
        libm::ceil(x)
    }
    pub fn round(x: f64) -> f64 {
        libm::round(x)
    }
    pub fn hypot(x: f64, y: f64) -> f64 {
        libm::hypot(x, y)
    }
    pub fn rad(deg: f64) -> f64 {
        deg * (core::f64::consts::PI / 180.0)
    }
    pub fn deg(rad: f64) -> f64 {
        rad * (180.0 / core::f64::consts::PI)
    }
    /// sin and cos of an angle in degrees, exact for multiples of 90.
    pub fn sincos_deg(deg: f64) -> (f64, f64) {
        let r = deg.rem_euclid(360.0);
        if r == 0.0 {
            return (0.0, 1.0);
        }
        if r == 90.0 {
            return (1.0, 0.0);
        }
        if r == 180.0 {
            return (0.0, -1.0);
        }
        if r == 270.0 {
            return (-1.0, 0.0);
        }
        let a = rad(deg);
        (sin(a), cos(a))
    }
}

#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn len(a: V3) -> f64 {
    m::sqrt(dot(a, a))
}
#[inline]
pub fn dist(a: V3, b: V3) -> f64 {
    len(sub(a, b))
}
pub fn normalize(a: V3) -> V3 {
    let l = len(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}
#[inline]
pub fn lerp(a: V3, b: V3, t: f64) -> V3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
#[inline]
pub fn vmin(a: V3, b: V3) -> V3 {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])]
}
#[inline]
pub fn vmax(a: V3, b: V3) -> V3 {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])]
}
/// Any unit vector perpendicular to `n` (n must be non-zero).
pub fn perp(n: V3) -> V3 {
    let a = if n[0].abs() <= n[1].abs() && n[0].abs() <= n[2].abs() {
        [1.0, 0.0, 0.0]
    } else if n[1].abs() <= n[2].abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    normalize(cross(n, a))
}

/// Axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bbox {
    pub min: V3,
    pub max: V3,
}

impl Bbox {
    pub fn empty() -> Bbox {
        Bbox { min: [f64::INFINITY; 3], max: [f64::NEG_INFINITY; 3] }
    }
    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }
    pub fn add(&mut self, p: V3) {
        self.min = vmin(self.min, p);
        self.max = vmax(self.max, p);
    }
    pub fn union(&self, o: &Bbox) -> Bbox {
        Bbox { min: vmin(self.min, o.min), max: vmax(self.max, o.max) }
    }
    pub fn size(&self) -> V3 {
        sub(self.max, self.min)
    }
    pub fn center(&self) -> V3 {
        scale(add(self.min, self.max), 0.5)
    }
    pub fn diag(&self) -> f64 {
        len(self.size())
    }
    pub fn overlaps(&self, o: &Bbox) -> bool {
        (0..3).all(|i| self.min[i] <= o.max[i] && o.min[i] <= self.max[i])
    }
}

/// Affine transform: a 3x3 linear part and a translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    /// Row-major 3x4 matrix.
    pub m: [[f64; 4]; 3],
}

impl Default for Xform {
    fn default() -> Self {
        Xform::identity()
    }
}

impl Xform {
    pub fn identity() -> Xform {
        Xform { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }
    }
    pub fn translate(t: V3) -> Xform {
        let mut x = Xform::identity();
        x.m[0][3] = t[0];
        x.m[1][3] = t[1];
        x.m[2][3] = t[2];
        x
    }
    pub fn scale(s: V3) -> Xform {
        Xform { m: [[s[0], 0.0, 0.0, 0.0], [0.0, s[1], 0.0, 0.0], [0.0, 0.0, s[2], 0.0]] }
    }
    /// Rotation by `deg` degrees about a unit axis through the origin (right-hand rule).
    pub fn rotate(axis: V3, deg: f64) -> Xform {
        let a = normalize(axis);
        let (s, c) = m::sincos_deg(deg);
        let t = 1.0 - c;
        let (x, y, z) = (a[0], a[1], a[2]);
        // Exact for the principal axes.
        Xform {
            m: [
                [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
                [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
                [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
            ],
        }
    }
    /// Rotation about X, then Y, then Z (degrees).
    pub fn rotate_xyz(r: V3) -> Xform {
        Xform::rotate([0.0, 0.0, 1.0], r[2]).then_after(&Xform::rotate([0.0, 1.0, 0.0], r[1])).then_after(&Xform::rotate([1.0, 0.0, 0.0], r[0]))
    }
    /// Mirror across the plane through the origin with normal `n`.
    pub fn mirror(n: V3) -> Xform {
        let n = normalize(n);
        let mut x = Xform::identity();
        for i in 0..3 {
            for j in 0..3 {
                x.m[i][j] -= 2.0 * n[i] * n[j];
            }
        }
        x
    }
    /// `self ∘ other`: apply `other` first, then `self`.
    pub fn then_after(&self, other: &Xform) -> Xform {
        let a = &self.m;
        let b = &other.m;
        let mut r = [[0.0; 4]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                let mut s = 0.0;
                for (k, bk) in b.iter().enumerate() {
                    s += a[i][k] * bk[j];
                }
                if j == 3 {
                    s += a[i][3];
                }
                *cell = s;
            }
        }
        Xform { m: r }
    }
    /// Apply `self` first, then `next`.
    pub fn then(&self, next: &Xform) -> Xform {
        next.then_after(self)
    }
    pub fn point(&self, p: V3) -> V3 {
        let m = &self.m;
        [
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
            m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3],
        ]
    }
    pub fn vector(&self, p: V3) -> V3 {
        let m = &self.m;
        [m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2], m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2], m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2]]
    }
    pub fn det(&self) -> f64 {
        let m = &self.m;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }
    pub fn is_finite(&self) -> bool {
        self.m.iter().all(|r| r.iter().all(|v| v.is_finite()))
    }
    /// Inverse transform (the linear part must be invertible).
    pub fn inverse(&self) -> Xform {
        let a = &self.m;
        let d = self.det();
        let id = if d != 0.0 { 1.0 / d } else { 0.0 };
        let mut r = [[0.0; 4]; 3];
        r[0][0] = (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * id;
        r[0][1] = (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * id;
        r[0][2] = (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * id;
        r[1][0] = (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * id;
        r[1][1] = (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * id;
        r[1][2] = (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * id;
        r[2][0] = (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * id;
        r[2][1] = (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * id;
        r[2][2] = (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * id;
        for i in 0..3 {
            r[i][3] = -(r[i][0] * a[0][3] + r[i][1] * a[1][3] + r[i][2] * a[2][3]);
        }
        Xform { m: r }
    }
}

/// Small deterministic PRNG (SplitMix64), used for seeded patterns and tests.
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f64()
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next_u64() % n
        }
    }
}
