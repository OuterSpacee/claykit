//! Software renderer: shaded previews with outlines, 4-view sheets,
//! turntables, and PNG / APNG encoding. No GPU, no I/O.

use crate::math::{add, cross, dot, len, m, normalize, scale, sub, Bbox, V3};
use crate::mesh::Mesh;

/// An RGBA8 image.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Image {
    pub fn new(w: u32, h: u32, c: [u8; 4]) -> Image {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            px.extend_from_slice(&c);
        }
        Image { w, h, px }
    }
    fn put(&mut self, x: i64, y: i64, c: [u8; 3], a: f64) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        for k in 0..3 {
            let v = self.px[i + k] as f64 * (1.0 - a) + c[k] as f64 * a;
            self.px[i + k] = m::round(v).clamp(0.0, 255.0) as u8;
        }
    }
    /// Copy `src` into this image at (x, y).
    pub fn blit(&mut self, src: &Image, x: u32, y: u32) {
        for j in 0..src.h {
            for i in 0..src.w {
                let (dx, dy) = (x + i, y + j);
                if dx < self.w && dy < self.h {
                    let s = ((j * src.w + i) * 4) as usize;
                    let d = ((dy * self.w + dx) * 4) as usize;
                    self.px[d..d + 4].copy_from_slice(&src.px[s..s + 4]);
                }
            }
        }
    }
}

/// Camera direction presets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Iso,
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    /// Azimuth (degrees, 0 = looking from the front, positive turns to the
    /// right side) and elevation (degrees above the horizon).
    Orbit(f64, f64),
}

impl View {
    pub fn parse(s: &str) -> Option<View> {
        Some(match s {
            "iso" => View::Iso,
            "front" => View::Front,
            "back" => View::Back,
            "left" => View::Left,
            "right" => View::Right,
            "top" => View::Top,
            "bottom" => View::Bottom,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            View::Iso => "iso",
            View::Front => "front",
            View::Back => "back",
            View::Left => "left",
            View::Right => "right",
            View::Top => "top",
            View::Bottom => "bottom",
            View::Orbit(..) => "orbit",
        }
    }
    /// (direction from the target towards the camera, screen up vector).
    fn basis(self) -> (V3, V3) {
        let z = [0.0, 0.0, 1.0];
        match self {
            View::Front => ([0.0, -1.0, 0.0], z),
            View::Back => ([0.0, 1.0, 0.0], z),
            View::Left => ([-1.0, 0.0, 0.0], z),
            View::Right => ([1.0, 0.0, 0.0], z),
            View::Top => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            View::Bottom => ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
            View::Iso => View::Orbit(35.0, 30.0).basis(),
            View::Orbit(az, el) => {
                let (sa, ca) = m::sincos_deg(az);
                let (se, ce) = m::sincos_deg(el);
                ([sa * ce, -ca * ce, se], z)
            }
        }
    }
}

/// Something to draw: a mesh and its sRGB colour.
pub struct Item<'a> {
    pub mesh: &'a Mesh,
    pub color: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub w: u32,
    pub h: u32,
    pub view: View,
    /// Draw outlines (silhouettes and sharp edges).
    pub edges: bool,
    /// Fixed framing: (centre, radius). None fits the view to the items.
    pub frame: Option<(V3, f64)>,
    /// Supersampling factor for anti-aliasing.
    pub ss: u32,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts { w: 800, h: 600, view: View::Iso, edges: true, frame: None, ss: 2 }
    }
}

struct Cam {
    right: V3,
    up: V3,
    fwd: V3,
    center: V3,
    scale: f64,
    w: f64,
    h: f64,
}

impl Cam {
    fn axes(view: View) -> (V3, V3, V3) {
        let (toward, up0) = view.basis();
        let fwd = scale(normalize(toward), -1.0);
        let right = normalize(cross(fwd, up0));
        let up = cross(right, fwd);
        (right, up, fwd)
    }
    fn project(&self, p: V3) -> (f64, f64, f64) {
        let d = sub(p, self.center);
        let x = self.w / 2.0 + dot(d, self.right) * self.scale;
        let y = self.h / 2.0 - dot(d, self.up) * self.scale;
        (x, y, dot(d, self.fwd))
    }
}

/// Bounding box of everything to draw.
pub fn items_bbox(items: &[Item]) -> Bbox {
    let mut b = Bbox::empty();
    for it in items {
        for t in &it.mesh.tri {
            for &i in t {
                b.add(it.mesh.pos[i as usize]);
            }
        }
    }
    b
}

fn srgb_to_lin(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        m::pow((c + 0.055) / 1.055, 2.4)
    }
}

fn lin_to_srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * m::pow(c, 1.0 / 2.4) - 0.055
    }
}

/// Per-corner normals: average of neighbouring faces within a crease angle.
fn corner_normals(mesh: &Mesh) -> Vec<[V3; 3]> {
    let fnrm: Vec<V3> = mesh.tri.iter().map(|t| mesh.tri_normal(t)).collect();
    let unit: Vec<V3> = fnrm.iter().map(|n| normalize(*n)).collect();
    let mut vt: Vec<Vec<u32>> = vec![Vec::new(); mesh.pos.len()];
    for (i, t) in mesh.tri.iter().enumerate() {
        for &v in t {
            vt[v as usize].push(i as u32);
        }
    }
    let cos_crease = m::sincos_deg(32.0).1;
    mesh.tri
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut out = [[0.0; 3]; 3];
            for k in 0..3 {
                let mut n = [0.0; 3];
                for &j in &vt[t[k] as usize] {
                    if dot(unit[j as usize], unit[i]) >= cos_crease {
                        n = add(n, fnrm[j as usize]);
                    }
                }
                out[k] = if len(n) > 0.0 { normalize(n) } else { unit[i] };
            }
            out
        })
        .collect()
}

/// Render the items into an image.
pub fn render(items: &[Item], o: &Opts) -> Image {
    let ss = o.ss.max(1);
    let (w, h) = (o.w * ss, o.h * ss);
    let (right, up, fwd) = Cam::axes(o.view);
    let bb = items_bbox(items);
    let (center, sc) = match o.frame {
        Some((c, r)) => (c, (o.w.min(o.h) as f64 * ss as f64 * 0.43) / r.max(1e-300)),
        None if bb.is_empty() => ([0.0; 3], 1.0),
        None => {
            // Fit the projected box.
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            for it in items {
                for p in &it.mesh.pos {
                    let x = dot(*p, right);
                    let y = dot(*p, up);
                    lo = [lo[0].min(x), lo[1].min(y)];
                    hi = [hi[0].max(x), hi[1].max(y)];
                }
            }
            let c2 = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
            let cz = dot(bb.center(), fwd);
            let center = add(add(scale(right, c2[0]), scale(up, c2[1])), scale(fwd, cz));
            let ext = ((hi[0] - lo[0]) / w as f64).max((hi[1] - lo[1]) / h as f64).max(1e-300);
            (center, 0.86 / ext)
        }
    };
    let cam = Cam { right, up, fwd, center, scale: sc, w: w as f64, h: h as f64 };
    let n = (w * h) as usize;
    let mut depth = vec![f64::INFINITY; n];
    let mut col = vec![[0f64; 3]; n];
    let mut nbuf = vec![[0f64; 3]; n];
    let mut id = vec![u32::MAX; n];
    // Lights in camera space: key from upper left front, fill from the right.
    let to_world = |l: [f64; 3]| normalize(add(add(scale(right, l[0]), scale(up, l[1])), scale(fwd, -l[2])));
    let key = to_world([-0.45, 0.65, 0.62]);
    let fill = to_world([0.7, 0.1, 0.4]);
    let rim = to_world([0.0, 0.4, -0.9]);
    let view_dir = scale(fwd, -1.0);
    let half = normalize(add(key, view_dir));
    let mut tri_id = 0u32;
    for it in items {
        let mesh = it.mesh;
        if mesh.tri.is_empty() {
            continue;
        }
        let base = [srgb_to_lin(it.color[0] as f64), srgb_to_lin(it.color[1] as f64), srgb_to_lin(it.color[2] as f64)];
        let cn = corner_normals(mesh);
        let sp: Vec<(f64, f64, f64)> = mesh.pos.iter().map(|p| cam.project(*p)).collect();
        for (ti, t) in mesh.tri.iter().enumerate() {
            tri_id += 1;
            let (a, b, c) = (sp[t[0] as usize], sp[t[1] as usize], sp[t[2] as usize]);
            let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            if area == 0.0 || !area.is_finite() {
                continue;
            }
            let x0 = (a.0.min(b.0).min(c.0).floor().max(0.0)) as i64;
            let x1 = (a.0.max(b.0).max(c.0).ceil().min(w as f64 - 1.0)) as i64;
            let y0 = (a.1.min(b.1).min(c.1).floor().max(0.0)) as i64;
            let y1 = (a.1.max(b.1).max(c.1).ceil().min(h as f64 - 1.0)) as i64;
            if x0 > x1 || y0 > y1 {
                continue;
            }
            let fnm = normalize(mesh.tri_normal(t));
            let facing = dot(fnm, view_dir) >= 0.0;
            for y in y0..=y1 {
                let py = y as f64 + 0.5;
                for x in x0..=x1 {
                    let px = x as f64 + 0.5;
                    let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
                    let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * a.2 + w1 * b.2 + w2 * c.2;
                    let idx = (y as u32 * w + x as u32) as usize;
                    if z >= depth[idx] {
                        continue;
                    }
                    depth[idx] = z;
                    let nn = cn[ti];
                    let mut nrm = normalize(add(add(scale(nn[0], w0), scale(nn[1], w1)), scale(nn[2], w2)));
                    if !facing {
                        nrm = scale(nrm, -1.0);
                    }
                    let dk = dot(nrm, key).max(0.0);
                    let df = dot(nrm, fill).max(0.0);
                    let dr = dot(nrm, rim).max(0.0);
                    let sp = m::pow(dot(nrm, half).max(0.0), 40.0) * 0.18;
                    let sky = 0.5 + 0.5 * dot(nrm, [0.0, 0.0, 1.0]);
                    let mut c3 = [0.0; 3];
                    for k in 0..3 {
                        let amb = base[k] * (0.10 + 0.10 * sky);
                        c3[k] = amb + base[k] * (0.85 * dk + 0.28 * df + 0.18 * dr) + sp;
                    }
                    col[idx] = c3;
                    nbuf[idx] = nrm;
                    id[idx] = tri_id;
                }
            }
        }
    }
    // Background: soft vertical gradient.
    let bg_top = [0.93, 0.94, 0.96];
    let bg_bot = [0.80, 0.82, 0.86];
    let mut img = Image::new(o.w, o.h, [0, 0, 0, 255]);
    let extent = 1.0 / sc;
    let mut acc = vec![[0f64; 3]; (o.w * o.h) as usize];
    for y in 0..h {
        let t = y as f64 / h as f64;
        let bg = [
            srgb_to_lin(bg_top[0] * (1.0 - t) + bg_bot[0] * t),
            srgb_to_lin(bg_top[1] * (1.0 - t) + bg_bot[1] * t),
            srgb_to_lin(bg_top[2] * (1.0 - t) + bg_bot[2] * t),
        ];
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let mut c = if depth[idx].is_finite() { col[idx] } else { bg };
            if o.edges {
                let e = edge_strength(&depth, &nbuf, &id, w, h, x, y, extent * 1.5);
                if e > 0.0 {
                    for k in 0..3 {
                        c[k] = c[k] * (1.0 - 0.85 * e) + 0.01 * e;
                    }
                }
            }
            let o_idx = ((y / ss) * o.w + x / ss) as usize;
            for k in 0..3 {
                acc[o_idx][k] += c[k];
            }
        }
    }
    let inv = 1.0 / (ss * ss) as f64;
    for (i, a) in acc.iter().enumerate() {
        for k in 0..3 {
            img.px[i * 4 + k] = m::round(lin_to_srgb(a[k] * inv) * 255.0) as u8;
        }
    }
    img
}

#[allow(clippy::too_many_arguments)]
fn edge_strength(depth: &[f64], nbuf: &[V3], id: &[u32], w: u32, h: u32, x: u32, y: u32, dz: f64) -> f64 {
    let i = (y * w + x) as usize;
    let here = depth[i];
    let mut e: f64 = 0.0;
    for (ox, oy) in [(1i64, 0i64), (0, 1), (-1, 0), (0, -1)] {
        let (nx, ny) = (x as i64 + ox, y as i64 + oy);
        if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
            continue;
        }
        let j = (ny as u32 * w + nx as u32) as usize;
        let there = depth[j];
        match (here.is_finite(), there.is_finite()) {
            (true, false) => e = 1.0,
            (true, true) => {
                // Only the nearer pixel draws the line, so lines stay thin.
                if there - here > dz * 4.0 {
                    e = 1.0;
                } else if id[i] != id[j] {
                    let c = dot(nbuf[i], nbuf[j]);
                    if c < 0.82 && here <= there {
                        e = e.max(((0.82 - c) / 0.25).min(1.0));
                    }
                }
            }
            _ => {}
        }
    }
    e
}

/// Front, right, top and iso views in a 2x2 sheet, all at the same scale.
pub fn four_views(items: &[Item], w: u32, h: u32) -> Image {
    let (tw, th) = (w / 2, h / 2);
    let bb = items_bbox(items);
    let r = if bb.is_empty() { 1.0 } else { bb.diag() / 2.0 };
    let c = if bb.is_empty() { [0.0; 3] } else { bb.center() };
    let mut sheet = Image::new(w, h, [255, 255, 255, 255]);
    for (k, v) in [View::Front, View::Right, View::Top, View::Iso].iter().enumerate() {
        let o = Opts { w: tw, h: th, view: *v, edges: true, frame: Some((c, r * 1.05)), ss: 2 };
        let mut tile = render(items, &o);
        text(&mut tile, 8, 8, &v.name().to_uppercase(), [40, 40, 48], 2);
        sheet.blit(&tile, (k as u32 % 2) * tw, (k as u32 / 2) * th);
    }
    // Separator lines.
    for x in 0..w {
        sheet.put(x as i64, th as i64, [160, 160, 168], 1.0);
    }
    for y in 0..h {
        sheet.put(tw as i64, y as i64, [160, 160, 168], 1.0);
    }
    sheet
}

/// `n` frames orbiting the model at elevation `el`, with fixed framing.
pub fn turntable(items: &[Item], n: usize, w: u32, h: u32, el: f64) -> Vec<Image> {
    let bb = items_bbox(items);
    let r = if bb.is_empty() { 1.0 } else { bb.diag() / 2.0 };
    let c = if bb.is_empty() { [0.0; 3] } else { bb.center() };
    (0..n)
        .map(|i| {
            let az = 360.0 * i as f64 / n as f64;
            render(items, &Opts { w, h, view: View::Orbit(az, el), edges: true, frame: Some((c, r)), ss: 2 })
        })
        .collect()
}

// ------------------------------------------------------------ text

const GLYPHS: &[(char, [u8; 7])] = &[
    ('A', [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('B', [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E]),
    ('C', [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E]),
    ('D', [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E]),
    ('E', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F]),
    ('F', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10]),
    ('G', [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F]),
    ('H', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('I', [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('J', [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C]),
    ('K', [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11]),
    ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F]),
    ('M', [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11]),
    ('N', [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11]),
    ('O', [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('P', [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10]),
    ('Q', [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D]),
    ('R', [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11]),
    ('S', [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E]),
    ('T', [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('U', [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('V', [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04]),
    ('W', [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A]),
    ('X', [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11]),
    ('Y', [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04]),
    ('Z', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F]),
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('.', [0, 0, 0, 0, 0, 0x0C, 0x0C]),
    ('-', [0, 0, 0, 0x1F, 0, 0, 0]),
    (':', [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0]),
    ('/', [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10]),
];

/// Draw upper-case text with the built-in 5x7 font at integer scale `s`.
pub fn text(img: &mut Image, x: u32, y: u32, s: &str, c: [u8; 3], sc: u32) {
    let mut cx = x as i64;
    for ch in s.chars() {
        let ch = ch.to_ascii_uppercase();
        if let Some((_, g)) = GLYPHS.iter().find(|g| g.0 == ch) {
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        for dy in 0..sc {
                            for dx in 0..sc {
                                img.put(cx + (col * sc + dx) as i64, y as i64 + (row as u32 * sc + dy) as i64, c, 1.0);
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * sc as i64;
    }
}

// ------------------------------------------------------------ PNG

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crate::io::crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Filtered, zlib-compressed scanlines (RGB, alpha dropped when opaque).
fn idat(img: &Image, rgba: bool) -> Vec<u8> {
    let bpp = if rgba { 4 } else { 3 };
    let stride = img.w as usize * bpp;
    let mut raw = Vec::with_capacity((stride + 1) * img.h as usize);
    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    for y in 0..img.h as usize {
        for x in 0..img.w as usize {
            let s = (y * img.w as usize + x) * 4;
            cur[x * bpp..x * bpp + bpp].copy_from_slice(&img.px[s..s + bpp]);
        }
        // Pick the filter with the smallest sum of absolute values.
        let mut best: Option<(u64, u8, Vec<u8>)> = None;
        for f in 0..5u8 {
            let mut line = Vec::with_capacity(stride);
            for i in 0..stride {
                let a = if i >= bpp { cur[i - bpp] as i16 } else { 0 };
                let b = prev[i] as i16;
                let c = if i >= bpp { prev[i - bpp] as i16 } else { 0 };
                let p = match f {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => (a + b) / 2,
                    _ => {
                        let pp = a + b - c;
                        let (pa, pb, pc) = ((pp - a).abs(), (pp - b).abs(), (pp - c).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                };
                line.push((cur[i] as i16 - p) as u8);
            }
            let score: u64 = line.iter().map(|&v| (v as i8).unsigned_abs() as u64).sum();
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                best = Some((score, f, line));
            }
        }
        let (_, f, line) = best.unwrap();
        raw.push(f);
        raw.extend_from_slice(&line);
        std::mem::swap(&mut prev, &mut cur);
    }
    miniz_oxide::deflate::compress_to_vec_zlib(&raw, 7)
}

fn ihdr(img: &Image, rgba: bool) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&img.w.to_be_bytes());
    d.extend_from_slice(&img.h.to_be_bytes());
    d.extend_from_slice(&[8, if rgba { 6 } else { 2 }, 0, 0, 0]);
    d
}

fn opaque(img: &Image) -> bool {
    img.px.chunks(4).all(|p| p[3] == 255)
}

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Encode a PNG.
pub fn png(img: &Image) -> Vec<u8> {
    let rgba = !opaque(img);
    let mut out = PNG_SIG.to_vec();
    chunk(&mut out, b"IHDR", &ihdr(img, rgba));
    chunk(&mut out, b"IDAT", &idat(img, rgba));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Encode an animated PNG (loops forever) with `delay_ms` per frame.
pub fn apng(frames: &[Image], delay_ms: u16) -> Vec<u8> {
    assert!(!frames.is_empty());
    let rgba = !frames.iter().all(opaque);
    let mut out = PNG_SIG.to_vec();
    chunk(&mut out, b"IHDR", &ihdr(&frames[0], rgba));
    let mut actl = Vec::new();
    actl.extend_from_slice(&(frames.len() as u32).to_be_bytes());
    actl.extend_from_slice(&0u32.to_be_bytes());
    chunk(&mut out, b"acTL", &actl);
    let mut seq = 0u32;
    for (i, f) in frames.iter().enumerate() {
        let mut fc = Vec::new();
        fc.extend_from_slice(&seq.to_be_bytes());
        seq += 1;
        fc.extend_from_slice(&f.w.to_be_bytes());
        fc.extend_from_slice(&f.h.to_be_bytes());
        fc.extend_from_slice(&0u32.to_be_bytes());
        fc.extend_from_slice(&0u32.to_be_bytes());
        fc.extend_from_slice(&delay_ms.to_be_bytes());
        fc.extend_from_slice(&1000u16.to_be_bytes());
        fc.extend_from_slice(&[0, 0]);
        chunk(&mut out, b"fcTL", &fc);
        let data = idat(f, rgba);
        if i == 0 {
            chunk(&mut out, b"IDAT", &data);
        } else {
            let mut fd = seq.to_be_bytes().to_vec();
            seq += 1;
            fd.extend_from_slice(&data);
            chunk(&mut out, b"fdAT", &fd);
        }
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_cube() {
        let cube = crate::prim::cuboid(2.0, 2.0, 2.0);
        let img = render(&[Item { mesh: &cube, color: [0.8, 0.3, 0.2] }], &Opts { w: 64, h: 48, ..Default::default() });
        assert_eq!(img.px.len(), 64 * 48 * 4);
        // The centre pixel shows the cube, the corner shows the background.
        let c = &img.px[((24 * 64 + 32) * 4) as usize..][..3];
        let k = &img.px[0..3];
        assert!(c[0] > c[2], "{:?}", c);
        assert!(k[0] > 200 && k[2] > 200, "{:?}", k);
        let p = png(&img);
        assert_eq!(&p[..8], &PNG_SIG);
        let a = apng(&[img.clone(), img], 100);
        assert!(a.windows(4).any(|w| w == b"acTL"));
    }
}
