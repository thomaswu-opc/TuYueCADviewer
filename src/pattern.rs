//! Local multi-entity recognition. Rigid transforms only. Every member is verified,
//! and accepted occurrences consume their members so nested repeats do not double count.
use crate::{geo::*, page::Page, reader::Res, scene::*, studio::*};
use std::collections::HashSet;

pub struct Occurrence {
    pub ids: Vec<usize>,
    pub bounds: Bounds,
    pub angle: f64,
    pub mirrored: bool,
}
fn pivot(s: &Shape) -> Pt {
    if s.kind == "CIRCLE" {
        return s.bounds.center();
    }
    if let Some(l) = &s.label {
        return l.origin;
    }
    let mut n = 0usize;
    let base = s.bounds.center();
    let mut sum = Pt::default();
    for k in s.paths.iter().flat_map(|t| &t.knots) {
        sum = sum + (k.pt - base);
        n += 1;
    }
    base + sum / n.max(1) as f64
}
fn compatible(a: &Shape, b: &Shape, tol: f64) -> bool {
    a.kind == b.kind
        && a.paths.len() == b.paths.len()
        && a.approx == b.approx
        && match (a.radius, b.radius) {
            (Some(p), Some(q)) => (p - q).abs() <= tol,
            (None, None) => true,
            _ => false,
        }
        && a.label.as_ref().map(|l| &l.value) == b.label.as_ref().map(|l| &l.value)
        && a.paths
            .iter()
            .zip(&b.paths)
            .all(|(a, b)| a.closed == b.closed && a.knots.len() == b.knots.len())
}
#[derive(Clone, Copy)]
struct Rigid {
    origin: Pt,
    to: Pt,
    rot: f64,
    mirror: bool,
}
impl Rigid {
    fn at(self, x: Pt) -> Pt {
        let mut v = x - self.origin;
        if self.mirror {
            v.y = -v.y;
        }
        self.to + v.rotate(self.rot)
    }
    fn same(self, s: &Shape, t: &Shape, tol: f64) -> bool {
        if !compatible(s, t, tol) || self.at(pivot(s)).dist(pivot(t)) > tol {
            return false;
        }
        if s.kind == "CIRCLE" && s.radius.is_some() {
            return true;
        }
        if let (Some(a), Some(b)) = (&s.label, &t.label) {
            return (a.size - b.size).abs() <= tol
                && (a.width - b.width).abs() < 1e-5
                && Pt::polar(self.rot + if self.mirror { -a.angle } else { a.angle }, 1.)
                    .dist(Pt::polar(b.angle, 1.))
                    < 1e-5;
        }
        for (a, b) in s.paths.iter().zip(&t.paths) {
            let n = a.knots.len();
            if n == 0 {
                return false;
            }
            let matches = |start: usize, rev: bool| {
                for i in 0..n {
                    let j = if rev {
                        (start + n - i) % n
                    } else {
                        (start + i) % n
                    };
                    if self.at(a.knots[i].pt).dist(b.knots[j].pt) > tol {
                        return false;
                    }
                    if a.closed || i + 1 < n {
                        let bulge = if rev {
                            -b.knots[(j + n - 1) % n].bulge
                        } else {
                            b.knots[j].bulge
                        };
                        if (a.knots[i].bulge * (if self.mirror { -1. } else { 1. }) - bulge).abs()
                            > 1e-7
                        {
                            return false;
                        }
                    }
                }
                true
            };
            if a.closed {
                let first = self.at(a.knots[0].pt);
                if !(0..n).any(|j| {
                    first.dist(b.knots[j].pt) <= tol && (matches(j, false) || matches(j, true))
                }) {
                    return false;
                }
            } else if !matches(0, false) && !matches(n - 1, true) {
                return false;
            }
        }
        true
    }
}
fn budget(work: &mut usize, n: usize) -> Res<()> {
    *work = work.saturating_add(n);
    if *work > 24_000_000 {
        return Err("图中候选过多，请先按图层隔离，或选择特征更明显的组合。".into());
    }
    Ok(())
}
fn assemble(
    s: &Scene,
    pat: &[usize],
    tr: Rigid,
    anchor: usize,
    tol: f64,
    used: &HashSet<usize>,
    work: &mut usize,
) -> Res<Option<Occurrence>> {
    let mut ids = Vec::with_capacity(pat.len());
    let mut b = Bounds::default();
    for (j, &index) in pat.iter().enumerate() {
        let src = &s.items[index];
        let p = tr.at(pivot(src));
        let candidates = if j == 0 {
            vec![anchor]
        } else {
            s.range(Bounds::new(p, p).grow(tol))
        };
        budget(work, candidates.len())?;
        let mut found = None;
        for item in candidates {
            if !used.contains(&item) && !ids.contains(&item) && tr.same(src, &s.items[item], tol) {
                found = Some(item);
                break;
            }
        }
        let Some(item) = found else { return Ok(None) };
        ids.push(item);
        b.union(s.items[item].bounds);
    }
    Ok(Some(Occurrence {
        ids,
        bounds: b,
        angle: tr.rot,
        mirrored: tr.mirror,
    }))
}
pub fn recognize(
    s: &Scene,
    sample: &Region,
    tol: f64,
    include_mirror: bool,
) -> Res<Vec<Occurrence>> {
    let mut pat = s
        .range(sample.bounds)
        .into_iter()
        .filter(|&i| sample.covers(&s.items[i]))
        .collect::<Vec<_>>();
    if !(2..=128).contains(&pat.len()) {
        return Err(format!(
            "样本内有 {} 个完整图元，组合识别需要 2 至 128 个。单图元可用点选识别。",
            pat.len()
        ));
    }
    let nodes = pat
        .iter()
        .flat_map(|&i| &s.items[i].paths)
        .map(|p| p.knots.len())
        .sum::<usize>();
    if nodes > 4096 {
        return Err("组合节点超过 4096 个，请缩小样本。".into());
    }
    // Pick a selective anchor while avoiding a full drawing scan per template component.
    let mut freq = std::collections::HashMap::new();
    let coarse = |it: &Shape| {
        (
            it.kind.clone(),
            it.paths.len(),
            it.paths.first().map_or(0, |p| p.knots.len()),
        )
    };
    for it in &s.items {
        if it.visible(&s.layers) {
            *freq.entry(coarse(it)).or_insert(0usize) += 1
        }
    }
    pat.sort_by_key(|&i| {
        freq.get(&coarse(&s.items[i]))
            .copied()
            .unwrap_or(usize::MAX)
    });
    let a = &s.items[pat[0]];
    let base = pivot(a);
    pat[1..].sort_by(|&i, &j| {
        pivot(&s.items[j])
            .dist(base)
            .total_cmp(&pivot(&s.items[i]).dist(base))
    });
    let second = &s.items[pat[1]];
    let from = pivot(second) - base;
    let radius = from.len();
    let mut work = 0;
    let mut result = vec![];
    let mut used = HashSet::new();
    // Prefer the defining occurrence in case the sample has rotational symmetry.
    for i in std::iter::once(pat[0]).chain(0..s.items.len()) {
        let candidate = &s.items[i];
        if !candidate.visible(&s.layers) || used.contains(&i) || !compatible(a, candidate, tol) {
            continue;
        }
        let to = pivot(candidate);
        let mut rotations = vec![(0., false)];
        if include_mirror {
            rotations.push((0., true));
        }
        if radius > tol * 4. {
            let near = s.range(Bounds::new(to, to).grow(radius + tol * 2.));
            budget(&mut work, near.len())?;
            for k in near {
                if k == i || used.contains(&k) || !compatible(second, &s.items[k], tol) {
                    continue;
                }
                let dir = pivot(&s.items[k]) - to;
                if (dir.len() - radius).abs() <= tol * 2. {
                    let angle = dir.angle() - from.angle();
                    if rotations.len() > 2048 {
                        return Err("组合存在太多重复方向，请先隔离图层。".into());
                    }
                    rotations.push((angle, false));
                    if include_mirror {
                        rotations.push((dir.angle() + from.angle(), true));
                    }
                }
            }
        } else {
            // Coincident centres can still supply orientation through a line or polygon vertex.
            if let Some(first) = a
                .paths
                .iter()
                .flat_map(|t| &t.knots)
                .map(|k| k.pt - base)
                .find(|d| d.len() > tol)
            {
                for dir in candidate
                    .paths
                    .iter()
                    .flat_map(|t| &t.knots)
                    .map(|k| k.pt - to)
                {
                    if (dir.len() - first.len()).abs() <= tol {
                        rotations.push((dir.angle() - first.angle(), false));
                        if include_mirror {
                            rotations.push((dir.angle() + first.angle(), true));
                        }
                    }
                }
            }
            for a in [90f64.to_radians(), 180f64.to_radians(), 270f64.to_radians()] {
                rotations.push((a, false));
                if include_mirror {
                    rotations.push((a, true));
                }
            }
        }
        rotations.sort_by_key(|p| p.1);
        for (rot, mirror) in rotations {
            let tr = Rigid {
                origin: base,
                to,
                rot,
                mirror,
            };
            budget(&mut work, pat.len() + nodes)?;
            if let Some(row) = assemble(s, &pat, tr, i, tol, &used, &mut work)? {
                for &v in &row.ids {
                    used.insert(v);
                }
                result.push(row);
                break;
            }
        }
        if result.len() > 50_000 {
            return Err("组合超过五万处，请按图层筛选。".into());
        }
    }
    Ok(result)
}
impl Page {
    pub fn pattern_report(&mut self, include_mirror: bool) -> Res<()> {
        let sample = self
            .studio
            .region
            .as_ref()
            .ok_or("请先用矩形或多边形框住一组完整的图形。")?;
        let tol = self.scale().mm.map_or(1e-4, |v| 0.1 / v);
        let rows = recognize(&self.s, sample, tol, include_mirror)?;
        let mirrors = rows.iter().filter(|r| r.mirrored).count();
        let mut rep = Report::new(
            "组合图形识别",
            format!("{} 组，含样本 · 镜像 {mirrors} 组，需复核", rows.len()),
        );
        let mut sh = Sheet::new(
            "组合候选",
            &[
                "组",
                "成员数",
                "中心 X",
                "中心 Y",
                "旋转 °",
                "镜像",
                "成员句柄",
                "含代理或离散",
            ],
        );
        let mut selected = vec![];
        for (n, row) in rows.into_iter().enumerate() {
            let at = row.bounds.center();
            let rot = row.angle.to_degrees().rem_euclid(360.);
            let ids = row
                .ids
                .iter()
                .map(|&i| self.s.items[i].meta.id.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let warn = row
                .ids
                .iter()
                .any(|&i| self.s.items[i].approx || !self.s.items[i].meta.proxy.is_empty());
            rep.row(
                format!("组合 {}   ·   {} 图元", n + 1, row.ids.len()),
                format!(
                    "X {:.3}  Y {:.3}   ·   {:.1}° {}",
                    at.x,
                    at.y,
                    rot,
                    if row.mirrored { "镜像" } else { "" }
                ),
                Jump::Focus(row.bounds),
            );
            sh.push(vec![
                (n + 1).into(),
                row.ids.len().into(),
                at.x.into(),
                at.y.into(),
                rot.into(),
                if row.mirrored { "是" } else { "否" }.into(),
                ids.into(),
                (if warn { "是" } else { "否" }).into(),
            ]);
            selected.extend(row.ids)
        }
        rep.table(sh);
        self.studio.region = None;
        self.studio.matches = selected;
        self.report(rep);
        Ok(())
    }
}

/// Compare an ordered block instance (or a single independent shape) with one
/// rigid transform for every constituent path. Only the traversal of closed
/// contours can cycle, and reversing an edge also reverses its signed bulge.
pub fn congruent(
    s: &Scene,
    left: &[usize],
    right: &[usize],
    tol: f64,
    work: &mut usize,
) -> Res<bool> {
    if left.is_empty() || left.len() != right.len() {
        return Ok(false);
    }
    if left == right {
        return Ok(true);
    }
    let pair = || {
        left.iter()
            .zip(right)
            .map(|(&i, &j)| (&s.items[i], &s.items[j]))
    };
    if pair().any(|(a, b)| !compatible(a, b, tol) || a.picture_frame() || b.picture_frame()) {
        return Ok(false);
    }
    let a = &s.items[left[0]];
    let b = &s.items[right[0]];
    let origin = pivot(a);
    let to = pivot(b);
    let cost = left
        .iter()
        .map(|&i| {
            s.items[i]
                .paths
                .iter()
                .map(|t| t.knots.len())
                .sum::<usize>()
                + 1
        })
        .sum::<usize>();
    if cost > 32_768 {
        return Err("样本过于复杂，请缩小范围或使用同名块检索。".into());
    }
    let verify = |angle: f64| {
        let tr = Rigid {
            origin,
            to,
            rot: angle,
            mirror: false,
        };
        pair().all(|(u, v)| tr.same(u, v, tol))
    };
    budget(work, cost)?;
    if verify(0.) {
        return Ok(true);
    }
    // The most distant member centre fixes the rotation of a block.
    let mut far = (Pt::default(), Pt::default());
    for (u, v) in pair() {
        let from = pivot(u) - origin;
        if from.len() > far.0.len() {
            far = (from, pivot(v) - to);
        }
    }
    if far.0.len() > 4. * tol {
        if (far.0.len() - far.1.len()).abs() > 2. * tol {
            return Ok(false);
        }
        budget(work, cost)?;
        return Ok(verify(far.1.angle() - far.0.angle()));
    }
    // Concentric shapes and single polylines have no second member centre.
    // Match one distant knot to each possible start knot of the same track.
    let mut arm = Pt::default();
    let mut target = None;
    for (u, v) in pair() {
        if u.kind == "CIRCLE" && u.radius.is_some() {
            continue;
        }
        if let (Some(la), Some(lb)) = (&u.label, &v.label) {
            budget(work, cost)?;
            return Ok(verify(lb.angle - la.angle));
        }
        for (x, y) in u.paths.iter().zip(&v.paths) {
            for knot in &x.knots {
                let d = knot.pt - origin;
                if d.len() > arm.len() {
                    arm = d;
                    target = Some(y);
                }
            }
        }
    }
    let Some(track) = target else {
        return Ok(false);
    };
    if arm.len() <= 1e-12 {
        return Ok(false);
    }
    for k in &track.knots {
        let v = k.pt - to;
        if (v.len() - arm.len()).abs() > 2. * tol {
            continue;
        }
        budget(work, cost)?;
        if verify(v.angle() - arm.angle()) {
            return Ok(true);
        }
    }
    Ok(false)
}
