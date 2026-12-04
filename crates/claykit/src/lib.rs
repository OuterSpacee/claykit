//! claykit: a small headless 3D modeling kernel.
//!
//! The library performs no I/O: it turns scripts and meshes into meshes,
//! measurements, images and file bytes.

#![allow(clippy::needless_range_loop)]
// `!(x > 0.0)` is used on purpose: it also rejects NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod api;
pub mod boolean;
pub mod bvh;
pub mod cdt;
pub mod cleanup;
pub mod drawing;
pub mod exact;
pub mod io;
pub mod json;
pub mod lang;
pub mod math;
pub mod mcp;
pub mod mesh;
pub mod ops;
pub mod poly2d;
pub mod prim;
pub mod render;
pub mod sdf;
pub mod selfx;
pub mod simplify;
pub mod text;
pub mod util;

pub use boolean::{boolean, union_all, BoolError, BoolOp};
pub use mesh::{Mesh, MeshReport};
