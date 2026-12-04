//! File formats: import (STL, OBJ, GLB) and export (STL, OBJ, GLB, 3MF,
//! STEP). Everything works on byte buffers; the caller does the file I/O.

use crate::json::Json;
use crate::lang::{Model, Unit};
use crate::math::{add, dot, normalize, scale, sub, Xform, V3};
use crate::mesh::Mesh;
use crate::util::{map_cap, FxHashMap};

// ----------------------------------------------------------------- import

/// Parse a mesh into model units of `unit_mm` millimetres. glTF files are in
/// metres and are converted; STL and OBJ carry no unit and are taken as
/// model units.
pub fn import_in(bytes: &[u8], ext: &str, unit_mm: f64) -> Result<Mesh, String> {
    let m = import(bytes, ext)?;
    Ok(if ext == "glb" { m.transform(&crate::math::Xform::scale([1000.0 / unit_mm; 3])) } else { m })
}

/// Parse a mesh from bytes as stored in the file (glTF: metres); `ext` is
/// the lowercase file extension.
pub fn import(bytes: &[u8], ext: &str) -> Result<Mesh, String> {
    let mut m = match ext {
        "stl" => import_stl(bytes)?,
        "obj" => import_obj(bytes)?,
        "glb" => import_glb(bytes)?,
        _ => return Err(format!("unsupported file type `.{}` (use .stl, .obj or .glb)", ext)),
    };
    m.weld_exact();
    m.compact();
    if m.tri.is_empty() {
        return Err("the file contains no triangles".into());
    }
    Ok(m)
}

fn rd_f32(b: &[u8], o: usize) -> f64 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f64
}
fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn import_stl(b: &[u8]) -> Result<Mesh, String> {
    let binary_ok = b.len() >= 84 && {
        let n = rd_u32(b, 80) as usize;
        84 + n * 50 == b.len()
    };
    let mut m = Mesh::new();
    if binary_ok {
        let n = rd_u32(b, 80) as usize;
        for i in 0..n {
            let o = 84 + i * 50 + 12;
            for k in 0..3 {
                m.pos.push([rd_f32(b, o + k * 12), rd_f32(b, o + k * 12 + 4), rd_f32(b, o + k * 12 + 8)]);
            }
            let s = (i * 3) as u32;
            m.tri.push([s, s + 1, s + 2]);
        }
        return Ok(m);
    }
    let text = std::str::from_utf8(b).map_err(|_| "not a valid STL file (binary size mismatch and not text)".to_string())?;
    let mut cur: Vec<V3> = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.first() {
            Some(&"vertex") => {
                if w.len() < 4 {
                    return Err(format!("STL line {}: bad vertex", ln + 1));
                }
                let p: Result<Vec<f64>, _> = w[1..4].iter().map(|s| s.parse::<f64>()).collect();
                let p = p.map_err(|_| format!("STL line {}: bad number", ln + 1))?;
                cur.push([p[0], p[1], p[2]]);
            }
            Some(&"endloop") => {
                if cur.len() >= 3 {
                    let s = m.pos.len() as u32;
                    m.pos.extend_from_slice(&cur);
                    for k in 1..cur.len() as u32 - 1 {
                        m.tri.push([s, s + k, s + k + 1]);
                    }
                }
                cur.clear();
            }
            _ => {}
        }
    }
    Ok(m)
}

fn import_obj(b: &[u8]) -> Result<Mesh, String> {
    let text = String::from_utf8_lossy(b);
    let mut m = Mesh::new();
    for (ln, line) in text.lines().enumerate() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.first() {
            Some(&"v") => {
                if w.len() < 4 {
                    return Err(format!("OBJ line {}: bad vertex", ln + 1));
                }
                let p: Result<Vec<f64>, _> = w[1..4].iter().map(|s| s.parse::<f64>()).collect();
                let p = p.map_err(|_| format!("OBJ line {}: bad number", ln + 1))?;
                m.pos.push([p[0], p[1], p[2]]);
            }
            Some(&"f") => {
                let mut idx = Vec::new();
                for t in &w[1..] {
                    let s = t.split('/').next().unwrap_or("");
                    let i: i64 = s.parse().map_err(|_| format!("OBJ line {}: bad face index", ln + 1))?;
                    let n = m.pos.len() as i64;
                    let k = if i < 0 { n + i } else { i - 1 };
                    if k < 0 || k >= n {
                        return Err(format!("OBJ line {}: face index out of range", ln + 1));
                    }
                    idx.push(k as u32);
                }
                for k in 1..idx.len().saturating_sub(1) {
                    m.tri.push([idx[0], idx[k], idx[k + 1]]);
                }
            }
            _ => {}
        }
    }
    Ok(m)
}

fn import_glb(b: &[u8]) -> Result<Mesh, String> {
    if b.len() < 20 || &b[0..4] != b"glTF" {
        return Err("not a GLB file".into());
    }
    let jlen = rd_u32(b, 12) as usize;
    if &b[16..20] != b"JSON" || 20 + jlen > b.len() {
        return Err("GLB: missing JSON chunk".into());
    }
    let j = Json::parse(std::str::from_utf8(&b[20..20 + jlen]).map_err(|_| "GLB: bad JSON")?)?;
    let mut bin: &[u8] = &[];
    let o = 20 + jlen;
    if o + 8 <= b.len() && &b[o + 4..o + 8] == b"BIN\0" {
        let blen = rd_u32(b, o) as usize;
        bin = &b[o + 8..(o + 8 + blen).min(b.len())];
    }
    let arr = |k: &str| j.get(k).and_then(|x| x.as_arr()).unwrap_or(&[]);
    let (accs, views, meshes, nodes) = (arr("accessors"), arr("bufferViews"), arr("meshes"), arr("nodes"));
    let num = |x: &Json, k: &str| x.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    let read_acc = |ai: usize| -> Result<(Vec<f64>, usize), String> {
        let a = accs.get(ai).ok_or("GLB: bad accessor")?;
        let v = views.get(num(a, "bufferView")).ok_or("GLB: bad buffer view")?;
        let count = num(a, "count");
        let ct = num(a, "componentType");
        let ncomp = match a.get("type").and_then(|t| t.as_str()).unwrap_or("SCALAR") {
            "VEC3" => 3,
            "VEC2" => 2,
            "VEC4" => 4,
            _ => 1,
        };
        let csize = match ct {
            5126 | 5125 => 4,
            5123 => 2,
            5121 => 1,
            _ => return Err("GLB: unsupported component type".into()),
        };
        let stride = v.get("byteStride").and_then(|s| s.as_f64()).map(|s| s as usize).unwrap_or(ncomp * csize);
        let base = num(v, "byteOffset") + num(a, "byteOffset");
        let mut out = Vec::with_capacity(count * ncomp);
        for i in 0..count {
            for c in 0..ncomp {
                let o = base + i * stride + c * csize;
                if o + csize > bin.len() {
                    return Err("GLB: accessor out of range".into());
                }
                out.push(match ct {
                    5126 => rd_f32(bin, o),
                    5125 => rd_u32(bin, o) as f64,
                    5123 => u16::from_le_bytes([bin[o], bin[o + 1]]) as f64,
                    _ => bin[o] as f64,
                });
            }
        }
        Ok((out, ncomp))
    };
    let mut m = Mesh::new();
    let add_mesh = |mi: usize, x: &Xform, m: &mut Mesh| -> Result<(), String> {
        let me = meshes.get(mi).ok_or("GLB: bad mesh index")?;
        for prim in me.get("primitives").and_then(|p| p.as_arr()).unwrap_or(&[]) {
            if prim.get("mode").and_then(|v| v.as_f64()).unwrap_or(4.0) != 4.0 {
                continue;
            }
            let pa = prim.get("attributes").and_then(|a| a.get("POSITION")).and_then(|v| v.as_f64()).ok_or("GLB: primitive without POSITION")? as usize;
            let (pv, _) = read_acc(pa)?;
            let s = m.pos.len() as u32;
            for c in pv.chunks(3) {
                m.pos.push(x.point([c[0], c[1], c[2]]));
            }
            let nv = (pv.len() / 3) as u32;
            let idx: Vec<u32> = match prim.get("indices").and_then(|v| v.as_f64()) {
                Some(ia) => read_acc(ia as usize)?.0.into_iter().map(|v| v as u32).collect(),
                None => (0..nv).collect(),
            };
            for t in idx.chunks(3) {
                if t.len() == 3 && t.iter().all(|&i| i < nv) {
                    let tr = [s + t[0], s + t[1], s + t[2]];
                    m.tri.push(if x.det() < 0.0 { [tr[0], tr[2], tr[1]] } else { tr });
                }
            }
        }
        Ok(())
    };
    let node_xf = |n: &Json| -> Xform {
        if let Some(mm) = n.get("matrix").and_then(|v| v.as_arr()) {
            let f: Vec<f64> = mm.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
            if f.len() == 16 {
                // Column-major 4x4.
                return Xform { m: [[f[0], f[4], f[8], f[12]], [f[1], f[5], f[9], f[13]], [f[2], f[6], f[10], f[14]]] };
            }
        }
        let vec = |k: &str, d: Vec<f64>| -> Vec<f64> {
            n.get(k).and_then(|v| v.as_arr()).map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()).unwrap_or(d)
        };
        let t = vec("translation", vec![0.0; 3]);
        let r = vec("rotation", vec![0.0, 0.0, 0.0, 1.0]);
        let s = vec("scale", vec![1.0; 3]);
        let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
        let rot = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ];
        let mut mm = [[0.0; 4]; 3];
        for i in 0..3 {
            for k in 0..3 {
                mm[i][k] = rot[i][k] * s[k];
            }
            mm[i][3] = t[i];
        }
        Xform { m: mm }
    };
    if nodes.is_empty() {
        for mi in 0..meshes.len() {
            add_mesh(mi, &Xform::identity(), &mut m)?;
        }
    } else {
        // Roots: nodes of the default scene, or nodes nobody references.
        let mut child = vec![false; nodes.len()];
        for n in nodes {
            for c in n.get("children").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                if let Some(i) = c.as_f64() {
                    if (i as usize) < child.len() {
                        child[i as usize] = true;
                    }
                }
            }
        }
        let mut stack: Vec<(usize, Xform, usize)> = (0..nodes.len()).filter(|&i| !child[i]).map(|i| (i, Xform::identity(), 0)).collect();
        stack.reverse();
        while let Some((ni, parent, depth)) = stack.pop() {
            if depth > 64 {
                return Err("GLB: node hierarchy too deep".into());
            }
            let n = &nodes[ni];
            let x = node_xf(n).then(&parent);
            if let Some(mi) = n.get("mesh").and_then(|v| v.as_f64()) {
                add_mesh(mi as usize, &x, &mut m)?;
            }
            for c in n.get("children").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                if let Some(i) = c.as_f64() {
                    if (i as usize) < nodes.len() {
                        stack.push((i as usize, x, depth + 1));
                    }
                }
            }
        }
    }
    Ok(m)
}

// ----------------------------------------------------------------- export

pub fn export(model: &Model, ext: &str) -> Result<Vec<u8>, String> {
    match ext {
        "stl" => Ok(stl(&model.merged())),
        "obj" => Ok(obj(model).into_bytes()),
        "glb" => Ok(glb(model)),
        "3mf" => Ok(threemf(model)),
        "step" | "stp" => Ok(step(model).into_bytes()),
        _ => Err(format!("unsupported output format `.{}` (use .stl, .obj, .glb, .3mf, .step, .png, .svg)", ext)),
    }
}

/// Binary STL.
pub fn stl(m: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + m.tri.len() * 50);
    let mut head = b"binary STL".to_vec();
    head.resize(80, b' ');
    out.extend_from_slice(&head);
    out.extend_from_slice(&(m.tri.len() as u32).to_le_bytes());
    for t in &m.tri {
        let n = normalize(m.tri_normal(t));
        for c in n {
            out.extend_from_slice(&(c as f32).to_le_bytes());
        }
        for &v in t {
            for c in m.pos[v as usize] {
                out.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

fn num(v: f64) -> String {
    crate::json::num_str(v)
}

pub fn obj(model: &Model) -> String {
    let mut s = format!("# units: {}\n", model.unit.name());
    let mut base = 1;
    for p in &model.parts {
        s += &format!("o {}\n", p.name);
        for v in &p.mesh.pos {
            s += &format!("v {} {} {}\n", num(v[0]), num(v[1]), num(v[2]));
        }
        for t in &p.mesh.tri {
            s += &format!("f {} {} {}\n", t[0] as usize + base, t[1] as usize + base, t[2] as usize + base);
        }
        base += p.mesh.pos.len();
    }
    s
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        crate::math::m::pow(((c + 0.055) / 1.055) as f64, 2.4) as f32
    }
}

/// Binary glTF 2.0, one mesh per part. Positions are stored in model units
/// (exact as 32-bit floats) and every node is scaled to metres.
pub fn glb(model: &Model) -> Vec<u8> {
    let to_m = model.unit.mm() / 1000.0;
    let mut bin: Vec<u8> = Vec::new();
    let (mut accessors, mut views, mut meshes, mut nodes, mut mats) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, p) in model.parts.iter().enumerate() {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let off = bin.len();
        for v in &p.mesh.pos {
            for c in 0..3 {
                let x = v[c] as f32;
                lo[c] = lo[c].min(x as f64);
                hi[c] = hi[c].max(x as f64);
                bin.extend_from_slice(&x.to_le_bytes());
            }
        }
        views.push(Json::obj().with("buffer", 0usize).with("byteOffset", off).with("byteLength", bin.len() - off).with("target", 34962usize));
        let ioff = bin.len();
        for t in &p.mesh.tri {
            for &v in t {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
        views.push(Json::obj().with("buffer", 0usize).with("byteOffset", ioff).with("byteLength", bin.len() - ioff).with("target", 34963usize));
        let vi = views.len();
        accessors.push(
            Json::obj()
                .with("bufferView", vi - 2)
                .with("componentType", 5126usize)
                .with("count", p.mesh.pos.len())
                .with("type", "VEC3")
                .with("min", Json::Arr(lo.iter().map(|x| Json::Num(*x)).collect()))
                .with("max", Json::Arr(hi.iter().map(|x| Json::Num(*x)).collect())),
        );
        accessors.push(Json::obj().with("bufferView", vi - 1).with("componentType", 5125usize).with("count", p.mesh.tri.len() * 3).with("type", "SCALAR"));
        let c = p.color;
        mats.push(
            Json::obj().with("name", p.name.as_str()).with(
                "pbrMetallicRoughness",
                Json::obj()
                    .with(
                        "baseColorFactor",
                        Json::Arr(vec![
                            Json::Num(srgb_to_linear(c[0]) as f64),
                            Json::Num(srgb_to_linear(c[1]) as f64),
                            Json::Num(srgb_to_linear(c[2]) as f64),
                            Json::Num(1.0),
                        ]),
                    )
                    .with("metallicFactor", 0.0)
                    .with("roughnessFactor", 0.6),
            ),
        );
        meshes.push(Json::obj().with("name", p.name.as_str()).with(
            "primitives",
            Json::Arr(vec![
                Json::obj().with("attributes", Json::obj().with("POSITION", 2 * i)).with("indices", 2 * i + 1).with("material", i).with("mode", 4usize),
            ]),
        ));
        nodes.push(Json::obj().with("name", p.name.as_str()).with("mesh", i).with("scale", Json::Arr(vec![Json::Num(to_m); 3])));
    }
    let doc = Json::obj()
        .with("asset", Json::obj().with("version", "2.0").with("generator", "claykit"))
        .with("scene", 0usize)
        .with("scenes", Json::Arr(vec![Json::obj().with("nodes", Json::Arr((0..nodes.len()).map(Json::from).collect()))]))
        .with("nodes", Json::Arr(nodes))
        .with("meshes", Json::Arr(meshes))
        .with("materials", Json::Arr(mats))
        .with("accessors", Json::Arr(accessors))
        .with("bufferViews", Json::Arr(views))
        .with("buffers", Json::Arr(vec![Json::obj().with("byteLength", bin.len())]));
    let mut js = doc.to_string().into_bytes();
    while !js.len().is_multiple_of(4) {
        js.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + js.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for i in 0..256u32 {
        let mut c = i;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        table[i as usize] = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

/// Minimal deterministic ZIP writer (deflate, fixed timestamps).
pub fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let comp = miniz_oxide::deflate::compress_to_vec(data, 6);
        let crc = crc32(data);
        let off = out.len() as u32;
        let header = |sig: u32, central: bool| -> Vec<u8> {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&8u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0x21u16.to_le_bytes());
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                h.extend_from_slice(&0u16.to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&off.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend_from_slice(&header(0x0403_4b50, false));
        out.extend_from_slice(&comp);
        central.extend_from_slice(&header(0x0201_4b50, true));
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 3MF package with one object per part and per-part colours.
pub fn threemf(model: &Model) -> Vec<u8> {
    let unit = match model.unit {
        Unit::Mm => "millimeter",
        Unit::Cm => "centimeter",
        Unit::M => "meter",
        Unit::In => "inch",
    };
    let mut x = String::new();
    x += "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    x += &format!("<model unit=\"{}\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n", unit);
    x += " <resources>\n  <basematerials id=\"1\">\n";
    for p in &model.parts {
        let c = p.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        x += &format!("   <base name=\"{}\" displaycolor=\"#{:02X}{:02X}{:02X}\"/>\n", xml_escape(&p.name), c[0], c[1], c[2]);
    }
    x += "  </basematerials>\n";
    for (i, p) in model.parts.iter().enumerate() {
        x += &format!("  <object id=\"{}\" name=\"{}\" type=\"model\" pid=\"1\" pindex=\"{}\">\n   <mesh>\n    <vertices>\n", i + 2, xml_escape(&p.name), i);
        for v in &p.mesh.pos {
            x += &format!("     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n", num(v[0]), num(v[1]), num(v[2]));
        }
        x += "    </vertices>\n    <triangles>\n";
        for t in &p.mesh.tri {
            x += &format!("     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n", t[0], t[1], t[2]);
        }
        x += "    </triangles>\n   </mesh>\n  </object>\n";
    }
    x += " </resources>\n <build>\n";
    for i in 0..model.parts.len() {
        x += &format!("  <item objectid=\"{}\"/>\n", i + 2);
    }
    x += " </build>\n</model>\n";
    let types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>\n";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>\n";
    zip(&[("[Content_Types].xml", types.as_bytes().to_vec()), ("_rels/.rels", rels.as_bytes().to_vec()), ("3D/3dmodel.model", x.into_bytes())])
}

/// STEP AP214 with a faceted boundary representation: every flat region of
/// the mesh becomes one planar face (curved surfaces stay faceted).
pub fn step(model: &Model) -> String {
    let mut w = StepWriter { lines: Vec::new() };
    let unit = match model.unit {
        Unit::Mm => "(.MILLI.,.METRE.)",
        Unit::Cm => "(.CENTI.,.METRE.)",
        Unit::M => "($,.METRE.)",
        Unit::In => "",
    };
    let len_unit = if model.unit == Unit::In {
        let mm = w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )".into());
        let mv = w.add(format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#{})", mm));
        let dim = w.add("DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.)".into());
        w.add(format!("( CONVERSION_BASED_UNIT('INCH',#{}) LENGTH_UNIT() NAMED_UNIT(#{}) )", mv, dim))
    } else {
        w.add(format!("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT{} )", unit))
    };
    let ang = w.add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )".into());
    let sol = w.add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )".into());
    // Twice the largest merge tolerance, and at least 1e-7.
    let accuracy = model.parts.iter().filter(|p| !p.mesh.tri.is_empty()).map(|p| 2.0 * step_tol(&p.mesh)).fold(1e-7, f64::max);
    let unc = w.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),#{},'distance_accuracy_value','confusion accuracy')", fnum(accuracy), len_unit));
    let ctx = w.add(format!(
        "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{},#{},#{})) REPRESENTATION_CONTEXT('Context3D','3D Context') )",
        unc, len_unit, ang, sol
    ));
    let app = w.add("APPLICATION_CONTEXT('automotive_design')".into());
    w.add(format!("APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{})", app));
    let pctx = w.add(format!("PRODUCT_CONTEXT('',#{},'mechanical')", app));
    let pdctx = w.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{},'design')", app));
    let origin = w.add("CARTESIAN_POINT('',(0.,0.,0.))".into());
    let dz = w.add("DIRECTION('',(0.,0.,1.))".into());
    let dx = w.add("DIRECTION('',(1.,0.,0.))".into());
    let world = w.add(format!("AXIS2_PLACEMENT_3D('',#{},#{},#{})", origin, dz, dx));
    let mut solids = Vec::new();
    for p in &model.parts {
        if let Some(s) = step_solid(&mut w, &p.mesh, &p.name) {
            solids.push(s);
        }
    }
    let list: Vec<String> = solids.iter().map(|s| format!("#{}", s)).collect();
    let rep = w.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({},#{}),#{})", list.join(","), world, ctx));
    let name = model.parts.first().map(|p| p.name.clone()).unwrap_or_else(|| "model".into());
    let prod = w.add(format!("PRODUCT('{}','{}','',(#{}))", step_str(&name), step_str(&name), pctx));
    let form = w.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{})", prod));
    let pd = w.add(format!("PRODUCT_DEFINITION('design','',#{},#{})", form, pdctx));
    let pds = w.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{})", pd));
    w.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{},#{})", pds, rep));
    w.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{}))", prod));
    let mut s = String::new();
    s += "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('claykit model'),'2;1');\n";
    s += &format!("FILE_NAME('{}.step','2000-01-01T00:00:00',(''),(''),'claykit','claykit','');\n", step_str(&name));
    s += "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n";
    for (i, l) in w.lines.iter().enumerate() {
        s += &format!("#{}={};\n", i + 1, l);
    }
    s += "ENDSEC;\nEND-ISO-10303-21;\n";
    s
}

struct StepWriter {
    lines: Vec<String>,
}

impl StepWriter {
    fn add(&mut self, l: String) -> usize {
        self.lines.push(l);
        self.lines.len()
    }
}

/// Coplanarity tolerance for merging triangles into STEP faces.
fn step_tol(mesh: &Mesh) -> f64 {
    crate::boolean::grid_quantum(&[mesh])
}

fn step_str(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii() && *c != '\'' && *c != '\\').collect()
}

fn fnum(v: f64) -> String {
    let s = num(v);
    if s.contains('.') || s.contains('e') {
        s.replace('e', "E")
    } else {
        format!("{}.", s)
    }
}

fn step_solid(w: &mut StepWriter, mesh: &Mesh, name: &str) -> Option<usize> {
    if mesh.tri.is_empty() {
        return None;
    }
    // Faces: flat regions with simple boundary loops, else single triangles.
    // Triangles are merged when every vertex lies within one boolean grid
    // step of the face plane (booleans round new vertices to that grid); the
    // file declares an uncertainty larger than that step.
    let tol = step_tol(mesh);
    let ft = crate::ops::features_tol(mesh, tol, 0.999).ok();
    // (normal, point on the plane, loops)
    let mut faces: Vec<(V3, V3, Vec<Vec<u32>>)> = Vec::new();
    let single = |faces: &mut Vec<(V3, V3, Vec<Vec<u32>>)>, tr: &[u32; 3]| {
        faces.push((normalize(mesh.tri_normal(tr)), mesh.pos[tr[0] as usize], vec![tr.to_vec()]));
    };
    match &ft {
        Some(ft) => {
            for f in 0..ft.faces.len() as u32 {
                let face = &ft.faces[f as usize];
                // The plane through the area-weighted centroid; keep the
                // merged face only if every vertex is within `tol` of it.
                let (mut c, mut area) = ([0.0; 3], 0.0);
                for &t in &face.tris {
                    let tr = mesh.tri[t as usize];
                    let a = mesh.tri_area(&tr);
                    for &v in &tr {
                        c = add(c, scale(mesh.pos[v as usize], a / 3.0));
                    }
                    area += a;
                }
                let c = scale(c, 1.0 / area.max(1e-300));
                let n = face.normal;
                let flat = area > 0.0 && face.tris.iter().all(|&t| mesh.tri[t as usize].iter().all(|&v| dot(sub(mesh.pos[v as usize], c), n).abs() <= tol));
                match crate::ops::face_loops(mesh, ft, f) {
                    Ok(loops) if flat && !loops.is_empty() => faces.push((n, c, loops)),
                    _ => {
                        for &t in &face.tris {
                            single(&mut faces, &mesh.tri[t as usize]);
                        }
                    }
                }
            }
        }
        None => {
            for tr in &mesh.tri {
                single(&mut faces, tr);
            }
        }
    }
    let mut vp: FxHashMap<u32, usize> = map_cap(mesh.pos.len());
    let mut edges: FxHashMap<(u32, u32), usize> = map_cap(mesh.tri.len() * 2);
    let mut face_ids = Vec::new();
    for (n, c, loops) in &faces {
        let mut bounds = Vec::new();
        for (li, l) in loops.iter().enumerate() {
            let mut oes = Vec::new();
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                for v in [a, b] {
                    if !vp.contains_key(&v) {
                        let p = mesh.pos[v as usize];
                        let cp = w.add(format!("CARTESIAN_POINT('',({},{},{}))", fnum(p[0]), fnum(p[1]), fnum(p[2])));
                        let id = w.add(format!("VERTEX_POINT('',#{})", cp));
                        vp.insert(v, id);
                    }
                }
                let key = (a.min(b), a.max(b));
                let eid = match edges.get(&key) {
                    Some(&e) => e,
                    None => {
                        let (pa, pb) = (mesh.pos[key.0 as usize], mesh.pos[key.1 as usize]);
                        let d = sub(pb, pa);
                        let l = crate::math::len(d);
                        let dn = normalize(d);
                        let cp = w.add(format!("CARTESIAN_POINT('',({},{},{}))", fnum(pa[0]), fnum(pa[1]), fnum(pa[2])));
                        let dir = w.add(format!("DIRECTION('',({},{},{}))", fnum(dn[0]), fnum(dn[1]), fnum(dn[2])));
                        let vec = w.add(format!("VECTOR('',#{},{})", dir, fnum(l)));
                        let line = w.add(format!("LINE('',#{},#{})", cp, vec));
                        let e = w.add(format!("EDGE_CURVE('',#{},#{},#{},.T.)", vp[&key.0], vp[&key.1], line));
                        edges.insert(key, e);
                        e
                    }
                };
                let same = a == key.0;
                oes.push(w.add(format!("ORIENTED_EDGE('',*,*,#{},{})", eid, if same { ".T." } else { ".F." })));
            }
            let list: Vec<String> = oes.iter().map(|e| format!("#{}", e)).collect();
            let lp = w.add(format!("EDGE_LOOP('',({}))", list.join(",")));
            let kind = if li == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" };
            bounds.push(w.add(format!("{}('',#{},.T.)", kind, lp)));
        }
        let p0 = mesh.pos[loops[0][0] as usize];
        let p1 = mesh.pos[loops[0][1] as usize];
        let rx = normalize(sub(sub(p1, p0), scale(*n, dot(sub(p1, p0), *n))));
        let rx = if rx.iter().all(|c| c.is_finite()) && crate::math::len(rx) > 0.5 { rx } else { normalize(crate::math::perp(*n)) };
        let cp = w.add(format!("CARTESIAN_POINT('',({},{},{}))", fnum(c[0]), fnum(c[1]), fnum(c[2])));
        let dn = w.add(format!("DIRECTION('',({},{},{}))", fnum(n[0]), fnum(n[1]), fnum(n[2])));
        let dr = w.add(format!("DIRECTION('',({},{},{}))", fnum(rx[0]), fnum(rx[1]), fnum(rx[2])));
        let ax = w.add(format!("AXIS2_PLACEMENT_3D('',#{},#{},#{})", cp, dn, dr));
        let pl = w.add(format!("PLANE('',#{})", ax));
        let list: Vec<String> = bounds.iter().map(|b| format!("#{}", b)).collect();
        face_ids.push(w.add(format!("ADVANCED_FACE('',({}),#{},.T.)", list.join(","), pl)));
    }
    let list: Vec<String> = face_ids.iter().map(|f| format!("#{}", f)).collect();
    let shell = w.add(format!("CLOSED_SHELL('',({}))", list.join(",")));
    Some(w.add(format!("MANIFOLD_SOLID_BREP('{}',#{})", step_str(name), shell)))
}
