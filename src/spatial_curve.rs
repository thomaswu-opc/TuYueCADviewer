//! Error-controlled display curves. All bounds here apply to chords in
//! world coordinates, never to the accuracy of a mouse pick or source CAD.
use crate::spatial::{Model, NO_KEY, V, dot, len, valid};
use std::f64::consts::{PI, TAU};

pub const POINT_MM: f64 = 0.05;
const MAX_PIECES: usize = 65_536;
const MAX_DEPTH: usize = 28;
const MAX_DEGREE: usize = 24;

#[derive(Default, Debug, Clone)]
pub struct Sampling {
    pub mm_per_unit: Option<f64>,
    pub controlled: usize,
    pub limited: usize,
    pub unverified: usize,
    pub max_bound: f64,
    pub solid_request: Option<f64>,
    pub solid_floor: bool,
}
impl Sampling {
    pub fn set_unit(&mut self, mm: Option<f64>) {
        self.mm_per_unit = mm.filter(|n| n.is_finite() && *n > 0.);
    }
    pub fn tolerance(&self) -> Option<f64> {
        self.mm_per_unit.map(|mm| POINT_MM / mm)
    }
    pub fn merge(&mut self, q: &Self) {
        self.controlled += q.controlled;
        self.limited += q.limited;
        self.unverified += q.unverified;
        self.max_bound = self.max_bound.max(q.max_bound);
    }
    fn local_target(&self, extent: f64) -> f64 {
        self.tolerance()
            .unwrap_or_else(|| (extent * 1e-4).max(1e-12))
    }
    // The largest singular value of the two transformed radius vectors
    // bounds chord deviation even after a rotated, non-uniform block scale.
    pub fn ellipse_steps(&mut self, u: V, v: V, sweep: f64) -> usize {
        if !valid(u) || !valid(v) || !sweep.is_finite() || sweep.abs() > 1e4 {
            self.unverified += 1;
            return 0;
        }
        let a = dot(u, u);
        let b = dot(v, v);
        let radius = ((a + b + (a - b).hypot(2. * dot(u, v))) * 0.5).sqrt();
        if !(radius > 0.) || sweep == 0. {
            return 0;
        }
        let tol = self.local_target(radius);
        // r*(1-cos(theta/2)) = 2*r*sin(theta/4)^2.
        // asin avoids subtracting two nearly equal values for large radii.
        let angle = (4. * (tol / (2. * radius)).clamp(0., 1.).sqrt().asin()).min(PI / 8.);
        let ideal = (sweep.abs() / angle).ceil().max(1.);
        let mut n = ideal.min(MAX_PIECES as f64) as usize;
        if (sweep.abs() - TAU).abs() < 1e-10 {
            n = n.next_multiple_of(4).min(MAX_PIECES);
        }
        let bound = 2. * radius * (sweep.abs() / (4. * n as f64)).sin().powi(2);
        self.max_bound = self.max_bound.max(bound);
        if ideal > MAX_PIECES as f64 || bound > tol * (1. + 1e-10) {
            self.limited += 1
        } else {
            self.controlled += 1
        }
        n
    }
}

// Homogeneous de Casteljau interpolation, using Euclidean points and a
// separate weight to avoid adding the large world-space offset repeatedly.
#[derive(Clone, Copy)]
struct Pole {
    p: V,
    w: f64,
}
impl Pole {
    fn mix(self, b: Self, t: f64) -> Self {
        let w = (1. - t) * self.w + t * b.w;
        Self {
            p: self.p + (b.p - self.p) * (t * b.w / w),
            w,
        }
    }
}
fn distance_to_chord(q: V, a: V, b: V) -> f64 {
    let v = b - a;
    let den = dot(v, v);
    if den <= 1e-30 {
        return len(q - a);
    }
    let r = q - a;
    len(r - v * (dot(r, v) / den).clamp(0., 1.))
}
fn hull_error(poles: &[Pole]) -> f64 {
    let a = poles[0].p;
    let b = poles.last().unwrap().p;
    poles[1..poles.len() - 1]
        .iter()
        .map(|c| distance_to_chord(c.p, a, b))
        .fold(0., f64::max)
}
fn split(p: &[Pole]) -> (Vec<Pole>, Vec<Pole>) {
    let n = p.len();
    let mut row = p.to_vec();
    let mut a = Vec::with_capacity(n);
    let mut b = Vec::with_capacity(n);
    for size in (1..=n).rev() {
        a.push(row[0]);
        b.push(row[size - 1]);
        for j in 0..size - 1 {
            row[j] = row[j].mix(row[j + 1], 0.5)
        }
    }
    b.reverse();
    (a, b)
}
impl Model {
    // For positive weights the rational curve lies in the convex hull
    // of the poles. Testing distance to the finite chord also catches
    // collinear reversals and S-curves that a midpoint check would miss.
    fn bezier_span(&mut self, key: u32, poles: Vec<Pole>) {
        if key == NO_KEY || self.truncated || poles.len() < 2 {
            return;
        }
        if poles
            .iter()
            .any(|q| !valid(q.p) || !q.w.is_finite() || q.w <= 0.)
        {
            self.sampling.unverified += 1;
            return;
        }
        let size = poles
            .iter()
            .map(|q| len(q.p - poles[0].p))
            .fold(0., f64::max);
        let tolerance = self.sampling.local_target(size);
        let mut stack = vec![(poles, 0usize)];
        let mut written = 0;
        let mut limited = false;
        while let Some((curve, depth)) = stack.pop() {
            if self.truncated {
                limited = true;
                break;
            }
            let err = hull_error(&curve);
            if err > tolerance && depth < MAX_DEPTH && written + stack.len() + 2 <= MAX_PIECES {
                let (left, right) = split(&curve);
                stack.push((right, depth + 1));
                stack.push((left, depth + 1));
                continue;
            }
            self.sampling.max_bound = self.sampling.max_bound.max(err);
            limited |= err > tolerance;
            self.line(key, curve[0].p, curve.last().unwrap().p);
            written += 1;
        }
        if limited {
            self.sampling.limited += 1
        } else {
            self.sampling.controlled += 1
        }
    }
    pub fn cubic(&mut self, key: u32, pts: [V; 4], w: [f64; 4]) {
        let sign = if w.iter().all(|&v| v < 0.) { -1. } else { 1. };
        self.bezier_span(
            key,
            pts.into_iter()
                .zip(w)
                .map(|(p, w)| Pole { p, w: w * sign })
                .collect(),
        );
    }
    // Exact Bezier extraction on each nonempty knot interval. The j-th
    // pole is the blossom at p-j left knots and j right knots. This works
    // for non-uniform, repeated and unclamped knots without flattening XY.
    pub fn nurbs(
        &mut self,
        key: u32,
        cp: &[V],
        knots: &[f64],
        weights: &[f64],
        degree: i32,
        closed: bool,
    ) -> bool {
        if self.truncated || key == NO_KEY {
            return false;
        }
        if degree < 1 || degree as usize > MAX_DEGREE {
            return false;
        }
        let d = degree as usize;
        let n = cp.len();
        if n <= d
            || knots.len() != n + d + 1
            || knots[n] <= knots[d]
            || knots.iter().any(|a| !a.is_finite())
            || knots.windows(2).any(|w| w[1] < w[0])
            || cp.iter().any(|&q| !valid(q))
            || !weights.is_empty()
                && (weights.len() != n || weights.iter().any(|v| !v.is_finite() || *v <= 0.))
        {
            return false;
        }
        let mut first = None;
        let mut last = None;
        let initial = self.lines.len();
        for i in d..n {
            if self.truncated {
                break;
            }
            let (a, b) = (knots[i], knots[i + 1]);
            if b <= a {
                continue;
            }
            let mut curve = Vec::with_capacity(d + 1);
            let mut row = Vec::with_capacity(d + 1);
            for j in 0..=d {
                row.clear();
                for k in i - d..=i {
                    row.push(Pole {
                        p: cp[k],
                        w: weights.get(k).copied().unwrap_or(1.),
                    });
                }
                for r in 1..=d {
                    let u = if r <= d - j { a } else { b };
                    for k in (r..=d).rev() {
                        let left = knots[i - d + k];
                        let right = knots[i + 1 + k - r];
                        let alpha = if right > left {
                            ((u - left) / (right - left)).clamp(0., 1.)
                        } else {
                            0.
                        };
                        row[k] = row[k - 1].mix(row[k], alpha);
                    }
                }
                curve.push(row[d]);
            }
            first.get_or_insert(curve[0].p);
            last = Some(curve[d].p);
            self.bezier_span(key, curve);
        }
        if closed
            && let (Some(a), Some(b)) = (first, last)
            && len(a - b) > 1e-10
        {
            self.line(key, b, a)
        }
        self.lines.len() > initial
    }
}
