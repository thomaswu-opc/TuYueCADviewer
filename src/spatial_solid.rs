//! Read modeler records separately from their display triangles. Compile a
//! definition once, transform the result into each uncut occurrence, and
//! isolate a bad solid without losing the remainder of the drawing.
use crate::{
    geo::{Frame, cross, vec3},
    reader::handle,
    scene::{Meta, Scene},
    spatial::*,
    spatial_input::{cached_wire, curve, wires},
    spatial_instances::max_scale,
};
use acadrust::{
    CadDocument, EntityType as E, Handle,
    entities::{
        acis::{SatDocument, SatEdge, SatFace, SatVertex},
        solid3d::AcisData,
    },
    render::{self, Curve, DrawPath},
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
pub struct BodyStats {
    pub definitions: HashMap<String, Topology>,
    pub feature_count: usize,
    pub limited_definitions: usize,
    pub isolated: usize,
    pub placed: usize,
    pub recovered: usize,
    pub errors: usize,
    pub clipped_unresolved: usize,
    pub missing_ids: Vec<(Meta, String)>,
}
pub struct Topology {
    pub format: &'static str,
    pub features: Vec<crate::spatial_acis::Feature>,
    pub incomplete: bool,
    pub bodies: usize,
    pub lumps: usize,
    pub shells: usize,
    pub faces: usize,
    pub loops: usize,
    pub edges: usize,
    pub vertices: usize,
    pub surfaces: BTreeMap<String, usize>,
    pub curves: BTreeMap<String, usize>,
    pub placement: Frame,
    pub request: Option<f64>,
    pub floor: bool,
    pub alternate: bool,
}
fn record_type(doc: &SatDocument, p: acadrust::entities::acis::SatPointer) -> String {
    doc.resolve(p)
        .map(|r| r.entity_type.chars().take(80).collect())
        .unwrap_or_else(|| "unresolved".into())
}
fn topology(data: &AcisData, alternate: bool, budget: usize) -> Option<Topology> {
    let doc = data.parse()?;
    let (a, t, k) = doc.placement();
    let axis = |i: usize| vec3(a[i][0], a[i][1], a[i][2]) * k;
    let placement = Frame {
        x: axis(0),
        y: axis(1),
        z: axis(2),
        o: vec3(t[0], t[1], t[2]),
    };
    let mut out = Topology {
        features: Vec::new(),
        incomplete: false,
        format: if data.is_binary { "SAB" } else { "SAT" },
        bodies: 0,
        lumps: 0,
        shells: 0,
        faces: 0,
        loops: 0,
        edges: 0,
        vertices: 0,
        surfaces: Default::default(),
        curves: Default::default(),
        placement,
        request: None,
        floor: false,
        alternate,
    };
    for rec in &doc.records {
        if !out.incomplete
            && let Some(r) = crate::spatial_acis::read(&doc, rec)
        {
            if out.features.len() < budget {
                out.features.push(r)
            } else {
                out.incomplete = true;
            }
        }
        if let Some(face) = SatFace::from_record(rec) {
            out.faces += 1;
            *out.surfaces
                .entry(record_type(&doc, face.surface()))
                .or_default() += 1;
        } else if let Some(edge) = SatEdge::from_record(rec) {
            out.edges += 1;
            *out.curves
                .entry(record_type(&doc, edge.curve()))
                .or_default() += 1;
        } else if SatVertex::from_record(rec).is_some() {
            out.vertices += 1
        } else {
            match rec.entity_type.as_str() {
                "body" => out.bodies += 1,
                "lump" => out.lumps += 1,
                "shell" => out.shells += 1,
                "loop" => out.loops += 1,
                _ => (),
            }
        }
    }
    Some(out)
}
impl BodyStats {
    fn retain(&mut self, h: Handle, details: Topology) {
        self.feature_count += details.features.len();
        if details.incomplete {
            self.limited_definitions += 1
        }
        self.definitions.insert(handle(h), details);
    }
}
fn data(e: &E) -> Option<&AcisData> {
    Some(match e {
        E::Solid3D(t) => &t.acis_data,
        E::Body(t) => &t.acis_data,
        E::Region(t) => &t.acis_data,
        E::Surface(t) => &t.acis_data,
        _ => return None,
    })
}
fn alternate(doc: &mut CadDocument, h: Handle) -> bool {
    let Some(e) = doc.get_entity_mut(h) else {
        return false;
    };
    let d = match e {
        E::Solid3D(t) => &mut t.acis_data,
        E::Body(t) => &mut t.acis_data,
        E::Region(t) => &mut t.acis_data,
        E::Surface(t) => &mut t.acis_data,
        _ => return false,
    };
    if (d.is_binary && d.sat_data.is_empty()) || (!d.is_binary && d.sab_data.is_empty()) {
        return false;
    }
    // Only the alternate encoding of the same geometry. extra_acis_data
    // can contain construction surfaces and is deliberately excluded.
    d.is_binary = !d.is_binary;
    true
}
pub fn instance_tolerance(model: &mut Model, gain: f64) -> (Option<f64>, bool) {
    let Some(tol) = model.sampling.tolerance() else {
        return (None, false);
    };
    if !gain.is_finite() || gain <= 0. {
        model.sampling.solid_floor = true;
        return (None, true);
    }
    let raw = tol / gain;
    let floor = raw < 1e-6;
    let request = raw.max(1e-6);
    model.sampling.solid_floor |= floor;
    model.sampling.solid_request = Some(
        model
            .sampling
            .solid_request
            .map_or(request, |t| t.min(request)),
    );
    (Some(request), floor)
}
fn transform(c: &Curve, f: Frame) -> Curve {
    match *c {
        Curve::Line { start, end } => Curve::Line {
            start: f.at(start),
            end: f.at(end),
        },
        Curve::Elliptic {
            center,
            u,
            v,
            start,
            sweep,
        } => Curve::Elliptic {
            center: f.at(center),
            u: f.dir(u),
            v: f.dir(v),
            start,
            sweep,
        },
        Curve::Cubic {
            p0,
            p1,
            p2,
            p3,
            weights,
        } => Curve::Cubic {
            p0: f.at(p0),
            p1: f.at(p1),
            p2: f.at(p2),
            p3: f.at(p3),
            weights,
        },
    }
}
fn has_faces(display: &render::Scene) -> bool {
    display.fills.iter().any(|g| {
        !g.background
            && g.path == DrawPath::Dedicated
            && g.style.opacity > 0.
            && g.triangles.len() >= 3
    })
}
fn draw(
    doc: &CadDocument,
    o: &render::CompileOptions,
    stats: &mut BodyStats,
) -> Option<render::Scene> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render::compile(doc, o))) {
        Ok(s) => Some(s),
        Err(_) => {
            stats.errors += 1;
            None
        }
    }
}
fn instance(
    model: &mut Model,
    e: &E,
    m: &Meta,
    f: Frame,
    display: Option<&render::Scene>,
    other: bool,
    recovery: Option<&(crate::spatial_acis::Recovery, Frame)>,
) {
    if model.truncated {
        return;
    }
    let start = (model.faces.len(), model.lines.len());
    let k = model.piece(m, e.as_entity().entity_type());
    if k == NO_KEY {
        return;
    }
    let acis = data(e).is_some();
    model.parts[k as usize].source = if other {
        "acis_alternate"
    } else if acis {
        "acis"
    } else {
        "native_mesh"
    };
    let mirrored = dot(cross(f.x, f.y), f.z) < 0.;
    if let Some(out) = display {
        for fill in &out.fills {
            if fill.background || fill.path != DrawPath::Dedicated || fill.style.opacity <= 0. {
                continue;
            }
            for t in fill.triangles.chunks_exact(3) {
                let mut tri = [f.at(t[0]), f.at(t[1]), f.at(t[2])];
                if mirrored {
                    tri.swap(1, 2)
                }
                model.face(k, tri);
                if model.truncated {
                    return;
                }
            }
        }
        for path in &out.strokes {
            if path.path != DrawPath::Dedicated || path.style.opacity <= 0. {
                continue;
            }
            if path.curves.is_empty() {
                if acis && path.points.len() > 2 {
                    model.sampling.unverified += 1
                }
                for w in path.points.windows(2) {
                    model.line(k, f.at(w[0]), f.at(w[1]));
                    if model.truncated {
                        return;
                    }
                }
                if path.closed && path.points.len() > 2 && path.points.first() != path.points.last()
                {
                    model.line(k, f.at(*path.points.last().unwrap()), f.at(path.points[0]));
                }
            } else {
                for c in &path.curves {
                    curve(model, k, transform(c, f));
                    if model.truncated {
                        return;
                    }
                }
            }
        }
    }
    if start.0 == model.faces.len()
        && let Some((edges, placement)) = recovery
    {
        edges.emit(model, k, f.then(*placement), start.1 == model.lines.len())
    }
    if start.0 == model.faces.len() && !acis {
        recover_mesh(model, k, e, f, start.1 == model.lines.len());
    }
    if start == (model.faces.len(), model.lines.len())
        && let Some(w) = wires(e)
        && !w.is_empty()
    {
        cached_wire(model, w, m, f);
    }
    if start == (model.faces.len(), model.lines.len()) {
        model.missing += 1;
        remember_missing(model, m, e);
    } else {
        model.bodies.placed += 1;
        if start.0 == model.faces.len() {
            model.wire_only += 1
        }
    }
}
pub fn remember_missing(model: &mut Model, m: &Meta, e: &E) {
    if model.bodies.missing_ids.len() < 4096 {
        model
            .bodies
            .missing_ids
            .push((m.clone(), e.as_entity().entity_type().to_owned()))
    }
}
// Keep all occurrences of a source together. A clipped occurrence sends
// its whole definition through the original block compiler (XCLIP aware).
pub fn compile(
    doc: &mut CadDocument,
    s: &mut Scene,
    opt: &mut render::CompileOptions,
) -> HashSet<Handle> {
    let mut done = HashSet::new();
    let mut groups = HashMap::<Handle, Vec<usize>>::new();
    let mut order = Vec::new();
    let mut grouped = std::mem::take(&mut s.model.instances);
    for (i, (h, _, _)) in grouped.iter().enumerate() {
        let indices = groups.entry(*h).or_default();
        if indices.is_empty() {
            order.push(*h)
        }
        indices.push(i);
    }
    let mut general_gain: f64 = 0.;
    for h in order {
        if s.model.truncated {
            break;
        }
        let Some(e) = doc.get_entity(h) else { continue };
        if matches!(e, E::Helix(_)) {
            continue;
        }
        let indices = &groups[&h];
        let gain = indices
            .iter()
            .map(|&i| max_scale(grouped[i].1))
            .fold(0., f64::max);
        let is_acis = data(e).is_some();
        let available = crate::spatial_acis::DOCUMENT_LIMIT
            .saturating_sub(s.model.bodies.feature_count)
            .min(crate::spatial_acis::DEFINITION_LIMIT);
        let parse = |doc: &CadDocument, other: bool| {
            let d = data(doc.get_entity(h)?)?;
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                topology(d, other, available)
            }))
            .ok()
            .flatten()
        };
        let mut info = parse(doc, false);
        let gain = info.as_ref().map_or(gain, |t| {
            indices
                .iter()
                .map(|&i| max_scale(grouped[i].1.then(t.placement)))
                .fold(gain, f64::max)
        });
        if s.model.instance_limit
            || indices
                .iter()
                .any(|&i| s.model.uncut_frame(&grouped[i].2.id).is_none())
        {
            if is_acis {
                general_gain = general_gain.max(gain)
            }
            if let Some(details) = info {
                s.model.bodies.retain(h, details);
            }
            continue;
        }
        let Some(space) = doc.block_records.get_mut("*Model_Space") else {
            continue;
        };
        let previous = std::mem::replace(&mut space.entity_handles, vec![h]);
        let (request, floor) = if is_acis {
            instance_tolerance(&mut s.model, gain)
        } else {
            (None, false)
        };
        opt.chord_tolerance = request;
        let mut display = draw(doc, opt, &mut s.model.bodies);
        let mut other = false;
        if is_acis && !display.as_ref().is_some_and(has_faces) && alternate(doc, h) {
            let retry = draw(doc, opt, &mut s.model.bodies);
            if retry.as_ref().is_some_and(has_faces)
                || (!display
                    .as_ref()
                    .is_some_and(|s| s.strokes.iter().any(|g| g.path == DrawPath::Dedicated))
                    && retry
                        .as_ref()
                        .is_some_and(|s| s.strokes.iter().any(|g| g.path == DrawPath::Dedicated)))
            {
                display = retry;
                other = true;
                info = parse(doc, true);
                s.model.bodies.recovered += 1;
            } else if info.is_none() {
                info = parse(doc, true)
            }
            if let Some(entity) = doc.get_entity_mut(h) {
                match entity {
                    E::Solid3D(t) => t.acis_data.is_binary = !t.acis_data.is_binary,
                    E::Body(t) => t.acis_data.is_binary = !t.acis_data.is_binary,
                    E::Region(t) => t.acis_data.is_binary = !t.acis_data.is_binary,
                    E::Surface(t) => t.acis_data.is_binary = !t.acis_data.is_binary,
                    _ => (),
                }
            }
        }
        if let Some(space) = doc.block_records.get_mut("*Model_Space") {
            space.entity_handles = previous;
        }
        let recovery = info
            .as_ref()
            .filter(|t| {
                !t.incomplete && !t.features.is_empty() && !display.as_ref().is_some_and(has_faces)
            })
            .map(|t| {
                (
                    crate::spatial_acis::Recovery::build(&t.features),
                    t.placement,
                )
            });
        if let Some(mut details) = info {
            details.request = request;
            details.floor = floor;
            s.model.bodies.retain(h, details);
        }
        let Some(e) = doc.get_entity(h) else { continue };
        s.model.bodies.isolated += 1;
        for &i in indices {
            if s.model.truncated {
                break;
            }
            let (_, f, m) = &grouped[i];
            instance(
                &mut s.model,
                e,
                m,
                *f,
                display.as_ref(),
                other,
                recovery.as_ref(),
            );
        }
        done.insert(h);
    }
    grouped.retain(|(h, _, _)| !done.contains(h));
    s.model.instances = grouped;
    opt.chord_tolerance = if general_gain > 0. {
        instance_tolerance(&mut s.model, general_gain).0
    } else {
        None
    };
    if s.model.bodies.limited_definitions > 0 {
        s.note(
            "部分原生拓扑记录超过保留上限",
            format!(
                "{} 个实体定义的可查询记录不完整。显示面片另行生成。",
                s.model.bodies.limited_definitions
            ),
        );
    }
    if s.model.bodies.errors > 0 {
        s.note(
            "已隔离异常的三维定义",
            format!(
                "{} 次实体编译异常，保留其他对象和能读取的边线。",
                s.model.bodies.errors
            ),
        );
    }
    done
}

// Last resort for mesh definitions with no emitted faces. Reuse only
// valid source connectivity, never synthesize a solid from a bounding box.
fn recover_mesh(model: &mut Model, k: u32, e: &E, f: Frame, edges: bool) {
    let before = model.faces.len();
    let mut ring = |points: Vec<V>, invisible: u8| -> bool {
        if points.len() < 3 || points.iter().any(|&p| !valid(p)) {
            return !model.truncated;
        }
        let mut points = points;
        if points.len() > 3 && points.first() == points.last() {
            points.pop();
        }
        if edges {
            for i in 0..points.len() {
                if i < 4 && (invisible & (1 << i)) != 0 {
                    continue;
                }
                model.line(k, points[i], points[(i + 1) % points.len()]);
            }
        }
        if dot(cross(f.x, f.y), f.z) < 0. {
            points.reverse()
        }
        crate::spatial_mesh::polygon(model, k, &[points]);
        !model.truncated
    };
    match e {
        E::Mesh(mesh) => {
            for face in &mesh.faces {
                if face.vertices.len() > 65_536 {
                    continue;
                }
                let Some(pts) = face
                    .vertices
                    .iter()
                    .map(|&i| mesh.vertices.get(i).map(|&q| f.at(q)))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                if !ring(pts, 0) {
                    break;
                }
            }
        }
        E::PolyfaceMesh(mesh) => {
            for face in &mesh.faces {
                let mut skip = 0;
                let mut pts = Vec::new();
                for j in [face.index1, face.index2, face.index3, face.index4] {
                    if j == 0 {
                        continue;
                    }
                    if j < 0 {
                        skip |= 1 << pts.len()
                    }
                    let Some(p) = mesh.vertices.get(j.unsigned_abs() as usize - 1) else {
                        pts.clear();
                        break;
                    };
                    pts.push(f.at(p.location));
                }
                if !ring(pts, skip) {
                    break;
                }
            }
        }
        E::PolygonMesh(mesh) => {
            let m = mesh.m_vertex_count.max(0) as usize;
            let n = mesh.n_vertex_count.max(0) as usize;
            if m < 2 || n < 2 || m * n != mesh.vertices.len() {
                return;
            }
            let at = |a: usize, b: usize| f.at(mesh.vertices[(a % m) * n + b % n].location);
            'grid: for a in 0..m - 1 + usize::from(mesh.is_closed_m()) {
                for b in 0..n - 1 + usize::from(mesh.is_closed_n()) {
                    if !ring(
                        vec![at(a, b), at(a + 1, b), at(a + 1, b + 1), at(a, b + 1)],
                        0,
                    ) {
                        break 'grid;
                    }
                }
            }
        }
        _ => (),
    }
    if model.faces.len() > before {
        model.parts[k as usize].source = "mesh_connectivity";
        model.bodies.recovered += 1
    }
}
