//! Topology on XY line segments and signed circular arcs. Drawing tessellation is
//! deliberately excluded. Ambiguous and over-budget regions must be reviewed.
use crate::{geo::*, reader::Res};

const TOO_COMPLEX: &str = "环边界过于复杂，请分区复核。";
const UNCERTAIN: &str = "环边界过近，无法可靠区分相切与包含，请人工复核。";
const LIMIT: usize = 8_000_000;

#[derive(Clone, Copy)]
struct Piece {
    index: usize,
    seg: Segment2,
    bounds: Bounds,
}

pub struct Loop {
    pieces: Vec<Piece>,
    bounds: Bounds,
    first: Pt,
    area: f64,
    eps: f64,
}

fn charge(budget: &mut usize, cost: usize) -> Res<()> {
    *budget = budget.checked_sub(cost).ok_or(TOO_COMPLEX)?;
    Ok(())
}

fn midpoint(s: Segment2) -> Pt {
    s.arc.map_or_else(|| (s.a + s.b) * 0.5, |arc| arc.at(0.5))
}

fn on(s: Segment2, q: Pt, eps: f64) -> bool {
    q.dist(s.a) <= eps || q.dist(s.b) <= eps || s.nearest(q).dist(q) <= eps
}

// Two adjacent edges meet at a known exact vertex. Reflect that point about
// the centre line / foot to find any second crossing. This avoids computing
// two nearly coincident roots at a tangent join.
fn adjacent_cross(a: Segment2, b: Segment2, common: Pt, eps: f64) -> bool {
    let foot = match (a.arc, b.arc) {
        (None, None) => return false,
        (Some(x), None) => project(b.a, b.b, x.c, false),
        (None, Some(y)) => project(a.a, a.b, y.c, false),
        (Some(x), Some(y)) => {
            if x.c.dist(y.c) <= eps {
                return on(a, midpoint(b), eps) || on(b, midpoint(a), eps);
            }
            project(x.c, y.c, common, false)
        }
    };
    let q = foot + (foot - common);
    q.dist(common) > eps && on(a, q, eps) && on(b, q, eps)
}

fn contact(a: Segment2, b: Segment2, eps: f64, at_a: bool, at_b: bool) -> bool {
    let allowed = |q: Pt| (at_a && q.dist(a.a) <= eps) || (at_b && q.dist(a.b) <= eps);
    for (q, s) in [(a.a, b), (a.b, b), (b.a, a), (b.b, a)] {
        if !allowed(q) && on(s, q, eps) {
            return true;
        }
    }
    // Both vertices are shared in a two-edge lens or a two-semicircle circle.
    // In this case only retracing an edge is invalid.
    if at_a && at_b {
        return on(a, midpoint(b), eps) || on(b, midpoint(a), eps);
    }
    if at_a || at_b {
        return adjacent_cross(a, b, if at_a { a.a } else { a.b }, eps);
    }
    let mut hit = false;
    a.intersections(b, |q| {
        if on(a, q, eps) && on(b, q, eps) {
            hit = true;
        }
    });
    if hit {
        return true;
    }
    // Check the possible interior extrema of separation too. In particular a
    // tangency can have a slightly negative discriminant after roundoff.
    match (a.arc, b.arc) {
        (None, None) => false,
        (Some(x), None) => on(a, project(b.a, b.b, x.c, true), eps),
        (None, Some(y)) => on(b, project(a.a, a.b, y.c, true), eps),
        (Some(x), Some(y)) => {
            let axis = y.c - x.c;
            if axis.len() <= eps {
                return (x.r - y.r).abs() <= eps
                    && (on(a, midpoint(b), eps) || on(b, midpoint(a), eps));
            }
            let v = axis.unit() * x.r;
            [x.c + v, x.c - v]
                .into_iter()
                .any(|q| on(a, q, eps) && on(b, q, eps))
        }
    }
}

impl Loop {
    pub fn new(nodes: &[Knot]) -> Res<Self> {
        if !(2..=8192).contains(&nodes.len())
            || nodes
                .iter()
                .any(|k| !k.pt.valid() || !k.bulge.is_finite() || k.bulge.abs() > 1e9)
        {
            return Err("环边界无效或超过 8192 个节点。".into());
        }
        let mut pieces = Vec::with_capacity(nodes.len());
        let mut bounds = Bounds::default();
        let mut magnitude = 1.0_f64;
        for (index, (k, b)) in edges(nodes, true).enumerate() {
            let seg = Segment2::from_knot(k, b);
            let mut r = Bounds::new(k.pt, b);
            if let Some(a) = seg.arc {
                if !a.c.valid() || !(0.0..1e15).contains(&a.r) {
                    return Err(UNCERTAIN.into());
                }
                magnitude = magnitude.max(a.r).max(a.c.x.abs()).max(a.c.y.abs());
                a.bound(&mut r);
            }
            bounds.union(r);
            pieces.push(Piece {
                index,
                seg,
                bounds: r,
            });
        }
        magnitude = magnitude
            .max(bounds.lo.x.abs())
            .max(bounds.lo.y.abs())
            .max(bounds.hi.x.abs())
            .max(bounds.hi.y.abs());
        let eps = (magnitude * 16.0 * f64::EPSILON)
            .max(1e-10)
            .max(bounds.span() * 1e-12);
        if pieces.iter().any(|x| x.seg.a.dist(x.seg.b) <= eps * 2.0) {
            return Err(UNCERTAIN.into());
        }
        pieces.sort_unstable_by(|a, b| a.bounds.lo.x.total_cmp(&b.bounds.lo.x));
        let n = pieces.len();
        let mut budget = LIMIT;
        for (i, a) in pieces.iter().enumerate() {
            let expanded = a.bounds.grow(eps);
            for b in &pieces[i + 1..] {
                if b.bounds.lo.x > expanded.hi.x {
                    break;
                }
                charge(&mut budget, 1)?;
                if expanded.touches(b.bounds)
                    && contact(
                        a.seg,
                        b.seg,
                        eps,
                        (b.index + 1) % n == a.index,
                        (a.index + 1) % n == b.index,
                    )
                {
                    return Err("轮廓自交、相切或重叠，无法确定净面积。".into());
                }
            }
        }
        let area = measures(nodes, true).1;
        if !area.is_finite() || area <= eps * eps {
            return Err("闭合轮廓面积退化。".into());
        }
        Ok(Self {
            pieces,
            bounds,
            first: nodes[0].pt,
            area,
            eps,
        })
    }

    fn touches(&self, other: &Self, budget: &mut usize) -> Res<bool> {
        let eps = self.eps.max(other.eps);
        // Both lists use the same x ordering. Only discard an edge permanently
        // when its high end is left of all remaining candidate low ends.
        let mut start = 0;
        for a in &self.pieces {
            let r = a.bounds.grow(eps);
            if !r.touches(other.bounds) {
                continue;
            }
            while start < other.pieces.len() && other.pieces[start].bounds.hi.x < r.lo.x {
                start += 1;
            }
            for b in &other.pieces[start..] {
                if b.bounds.lo.x > r.hi.x {
                    break;
                }
                charge(budget, 1)?;
                if r.touches(b.bounds) && contact(a.seg, b.seg, eps, false, false) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn contains(&self, q: Pt, budget: &mut usize) -> Res<bool> {
        if !self.bounds.grow(self.eps).contains(q) {
            return Ok(false);
        }
        // Boundary contact has already been excluded. Retry if a ray passes
        // through a vertex or is tangent to a supporting circle.
        'direction: for k in 0..17 {
            let angle = 0.137_007 + (k as f64) * 1.199_981_614_86;
            let ex = Pt::polar(angle, 1.);
            let ey = ex.perp();
            let mut inside = false;
            charge(budget, self.pieces.len())?;
            for item in &self.pieces {
                let s = item.seg;
                let (a, b) = (s.a - q, s.b - q);
                let (ya, yb) = (a.dot(ey), b.dot(ey));
                if ya.abs() <= self.eps || yb.abs() <= self.eps {
                    continue 'direction;
                }
                if let Some(arc) = s.arc {
                    let c = arc.c - q;
                    let (cx, cy) = (c.dot(ex), c.dot(ey));
                    let h = arc.r - cy.abs();
                    if h.abs() <= self.eps {
                        continue 'direction;
                    }
                    if h < 0. {
                        continue;
                    }
                    let dx = (h * (arc.r + cy.abs())).sqrt();
                    for u in [-dx, dx] {
                        if arc.covers((-cy).atan2(u) + angle) {
                            let x = cx + u;
                            if x.abs() <= self.eps {
                                return Err(UNCERTAIN.into());
                            }
                            if x > 0. {
                                inside = !inside
                            }
                        }
                    }
                } else if (ya < 0.) != (yb < 0.) {
                    let x = (a + (b - a) * (ya / (ya - yb))).dot(ex);
                    if x.abs() <= self.eps {
                        return Err(UNCERTAIN.into());
                    }
                    if x > 0. {
                        inside = !inside
                    }
                }
            }
            return Ok(inside);
        }
        Err(UNCERTAIN.into())
    }
}

// Classify unordered, pairwise disjoint rings. A child belongs to the smallest
// area ancestor. Reject ambiguous containment instead of silently guessing.
pub fn nesting(rings: &[Loop]) -> Res<(Vec<Option<usize>>, Vec<usize>)> {
    let mut budget = LIMIT;
    let mut parents = vec![None; rings.len()];
    let mut depth = vec![0usize; rings.len()];
    let mut best = vec![f64::INFINITY; rings.len()];
    for (i, a) in rings.iter().enumerate() {
        for (j, b) in rings.iter().enumerate().skip(i + 1) {
            let eps = a.eps.max(b.eps);
            if !a.bounds.grow(eps).touches(b.bounds) {
                continue;
            }
            charge(&mut budget, a.pieces.len().saturating_add(b.pieces.len()))?;
            if a.touches(b, &mut budget)? {
                return Err("环边界相交、相切或过近，已停止自动扣减。".into());
            }
            for (child, outer) in [(i, j), (j, i)] {
                let r = &rings[child];
                let parent = &rings[outer];
                if parent.contains(r.first, &mut budget)? {
                    if parent.area <= r.area
                        || !parent.bounds.grow(eps).contains(r.bounds.lo)
                        || !parent.bounds.grow(eps).contains(r.bounds.hi)
                    {
                        return Err(UNCERTAIN.into());
                    }
                    depth[child] += 1;
                    if parent.area < best[child] {
                        parents[child] = Some(outer);
                        best[child] = parent.area;
                    }
                }
            }
        }
    }
    for (i, parent) in parents.iter().enumerate() {
        if parent.is_some_and(|p| depth[p] + 1 != depth[i]) {
            return Err(UNCERTAIN.into());
        }
    }
    Ok((parents, depth))
}
