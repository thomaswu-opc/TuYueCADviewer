//! Compile untouched model-space DWG/DXF entities in XYZ. Separate from
//! the 2D path compiler, which intentionally projects onto the work plane.
use crate::{
    geo::*,
    reader,
    scene::{Meta, Scene},
    spatial::*,
};
use acadrust::{
    CadDocument, EntityType as E, Handle,
    entities::solid3d::Wire,
    render::{self, Curve, DrawPath, EntityRef, StandardVisualStyle, Style, VisualStyleRequest},
};
use std::{collections::HashSet, f64::consts::TAU};

fn elevated(q: V) -> bool {
    q.z.is_finite() && q.z.abs() > 1e-9
}
fn tilted(n: V) -> bool {
    n.x.abs() + n.y.abs() > 1e-10
}
pub fn spatial_entity(e: &E) -> bool {
    if thickness(e).is_some() {
        return true;
    }
    match e {
        E::Solid3D(_)
        | E::Surface(_)
        | E::Body(_)
        | E::Region(_)
        | E::Mesh(_)
        | E::PolyfaceMesh(_)
        | E::PolygonMesh(_)
        | E::Face3D(_)
        | E::Polyline3D(_)
        | E::Helix(_) => true,
        E::Point(a) => elevated(a.location),
        E::Line(a) => elevated(a.start) || elevated(a.end) || a.thickness.abs() > 1e-9,
        E::LwPolyline(a) => {
            a.elevation.abs() > 1e-9 || tilted(a.normal) || a.thickness.abs() > 1e-9
        }
        E::Polyline2D(a) => a.elevation.abs() > 1e-9 || tilted(a.normal),
        E::Polyline(a) => a.vertices.iter().any(|v| elevated(v.location)),
        E::Arc(a) => elevated(a.center) || tilted(a.normal) || a.thickness.abs() > 1e-9,
        E::Circle(a) => elevated(a.center) || tilted(a.normal) || a.thickness.abs() > 1e-9,
        E::Ellipse(a) => elevated(a.center) || tilted(a.normal) || elevated(a.major_axis),
        E::Solid(a) => {
            tilted(a.normal)
                || [
                    a.first_corner,
                    a.second_corner,
                    a.third_corner,
                    a.fourth_corner,
                ]
                .into_iter()
                .any(elevated)
        }
        E::Insert(a) => elevated(a.insert_point) || tilted(a.normal),
        E::Spline(a) => a
            .control_points
            .iter()
            .chain(&a.fit_points)
            .copied()
            .any(elevated),
        E::Leader(a) => a.vertices.iter().copied().any(elevated),
        _ => false,
    }
}
pub fn dedicated(e: &E) -> bool {
    matches!(
        e,
        E::Solid3D(_)
            | E::Body(_)
            | E::Surface(_)
            | E::Region(_)
            | E::Mesh(_)
            | E::PolyfaceMesh(_)
            | E::PolygonMesh(_)
            | E::Helix(_)
    )
}

pub(super) fn wires(e: &E) -> Option<&[Wire]> {
    Some(match e {
        E::Solid3D(x) => &x.wires,
        E::Body(x) => &x.wires,
        E::Region(x) => &x.wires,
        E::Surface(x) => &x.wires,
        _ => return None,
    })
}
pub fn retain_instance(model: &mut Model, e: &E, m: &Meta, f: Frame) {
    if !dedicated(e) {
        return;
    }
    if model.instances.len() < 300_000 {
        model.instances.push((e.common().handle, f, m.clone()));
    } else {
        model.instance_limit = true;
    }
}
pub(super) fn cached_wire(model: &mut Model, w: &[Wire], m: &Meta, f: Frame) -> bool {
    let initial = model.lines.len();
    let k = model.piece(m, "ACIS 线框");
    if let Some(t) = model.parts.get_mut(k as usize) {
        t.source = "acis_wire_cache";
    }
    for wire in w {
        let placement = if wire.has_transform {
            f.then(Frame {
                x: wire.x_axis * wire.scale.x,
                y: wire.y_axis * wire.scale.y,
                z: wire.z_axis * wire.scale.z,
                o: wire.translation,
            })
        } else {
            f
        };
        for pair in wire.points.windows(2) {
            if model.truncated {
                break;
            }
            model.line(k, placement.at(pair[0]), placement.at(pair[1]));
        }
    }
    initial < model.lines.len()
}
fn layer(scene: &mut Scene, name: &str) -> usize {
    if let Some(id) = scene.layer_ids.get(name) {
        *id
    } else {
        scene
            .layers
            .iter()
            .position(|l| l.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| scene.layer(name, 0xffffff, true))
    }
}
fn part(
    scene: &mut Scene,
    doc: &CadDocument,
    source: &EntityRef,
    style: &Style,
    aliases: &crate::spatial_instances::Aliases,
) -> u32 {
    let mut meta = Meta::default();
    let mut inherited = None;
    for &h in &source.insert_path {
        if let Some(name) = aliases.get(&h) {
            meta.id.push_str(name)
        } else {
            meta.id.push_str(&reader::handle(h))
        }
        meta.id.push('/');
        let Some(insert) = doc.get_entity(h) else {
            continue;
        };
        let name = &insert.common().layer;
        let layer_id = if name == "0"
            && let Some(k) = inherited
        {
            k
        } else {
            layer(scene, name)
        };
        if !meta.parents.contains(&layer_id) {
            meta.parents.push(layer_id)
        }
        inherited = Some(layer_id);
    }
    meta.id.push_str(&reader::handle(source.handle));
    meta.layer = layer(scene, &style.layer);
    let [r, g, b] = style.rgb;
    meta.color = if style.aci7 {
        0xffffff
    } else {
        ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    };
    let kind = doc
        .get_entity(source.handle)
        .map(|e| e.as_entity().entity_type())
        .unwrap_or("CAD");
    scene.model.piece(&meta, kind)
}

pub(super) fn curve(out: &mut Model, k: u32, c: Curve) {
    match c {
        Curve::Line { start, end } => out.line(k, start, end),
        Curve::Elliptic {
            center,
            u,
            v,
            start,
            sweep,
        } => out.ellipse(k, center, u, v, start, sweep),
        Curve::Cubic {
            p0,
            p1,
            p2,
            p3,
            weights: w,
        } => out.cubic(k, [p0, p1, p2, p3], w),
    }
}

// Remove references to external assets and non-model stand-ins before
// passing the in-memory document to the display compiler. It must not open
// file names preserved inside a drawing, including images and underlays.
fn geometry_only(e: &E) -> bool {
    matches!(
        e,
        E::Line(_)
            | E::Point(_)
            | E::Circle(_)
            | E::Arc(_)
            | E::Ellipse(_)
            | E::Polyline(_)
            | E::Polyline2D(_)
            | E::Polyline3D(_)
            | E::LwPolyline(_)
            | E::Spline(_)
            | E::Helix(_)
            | E::Solid(_)
            | E::Face3D(_)
            | E::Mesh(_)
            | E::Solid3D(_)
            | E::Region(_)
            | E::Body(_)
            | E::Surface(_)
            | E::PolyfaceMesh(_)
            | E::PolygonMesh(_)
            | E::Insert(_)
            | E::Block(_)
            | E::BlockEnd(_)
            | E::Seqend(_)
            | E::Hatch(_)
            | E::Leader(_)
            | E::MLine(_)
            | E::Dimension(_)
            | E::Text(_)
            | E::MText(_)
            | E::AttributeEntity(_)
            | E::AttributeDefinition(_)
    )
}
pub fn compile(mut doc: CadDocument, s: &mut Scene) {
    if s.space.is_some() || !s.model.requested {
        return;
    }
    // Visibility is evaluated when each frame is drawn so a hidden layer
    // can be restored interactively. Only this disposable document changes.
    for l in doc.layers.iter_mut() {
        l.thaw();
        l.turn_on()
    }
    let mut opts = render::CompileOptions {
        visual_style: VisualStyleRequest::Standard(StandardVisualStyle::ShadedWithEdges),
        ..Default::default()
    };
    let isolated = crate::spatial_solid::compile(&mut doc, s, &mut opts);
    if s.model.truncated {
        s.model.instances.clear();
        s.model.arrays.clear();
        finish(s);
        return;
    }
    let excluded: HashSet<Handle> = doc
        .entities()
        .filter(|e| {
            !geometry_only(e) || thickness(e).is_some() || isolated.contains(&e.common().handle)
        })
        .map(|e| e.common().handle)
        .collect();
    for block in doc.block_records.iter_mut() {
        block.entity_handles.retain(|h| !excluded.contains(h))
    }
    let aliases = crate::spatial_instances::split_arrays(&mut doc, &mut s.model);
    let mut emitted = HashSet::new();
    let mut surfaced = HashSet::new();
    let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        render::compile(&doc, &opts)
    }));
    match output {
        Ok(display) => {
            for fill in display.fills {
                if s.model.truncated {
                    break;
                }
                if fill.background || fill.path != DrawPath::Dedicated || fill.style.opacity <= 0. {
                    continue;
                }
                let k = part(s, &doc, &fill.source, &fill.style, &aliases);
                if k == NO_KEY {
                    break;
                }
                let n = s.model.faces.len();
                for p in fill.triangles.chunks_exact(3) {
                    s.model.face(k, [p[0], p[1], p[2]]);
                    if s.model.truncated {
                        break;
                    }
                }
                if n != s.model.faces.len() {
                    let id = &s.model.parts[k as usize].id;
                    if !s.model.instances.is_empty() && !emitted.contains(id) {
                        emitted.insert(id.clone());
                    }
                    if !s.model.instances.is_empty() && !surfaced.contains(id) {
                        surfaced.insert(id.clone());
                    }
                }
            }
            for line in display.strokes {
                if s.model.truncated {
                    break;
                }
                if line.path != DrawPath::Dedicated || line.style.opacity <= 0. {
                    continue;
                }
                let k = part(s, &doc, &line.source, &line.style, &aliases);
                if k == NO_KEY {
                    break;
                }
                let n = s.model.lines.len();
                let obj = doc.get_entity(line.source.handle);
                let exact = if let Some(E::Spline(sp)) = obj
                    && let Some(f) = s.model.uncut_frame(&s.model.parts[k as usize].id)
                {
                    let world = sp
                        .control_points
                        .iter()
                        .map(|&q| f.at(q))
                        .collect::<Vec<_>>();
                    s.model.nurbs(
                        k,
                        &world,
                        &sp.knots,
                        &sp.weights,
                        sp.degree,
                        sp.flags.closed,
                    )
                } else {
                    false
                };
                if exact {
                    s.model.parts[k as usize].source = "nurbs";
                } else if line.curves.is_empty() {
                    if matches!(
                        obj,
                        Some(E::Spline(_) | E::Arc(_) | E::Circle(_) | E::Ellipse(_))
                    ) || matches!(
                        obj,
                        Some(
                            E::Helix(_) | E::Solid3D(_) | E::Region(_) | E::Body(_) | E::Surface(_)
                        )
                    ) && line.points.len() > 2
                    {
                        s.model.sampling.unverified += 1;
                    }
                    s.model.path(k, &line.points, line.closed)
                } else {
                    if matches!(obj, Some(E::Spline(_) | E::Helix(_))) {
                        s.model.sampling.unverified += 1
                    }
                    for c in line.curves {
                        if s.model.truncated {
                            break;
                        }
                        curve(&mut s.model, k, c)
                    }
                }
                if n != s.model.lines.len() {
                    let id = &s.model.parts[k as usize].id;
                    if !s.model.instances.is_empty() && !emitted.contains(id) {
                        emitted.insert(id.clone());
                    }
                }
            }
            let skipped = display.skipped.len();
            if skipped > 0 {
                s.note(
                    "三维显示有未处理的记录",
                    format!("{skipped} 条。外参、字体、专业图形等请对照原图。"),
                )
            }
        }
        Err(_) => s.note(
            "三维面解析异常",
            "保留二维图纸和可用的三维缓存线框。".into(),
        ),
    }
    // Some ACIS versions supply display wires even when a body cannot be
    // tessellated. Never replace a missing solid with the library's box.
    for (h, f, m) in std::mem::take(&mut s.model.instances) {
        let Some(e) = doc.get_entity(h) else { continue };
        if emitted.contains(&m.id) {
            if !surfaced.contains(&m.id) && wires(e).is_some() {
                s.model.wire_only += 1;
            }
            continue;
        }
        if s.model.uncut_frame(&m.id).is_none() {
            // Empty can mean deliberately cut away. Don't project uncut wires.
            s.model.bodies.clipped_unresolved += 1;
            continue;
        }
        if let Some(w) = wires(e)
            && !w.is_empty()
            && cached_wire(&mut s.model, w, &m, f)
        {
            s.model.wire_only += 1;
            continue;
        }
        s.model.missing += 1;
        crate::spatial_solid::remember_missing(&mut s.model, &m, e);
    }
    for (meta, kind) in s
        .model
        .bodies
        .missing_ids
        .iter()
        .take(60)
        .cloned()
        .collect::<Vec<_>>()
    {
        s.note("三维对象没有可用的面或边", format!("#{}  {kind}", meta.id));
    }
    finish(s)
}
pub fn finish(s: &mut Scene) {
    if s.model.placement_limit || s.model.array_limit {
        s.note(
            "部分阵列或实例信息未载入",
            "三维实例超出数量限制或句柄无法分配。未展开单元不会并入首个实例。".into(),
        );
    }
    if s.model.bodies.clipped_unresolved > 0 {
        s.note(
            "部分三维实例未输出显示几何",
            format!(
                "{} 个实例处于裁剪块内或缺少变换，跳过未裁剪的边线回退。",
                s.model.bodies.clipped_unresolved
            ),
        );
    }
    let q = &s.model.sampling;
    if q.limited > 0 || q.unverified > 0 || q.solid_floor {
        s.note(
            "部分曲线或曲面弦差需复核",
            format!(
                "{} 段达到细分上限，{} 段来自已有折线或无法校验。{}",
                q.limited,
                q.unverified,
                if q.solid_floor {
                    "实体细分受内核最小容差限制。"
                } else {
                    ""
                }
            ),
        );
    }
    if s.model.sampling.mm_per_unit.is_none() && s.model.sampling.controlled > 0 {
        s.note(
            "三维曲线采用相对弦差",
            "未识别图纸单位，无法推断每个图纸单位代表的毫米数。".into(),
        );
    }
    if s.model.instance_limit {
        s.note(
            "部分实体缺少线框回退检查",
            "展开超过 300,000 个三维实例，仅为前 300,000 个保留原始边线回退信息。".into(),
        );
    }
    if s.model.truncated {
        s.note(
            "三维数据达到显示上限",
            "某些图元没有载入。请分图查看。".into(),
        )
    }
    if s.model.wire_only > 0 {
        s.note(
            "部分三维实体使用原始线框",
            format!("{} 个对象只能查看边线。", s.model.wire_only),
        )
    }
    s.model.finish(&s.layers);
    let visible = s.model.visible(&s.layers);
    s.model.automatic = visible.spatial() && !s.model.planar_copy;
}
pub fn proxy_command(
    model: &mut Model,
    m: &Meta,
    f: Frame,
    c: &acadrust::entities::proxy_graphics::ProxyGraphicCommand,
    fill: bool,
) {
    use acadrust::entities::proxy_graphics::ProxyGraphicCommand as C;
    if model.truncated {
        return;
    }
    let kind = if m.proxy.is_empty() {
        "代理缓存"
    } else {
        &m.proxy
    };
    let use_part = |model: &mut Model| {
        model.requested = true;
        model.piece(m, kind)
    };
    match c {
        C::Polyline(v) | C::Polygon(v) | C::PolylineWithNormal { vertices: v, .. }
            if v.len() > 1 =>
        {
            if !model.requested && !v.iter().any(|&q| elevated(f.at(q))) {
                return;
            }
            let k = use_part(model);
            for pair in v.windows(2) {
                model.line(k, f.at(pair[0]), f.at(pair[1]));
            }
            let polygon = matches!(c, C::Polygon(_));
            if polygon {
                model.line(k, f.at(*v.last().unwrap()), f.at(v[0]));
            }
            if fill && (polygon || v.first() == v.last()) && (3..=16_384).contains(&v.len()) {
                let mut pts = v.iter().map(|&q| f.at(q)).collect::<Vec<_>>();
                if pts.first() == pts.last() {
                    pts.pop();
                }
                crate::spatial_mesh::polygon(model, k, &[pts]);
            }
        }
        C::Circle {
            center,
            radius,
            normal,
        } => {
            let g = f.then(Frame::basis(*normal));
            let pos = f.at(*center);
            if !model.requested && !elevated(pos) && !elevated(g.x) && !elevated(g.y) {
                return;
            }
            let k = use_part(model);
            model.ellipse(k, pos, g.x * *radius, g.y * *radius, 0., TAU)
        }
        C::CircularArc {
            center,
            radius,
            normal,
            start_direction,
            sweep_angle,
            ..
        } => {
            let u = f.dir(unit(*start_direction) * *radius);
            let v = f.dir(unit(cross(*normal, *start_direction)) * *radius);
            let pos = f.at(*center);
            if !model.requested && !elevated(pos) && !elevated(u) && !elevated(v) {
                return;
            }
            let k = use_part(model);
            model.ellipse(k, pos, u, v, 0., *sweep_angle)
        }
        C::Circle3([a, b, c3])
        | C::CircularArc3 {
            points: [a, b, c3], ..
        } => {
            if !model.requested && ![*a, *b, *c3].into_iter().any(|q| elevated(f.at(q))) {
                return;
            }
            let k = use_part(model);
            arc_three(model, k, f, [*a, *b, *c3], matches!(c, C::Circle3(_)));
        }
        _ => {}
    }
}
pub fn arc_three(model: &mut Model, k: u32, f: Frame, [a, b, c]: [V; 3], full: bool) {
    let x = unit(b - a);
    let cross_v = cross(b - a, c - a);
    if len(cross_v) < 1e-14 {
        return;
    }
    let y = unit(cross(cross_v, x));
    let local = |q: V| p(dot(q - a, x), dot(q - a, y));
    if let Some(arc) = Arc2::three(p(0., 0.), local(b), local(c)) {
        let pos = f.at(a + x * arc.c.x + y * arc.c.y);
        model.ellipse(
            k,
            pos,
            f.dir(x * arc.r),
            f.dir(y * arc.r),
            arc.start,
            if full { TAU } else { arc.sweep },
        )
    }
}

// Sample a bulge in the source OCS first. Sampling after transformation
// would make a circular segment wrong under a nonuniform block scale.
pub fn bulge_points(
    frame: Frame,
    pts: &[(V, f64)],
    closed: bool,
    sampling: &mut crate::spatial_curve::Sampling,
) -> Vec<V> {
    let mut out = Vec::with_capacity(pts.len().min(500_000));
    for (i, &(a, bulge)) in pts.iter().enumerate() {
        if out.len() >= 1_000_000 {
            sampling.limited += 1;
            return Vec::new();
        }
        out.push(frame.at(a));
        if (closed || i + 1 < pts.len())
            && let Some(arc) = Arc2::between(xy(a), xy(pts[(i + 1) % pts.len()].0), bulge)
        {
            let n = sampling.ellipse_steps(frame.x * arc.r, frame.y * arc.r, arc.sweep);
            if n == 0 || out.len() + n - 1 > 1_000_000 {
                sampling.limited += 1;
                return Vec::new();
            }
            for j in 1..n {
                let q = arc.at(j as f64 / n as f64);
                out.push(frame.at(vec3(q.x, q.y, a.z)));
            }
        }
    }
    out
}
fn thickness(e: &E) -> Option<(V, f64)> {
    let (n, h) = match e {
        E::Point(a) => (a.normal, a.thickness),
        E::Line(a) => (a.normal, a.thickness),
        E::Arc(a) => (a.normal, a.thickness),
        E::Circle(a) => (a.normal, a.thickness),
        E::LwPolyline(a) => (a.normal, a.thickness),
        E::Polyline2D(a) => (a.normal, a.thickness),
        E::Solid(a) => (a.normal, a.thickness),
        _ => return None,
    };
    (h.is_finite() && h.abs() > 1e-9).then_some((n, h))
}
pub fn add_thickness(model: &mut Model, e: &E, m: &Meta, f: Frame) {
    let Some((normal, h)) = thickness(e) else {
        return;
    };
    if model.truncated {
        return;
    }
    let basis = f.then(Frame::basis(normal));
    let offset = basis.z * h;
    let mut arc = |center: V, r: f64, start: f64, sweep: f64, closed: bool| {
        let n = model
            .sampling
            .ellipse_steps(basis.x * r, basis.y * r, sweep);
        if n == 0 {
            return Vec::new();
        }
        (0..n + usize::from(!closed))
            .map(|j| {
                let t = start + sweep * j as f64 / n as f64;
                basis.at(center + vec3(t.cos() * r, t.sin() * r, 0.))
            })
            .collect::<Vec<_>>()
    };
    let (points, closed) = match e {
        E::Point(a) => (vec![f.at(a.location)], false),
        E::Line(a) => (vec![f.at(a.start), f.at(a.end)], false),
        E::Arc(a) => (
            arc(a.center, a.radius, a.start_angle, a.sweep_angle(), false),
            false,
        ),
        E::Circle(a) => (arc(a.center, a.radius, 0., TAU, true), true),
        E::Solid(a) => (
            [
                a.first_corner,
                a.second_corner,
                a.fourth_corner,
                a.third_corner,
            ]
            .map(|q| basis.at(q))
            .to_vec(),
            true,
        ),
        E::LwPolyline(a) => {
            let pts = a
                .vertices
                .iter()
                .map(|v| (vec3(v.location.x, v.location.y, a.elevation), v.bulge))
                .collect::<Vec<_>>();
            (
                bulge_points(basis, &pts, a.is_closed, &mut model.sampling),
                a.is_closed,
            )
        }
        E::Polyline2D(a) => {
            let pts = a
                .vertices
                .iter()
                .map(|v| (vec3(v.location.x, v.location.y, a.elevation), v.bulge))
                .collect::<Vec<_>>();
            (
                bulge_points(basis, &pts, a.is_closed(), &mut model.sampling),
                a.is_closed(),
            )
        }
        _ => return,
    };
    if points.is_empty() {
        model.missing += 1;
        return;
    }
    let k = model.piece(m, e.as_entity().entity_type());
    let upper = points.iter().map(|&q| q + offset).collect::<Vec<_>>();
    model.path(k, &points, closed);
    model.path(k, &upper, closed);
    for (i, &a) in points.iter().enumerate() {
        if model.truncated {
            break;
        }
        if !matches!(e, E::Arc(_) | E::Circle(_))
            || i % 12 == 0
            || (!closed && i + 1 == points.len())
        {
            model.line(k, a, upper[i]);
        }
        if closed || i + 1 < points.len() {
            let next = (i + 1) % points.len();
            let b = points[next];
            model.face(k, [a, b, upper[next]]);
            model.face(k, [a, upper[next], upper[i]]);
        }
    }
    if matches!(e, E::Solid(_)) {
        for ring in [&points, &upper] {
            for v in ring[1..].windows(2) {
                model.face(k, [ring[0], v[0], v[1]]);
            }
        }
    }
}
