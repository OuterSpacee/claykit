//! Axis-aligned bounding volume hierarchy, generic over the coordinate type.

#[derive(Clone, Copy, Debug)]
pub struct Node<T> {
    pub min: [T; 3],
    pub max: [T; 3],
    /// For leaves: start into `items`; for inner nodes: index of the left child
    /// (the right child is `left + 1`).
    pub a: u32,
    /// Item count for leaves, 0 for inner nodes.
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Bvh<T> {
    pub nodes: Vec<Node<T>>,
    pub items: Vec<u32>,
}

pub trait Coord: Copy + PartialOrd + std::fmt::Debug {
    fn mid(a: Self, b: Self) -> f64;
    fn to_f(self) -> f64;
}
impl Coord for i64 {
    fn mid(a: i64, b: i64) -> f64 {
        (a as f64 + b as f64) * 0.5
    }
    fn to_f(self) -> f64 {
        self as f64
    }
}
impl Coord for f64 {
    fn mid(a: f64, b: f64) -> f64 {
        (a + b) * 0.5
    }
    fn to_f(self) -> f64 {
        self
    }
}

fn pmin<T: Coord>(a: T, b: T) -> T {
    if b < a {
        b
    } else {
        a
    }
}
fn pmax<T: Coord>(a: T, b: T) -> T {
    if b > a {
        b
    } else {
        a
    }
}

impl<T: Coord> Bvh<T> {
    pub fn build(boxes: &[([T; 3], [T; 3])]) -> Bvh<T> {
        let mut b = Bvh { nodes: Vec::new(), items: (0..boxes.len() as u32).collect() };
        if boxes.is_empty() {
            return b;
        }
        let cent: Vec<[f64; 3]> = boxes.iter().map(|(lo, hi)| [T::mid(lo[0], hi[0]), T::mid(lo[1], hi[1]), T::mid(lo[2], hi[2])]).collect();
        b.nodes.push(Node { min: boxes[0].0, max: boxes[0].1, a: 0, count: 0 });
        let n = boxes.len();
        b.split(0, 0, n, boxes, &cent);
        b
    }

    fn split(&mut self, node: usize, start: usize, end: usize, boxes: &[([T; 3], [T; 3])], cent: &[[f64; 3]]) {
        let mut lo = boxes[self.items[start] as usize].0;
        let mut hi = boxes[self.items[start] as usize].1;
        let mut clo = [f64::INFINITY; 3];
        let mut chi = [f64::NEG_INFINITY; 3];
        for &it in &self.items[start..end] {
            let (l, h) = &boxes[it as usize];
            for k in 0..3 {
                lo[k] = pmin(lo[k], l[k]);
                hi[k] = pmax(hi[k], h[k]);
                clo[k] = clo[k].min(cent[it as usize][k]);
                chi[k] = chi[k].max(cent[it as usize][k]);
            }
        }
        self.nodes[node].min = lo;
        self.nodes[node].max = hi;
        let count = end - start;
        let axis = (0..3).max_by(|&a, &b| (chi[a] - clo[a]).partial_cmp(&(chi[b] - clo[b])).unwrap()).unwrap();
        if count <= 4 || chi[axis] - clo[axis] <= 0.0 {
            self.nodes[node].a = start as u32;
            self.nodes[node].count = count as u32;
            return;
        }
        let mid = start + count / 2;
        self.items[start..end]
            .select_nth_unstable_by(mid - start, |&x, &y| cent[x as usize][axis].partial_cmp(&cent[y as usize][axis]).unwrap().then(x.cmp(&y)));
        let left = self.nodes.len();
        self.nodes.push(Node { min: lo, max: hi, a: 0, count: 0 });
        self.nodes.push(Node { min: lo, max: hi, a: 0, count: 0 });
        self.nodes[node].a = left as u32;
        self.nodes[node].count = 0;
        self.split(left, start, mid, boxes, cent);
        self.split(left + 1, mid, end, boxes, cent);
    }

    /// All items whose box overlaps [lo, hi] (inclusive).
    pub fn query(&self, lo: &[T; 3], hi: &[T; 3], out: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![0u32];
        while let Some(n) = stack.pop() {
            let nd = &self.nodes[n as usize];
            if (0..3).any(|k| nd.min[k] > hi[k] || lo[k] > nd.max[k]) {
                continue;
            }
            if nd.count > 0 {
                out.extend_from_slice(&self.items[nd.a as usize..(nd.a + nd.count) as usize]);
            } else {
                stack.push(nd.a + 1);
                stack.push(nd.a);
            }
        }
    }

    /// Visit nodes with a custom pruning test; leaves report their items.
    pub fn visit(&self, mut keep: impl FnMut(&[T; 3], &[T; 3]) -> bool, mut item: impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![0u32];
        while let Some(n) = stack.pop() {
            let nd = &self.nodes[n as usize];
            if !keep(&nd.min, &nd.max) {
                continue;
            }
            if nd.count > 0 {
                for &it in &self.items[nd.a as usize..(nd.a + nd.count) as usize] {
                    item(it);
                }
            } else {
                stack.push(nd.a + 1);
                stack.push(nd.a);
            }
        }
    }
}
