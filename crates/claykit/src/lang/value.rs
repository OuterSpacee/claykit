//! Runtime values of the script language.

use super::parse::{Expr, Param};
use crate::math::V3;
use crate::mesh::Mesh;
use crate::poly2d::P2;
use crate::sdf::Field;
use crate::util::fmt_num;
use std::rc::Rc;

/// A solid with display metadata.
#[derive(Clone, Debug)]
pub struct Shape {
    pub mesh: Rc<Mesh>,
    pub color: Option<[f32; 3]>,
    /// Name used in messages (part or variable name, or a description).
    pub label: Rc<str>,
}

/// A 2D region: one outer loop (counter-clockwise) and holes (clockwise).
#[derive(Clone, Debug)]
pub struct Profile {
    pub outer: Vec<P2>,
    pub holes: Vec<Vec<P2>>,
}

#[derive(Clone, Debug)]
pub struct UserFn {
    pub name: String,
    pub params: Rc<Vec<Param>>,
    pub body: Rc<Expr>,
}

#[derive(Clone, Debug)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Str(Rc<str>),
    List(Rc<Vec<Value>>),
    Solid(Rc<Shape>),
    Profile(Rc<Profile>),
    /// An implicit (signed distance) shape, meshed on demand.
    Field(Rc<Field>),
    Func(Rc<UserFn>),
    /// Record with named fields (for example a bounding box).
    Obj(Rc<Vec<(String, Value)>>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Num(_) => "number",
            Value::Bool(_) => "bool",
            Value::Str(_) => "string",
            Value::List(l) => {
                if l.len() == 3 && l.iter().all(|v| matches!(v, Value::Num(_))) {
                    "vector"
                } else {
                    "list"
                }
            }
            Value::Solid(_) => "solid",
            Value::Profile(_) => "profile",
            Value::Field(_) => "organic shape",
            Value::Func(_) => "function",
            Value::Obj(_) => "record",
        }
    }
    pub fn vec3(v: V3) -> Value {
        Value::List(Rc::new(v.iter().map(|x| Value::Num(*x)).collect()))
    }
    pub fn as_vec3(&self) -> Option<V3> {
        match self {
            Value::List(l) if l.len() == 3 => {
                let mut o = [0.0; 3];
                for (i, v) in l.iter().enumerate() {
                    match v {
                        Value::Num(n) => o[i] = *n,
                        _ => return None,
                    }
                }
                Some(o)
            }
            _ => None,
        }
    }
    pub fn as_p2(&self) -> Option<P2> {
        match self {
            Value::List(l) if l.len() == 2 => match (&l[0], &l[1]) {
                (Value::Num(a), Value::Num(b)) => Some([*a, *b]),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn truthy(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn obj(fields: Vec<(&str, Value)>) -> Value {
        Value::Obj(Rc::new(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
    }
    /// Short display form used by `print` and in messages.
    pub fn show(&self) -> String {
        match self {
            Value::Num(n) => fmt_num(*n),
            Value::Bool(b) => b.to_string(),
            Value::Str(s) => s.to_string(),
            Value::List(l) => {
                let items: Vec<String> = l.iter().take(12).map(|v| v.show()).collect();
                let more = if l.len() > 12 { format!(", ... ({} items)", l.len()) } else { String::new() };
                format!("[{}{}]", items.join(", "), more)
            }
            Value::Solid(s) => format!("solid `{}` ({} triangles)", s.label, s.mesh.tri.len()),
            Value::Profile(p) => format!("profile ({} points, {} holes)", p.outer.len(), p.holes.len()),
            Value::Field(_) => "organic shape".into(),
            Value::Func(f) => format!("function {}", f.name),
            Value::Obj(o) => {
                let items: Vec<String> = o.iter().map(|(k, v)| format!("{}: {}", k, v.show())).collect();
                format!("{{{}}}", items.join(", "))
            }
        }
    }
}
