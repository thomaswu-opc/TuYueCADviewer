//! Bounded proxy MESH / SHELL readers. The same validated topology is used
//! by the binary cache and the DwgDirect archive adapter. Coordinates are
//! read as doubles and transformed exactly once, in the current local frame.
use crate::{
    geo::*,
    scene::{Meta, Shape, Track},
    spatial::*,
};

const MAX_VERTICES: usize = 300_000;
const MAX_INDICES: usize = 1_500_000;
const MAX_LOOP: usize = 16_384;
pub(crate) struct Mesh {
    pts: Vec<V>,
    topology: Topology,
    pub traits: bool,
}
enum Topology {
    Grid(usize, usize),
    Shell(Vec<(bool, Vec<usize>)>),
}
struct Data<'a>(&'a [u8]);
impl Data<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (start, end) = self.0.split_at_checked(N)?;
        self.0 = end;
        start.try_into().ok()
    }
    fn count(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take()?) as usize)
    }
    fn real(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take()?))
    }
    fn points(&mut self, n: usize, f: Frame) -> Option<Vec<V>> {
        if !(3..=MAX_VERTICES).contains(&n) || n.checked_mul(24)? > self.0.len() {
            return None;
        }
        let mut values = Vec::with_capacity(n);
        for _ in 0..n {
            let p = f.at(vec3(self.real()?, self.real()?, self.real()?));
            if !valid(p) {
                return None;
            }
            values.push(p);
        }
        Some(values)
    }
}

impl Mesh {
    pub fn decode(typ: u32, bytes: &[u8], f: Frame) -> Option<Self> {
        let mut d = Data(bytes);
        let mut mesh = match typ {
            8 => {
                let nr = d.count()?;
                let nc = d.count()?;
                let pts = d.points(nr.checked_mul(nc)?, f)?;
                Self::grid(pts, nr, nc)?
            }
            9 => {
                let count = d.count()?;
                let pts = d.points(count, f)?;
                let entries = d.count()?;
                if !(4..=MAX_INDICES).contains(&entries) || entries.checked_mul(4)? > d.0.len() {
                    return None;
                }
                let mut used = 0;
                let mut faces = Vec::new();
                while used < entries {
                    let signed = i32::from_le_bytes(d.take()?);
                    let n = signed.unsigned_abs() as usize;
                    if !(3..=MAX_LOOP).contains(&n) || n + 1 > entries - used {
                        return None;
                    }
                    let face = (0..n).map(|_| d.count()).collect::<Option<Vec<_>>>()?;
                    faces.push((signed < 0, face));
                    used += n + 1;
                }
                Self::shell(pts, faces)?
            }
            _ => return None,
        };
        // Extra per-edge/face/vertex appearance data is deliberately not
        // interpreted as indices. Mark this proxy for visual review.
        mesh.traits = d.0.iter().any(|&v| v != 0);
        Some(mesh)
    }
    pub fn grid(pts: Vec<V>, nr: usize, nc: usize) -> Option<Self> {
        if nr < 2
            || nc < 2
            || nr.checked_mul(nc)? != pts.len()
            || pts.len() > MAX_VERTICES
            || !pts.iter().copied().all(valid)
        {
            return None;
        }
        Some(Self {
            pts,
            topology: Topology::Grid(nr, nc),
            traits: false,
        })
    }
    pub fn shell(pts: Vec<V>, faces: Vec<(bool, Vec<usize>)>) -> Option<Self> {
        if pts.len() > MAX_VERTICES
            || !pts.iter().copied().all(valid)
            || faces.first().is_none_or(|f| f.0)
        {
            return None;
        }
        let mut used = 0usize;
        for (_, ids) in &faces {
            used = used.checked_add(1 + ids.len())?;
            if used > MAX_INDICES
                || !(3..=MAX_LOOP).contains(&ids.len())
                || ids.iter().any(|&i| i >= pts.len())
            {
                return None;
            }
        }
        Some(Self {
            pts,
            topology: Topology::Shell(faces),
            traits: false,
        })
    }
    pub fn emit(&self, model: &mut Model, m: &Meta) -> (Shape, bool) {
        let kind = if matches!(self.topology, Topology::Grid(..)) {
            "MESH"
        } else {
            "SHELL"
        };
        let key = model.piece(m, kind);
        let mut outline = Shape::new(m, kind);
        let mut complete = true;
        let mut path = |model: &mut Model, vs: &[V], closed: bool| {
            model.path(key, vs, closed);
            let mut points = vs.iter().copied().map(xy).collect::<Vec<_>>();
            points.dedup_by(|a, b| a.dist(*b) < 1e-10);
            if points.len() > 1 {
                outline
                    .paths
                    .push(Track::new(points, closed && vs.len() > 2));
            }
        };
        match &self.topology {
            Topology::Grid(nr, nc) => {
                let (nr, nc) = (*nr, *nc);
                for row in self.pts.chunks_exact(nc) {
                    path(model, row, false);
                }
                for j in 0..nc {
                    let col = (0..nr).map(|i| self.pts[i * nc + j]).collect::<Vec<_>>();
                    path(model, &col, false);
                }
                for i in 1..nr {
                    for j in 1..nc {
                        let k = i * nc + j;
                        let [a, b, c, d] = [k - nc - 1, k - nc, k, k - 1].map(|i| self.pts[i]);
                        model.face(key, [a, b, c]);
                        model.face(key, [a, c, d]);
                    }
                }
            }
            Topology::Shell(faces) => {
                let mut group = Vec::new();
                let mut count = 0usize;
                for (hole, indices) in faces {
                    if !hole && !group.is_empty() {
                        complete &= polygon(model, key, &group);
                        group.clear();
                        count = 0;
                    }
                    let mut ring = indices.iter().map(|&i| self.pts[i]).collect::<Vec<_>>();
                    if ring.first() == ring.last() {
                        ring.pop();
                    }
                    path(model, &ring, true);
                    count += ring.len();
                    if count <= MAX_LOOP {
                        group.push(ring)
                    } else {
                        // Never silently cap a hole. Reject the whole group.
                        if group.last().is_some_and(|v| !v.is_empty()) {
                            group.push(vec![]);
                        }
                        complete = false;
                    }
                }
                if !group.is_empty() {
                    complete &= polygon(model, key, &group);
                }
            }
        }
        (outline, complete && !model.truncated)
    }
}

// Project rings to a basis on the actual face, preserving vertically oriented
// faces and hole topology. Non-planar or malformed groups remain wire-only.
pub fn polygon(model: &mut Model, key: u32, rings: &[Vec<V>]) -> bool {
    let Some(first) = rings.first() else {
        return false;
    };
    if rings.iter().any(|r| r.len() < 3) || rings.iter().map(Vec::len).sum::<usize>() > MAX_LOOP {
        return false;
    }
    if rings.len() == 1 && first.len() == 3 {
        let old = model.faces.len();
        model.face(key, [first[0], first[1], first[2]]);
        return model.faces.len() > old;
    }
    let center = first[0];
    let mut normal = V::ZERO;
    for c in first[1..].windows(2) {
        normal = normal + cross(c[0] - center, c[1] - center);
    }
    if len(normal) < 1e-14 {
        return false;
    }
    let basis = Frame::basis(normal);
    let size = first.iter().map(|&p| len(p - center)).fold(1., f64::max);
    let mut points = Vec::new();
    let mut xy = Vec::new();
    let mut holes = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if i > 0 {
            holes.push(points.len())
        }
        for &v in ring {
            let q = v - center;
            if !valid(v) || dot(q, basis.z).abs() > 1e-7 * size {
                return false;
            }
            points.push(v);
            xy.extend([dot(q, basis.x), dot(q, basis.y)]);
        }
    }
    let Ok(Ok(ids)) = std::panic::catch_unwind(|| earcutr::earcut(&xy, &holes, 2)) else {
        return false;
    };
    if ids.is_empty() || ids.len() % 3 != 0 || ids.iter().any(|&i| i >= points.len()) {
        return false;
    }
    let area = |ring: &[V]| {
        ring[1..]
            .windows(2)
            .map(|w| dot(cross(w[0] - center, w[1] - center), basis.z))
            .sum::<f64>()
    };
    let loop_area = |ring: &[V]| {
        let origin = ring[0];
        ring[1..]
            .windows(2)
            .map(|w| dot(cross(w[0] - origin, w[1] - origin), basis.z))
            .sum::<f64>()
            .abs()
    };
    let target = area(first).abs() - rings[1..].iter().map(|r| loop_area(r)).sum::<f64>();
    let covered = ids
        .chunks_exact(3)
        .map(|t| {
            len(cross(
                points[t[1]] - points[t[0]],
                points[t[2]] - points[t[0]],
            ))
        })
        .sum::<f64>();
    if target <= 0. || (covered - target).abs() > 1e-6 * target.max(1e-12) {
        return false;
    }
    for t in ids.chunks_exact(3) {
        model.face(key, [points[t[0]], points[t[1]], points[t[2]]]);
    }
    true
}
