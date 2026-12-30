//! Clip projected geometry without turning a crossing edge into a fictitious closed contour.
//! A segment is split at every clip-boundary intersection. Each surviving circular subarc
//! stores its original signed sweep as a bulge. Fills use polygon intersection and are flagged.
use crate::{geo::*, scene::*, studio::Region};
use ::geo::{BooleanOps, LineString, Polygon, Validation};
use std::f64::consts::TAU;

fn fractions(k: Knot, end: Pt, border: &Region) -> Vec<f64> {
    let mut cuts = vec![0., 1.];
    let dir = end - k.pt;
    let chord = dir.len();
    if chord < 1e-12 {
        return cuts;
    }
    let maybe_arc = Arc2::between(k.pt, end, k.bulge);
    let mut add = |t: f64| {
        if (1e-12..1. - 1e-12).contains(&t) {
            cuts.push(t)
        }
    };
    for (&a, &b) in border
        .points
        .iter()
        .zip(border.points.iter().cycle().skip(1))
    {
        let edge = b - a;
        let length = edge.len();
        if length < 1e-12 {
            continue;
        }
        if let Some(arc) = maybe_arc {
            let foot = project(a, b, arc.c, false);
            let distance = foot.dist(arc.c);
            if distance > arc.r * (1. + 1e-11) {
                continue;
            }
            let offset = ((arc.r - distance) * (arc.r + distance)).max(0.).sqrt();
            let v = edge / length;
            for pt in [foot - v * offset, foot + v * offset] {
                let along = (pt - a).dot(v);
                if along < -1e-8 || along > length + 1e-8 {
                    continue;
                }
                let theta = ((pt - arc.c).angle() - arc.start) * arc.sweep.signum();
                add(theta.rem_euclid(TAU) / arc.sweep.abs());
            }
        } else {
            let cross = dir.cross(edge);
            if cross.abs() > chord * length * 1e-13 {
                let u = (a - k.pt).cross(dir) / cross;
                if (-1e-12..=1. + 1e-12).contains(&u) {
                    add((a - k.pt).cross(edge) / cross)
                }
            } else if (a - k.pt).cross(dir).abs() < chord * 1e-8 {
                add((a - k.pt).dot(dir) / (chord * chord));
                add((b - k.pt).dot(dir) / (chord * chord))
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-11);
    cuts
}
fn subpoint(k: Knot, b: Pt, arc: Option<Arc2>, t: f64) -> Pt {
    if t <= 0. {
        k.pt
    } else if t >= 1. {
        b
    } else if let Some(a) = arc {
        a.at(t)
    } else {
        k.pt + (b - k.pt) * t
    }
}
pub fn entirely_inside(s: &Shape, reg: &Region) -> bool {
    if !reg.bounds.contains(s.bounds.lo) || !reg.bounds.contains(s.bounds.hi) {
        return false;
    }
    if reg.points.len() == 4
        && reg.points.iter().all(|q| {
            (q.x == reg.bounds.lo.x || q.x == reg.bounds.hi.x)
                && (q.y == reg.bounds.lo.y || q.y == reg.bounds.hi.y)
        })
    {
        return true;
    }
    if let Some(label) = &s.label {
        return reg.contains(label.origin);
    }
    s.paths.iter().all(|t| {
        t.knots.iter().all(|k| reg.contains(k.pt))
            && edges(&t.knots, t.closed).all(|(k, b)| {
                let arc = Arc2::between(k.pt, b, k.bulge);
                fractions(k, b, reg)
                    .windows(2)
                    .all(|w| reg.contains(subpoint(k, b, arc, (w[0] + w[1]) * 0.5)))
            })
    })
}
fn lines(track: &Track, reg: &Region) -> Vec<Track> {
    if track.knots.len() < 2 {
        return if track.knots.first().is_some_and(|v| reg.contains(v.pt)) {
            vec![track.clone()]
        } else {
            vec![]
        };
    }
    let mut parts = Vec::<Track>::new();
    let mut current = Vec::<Knot>::new();
    for (k, b) in edges(&track.knots, track.closed) {
        let arc = Arc2::between(k.pt, b, k.bulge);
        for pair in fractions(k, b, reg).windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let pt = |u| subpoint(k, b, arc, u);
            if !reg.contains(pt((start + end) * 0.5)) {
                if current.len() > 1 {
                    parts.push(Track {
                        knots: std::mem::take(&mut current),
                        closed: false,
                    })
                }
                continue;
            }
            let left = pt(start);
            let right = pt(end);
            if left.dist(right) < 1e-10 {
                continue;
            }
            if let Some(last) = current.last()
                && last.pt.dist(left) > 1e-8
            {
                parts.push(Track {
                    knots: std::mem::take(&mut current),
                    closed: false,
                })
            }
            if current.is_empty() {
                current.push(left.into())
            }
            current.last_mut().unwrap().bulge =
                arc.map_or(0., |v| (v.sweep * (end - start) / 4.).tan());
            current.push(right.into())
        }
    }
    if current.len() > 1 {
        parts.push(Track {
            knots: current,
            closed: false,
        })
    }
    if track.closed
        && parts.len() > 1
        && parts
            .last()
            .unwrap()
            .knots
            .last()
            .unwrap()
            .pt
            .dist(parts[0].knots[0].pt)
            < 1e-8
    {
        let mut last = parts.pop().unwrap().knots;
        last.pop();
        last.append(&mut parts[0].knots);
        parts[0].knots = last;
    }
    for item in &mut parts {
        if item.knots.len() > 2 && item.knots[0].pt.dist(item.knots.last().unwrap().pt) < 1e-9 {
            item.closed = true;
            item.knots.pop();
        }
    }
    parts
}
fn line_string(points: impl Iterator<Item = Pt>) -> LineString<f64> {
    LineString::from(points.map(|q| (q.x, q.y)).collect::<Vec<_>>())
}
fn fill(s: &Shape, reg: &Region) -> Option<Vec<Track>> {
    let clip = Polygon::new(line_string(reg.points.iter().copied()), vec![]);
    if !clip.is_valid() {
        return None;
    }
    let marks = crate::quantity::measure_shape(s, 0).ok()?;
    let mut paths = vec![];
    let tol = (s.bounds.span() * 1e-6).max(1e-9);
    for mark in marks {
        if !mark.closed() {
            return None;
        }
        let path = |k: &Vec<Knot>| line_string(flatten(k, true, tol).into_iter());
        let face = Polygon::new(path(&mark.nodes), mark.holes.iter().map(path).collect());
        if !face.is_valid() {
            return None;
        }
        for shape in face.intersection(&clip) {
            for line in std::iter::once(shape.exterior()).chain(shape.interiors()) {
                let points: Vec<Pt> = line
                    .0
                    .iter()
                    .take(line.0.len().saturating_sub(1))
                    .map(|q| p(q.x, q.y))
                    .collect();
                if points.len() >= 3 {
                    paths.push(Track::new(points, true))
                }
            }
        }
    }
    Some(paths)
}
pub fn shape(s: &Shape, reg: &Region) -> Option<Shape> {
    if !s.bounds.touches(reg.bounds) {
        return None;
    }
    if let Some(l) = &s.label {
        return reg.contains(l.origin).then(|| s.clone());
    }
    if entirely_inside(s, reg) {
        return Some(s.clone());
    }
    let mut out = s.clone();
    if out.picture_frame() {
        out.raster = None
    }
    out.bounds = Bounds::default();
    out.anchors.clear();
    out.paths.clear();
    out.radius = None;
    if s.filled || s.kind == "HATCH" {
        if let Some(paths) = fill(s, reg) {
            out.paths = paths;
            out.approx = true;
        } else {
            out.filled = false;
            out.hatch = None;
            out.approx = true;
            out.kind = "LWPOLYLINE".into();
            out.paths = s.paths.iter().flat_map(|p| lines(p, reg)).collect();
        }
    } else {
        out.paths = s.paths.iter().flat_map(|p| lines(p, reg)).collect();
        if s.kind == "CIRCLE" || s.kind == "ARC" {
            out.kind = if out.paths.len() == 1 && out.paths[0].knots.len() == 2 {
                "ARC".into()
            } else {
                "LWPOLYLINE".into()
            };
            if out.kind == "ARC" {
                out.radius = s.radius
            }
        }
    }
    if out.paths.is_empty() || !out.finish() {
        return None;
    }
    Some(out)
}
pub fn viewport_model(
    doc: &acadrust::CadDocument,
    layout: &acadrust::tables::BlockRecord,
    out: &mut Scene,
) -> crate::reader::Res<()> {
    use acadrust::EntityType as E;
    let ports = layout
        .entity_handles
        .iter()
        .filter_map(|h| {
            if let Some(E::Viewport(v)) = doc.get_entity(*h)
                && v.id != 1
                && !v.status.is_off
                && v.dxf_status != Some(0)
                && !v.common.invisible
            {
                Some(v)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if ports.is_empty() {
        return Ok(());
    }
    let model = crate::reader::model_scene(doc)?;
    let mut map = Vec::new();
    for l in &model.layers {
        map.push(out.layer(&l.name, l.color, l.initial))
    }
    let mut count = 0;
    let mut clipped = 0;
    let handles = doc
        .layers
        .iter()
        .map(|l| (l.handle, l.name.as_str()))
        .collect::<std::collections::HashMap<_, _>>();
    for vp in ports {
        let id = crate::reader::handle(vp.common.handle);
        let view = vp.view_direction;
        if vp.status.perspective
            || view.x.hypot(view.y) > 1e-9
            || view.z <= 0.
            || vp.view_height <= 1e-10
            || vp.width <= 0.
            || vp.height <= 0.
        {
            out.note(
                "视口不属于平面正投影",
                format!("#{id} · 已跳过透视、倾斜或无效视口"),
            );
            continue;
        }
        let center = xy(vp.center);
        let half = p(vp.width, vp.height) * 0.5;
        let clip_rect = Bounds::new(center - half, center + half);
        let reg = if vp.status.non_rectangular_clipping {
            let clip = doc
                .get_entity(vp.clip_boundary_handle)
                .and_then(|e| crate::reader::entity(e, &Meta::default(), Frame::id()));
            let Some(t) = clip
                .as_ref()
                .and_then(|s| s.paths.first())
                .filter(|t| t.closed)
            else {
                out.note("视口裁剪边界不可用", format!("#{id} · 已跳过该视口"));
                continue;
            };
            let mut ps = flatten(&t.knots, true, (clip_rect.span() * 1e-5).max(1e-8));
            ps.pop();
            let Ok(r) = Region::new(ps) else {
                out.note("视口裁剪环无效", id);
                continue;
            };
            r
        } else {
            Region::rect(clip_rect)
        };
        let scale = vp.height / vp.view_height;
        let theta = vp.twist_angle;
        let origin = xy(vp.view_target) + xy(vp.view_center).rotate(-theta);
        let tr = crate::edit::Transform::new(origin, center, scale, theta, false);
        let mut query = Bounds::default();
        for &q in &reg.points {
            query.extend(origin + (q - center).rotate(-theta) / scale)
        }
        if !query.valid() || !scale.is_finite() || scale <= 0. {
            out.note("视口变换无效", id);
            continue;
        }
        let hidden = vp
            .frozen_layers
            .iter()
            .filter_map(|h| handles.get(h))
            .filter_map(|name| model.layer_ids.get(*name))
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let parent = out.layer(&vp.common.layer, 0xffffff, true);
        for i in model.range(query) {
            let s = &model.items[i];
            if hidden.contains(&s.meta.layer) || s.meta.parents.iter().any(|j| hidden.contains(j)) {
                continue;
            }
            let mut part = s.clone();
            tr.shape(&mut part)?;
            if !entirely_inside(&part, &reg) {
                clipped += 1
            }
            let Some(mut item) = shape(&part, &reg) else {
                continue;
            };
            item.meta.layer = map[item.meta.layer];
            for j in &mut item.meta.parents {
                *j = map[*j]
            }
            item.meta.parents.push(parent);
            item.meta.id = format!("VP-{id}/{}", item.meta.id);
            out.push(item)?;
        }
        count += 1;
    }
    if count > 0 {
        out.details.push(format!(
            "已展开 {count} 个正交视口，{clipped} 项经过边界筛选。"
        ))
    }
    if model.missing > 0 {
        out.note(
            "模型空间有待核代理",
            format!("{} 个缓存不完整，布局投影也可能缺失。", model.missing),
        )
    }
    Ok(())
}
