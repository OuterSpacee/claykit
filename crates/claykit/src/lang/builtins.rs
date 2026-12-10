//! Built-in functions, methods and solid properties.

use super::eval::{check_valid, empty_offset_error, make_profile, need_profile, ops_err, parse_color, xform_value, Args, Ev};
use super::parse::Pos;
use super::value::{Profile, Shape, Value};
use super::Error;
use crate::boolean::BoolOp;
use crate::math::{self, m, Rng, Xform, V3};
use crate::mesh::Mesh;
use crate::ops;
use crate::poly2d::{self, P2};
use crate::prim;
use crate::sdf::Field;
use crate::util::fmt_num;
use std::rc::Rc;

fn num_list(v: &Value, p: Pos, what: &str) -> Result<Vec<f64>, Error> {
    match v {
        Value::List(l) => l
            .iter()
            .map(|x| match x {
                Value::Num(n) => Ok(*n),
                _ => Err(Error::pos(p, format!("{} must be a list of numbers", what))),
            })
            .collect(),
        _ => Err(Error::pos(p, format!("{} must be a list of numbers, got {}", what, v.type_name()))),
    }
}

fn points3(v: &Value, p: Pos, what: &str) -> Result<Vec<V3>, Error> {
    match v {
        Value::List(l) => l.iter().map(|x| x.as_vec3().ok_or_else(|| Error::pos(p, format!("{} must be a list of [x, y, z] points", what)))).collect(),
        _ => Err(Error::pos(p, format!("{} must be a list of [x, y, z] points, got {}", what, v.type_name()))),
    }
}

fn radius(a: &Args, rname: &str) -> Result<f64, Error> {
    if a.a_has("d") {
        if a.a_has(rname) {
            return Err(Error::pos(a.a_at("d"), format!("{}(): give either `{}` or `d`, not both", a.a_name(), rname)));
        }
        Ok(a.a_pos("d")? / 2.0)
    } else {
        a.a_pos(rname)
    }
}

fn base_on_floor(mesh: Mesh, h: f64, center: bool) -> Mesh {
    if center {
        mesh
    } else {
        mesh.translate([0.0, 0.0, h / 2.0])
    }
}

fn field_of(ev: &mut Ev, v: &Value, p: Pos) -> Result<Rc<Field>, Error> {
    match v {
        Value::Field(f) => Ok(f.clone()),
        Value::Solid(s) => Ok(Rc::new(Field::from_mesh(&s.mesh))),
        Value::List(_) => {
            let s = ev.as_solid(v, p, "list")?;
            Ok(Rc::new(Field::from_mesh(&s.mesh)))
        }
        _ => Err(Error::pos(p, format!("expected an organic shape or solid, got {}", v.type_name()))),
    }
}

fn extrude_profile(ev: &mut Ev, pr: &Profile, h: f64, p: Pos) -> Result<Mesh, Error> {
    let outer = prim::extrude(&pr.outer, h).map_err(|e| ops_err(p, "extrude", e))?;
    if pr.holes.is_empty() {
        return Ok(outer);
    }
    let mut cut = Vec::new();
    for hole in &pr.holes {
        let mut hp = hole.clone();
        hp.reverse();
        cut.push(prim::extrude(&hp, h + 2.0).map_err(|e| ops_err(p, "extrude", e))?.translate([0.0, 0.0, -1.0]));
    }
    let c = crate::boolean::union_all(cut).map_err(|e| ev.bool_err("union", &["holes".into()], e, p))?;
    crate::boolean::boolean(&outer, &c, BoolOp::Difference).map_err(|e| ev.bool_err("difference", &["outline".into(), "holes".into()], e, p))
}

pub(crate) fn call(ev: &mut Ev, n: &str, a: &Args, p: Pos) -> Result<Value, Error> {
    let num = |x: f64| Ok(Value::Num(x));
    match n {
        "box" => {
            let s = if a.a_has("size") {
                a.a_vec3("size")?
            } else {
                let x = a.a_pos("x")?;
                let y = if a.a_has("y") { a.a_pos("y")? } else { x };
                let z = if a.a_has("z") { a.a_pos("z")? } else { x };
                [x, y, z]
            };
            if s.iter().any(|v| !(*v > 0.0)) {
                return Err(Error::pos(p, "box(): sizes must be greater than 0"));
            }
            let mesh = base_on_floor(prim::cuboid(s[0], s[1], s[2]), s[2], a.a_bool("center", false)?);
            Ok(ev.shape(mesh, "box", p))
        }
        "cube" => {
            let s = a.a_pos("s")?;
            Ok(ev.shape(base_on_floor(prim::cuboid(s, s, s), s, a.a_bool("center", false)?), "cube", p))
        }
        "cyl" => {
            let r = radius(a, "r")?;
            let h = a.a_pos("h")?;
            let seg = ev.seg(a)?;
            Ok(ev.shape(base_on_floor(prim::cylinder(r, h, seg), h, a.a_bool("center", false)?), "cyl", p))
        }
        "cone" => {
            let r1 = a.a_num("r1")?;
            let r2 = a.a_num("r2")?;
            let h = a.a_pos("h")?;
            if r1 < 0.0 || r2 < 0.0 || (r1 == 0.0 && r2 == 0.0) {
                return Err(Error::pos(p, "cone(): radii must be >= 0 and not both 0"));
            }
            let seg = ev.seg(a)?;
            Ok(ev.shape(base_on_floor(prim::cone(r1, r2, h, seg), h, a.a_bool("center", false)?), "cone", p))
        }
        "sphere" => {
            let r = radius(a, "r")?;
            let seg = ev.seg(a)?;
            Ok(ev.shape(prim::sphere(r, seg), "sphere", p))
        }
        "torus" => {
            let big = a.a_pos("R")?;
            let r = a.a_pos("r")?;
            if r >= big {
                return Err(Error::pos(p, "torus(): the tube radius `r` must be smaller than `R`"));
            }
            let seg = ev.seg(a)?;
            Ok(ev.shape(prim::torus(big, r, seg, (seg / 2).max(8)), "torus", p))
        }
        "text" => {
            let txt = a.a_str("s", "")?;
            let size = if a.a_has("size") { a.a_pos("size")? } else { 10.0 };
            let h = if a.a_has("h") { a.a_pos("h")? } else { 1.0 };
            let width = if a.a_has("width") { a.a_pos("width")? } else { size * 0.12 };
            let seg = if a.a_has("seg") { a.a_int("seg", 3, 1024)? } else { 12 };
            let mesh = crate::text::text(&txt, size, h, width, seg / 2).map_err(|e| Error::pos(p, format!("text(): {}", e)))?;
            // Centred in x and y, standing on z = 0, like the other solids.
            let c = mesh.bbox().center();
            Ok(ev.shape(mesh.translate([-c[0], -c[1], 0.0]), "text", p))
        }
        "extrude" => {
            let pr = need_profile(a.a_val("profile")?, a.a_at("profile"), "extrude")?;
            let h = a.a_pos("h")?;
            let mesh = extrude_profile(ev, &pr, h, p)?;
            let mesh = if a.a_bool("center", false)? { mesh.translate([0.0, 0.0, -h / 2.0]) } else { mesh };
            Ok(ev.shape(mesh, "extrude", p))
        }
        "revolve" => {
            let pr = need_profile(a.a_val("profile")?, a.a_at("profile"), "revolve")?;
            let ang = a.a_num_or("angle", 360.0)?;
            let seg = ev.seg(a)?;
            if pr.outer.iter().any(|q| q[0] < 0.0) {
                return Err(Error::pos(p, "revolve(): the profile must lie at x >= 0 (x is the distance from the z axis)"));
            }
            let mut mesh = prim::revolve(&pr.outer, ang, seg).map_err(|e| ops_err(p, "revolve", e))?;
            for hole in &pr.holes {
                let mut hp = hole.clone();
                hp.reverse();
                let hm = prim::revolve(&hp, ang, seg).map_err(|e| ops_err(p, "revolve", e))?;
                mesh =
                    crate::boolean::boolean(&mesh, &hm, BoolOp::Difference).map_err(|e| ev.bool_err("difference", &["outline".into(), "hole".into()], e, p))?;
            }
            Ok(ev.shape(mesh, "revolve", p))
        }
        "sweep" => {
            let pr = need_profile(a.a_val("profile")?, a.a_at("profile"), "sweep")?;
            let path = points3(a.a_val("path")?, a.a_at("path"), "sweep(): `path`")?;
            let mesh = ops::sweep(&pr.outer, &path).map_err(|e| ops_err(p, "sweep", e))?;
            check_valid(&mesh, p, "sweep", "sweep")?;
            Ok(ev.shape(mesh, "sweep", p))
        }
        "loft" => {
            let list = match a.a_val("profiles")? {
                Value::List(l) => l.clone(),
                v => return Err(Error::pos(a.a_at("profiles"), format!("loft(): `profiles` must be a list of profiles, got {}", v.type_name()))),
            };
            let zs = num_list(a.a_val("z")?, a.a_at("z"), "loft(): `z`")?;
            if zs.len() != list.len() || list.len() < 2 {
                return Err(Error::pos(p, "loft(): give at least 2 profiles and one z height per profile"));
            }
            let mut prs = Vec::new();
            for v in list.iter() {
                prs.push(need_profile(v, a.a_at("profiles"), "loft")?);
            }
            let outs: Vec<Vec<P2>> = prs.iter().map(|pr| pr.outer.clone()).collect();
            let mut mesh = ops::loft(&outs, &zs).map_err(|e| ops_err(p, "loft", e))?;
            check_valid(&mesh, p, "loft", "loft")?;
            // Holes: the i-th hole of every profile is lofted the same way
            // (and carried straight on past both ends) and cut out.
            let nh = prs[0].holes.len();
            if let Some(i) = prs.iter().position(|pr| pr.holes.len() != nh) {
                return Err(Error::pos(
                    a.a_at("profiles"),
                    format!("loft(): every profile needs the same number of holes (profile 1 has {}, profile {} has {})", nh, i + 1, prs[i].holes.len()),
                )
                .hint("loft the outlines and subtract the holes as separate solids"));
            }
            if nh > 0 {
                let ext = (zs[zs.len() - 1] - zs[0]) * 0.05;
                let mut hz = vec![zs[0] - ext];
                hz.extend_from_slice(&zs);
                hz.push(zs[zs.len() - 1] + ext);
                let mut cut = Vec::new();
                for h in 0..nh {
                    let mut hp: Vec<Vec<P2>> = prs.iter().map(|pr| pr.holes[h].clone()).collect();
                    hp.insert(0, hp[0].clone());
                    hp.push(hp[hp.len() - 1].clone());
                    let hm = ops::loft(&hp, &hz).map_err(|e| ops_err(p, "loft of a hole", e))?;
                    check_valid(&hm, p, "loft", "loft of a hole")?;
                    cut.push(hm);
                }
                let c = crate::boolean::union_all(cut).map_err(|e| ev.bool_err("union", &["holes".into()], e, p))?;
                mesh =
                    crate::boolean::boolean(&mesh, &c, BoolOp::Difference).map_err(|e| ev.bool_err("difference", &["outline".into(), "holes".into()], e, p))?;
            }
            Ok(ev.shape(mesh, "loft", p))
        }
        "rect" => {
            let w = a.a_pos("w")?;
            let h = if a.a_has("h") { a.a_pos("h")? } else { w };
            let (x0, y0) = if a.a_bool("center", true)? { (-w / 2.0, -h / 2.0) } else { (0.0, 0.0) };
            Ok(Value::Profile(Rc::new(Profile { outer: vec![[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]], holes: vec![] })))
        }
        "circle" => {
            let r = radius(a, "r")?;
            let seg = ev.seg(a)?;
            Ok(Value::Profile(Rc::new(Profile { outer: poly2d::circle(r, seg), holes: vec![] })))
        }
        "ngon" => {
            let k = a.a_int("n", 3, 1024)?;
            let r = a.a_pos("r")?;
            Ok(Value::Profile(Rc::new(Profile { outer: poly2d::circle(r, k), holes: vec![] })))
        }
        "polygon" => {
            let v = a.a_val("points")?;
            let pts: Option<Vec<P2>> = match v {
                Value::List(l) => l.iter().map(|x| x.as_p2()).collect(),
                _ => None,
            };
            let pts = pts.ok_or_else(|| Error::pos(a.a_at("points"), "polygon(): `points` must be a list of [x, y] points"))?;
            Ok(Value::Profile(Rc::new(make_profile(pts, p)?)))
        }
        "ball" => Ok(Value::Field(Rc::new(Field::sphere(a.a_pos("r")?)))),
        "ellipsoid" => {
            let r = if let Some(v) = a.a_val("rx").ok().and_then(|v| v.as_vec3()) {
                v
            } else {
                let rx = a.a_pos("rx")?;
                [rx, if a.a_has("ry") { a.a_pos("ry")? } else { rx }, if a.a_has("rz") { a.a_pos("rz")? } else { rx }]
            };
            if r.iter().any(|x| !(*x > 0.0)) {
                return Err(Error::pos(p, "ellipsoid(): radii must be greater than 0"));
            }
            Ok(Value::Field(Rc::new(Field::ellipsoid(r))))
        }
        "capsule" => Ok(Value::Field(Rc::new(Field::capsule(a.a_vec3("a")?, a.a_vec3("b")?, a.a_pos("r")?)))),
        "tube" => {
            let pts = points3(a.a_val("points")?, a.a_at("points"), "tube(): `points`")?;
            if pts.len() < 2 {
                return Err(Error::pos(p, "tube(): needs at least 2 points"));
            }
            let rs = match a.a_val("r")? {
                Value::Num(r) if *r > 0.0 => vec![*r; pts.len()],
                v @ Value::List(_) => {
                    let rs = num_list(v, a.a_at("r"), "tube(): `r`")?;
                    if rs.len() != pts.len() || rs.iter().any(|x| !(*x > 0.0)) {
                        return Err(Error::pos(a.a_at("r"), "tube(): `r` must be a positive number or one positive radius per point"));
                    }
                    rs
                }
                _ => return Err(Error::pos(a.a_at("r"), "tube(): `r` must be a positive number")),
            };
            Ok(Value::Field(Rc::new(Field::tube(pts, rs))))
        }
        "blend" => {
            let items = match a.a_val("items")? {
                Value::List(l) => l.clone(),
                v => return Err(Error::pos(a.a_at("items"), format!("blend(): `items` must be a list of shapes, got {}", v.type_name()))),
            };
            if items.is_empty() {
                return Err(Error::pos(p, "blend(): `items` is empty"));
            }
            let mut fs = Vec::new();
            for it in items.iter() {
                fs.push(field_of(ev, it, a.a_at("items"))?);
            }
            let k = if a.a_has("k") {
                a.a_num("k")?
            } else {
                let mut bb = math::Bbox::empty();
                for f in &fs {
                    bb = bb.union(&f.bbox);
                }
                bb.diag() * 0.03
            };
            if !(k >= 0.0) {
                return Err(Error::pos(a.a_at("k"), "blend(): `k` must be >= 0"));
            }
            Ok(Value::Field(Rc::new(Field::blend(k, fs))))
        }
        "union" => {
            let v = a.a_val("items")?.clone();
            match &v {
                Value::List(l) if l.iter().all(|x| matches!(x, Value::Field(_))) && !l.is_empty() => {
                    let fs = l.iter().map(|x| if let Value::Field(f) = x { f.clone() } else { unreachable!() }).collect();
                    Ok(Value::Field(Rc::new(Field::union(fs))))
                }
                _ => Ok(Value::Solid(ev.as_solid(&v, p, "union")?)),
            }
        }
        "difference" => {
            let base = a.a_val("a")?.clone();
            let items = a.a_val("items")?.clone();
            ev.boolean_values(BoolOp::Difference, base, items, p)
        }
        "intersection" => {
            let items = match a.a_val("items")? {
                Value::List(l) if l.len() >= 2 => l.clone(),
                _ => return Err(Error::pos(p, "intersection(): `items` must be a list of at least 2 solids")),
            };
            let mut acc = items[0].clone();
            for it in items.iter().skip(1) {
                acc = ev.boolean_values(BoolOp::Intersection, acc, it.clone(), p)?;
            }
            Ok(acc)
        }
        "import" => {
            let path = match a.a_val("path")? {
                Value::Str(s) => s.to_string(),
                v => return Err(Error::pos(a.a_at("path"), format!("import(): `path` must be a string, got {}", v.type_name()))),
            };
            let bytes = ev.host().read_file(&path).map_err(|e| Error::pos(p, format!("import(): {}", e)))?;
            let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let mesh = crate::io::import_in(&bytes, &ext, ev.unit_mm()).map_err(|e| Error::pos(p, format!("import(\"{}\"): {}", path, e)))?;
            let label: Rc<str> = format!("<{}>", path.rsplit(['/', '\\']).next().unwrap_or(&path)).into();
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: None, label })))
        }
        "volume" | "area" | "bbox" => {
            let v = a.a_val("s")?.clone();
            let s = ev.as_solid(&v, a.a_at("s"), "shape")?;
            solid_prop(&s, n, p)
        }
        "clearance" | "overlap" => {
            let va = a.a_val("a")?.clone();
            let vb = a.a_val("b")?.clone();
            let sa = ev.as_solid(&va, a.a_at("a"), "a")?;
            let sb = ev.as_solid(&vb, a.a_at("b"), "b")?;
            if n == "clearance" {
                num(ops::clearance(&sa.mesh, &sb.mesh))
            } else {
                let i = crate::boolean::boolean(&sa.mesh, &sb.mesh, BoolOp::Intersection)
                    .map_err(|e| ev.bool_err("intersection", &[sa.label.to_string(), sb.label.to_string()], e, p))?;
                num(i.volume().max(0.0))
            }
        }
        "section" => {
            let v = a.a_val("s")?.clone();
            let s = ev.as_solid(&v, a.a_at("s"), "shape")?;
            let given: Vec<(usize, &str)> = [(0, "x"), (1, "y"), (2, "z")].into_iter().filter(|(_, k)| a.a_has(k)).collect();
            if given.len() != 1 {
                return Err(Error::pos(p, "section(): give exactly one plane, e.g. section(part, z=5)"));
            }
            let (axis, k) = given[0];
            let c = a.a_num(k)?;
            let sec = ops::section(&s.mesh, axis, c);
            Ok(Value::obj(vec![("area", Value::Num(sec.area)), ("perimeter", Value::Num(sec.perimeter)), ("loops", Value::Num(sec.loops as f64))]))
        }
        "sin" => num(m::sincos_deg(a.a_num("deg")?).0),
        "cos" => num(m::sincos_deg(a.a_num("deg")?).1),
        "tan" => {
            let (s, c) = m::sincos_deg(a.a_num("deg")?);
            if c == 0.0 {
                return Err(Error::pos(p, "tan() is undefined at this angle"));
            }
            num(s / c)
        }
        "asin" | "acos" => {
            let x = a.a_num("x")?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(Error::pos(p, format!("{}() needs a value from -1 to 1, got {}", n, fmt_num(x))));
            }
            num(m::deg(if n == "asin" { m::asin(x) } else { m::acos(x) }))
        }
        "atan" => num(m::deg(m::atan(a.a_num("x")?))),
        "atan2" => num(m::deg(m::atan2(a.a_num("y")?, a.a_num("x")?))),
        "sqrt" => {
            let x = a.a_num("x")?;
            if x < 0.0 {
                return Err(Error::pos(p, format!("sqrt() of a negative number ({})", fmt_num(x))));
            }
            num(m::sqrt(x))
        }
        "abs" => num(a.a_num("x")?.abs()),
        "floor" => num(m::floor(a.a_num("x")?)),
        "ceil" => num(m::ceil(a.a_num("x")?)),
        "round" => num(m::round(a.a_num("x")?)),
        "pow" => num(m::pow(a.a_num("x")?, a.a_num("y")?)),
        "exp" => num(m::exp(a.a_num("x")?)),
        "ln" | "log10" => {
            let x = a.a_num("x")?;
            if x <= 0.0 {
                return Err(Error::pos(p, format!("{}() needs a positive number", n)));
            }
            num(if n == "ln" { m::ln(x) } else { m::log10(x) })
        }
        "min" | "max" => {
            let mut vals = Vec::new();
            for k in ["a", "b", "c", "d"] {
                if a.a_has(k) {
                    match a.a_val(k)? {
                        Value::Num(x) => vals.push(*x),
                        v @ Value::List(_) => vals.extend(num_list(v, a.a_at(k), &format!("{}()", n))?),
                        v => return Err(Error::pos(a.a_at(k), format!("{}() needs numbers, got {}", n, v.type_name()))),
                    }
                }
            }
            if vals.is_empty() {
                return Err(Error::pos(p, format!("{}() needs at least one number", n)));
            }
            num(if n == "min" { vals.iter().cloned().fold(f64::INFINITY, f64::min) } else { vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max) })
        }
        "clamp" => num(a.a_num("x")?.max(a.a_num("lo")?).min(a.a_num("hi")?)),
        "lerp" => {
            let t = a.a_num("t")?;
            match (a.a_val("a")?, a.a_val("b")?) {
                (Value::Num(x), Value::Num(y)) => num(x + (y - x) * t),
                (u, v) => match (u.as_vec3(), v.as_vec3()) {
                    (Some(x), Some(y)) => Ok(Value::vec3(math::lerp(x, y, t))),
                    _ => Err(Error::pos(p, "lerp() needs two numbers or two vectors")),
                },
            }
        }
        "count" => match a.a_val("list")? {
            Value::List(l) => num(l.len() as f64),
            v => Err(Error::pos(p, format!("count() needs a list, got {}", v.type_name()))),
        },
        "flat" => match a.a_val("lists")? {
            Value::List(l) => {
                let mut out = Vec::new();
                for x in l.iter() {
                    match x {
                        Value::List(inner) => out.extend(inner.iter().cloned()),
                        v => out.push(v.clone()),
                    }
                }
                Ok(Value::List(Rc::new(out)))
            }
            v => Err(Error::pos(p, format!("flat() needs a list of lists, got {}", v.type_name()))),
        },
        "sum" => match a.a_val("list")? {
            Value::List(l) => {
                if l.iter().all(|x| matches!(x, Value::Num(_))) {
                    num(l.iter().map(|x| if let Value::Num(v) = x { *v } else { 0.0 }).sum())
                } else if let Some(vs) = l.iter().map(|x| x.as_vec3()).collect::<Option<Vec<_>>>() {
                    Ok(Value::vec3(vs.iter().fold([0.0; 3], |s, v| math::add(s, *v))))
                } else {
                    Err(Error::pos(p, "sum() needs a list of numbers or vectors"))
                }
            }
            v => Err(Error::pos(p, format!("sum() needs a list, got {}", v.type_name()))),
        },
        "range" => {
            let (x0, x1) = if a.a_has("b") { (a.a_num("a")?, a.a_num("b")?) } else { (0.0, a.a_num("a")?) };
            let st = a.a_num_or("step", 1.0)?;
            if st == 0.0 || !st.is_finite() {
                return Err(Error::pos(p, "range(): `step` must not be 0"));
            }
            let cnt = m::ceil((x1 - x0) / st).max(0.0);
            if cnt > 1e6 {
                return Err(Error::pos(p, "range(): more than 1,000,000 items"));
            }
            Ok(Value::List(Rc::new((0..cnt as usize).map(|i| Value::Num(x0 + st * i as f64)).collect())))
        }
        "linspace" => {
            let (x0, x1) = (a.a_num("a")?, a.a_num("b")?);
            let k = a.a_int("n", 1, 1_000_000)?;
            Ok(Value::List(Rc::new((0..k).map(|i| Value::Num(if k == 1 { x0 } else { x0 + (x1 - x0) * i as f64 / (k - 1) as f64 })).collect())))
        }
        "norm" => num(math::len(a.a_vec3("v")?)),
        "dot" => num(math::dot(a.a_vec3("a")?, a.a_vec3("b")?)),
        "cross" => Ok(Value::vec3(math::cross(a.a_vec3("a")?, a.a_vec3("b")?))),
        "normalize" => {
            let v = a.a_vec3("v")?;
            if math::len(v) == 0.0 {
                return Err(Error::pos(p, "normalize() of a zero vector"));
            }
            Ok(Value::vec3(math::normalize(v)))
        }
        "random" => {
            let seed = a.a_num("seed")?;
            let mut r = Rng::new(seed.to_bits());
            if a.a_has("n") {
                let k = a.a_int("n", 0, 1_000_000)?;
                Ok(Value::List(Rc::new((0..k).map(|_| Value::Num(r.f64())).collect())))
            } else {
                num(r.f64())
            }
        }
        "str" => Ok(Value::Str(a.a_val("x")?.show().into())),
        _ => Err(Error::pos(p, format!("unknown function `{}`", n))),
    }
}

pub(crate) fn solid_prop(s: &Shape, n: &str, p: Pos) -> Result<Value, Error> {
    let bb = s.mesh.bbox();
    let bbv = |b: &math::Bbox| {
        Value::obj(vec![("min", Value::vec3(b.min)), ("max", Value::vec3(b.max)), ("size", Value::vec3(b.size())), ("center", Value::vec3(b.center()))])
    };
    let empty = s.mesh.is_empty();
    let z = [0.0; 3];
    match n {
        "volume" => Ok(Value::Num(s.mesh.volume())),
        "area" => Ok(Value::Num(s.mesh.area())),
        "bbox" => Ok(if empty { bbv(&math::Bbox { min: z, max: z }) } else { bbv(&bb) }),
        "size" => Ok(Value::vec3(if empty { z } else { bb.size() })),
        "center" => Ok(Value::vec3(if empty { z } else { bb.center() })),
        "min" => Ok(Value::vec3(if empty { z } else { bb.min })),
        "max" => Ok(Value::vec3(if empty { z } else { bb.max })),
        "tris" => Ok(Value::Num(s.mesh.tri.len() as f64)),
        "genus" => Ok(Value::Num(s.mesh.report().genus() as f64)),
        "parts" => Ok(Value::Num(s.mesh.report().components as f64)),
        "closed" => Ok(Value::Bool(s.mesh.report().is_solid())),
        _ => Err(Error::pos(p, format!("a solid has no property `{}`", n))
            .hint("solids have .volume, .area, .bbox, .size, .center, .min, .max, .tris, .genus, .parts, .closed")),
    }
}

fn axis_vec(v: &Value, p: Pos) -> Result<V3, Error> {
    match v {
        Value::Str(s) => match &**s {
            "x" | "X" => Ok([1.0, 0.0, 0.0]),
            "y" | "Y" => Ok([0.0, 1.0, 0.0]),
            "z" | "Z" => Ok([0.0, 0.0, 1.0]),
            _ => Err(Error::pos(p, format!("unknown axis \"{}\"", s)).hint("use \"x\", \"y\", \"z\" or a vector")),
        },
        _ => v.as_vec3().filter(|a| math::len(*a) > 0.0).ok_or_else(|| Error::pos(p, "axis must be \"x\", \"y\", \"z\" or a non-zero vector")),
    }
}

fn copies(v: &Value, xs: Vec<Xform>, p: Pos) -> Result<Value, Error> {
    let mut out = Vec::with_capacity(xs.len());
    for x in &xs {
        out.push(xform_value(v, x, p)?);
    }
    Ok(Value::List(Rc::new(out)))
}

fn xform_profile(pr: &Profile, f: impl Fn(P2) -> P2, flip: bool) -> Profile {
    let map = |l: &Vec<P2>| {
        let mut o: Vec<P2> = l.iter().map(|q| f(*q)).collect();
        if flip {
            o.reverse();
        }
        o
    };
    Profile { outer: map(&pr.outer), holes: pr.holes.iter().map(map).collect() }
}

pub(crate) fn method(ev: &mut Ev, r: Value, n: &str, a: &Args, p: Pos) -> Result<Value, Error> {
    // 2D profiles.
    if let Value::Profile(pr) = &r {
        return match n {
            "move" => {
                let (dx, dy) = match a.a_val("x") {
                    Ok(v @ Value::List(_)) => {
                        let q = v.as_p2().ok_or_else(|| Error::pos(a.a_at("x"), "move(): expected [x, y]"))?;
                        (q[0], q[1])
                    }
                    _ => (a.a_num_or("x", 0.0)?, a.a_num_or("y", 0.0)?),
                };
                Ok(Value::Profile(Rc::new(xform_profile(pr, |q| [q[0] + dx, q[1] + dy], false))))
            }
            "rotate" => {
                let ang = if a.a_has("angle") { a.a_num("angle")? } else { a.a_num_or("z", a.a_num_or("x", 0.0)?)? };
                let (s, c) = m::sincos_deg(ang);
                Ok(Value::Profile(Rc::new(xform_profile(pr, |q| [c * q[0] - s * q[1], s * q[0] + c * q[1]], false))))
            }
            "scale" => {
                let su = a.a_num_or("s", 1.0)?;
                let (sx, sy) = (a.a_num_or("x", su)?, a.a_num_or("y", su)?);
                if sx == 0.0 || sy == 0.0 {
                    return Err(Error::pos(p, "scale(): factors must not be 0"));
                }
                Ok(Value::Profile(Rc::new(xform_profile(pr, |q| [q[0] * sx, q[1] * sy], sx * sy < 0.0))))
            }
            "offset" => {
                let d = a.a_num("d")?;
                let outer = poly2d::offset(&pr.outer, d);
                if !poly2d::is_simple(&outer) || poly2d::signed_area(&outer) <= 0.0 {
                    return Err(Error::pos(p, format!("offset({}) makes the outline cross itself", fmt_num(d))).hint("use a smaller distance"));
                }
                let mut holes = Vec::new();
                for h in &pr.holes {
                    let o = poly2d::offset(h, d);
                    if !poly2d::is_simple(&o) || poly2d::signed_area(&o) >= 0.0 {
                        return Err(Error::pos(p, format!("offset({}) closes or breaks a hole", fmt_num(d))));
                    }
                    holes.push(o);
                }
                Ok(Value::Profile(Rc::new(Profile { outer, holes })))
            }
            _ => Err(Error::pos(p, format!("a profile has no method `{}`", n))
                .hint("profiles support .move, .rotate, .scale and .offset; use extrude() or revolve() to make a solid")),
        };
    }
    if !matches!(r, Value::Solid(_) | Value::Field(_)) {
        if let Value::List(l) = &r {
            if l.iter().all(|x| matches!(x, Value::Solid(_))) && !l.is_empty() {
                let s = ev.as_solid(&r, p, "list")?;
                return method(ev, Value::Solid(s), n, a, p);
            }
        }
        return Err(Error::pos(p, format!("cannot call .{}() on a {}", n, r.type_name())));
    }
    match n {
        "move" => {
            let v = if a.a_has("v") {
                a.a_vec3("v")?
            } else if let Ok(Value::List(_)) = a.a_val("x") {
                a.a_vec3("x")?
            } else {
                [a.a_num_or("x", 0.0)?, a.a_num_or("y", 0.0)?, a.a_num_or("z", 0.0)?]
            };
            xform_value(&r, &Xform::translate(v), p)
        }
        "rotate" => {
            let mut x = if a.a_has("angle") {
                let ax = if a.a_has("axis") { axis_vec(a.a_val("axis")?, a.a_at("axis"))? } else { [0.0, 0.0, 1.0] };
                Xform::rotate(ax, a.a_num("angle")?)
            } else if let Ok(Value::List(_)) = a.a_val("x") {
                Xform::rotate_xyz(a.a_vec3("x")?)
            } else {
                Xform::rotate_xyz([a.a_num_or("x", 0.0)?, a.a_num_or("y", 0.0)?, a.a_num_or("z", 0.0)?])
            };
            if a.a_has("about") {
                let c = a.a_vec3("about")?;
                x = Xform::translate(math::scale(c, -1.0)).then(&x).then(&Xform::translate(c));
            }
            xform_value(&r, &x, p)
        }
        "scale" => {
            let s = if let Ok(Value::List(_)) = a.a_val("x") {
                a.a_vec3("x")?
            } else {
                let su = a.a_num_or("s", 1.0)?;
                [a.a_num_or("x", su)?, a.a_num_or("y", su)?, a.a_num_or("z", su)?]
            };
            if s.iter().any(|v| *v == 0.0 || !v.is_finite()) {
                return Err(Error::pos(p, "scale(): factors must be non-zero numbers"));
            }
            xform_value(&r, &Xform::scale(s), p)
        }
        "mirror" => {
            let ax = axis_vec(a.a_val("axis")?, a.a_at("axis"))?;
            let mut x = Xform::mirror(ax);
            if a.a_has("about") {
                let c = a.a_vec3("about")?;
                x = Xform::translate(math::scale(c, -1.0)).then(&x).then(&Xform::translate(c));
            }
            xform_value(&r, &x, p)
        }
        "color" => {
            let c = match a.a_val("c")? {
                Value::Str(s) => parse_color(s).ok_or_else(|| {
                    Error::pos(a.a_at("c"), format!("unknown colour \"{}\"", s))
                        .hint("use a name such as \"red\", \"steelblue\", \"wood\" or a hex value \"#ff8800\"")
                })?,
                v => match v.as_vec3() {
                    Some(c) if c.iter().all(|x| (0.0..=1.0).contains(x)) => [c[0] as f32, c[1] as f32, c[2] as f32],
                    _ => return Err(Error::pos(a.a_at("c"), "colour must be a name, \"#rrggbb\" or [r, g, b] with values from 0 to 1")),
                },
            };
            let s = ev.as_solid(&r, p, "shape")?;
            Ok(Value::Solid(Rc::new(Shape { mesh: s.mesh.clone(), color: Some(c), label: s.label.clone() })))
        }
        "on" => {
            let tv = a.a_val("target")?.clone();
            let t = ev.as_solid(&tv, a.a_at("target"), "target")?;
            let s = ev.as_solid(&r, p, "shape")?;
            if t.mesh.is_empty() || s.mesh.is_empty() {
                return Err(Error::pos(p, "on(): both shapes must be non-empty"));
            }
            let (tb, sb) = (t.mesh.bbox(), s.mesh.bbox());
            let cx = a.a_num_or("x", tb.center()[0])?;
            let cy = a.a_num_or("y", tb.center()[1])?;
            let d = [cx - sb.center()[0], cy - sb.center()[1], tb.max[2] - sb.min[2]];
            xform_value(&Value::Solid(s), &Xform::translate(d), p)
        }
        "center" => {
            let s = ev.as_solid(&r, p, "shape")?;
            if s.mesh.is_empty() {
                return Ok(Value::Solid(s));
            }
            let c = s.mesh.bbox().center();
            let d = [
                if a.a_bool("x", true)? { -c[0] } else { 0.0 },
                if a.a_bool("y", true)? { -c[1] } else { 0.0 },
                if a.a_bool("z", true)? { -c[2] } else { 0.0 },
            ];
            xform_value(&Value::Solid(s), &Xform::translate(d), p)
        }
        "linear" => {
            let k = a.a_int("n", 1, 100_000)?;
            let st = if a.a_has("step") { a.a_vec3("step")? } else { [a.a_num_or("x", 0.0)?, a.a_num_or("y", 0.0)?, a.a_num_or("z", 0.0)?] };
            copies(&r, (0..k).map(|i| Xform::translate(math::scale(st, i as f64))).collect(), p)
        }
        "radial" => {
            let k = a.a_int("n", 1, 100_000)?;
            let ang = a.a_num_or("angle", 360.0)?;
            let step = if (ang.abs() - 360.0).abs() < 1e-12 || k == 1 { ang / k as f64 } else { ang / (k - 1) as f64 };
            copies(&r, (0..k).map(|i| Xform::rotate([0.0, 0.0, 1.0], step * i as f64)).collect(), p)
        }
        "grid" => {
            let nx = a.a_int("nx", 1, 10_000)?;
            let ny = a.a_int("ny", 1, 10_000)?;
            let dx = a.a_num("dx")?;
            let dy = a.a_num_or("dy", dx)?;
            let mut xs = Vec::new();
            for j in 0..ny {
                for i in 0..nx {
                    xs.push(Xform::translate([i as f64 * dx, j as f64 * dy, 0.0]));
                }
            }
            copies(&r, xs, p)
        }
        "at" => {
            let pts = points3(a.a_val("points")?, a.a_at("points"), "at(): `points`")?;
            copies(&r, pts.into_iter().map(Xform::translate).collect(), p)
        }
        "chamfer" | "fillet" => {
            let s = ev.as_solid(&r, p, "shape")?;
            let d = if n == "chamfer" { a.a_pos("d")? } else { a.a_pos("r")? };
            let sel_txt = a.a_str("edges", "all")?;
            let sel = ops::EdgeSel::parse(&sel_txt).map_err(|e| Error::pos(a.a_at("edges"), e).hint(ops::EdgeSel::HELP))?;
            let seg = if n == "fillet" {
                if a.a_has("seg") {
                    a.a_int("seg", 1, 256)?
                } else {
                    8
                }
            } else {
                1
            };
            let (arg, what) = if n == "chamfer" { ("d", "size") } else { ("r", "radius") };
            let mesh = ops::edge_round_detailed(&s.mesh, d, &sel, n == "fillet", seg).map_err(|e| match e.size {
                Some((true, max)) => Error::pos(a.a_at(arg), format!("{}(): {} {} is too large for `{}`", n, what, fmt_num(d), s.label))
                    .note(e.msg)
                    .hint(format!("use a {} smaller than {}, or select fewer edges", what, fmt_num(max)))
                    .part(&s.label),
                Some((false, _)) => Error::pos(a.a_at(arg), format!("{}(): {} {} is too small for `{}`", n, what, fmt_num(d), s.label))
                    .note(e.msg)
                    .hint(format!("use a larger {}, or leave out the {}", what, n))
                    .part(&s.label),
                None => Error::pos(p, format!("{} of `{}` failed: {}", n, s.label, e.msg)).part(&s.label),
            })?;
            check_valid(&mesh, p, &s.label, n)?;
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: s.color, label: s.label.clone() })))
        }
        "shell" => {
            let t = a.a_pos("t")?;
            let open = a.a_str("open", "")?;
            let f = field_of(ev, &r, p)?;
            let res = if a.a_has("res") { a.a_pos("res")? } else { ev.res().unwrap_or((t / 2.0).min(f.bbox.diag() / 60.0)) };
            let color = if let Value::Solid(s) = &r { s.color } else { None };
            let mesh = ops::shell(&f, t, &open, res).map_err(|e| Error::pos(p, format!("shell failed: {}", e)))?;
            let mesh = ev.simplified(mesh, res);
            check_valid(&mesh, p, "shell", "shell")?;
            let label = if let Value::Solid(s) = &r { s.label.clone() } else { "shell".into() };
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color, label })))
        }
        "remesh" | "mesh" | "offset" => {
            let f = if n == "offset" {
                let d = a.a_num("d")?;
                Rc::new(Field::offset(d, field_of(ev, &r, p)?))
            } else {
                field_of(ev, &r, p)?
            };
            if n == "offset" && matches!(r, Value::Field(_)) {
                return Ok(Value::Field(f));
            }
            let res = if a.a_has("res") { a.a_pos("res")? } else { ev.field_res(&f) };
            let mesh = f.mesh(res).map_err(|e| Error::pos(p, format!("{}: {}", n, e)))?;
            if mesh.tri.is_empty() && !f.bbox.is_empty() {
                if let Some(e) = empty_offset_error(&f, p) {
                    return Err(e);
                }
                return Err(Error::pos(p, format!("{}: nothing is left at resolution {}; the shape is thinner than one cell", n, fmt_num(res)))
                    .hint("use a smaller `res`"));
            }
            let mesh = ev.simplified(mesh, res);
            check_valid(&mesh, p, "shape", n)?;
            let (color, label) = match &r {
                Value::Solid(s) => (s.color, s.label.clone()),
                _ => (None, format!("<organic shape at line {}>", p.line).into()),
            };
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color, label })))
        }
        "decimate" => {
            let s = ev.as_solid(&r, p, "shape")?;
            let target = if a.a_has("tris") {
                a.a_int("tris", 4, 100_000_000)?
            } else {
                let ratio = a.a_num_or("ratio", 0.5)?;
                if !(ratio > 0.0 && ratio <= 1.0) {
                    return Err(Error::pos(a.a_at("ratio"), "decimate(): `ratio` must be in (0, 1]"));
                }
                ((s.mesh.tri.len() as f64 * ratio) as usize).max(4)
            };
            let mesh = ops::decimate(&s.mesh, target);
            check_valid(&mesh, p, &s.label, "decimate")?;
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: s.color, label: s.label.clone() })))
        }
        "repair" => {
            let s = ev.as_solid(&r, p, "shape")?;
            let (mesh, notes) = ops::repair(&s.mesh);
            for nn in notes {
                ev.warn(format!("line {}: repair of `{}`: {}", p.line, s.label, nn));
            }
            Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: s.color, label: s.label.clone() })))
        }
        _ => Err(Error::pos(p, format!("unknown method `{}`", n))),
    }
}
