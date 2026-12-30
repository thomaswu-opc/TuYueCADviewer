use acadrust::Vector3 as V;
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::{PI, TAU},
    ops::{Add, Div, Mul, Neg, Sub},
};

#[derive(Default, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}
pub fn p(x: f64, y: f64) -> Pt {
    Pt { x, y }
}
impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Self) -> Pt {
        p(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Self) -> Pt {
        p(self.x - o.x, self.y - o.y)
    }
}
impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        p(-self.x, -self.y)
    }
}
impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        p(self.x * k, self.y * k)
    }
}
impl Div<f64> for Pt {
    type Output = Pt;
    fn div(self, k: f64) -> Pt {
        p(self.x / k, self.y / k)
    }
}
impl Pt {
    pub fn valid(self) -> bool {
        self.x.abs() < 1e15 && self.y.abs() < 1e15
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: Pt) -> f64 {
        (self - o).len()
    }
    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: Pt) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn unit(self) -> Pt {
        self / self.len().max(1e-30)
    }
    pub fn perp(self) -> Pt {
        p(-self.y, self.x)
    }
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
    pub fn rotate(self, a: f64) -> Pt {
        let (s, c) = a.sin_cos();
        self * c + self.perp() * s
    }
    pub fn polar(a: f64, r: f64) -> Pt {
        p(a.cos() * r, a.sin() * r)
    }
}
pub fn project(a: Pt, b: Pt, q: Pt, limit: bool) -> Pt {
    let d = b - a;
    let t = (q - a).dot(d) / d.dot(d).max(1e-30);
    a + d * if limit { t.clamp(0., 1.) } else { t }
}
pub fn intersect(a: Pt, b: Pt, c: Pt, d: Pt) -> Option<Pt> {
    let (v, w) = (b - a, d - c);
    let k = v.cross(w);
    if k.abs() < 1e-12 * (v.len() * w.len()).max(1e-20) {
        return None;
    }
    let t = (c - a).cross(w) / k;
    let u = (c - a).cross(v) / k;
    if (-1e-9..=1.000000001).contains(&t) && (-1e-9..=1.000000001).contains(&u) {
        Some(a + v * t)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub lo: Pt,
    pub hi: Pt,
}
impl Default for Bounds {
    fn default() -> Self {
        Self {
            lo: p(f64::INFINITY, f64::INFINITY),
            hi: p(f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
}
impl Bounds {
    pub fn new(a: Pt, b: Pt) -> Self {
        Self {
            lo: p(a.x.min(b.x), a.y.min(b.y)),
            hi: p(a.x.max(b.x), a.y.max(b.y)),
        }
    }
    pub fn center(self) -> Pt {
        (self.lo + self.hi) * 0.5
    }
    pub fn size(self) -> Pt {
        self.hi - self.lo
    }
    pub fn span(self) -> f64 {
        let s = self.size();
        s.x.max(s.y)
    }
    pub fn valid(self) -> bool {
        self.lo.valid() && self.hi.valid() && self.hi.x >= self.lo.x && self.hi.y >= self.lo.y
    }
    pub fn extend(&mut self, q: Pt) {
        if !q.valid() {
            return;
        }
        self.lo.x = self.lo.x.min(q.x);
        self.lo.y = self.lo.y.min(q.y);
        self.hi.x = self.hi.x.max(q.x);
        self.hi.y = self.hi.y.max(q.y);
    }
    pub fn union(&mut self, b: Bounds) {
        if b.valid() {
            self.extend(b.lo);
            self.extend(b.hi);
        }
    }
    pub fn grow(self, d: f64) -> Self {
        Self {
            lo: self.lo - p(d, d),
            hi: self.hi + p(d, d),
        }
    }
    pub fn contains(self, q: Pt) -> bool {
        q.x >= self.lo.x && q.y >= self.lo.y && q.x <= self.hi.x && q.y <= self.hi.y
    }
    pub fn touches(self, b: Bounds) -> bool {
        self.hi.x >= b.lo.x && self.hi.y >= b.lo.y && self.lo.x <= b.hi.x && self.lo.y <= b.hi.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cam {
    pub center: Pt,
    pub scale: f64,
    pub angle: f64,
}
impl Default for Cam {
    fn default() -> Self {
        Self {
            center: p(0., 0.),
            scale: 1.,
            angle: 0.,
        }
    }
}
impl Cam {
    pub fn screen(self, w: Pt, mid: Pt) -> Pt {
        let d = (w - self.center).rotate(self.angle) * self.scale;
        mid + p(d.x, -d.y)
    }
    pub fn world(self, s: Pt, mid: Pt) -> Pt {
        let d = (s - mid) / self.scale;
        self.center + p(d.x, -d.y).rotate(-self.angle)
    }
    pub fn zoom(&mut self, s: Pt, mid: Pt, factor: f64) {
        let old = self.world(s, mid);
        self.scale = (self.scale * factor).clamp(1e-11, 1e10);
        self.center = self.center + (old - self.world(s, mid));
    }
    pub fn pan(&mut self, delta: Pt) {
        self.center = self.center - p(delta.x, -delta.y).rotate(-self.angle) / self.scale;
    }
    pub fn fit(&mut self, b: Bounds, size: Pt, pad: f64) {
        if !b.valid() {
            return;
        }
        self.center = b.center();
        let s = b.size();
        let (sn, cs) = self.angle.sin_cos();
        let (x, y) = (
            s.x * cs.abs() + s.y * sn.abs(),
            s.x * sn.abs() + s.y * cs.abs(),
        );
        self.scale = if x.max(y) < 1e-9 {
            size.x.min(size.y) / 100.
        } else {
            ((size.x - 2. * pad).max(8.) / x.max(1e-12))
                .min((size.y - 2. * pad).max(8.) / y.max(1e-12))
        }
        .clamp(1e-11, 1e10);
    }
    pub fn visible(self, mid: Pt, size: Pt) -> Bounds {
        let mut b = Bounds::default();
        for x in [-0.5, 0.5] {
            for y in [-0.5, 0.5] {
                b.extend(self.world(mid + p(x * size.x, y * size.y), mid))
            }
        }
        b
    }
}

/// A signed CAD bulge belongs to the outgoing segment. A zero bulge denotes a straight edge.
#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knot {
    pub pt: Pt,
    #[serde(default)]
    pub bulge: f64,
}
impl From<Pt> for Knot {
    fn from(pt: Pt) -> Self {
        Self { pt, bulge: 0. }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Arc2 {
    pub c: Pt,
    pub r: f64,
    pub start: f64,
    pub sweep: f64,
}
impl Arc2 {
    pub fn between(a: Pt, b: Pt, bulge: f64) -> Option<Self> {
        let d = b - a;
        if bulge.abs() < 1e-11 || !bulge.is_finite() || d.len() < 1e-12 {
            return None;
        }
        let c = (a + b) * 0.5 + d.perp() * ((1. - bulge * bulge) / (4. * bulge));
        Some(Self {
            c,
            r: c.dist(a),
            start: (a - c).angle(),
            sweep: 4. * bulge.atan(),
        })
    }
    pub fn three(a: Pt, b: Pt, c: Pt) -> Option<Self> {
        let (u, v) = (b - a, c - a);
        let k = 2. * u.cross(v);
        if k.abs() < 1e-16 {
            return None;
        }
        let o = a + (u.perp() * v.dot(v) - v.perp() * u.dot(u)) / k;
        let start = (a - o).angle();
        let mut sweep = ((c - o).angle() - start).rem_euclid(TAU);
        if ((b - o).angle() - start).rem_euclid(TAU) > sweep {
            sweep -= TAU;
        }
        Some(Self {
            c: o,
            r: a.dist(o),
            start,
            sweep,
        })
    }
    pub fn at(self, t: f64) -> Pt {
        self.c + Pt::polar(self.start + self.sweep * t, self.r)
    }
    pub fn length(self) -> f64 {
        self.r * self.sweep.abs()
    }
    pub fn covers(self, t: f64) -> bool {
        let d = ((t - self.start) * self.sweep.signum()).rem_euclid(TAU);
        d <= self.sweep.abs() + 1e-11 || TAU - d < 1e-11
    }
    pub fn nearest(self, q: Pt) -> Pt {
        let a = (q - self.c).angle();
        if self.covers(a) {
            self.c + Pt::polar(a, self.r)
        } else if q.dist(self.at(0.)) < q.dist(self.at(1.)) {
            self.at(0.)
        } else {
            self.at(1.)
        }
    }
    pub fn bound(self, b: &mut Bounds) {
        b.extend(self.at(0.));
        b.extend(self.at(1.));
        for k in 0..4 {
            let t = k as f64 * PI * 0.5;
            if self.covers(t) {
                b.extend(self.c + Pt::polar(t, self.r));
            }
        }
    }
    pub fn steps(self, tol: f64) -> usize {
        let step =
            (2. * (1. - tol / self.r.max(1e-18)).clamp(-1., 1.).acos()).clamp(0.001, PI / 10.);
        (self.sweep.abs() / step).ceil().clamp(2., 4096.) as usize
    }
}
pub fn edges(k: &[Knot], closed: bool) -> impl Iterator<Item = (Knot, Pt)> + '_ {
    k.iter()
        .copied()
        .zip(k.iter().cycle().skip(1).map(|f| f.pt))
        .take(if closed {
            k.len()
        } else {
            k.len().saturating_sub(1)
        })
}
pub fn flatten(k: &[Knot], closed: bool, tolerance: f64) -> Vec<Pt> {
    let Some(first) = k.first() else {
        return vec![];
    };
    let mut ps = vec![first.pt];
    for (a, b) in edges(k, closed) {
        if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
            let n = arc.steps(tolerance);
            for i in 1..n {
                ps.push(arc.at(i as f64 / n as f64));
            }
        }
        ps.push(b);
        if ps.len() > 300_000 {
            break;
        }
    }
    ps
}
pub fn measures(k: &[Knot], closed: bool) -> (f64, f64) {
    if k.len() < 2 {
        return (0., 0.);
    }
    fn add(sum: &mut f64, correction: &mut f64, value: f64) {
        let adjusted = value - *correction;
        let next = *sum + adjusted;
        *correction = (next - *sum) - adjusted;
        *sum = next;
    }
    let origin = k[0].pt;
    let (mut length, mut area, mut lc, mut ac) = (0., 0., 0., 0.);
    for (a, b) in edges(k, closed) {
        add(&mut area, &mut ac, (a.pt - origin).cross(b - origin) * 0.5);
        if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
            add(&mut length, &mut lc, arc.length());
            // Preserve the small circular segment even when x and sin(x)
            // round to the same value.
            let x = arc.sweep;
            let excess = if x.abs() < 0.05 {
                let z = x * x;
                x * z * (1. / 6. - z * (1. / 120. - z * (1. / 5040. - z / 362880.)))
            } else {
                x - x.sin()
            };
            add(&mut area, &mut ac, arc.r * arc.r * excess * 0.5);
        } else {
            add(&mut length, &mut lc, a.pt.dist(b));
        }
    }
    (length, if closed { area.abs() } else { 0. })
}
pub fn simple(k: &[Knot]) -> bool {
    let k = if k.len() > 2 && k[0].pt.dist(k.last().unwrap().pt) < 1e-10 {
        &k[..k.len() - 1]
    } else {
        k
    };
    crate::topology::Loop::new(k).is_ok()
}
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub x: V,
    pub y: V,
    pub z: V,
    pub o: V,
}
pub fn vec3(x: f64, y: f64, z: f64) -> V {
    V::new(x, y, z)
}
pub fn xy(v: V) -> Pt {
    p(v.x, v.y)
}
pub fn unit(v: V) -> V {
    let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    if length < 1e-14 {
        vec3(0., 0., 1.)
    } else {
        v * (1. / length)
    }
}
pub fn cross(a: V, b: V) -> V {
    vec3(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}
impl Frame {
    pub fn id() -> Self {
        Self {
            x: vec3(1., 0., 0.),
            y: vec3(0., 1., 0.),
            z: vec3(0., 0., 1.),
            o: V::ZERO,
        }
    }
    pub fn basis(n: V) -> Self {
        let z = unit(n);
        let axis = if z.x.abs() < 1. / 64. && z.y.abs() < 1. / 64. {
            Self::id().y
        } else {
            Self::id().z
        };
        let x = unit(cross(axis, z));
        Self {
            x,
            y: cross(z, x),
            z,
            o: V::ZERO,
        }
    }
    pub fn dir(self, v: V) -> V {
        self.x * v.x + self.y * v.y + self.z * v.z
    }
    pub fn at(self, v: V) -> V {
        self.o + self.dir(v)
    }
    pub fn pt(self, v: V) -> Pt {
        xy(self.at(v))
    }
    pub fn then(self, f: Frame) -> Self {
        Self {
            x: self.dir(f.x),
            y: self.dir(f.y),
            z: self.dir(f.z),
            o: self.at(f.o),
        }
    }
    pub fn similarity(self) -> Option<f64> {
        let (x, y) = (xy(self.x), xy(self.y));
        let s = x.len();
        if s > 1e-13 && (y.len() - s).abs() < s * 1e-9 && x.dot(y).abs() < s * s * 1e-9 {
            Some(s * x.cross(y).signum())
        } else {
            None
        }
    }
}

/// A finite straight or circular segment. Intersection and chain measurements share
/// this representation to keep the signed sweep through a clipped portion of an arc.
#[derive(Clone, Copy)]
pub struct Segment2 {
    pub a: Pt,
    pub b: Pt,
    pub arc: Option<Arc2>,
}
impl Segment2 {
    pub fn from_knot(a: Knot, b: Pt) -> Self {
        Self {
            a: a.pt,
            b,
            arc: Arc2::between(a.pt, b, a.bulge),
        }
    }
    pub fn nearest(self, pt: Pt) -> Pt {
        if let Some(arc) = self.arc {
            arc.nearest(pt)
        } else {
            project(self.a, self.b, pt, true)
        }
    }
    pub fn parameter(self, pt: Pt) -> Option<f64> {
        let eps = (self.a.dist(self.b) * 1e-10).clamp(1e-8, 1e-4);
        if pt.dist(self.a) <= eps {
            return Some(0.);
        }
        if pt.dist(self.b) <= eps {
            return Some(1.);
        }
        if self.nearest(pt).dist(pt) > eps {
            return None;
        }
        if let Some(arc) = self.arc {
            let angle = ((pt - arc.c).angle() - arc.start) * arc.sweep.signum();
            Some((angle.rem_euclid(TAU) / arc.sweep.abs()).clamp(0., 1.))
        } else {
            let d = self.b - self.a;
            Some(((pt - self.a).dot(d) / d.dot(d).max(1e-30)).clamp(0., 1.))
        }
    }
    pub fn intersections(self, other: Self, mut emit: impl FnMut(Pt)) {
        let arc_line = |a: Arc2, line: Self, output: &mut dyn FnMut(Pt)| {
            let len = line.a.dist(line.b);
            if len < 1e-12 {
                return;
            }
            let dir = (line.b - line.a) / len;
            let foot = project(line.a, line.b, a.c, false);
            let dist = foot.dist(a.c);
            if dist > a.r + (a.r * 1e-12).max(1e-10) {
                return;
            }
            let offset = ((a.r - dist).max(0.) * (a.r + dist)).sqrt();
            for pt in [foot + dir * offset, foot - dir * offset] {
                let t = (pt - line.a).dot(dir);
                if t >= -1e-9 && t <= len + 1e-9 && a.covers((pt - a.c).angle()) {
                    output(pt)
                }
                if offset == 0. {
                    break;
                }
            }
        };
        match (self.arc, other.arc) {
            (None, None) => {
                if let Some(pt) = intersect(self.a, self.b, other.a, other.b) {
                    emit(pt)
                }
            }
            (Some(a), None) => arc_line(a, other, &mut emit),
            (None, Some(a)) => arc_line(a, self, &mut emit),
            (Some(a), Some(b)) => {
                let dist = a.c.dist(b.c);
                let eps = ((a.r + b.r) * 1e-12).max(1e-10);
                if dist < eps || dist > a.r + b.r + eps || dist < (a.r - b.r).abs() - eps {
                    return;
                }
                let base = ((a.r - b.r) * (a.r + b.r) / dist + dist) * 0.5;
                let u = (b.c - a.c) / dist;
                let center = a.c + u * base;
                let off = ((a.r - base) * (a.r + base)).max(0.).sqrt();
                for pt in [center + u.perp() * off, center - u.perp() * off] {
                    if a.covers((pt - a.c).angle()) && b.covers((pt - b.c).angle()) {
                        emit(pt)
                    }
                    if off == 0. {
                        break;
                    }
                }
            }
        }
    }
}
