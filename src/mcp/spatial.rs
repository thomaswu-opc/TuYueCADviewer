//! Bounded, read-only access to source XYZ display geometry. This uses the
//! launcher-authorized snapshot, never a page from a running GUI process.
use super::{
    Reply,
    catalog::{flag_on, get},
    query::page_range,
};
use crate::{
    draw::{Canvas, GdiPlus, r},
    geo::Frame,
    orbit::{Camera, Style},
    page::Page,
    reader::Res,
    spatial::{Box3, V},
    spatial_instances::{Placement, leaf, parent},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

fn xyz(p: V) -> [f64; 3] {
    [p.x, p.y, p.z]
}
fn bounds(b: Box3) -> Value {
    if b.ok() {
        json!({"min":xyz(b.lo),"max":xyz(b.hi)})
    } else {
        Value::Null
    }
}
pub(super) fn summary(d: &Page) -> Value {
    let m = &d.s.model;
    json!({"available":m.has_geometry(),"hasZVariation":m.bounds.spatial(),"bounds":bounds(m.bounds),
    "parts":m.parts.iter().filter(|part|part.bounds.ok()).count(),"visibleParts":m.parts.iter().filter(|part|part.visible(&d.s.layers)).count(),
    "edgeSegments":m.lines.len(),"triangles":m.faces.len(),"wireOnlyBodies":m.wire_only,
    "missingObjects":m.missing,"incompleteProxies":d.s.missing,"truncated":m.truncated,"wireFallbackLimit":m.instance_limit,
    "blockInstances":m.placements.len(),"instanceInfoLimited":m.placement_limit,
    "arrayExpansionLimited":m.array_limit,"solidDefinitions":m.bodies.definitions.len(),
    "sourceFeatureRecords":m.bodies.feature_count,"definitionsWithLimitedRecords":m.bodies.limited_definitions,
    "isolatedDefinitions":m.bodies.isolated,"resolvedInstances":m.bodies.placed,
    "recoveredGeometry":m.bodies.recovered,"isolatedFailures":m.bodies.errors,
    "unresolvedInClipOrMissingTransform":m.bodies.clipped_unresolved,
    "curveAccuracy":accuracy(d),"units":d.s.unit().0,"coordinateFrame":"source_model_xyz","representation":"tessellated_display_geometry","reviewRequired":true})
}
pub(super) fn describe(d: &Page, i: usize) -> Value {
    let t = &d.s.model.parts[i];
    json!({"partIndex":i,"id":t.id,"kind":t.kind,"layer":d.s.layers[t.layer].name,"proxyDisplay":t.proxy,
    "visible":t.visible(&d.s.layers),"bounds":bounds(t.bounds),"edgeSegments":t.edges,"triangles":t.faces,
    "sourceHandle":leaf(&t.id),"instanceId":parent(&t.id),"geometrySource":t.source,
    "representation":t.representation(),"hasSourceTopology":d.s.model.bodies.definitions.contains_key(leaf(&t.id)),
    "arrayPath":array_path(d,&t.id)})
}
pub(super) fn call(d: &mut Page, a: &Value) -> Res<Reply> {
    let m = &d.s.model;
    let mode = a["mode"].as_str().unwrap_or("objects");
    let hidden = flag_on(a, "includeHidden");
    let id = a["id"].as_str();
    let instance = a["instanceId"].as_str();
    if id.is_some() && !matches!(mode, "objects" | "issues" | "features") {
        return Err("id 仅可用于 objects、features 或 issues。".into());
    }
    if instance.is_some() && !matches!(mode, "objects" | "issues" | "instances") {
        return Err("instanceId 仅可用于 instances、objects 或 issues。".into());
    }
    if matches!(mode, "instances" | "issues") && a.get("partIndex").is_some() {
        return Err("列出块实例或缺失对象时不能指定 partIndex。".into());
    }
    let part = a["partIndex"].as_u64().map(|v| v as usize);
    if let Some(i) = part {
        let item = m
            .parts
            .get(i)
            .filter(|g| g.bounds.ok())
            .ok_or("partIndex 无效，请先读取三维对象列表。")?;
        if !item.visible(&d.s.layers) && (!hidden || mode == "preview") {
            return Err("指定对象在隐藏图层上。预览只使用初始可见图层。".into());
        }
    }
    if mode == "preview" {
        if ["offset", "limit", "includeHidden"]
            .iter()
            .any(|&key| a.get(key).is_some())
        {
            return Err("preview 不接受分页或 includeHidden。".into());
        }
        return preview(d, a, part);
    }
    if [
        "width",
        "height",
        "yaw",
        "pitch",
        "style",
        "paper",
        "perspective",
    ]
    .iter()
    .any(|&key| a.get(key).is_some())
    {
        return Err("画面、角度和样式参数仅用于 preview 模式。".into());
    }
    let data = match mode {
        "instances" => instances(d, a, hidden, instance)?,
        "issues" => issues(d, a, hidden, instance, id)?,
        "features" => features(d, a, part, id, hidden)?,
        "topology" => {
            if a.get("offset").is_some() || a.get("limit").is_some() {
                return Err("topology 不接受分页参数。".into());
            }
            let index = part.ok_or("查看定义拓扑需要 objects 返回的 partIndex。")?;
            topology(d, index)
        }
        "objects" => {
            let ids = m
                .parts
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    part.is_none_or(|k| k == *i)
                        && id.is_none_or(|key| t.id == key)
                        && within(&t.id, instance)
                        && t.bounds.ok()
                        && (hidden || t.visible(&d.s.layers))
                })
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            let (range, mut fields) = page_range(a, ids.len(), 40)?;
            fields["objects"] = json!(
                ids[range]
                    .iter()
                    .map(|&i| describe(d, i))
                    .collect::<Vec<_>>()
            );
            fields
        }
        "edges" | "triangles" => {
            let i =
                part.ok_or("请提供 objects 返回的 partIndex。三维对象和二维图元的序号相互独立。")?;
            let t = &m.parts[i];
            let (range, mut fields) =
                page_range(a, if mode == "edges" { t.edges } else { t.faces }, 100)?;
            fields["object"] = describe(d, i);
            fields[mode] = if mode == "edges" {
                json!(
                    m.lines
                        .iter()
                        .filter(|e| e.key as usize == i)
                        .skip(range.start)
                        .take(range.len())
                        .map(|e| [xyz(e.a), xyz(e.b)])
                        .collect::<Vec<_>>()
                )
            } else {
                json!(
                    m.faces
                        .iter()
                        .filter(|e| e.key as usize == i)
                        .skip(range.start)
                        .take(range.len())
                        .map(|e| e.p.map(xyz))
                        .collect::<Vec<_>>()
                )
            };
            fields
        }
        _ => return Err("未知的三维查询。".into()),
    };
    let mut reply = Reply::data(data);
    reply.data["model3d"] = summary(d);
    Ok(reply)
}
fn preview(d: &mut Page, a: &Value, part: Option<usize>) -> Res<Reply> {
    let m = &d.s.model;
    let selected = part.map_or_else(|| m.visible(&d.s.layers), |i| m.parts[i].bounds);
    if !selected.ok() {
        return Err("原图无可见三维显示几何，请使用 cad_preview 查看平面。".into());
    }
    let (width, height) = (get(a, "width", 1024) as i32, get(a, "height", 768) as i32);
    let view = r(0., 0., width as f64, height as f64);
    let mut cam = Camera::default();
    if let Some(deg) = a["yaw"].as_f64() {
        cam.yaw = deg.to_radians();
    }
    if let Some(deg) = a["pitch"].as_f64() {
        cam.pitch = deg.to_radians();
    }
    cam.perspective = flag_on(a, "perspective");
    cam.fit(selected, m.bounds, view.size());
    let style = match a["style"].as_str() {
        Some("wire") => Style::Wire,
        Some("hidden") => Style::Hidden,
        None if m.faces.is_empty() => Style::Wire,
        _ => Style::Shaded,
    };
    let _gdip = GdiPlus::init()?;
    let canvas = Canvas::create(width, height, 1.)?;
    let old = std::mem::take(&mut d.orbit);
    d.orbit.camera = cam;
    d.orbit.style = style;
    let paper = flag_on(a, "paper");
    canvas.clear(if paper {
        crate::render::PAPER
    } else {
        crate::render::NIGHT
    });
    crate::orbit_draw::draw(&canvas, d, view, paper, true, false, false);
    d.orbit = old;
    let png = canvas.png_bytes()?;
    if png.len() > 4 * 1024 * 1024 {
        return Err("预览超过 4 MiB，请降低宽高。".into());
    }
    Ok(Reply {
        data: json!({"mimeType":"image/png","width":width,"height":height,"targetBounds":bounds(selected),
        "yaw":cam.yaw.to_degrees(),"pitch":cam.pitch.to_degrees(),"perspective":cam.perspective,
        "pivot":xyz(cam.pivot),"style":match style{Style::Shaded=>"shaded",Style::Wire=>"wire",Style::Hidden=>"hidden"},
        "annotationsShown":false,"model3d":summary(d)}),
        image: Some(STANDARD.encode(png)),
    })
}

fn accuracy(d: &Page) -> Value {
    let m = &d.s.model;
    let q = &m.sampling;
    let known = q.mm_per_unit;
    let bound = (q.controlled + q.limited > 0).then_some(q.max_bound);
    json!({"scope":"world_space_chords_only","mmPerUnit":known,
        "targetPerPointMm":known.map(|_|crate::spatial_curve::POINT_MM),
        "targetDrawingUnits":q.tolerance(),"relativeFallback":known.is_none(),
        "controlledSpans":q.controlled,"limitedSpans":q.limited,"unverified":q.unverified,
        "maxComputedBoundDrawingUnits":bound,"maxComputedBoundMm":bound.zip(known).map(|(b,mm)|b*mm),
        "finestAcisRequestLocalUnits":q.solid_request,"acisToleranceFloor":q.solid_floor,
        "includesSurfaceError":false,"includesPickError":false,"complete":!m.truncated&&!m.array_limit&&q.unverified==0&&q.limited==0&&known.is_some()&&q.controlled>0})
}
pub(super) fn frame(f: Frame) -> Value {
    json!({"origin":xyz(f.o),"xAxis":xyz(f.x),"yAxis":xyz(f.y),"zAxis":xyz(f.z),
        "mirrored":crate::spatial::dot(crate::geo::cross(f.x,f.y),f.z)<0.})
}
pub(super) fn grid(p: &Placement) -> Value {
    json!({"row":p.row,"column":p.column,"rows":p.rows,"columns":p.columns,"indexBase":0})
}
fn array_path(d: &Page, object: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut next = parent(object);
    while let Some(path) = next {
        if let Some(p) = d.s.model.placements.get(path)
            && p.array()
        {
            out.push(json!({"instanceId":path,"cell":grid(p)}))
        }
        next = parent(path)
    }
    out.reverse();
    out
}
fn within(id: &str, filter: Option<&str>) -> bool {
    filter.is_none_or(|p| id == p || id.strip_prefix(p).is_some_and(|tail| tail.starts_with('/')))
}
fn instances(d: &Page, a: &Value, hidden: bool, filter: Option<&str>) -> Res<Value> {
    use std::collections::HashMap;
    let m = &d.s.model;
    #[derive(Clone, Copy, Default)]
    struct Group {
        direct: usize,
        all: usize,
        bounds: Box3,
        edges: usize,
        faces: usize,
    }
    let mut groups = HashMap::<&str, Group>::new();
    for part in &m.parts {
        if !part.bounds.ok() || (!hidden && !part.visible(&d.s.layers)) || !within(&part.id, filter)
        {
            continue;
        }
        let Some(id) = parent(&part.id) else { continue };
        let g = groups.entry(id).or_default();
        g.direct += 1;
        g.all += 1;
        g.bounds.merge(part.bounds);
        g.edges += part.edges;
        g.faces += part.faces;
    }
    // A child path is ordered after its exact parent, so a reverse
    // pass aggregates descendants without revisiting every part.
    for key in m.placements.keys().rev() {
        let Some(g) = groups.get(key.as_str()).copied() else {
            continue;
        };
        let Some(p) = parent(key) else { continue };
        let top = groups.entry(p).or_default();
        top.all += g.all;
        top.bounds.merge(g.bounds);
        top.edges += g.edges;
        top.faces += g.faces;
    }
    let ids = m
        .placements
        .iter()
        .filter(|(id, _)| within(id, filter) && groups.contains_key(id.as_str()))
        .collect::<Vec<_>>();
    let (range, mut reply) = page_range(a, ids.len(), 30)?;
    reply["instances"]=json!(ids[range].iter().map(|(id,p)|{
        let g=groups[id.as_str()];
        json!({"instanceId":id,"parentInstanceId":parent(id),"insertHandle":leaf(id).split('[').next(),
            "block":p.block,"layer":d.s.layers[p.layer].name,"cell":grid(p),"isArray":p.array(),"hasClip":p.clipped,
            "blockToWorld":frame(p.frame),"directParts":g.direct,"partsIncludingNested":g.all,
            "edgeSegments":g.edges,"triangles":g.faces,"bounds":bounds(g.bounds)})
    }).collect::<Vec<_>>());
    reply["scope"] = json!("instances_with_matching_display_geometry");
    Ok(reply)
}
fn issues(
    d: &Page,
    a: &Value,
    hidden: bool,
    filter: Option<&str>,
    object: Option<&str>,
) -> Res<Value> {
    let m = &d.s.model;
    let ids = m
        .bodies
        .missing_ids
        .iter()
        .filter(|(meta, _)| {
            within(&meta.id, filter)
                && object.is_none_or(|s| s == meta.id)
                && (hidden
                    || d.s.layers[meta.layer].active()
                        && meta.parents.iter().all(|&i| d.s.layers[i].active()))
        })
        .collect::<Vec<_>>();
    let (range, mut reply) = page_range(a, ids.len(), 40)?;
    reply["issues"]=json!(ids[range].iter().map(|(meta,kind)|json!({"id":meta.id,"kind":kind,
        "sourceHandle":leaf(&meta.id),"instanceId":parent(&meta.id),"layer":d.s.layers[meta.layer].name,
        "arrayPath":array_path(d,&meta.id),"reason":"no_display_faces_or_edges",
        "hasSourceTopology":m.bodies.definitions.contains_key(leaf(&meta.id))})).collect::<Vec<_>>());
    reply["scope"] = json!("dedicated_objects_without_display_geometry");
    reply["listLimited"] =
        json!(m.bodies.missing_ids.len() >= 4096 || m.instance_limit || m.truncated);
    Ok(reply)
}
fn topology(d: &Page, index: usize) -> Value {
    let m = &d.s.model;
    let part = &m.parts[index];
    let h = leaf(&part.id);
    let block = if parent(&part.id).is_none() {
        Some(Frame::id())
    } else {
        m.container(&part.id).map(|p| p.frame)
    };
    let source=m.bodies.definitions.get(h).map(|t|json!({
        "format":t.format,"featureRecords":t.features.len(),"recordsLimited":t.incomplete,"alternateEncoding":t.alternate,"scope":"unclipped_source_definition_records",
        "bodies":t.bodies,"lumps":t.lumps,"shells":t.shells,"faces":t.faces,"loops":t.loops,
        "edges":t.edges,"vertices":t.vertices,"surfaceTypes":t.surfaces,"curveTypes":t.curves,
        "modelerToBlock":frame(t.placement),"modelerToWorld":block.map(|b|frame(b.then(t.placement))),
        "requestedChordLocalUnits":t.request,"chordFloorReached":t.floor
    }));
    json!({"object":describe(d,index),"blockToWorld":block.map(frame),
        "sourceTopology":source,"closedSolidVerified":false,
        "displayMesh":mesh_report(d,index),
        "note":"原生拓扑为未裁剪的定义记录。显示面片仅供复核，不代表已验证的闭合实体。"})
}
// A conservative audit of the actual display mesh. Exact keys preserve
// cracks instead of merging nearby corners using a made-up tolerance.
fn mesh_report(d: &Page, index: usize) -> Value {
    use crate::{geo::cross, spatial::len};
    use std::collections::HashMap;
    let m = &d.s.model;
    let t = &m.parts[index];
    if t.faces == 0 {
        return json!({"available":false,"reason":"no_triangles"});
    }
    const MAX_CHECK: usize = 350_000;
    if t.faces > MAX_CHECK {
        return json!({"available":false,"reason":"face_budget","budget":MAX_CHECK});
    }
    let mut coords = HashMap::<[u64; 3], u32>::new();
    let mut edges = HashMap::<(u32, u32), (u32, i32)>::new();
    let mut area = 0.;
    let mut carry = 0.;
    for face in m.faces.iter().filter(|f| f.key as usize == index) {
        let [a, b, c] = face.p;
        let val = 0.5 * len(cross(b - a, c - a)) - carry;
        let next = area + val;
        carry = (next - area) - val;
        area = next;
        let ids = face.p.map(|q| {
            let key = xyz(q).map(|v| if v == 0. { 0 } else { v.to_bits() });
            let next = coords.len() as u32;
            *coords.entry(key).or_insert(next)
        });
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (u, v) = (ids[i], ids[j]);
            let entry = edges.entry((u.min(v), u.max(v))).or_default();
            entry.0 += 1;
            entry.1 += if u < v { 1 } else { -1 };
        }
    }
    let (mut boundary, mut nonmanifold, mut winding) = (0usize, 0usize, 0usize);
    for &(n, dir) in edges.values() {
        match n {
            1 => boundary += 1,
            2 if dir != 0 => winding += 1,
            2 => (),
            _ => nonmanifold += 1,
        }
    }
    json!({"available":true,"vertices":coords.len(),"triangles":t.faces,"uniqueEdges":edges.len(),
        "boundaryEdges":boundary,"nonManifoldEdges":nonmanifold,"inconsistentWindingEdges":winding,
        "allEdgesPairedOppositely":!m.truncated&&boundary==0&&nonmanifold==0&&winding==0,
        "vertexMatching":"exact_xyz","areaDrawingUnitsSquared":area,
        "areaMmSquared":d.s.unit().1.map(|mm|area*mm*mm),"selfIntersectionChecked":false})
}

fn features(
    d: &Page,
    a: &Value,
    index: Option<usize>,
    id: Option<&str>,
    hidden: bool,
) -> Res<Value> {
    let m = &d.s.model;
    let (path, object) = match (index, id) {
        (Some(i), None) => (m.parts[i].id.as_str(), describe(d, i)),
        (None, Some(id)) => {
            if let Some((i, p)) =
                m.parts.iter().enumerate().find(|(_, p)| {
                    p.id == id && p.bounds.ok() && (hidden || p.visible(&d.s.layers))
                })
            {
                (p.id.as_str(), describe(d, i))
            } else {
                let (meta, kind) = m
                    .bodies
                    .missing_ids
                    .iter()
                    .find(|(meta, _)| {
                        meta.id == id
                            && (hidden
                                || d.s.layers[meta.layer].active()
                                    && meta.parents.iter().all(|&i| d.s.layers[i].active()))
                    })
                    .ok_or("未找到该路径对应的可查询实体。请使用 objects 或 issues 返回的 id。")?;
                (
                    meta.id.as_str(),
                    json!({"id":id,"kind":kind,"sourceHandle":leaf(id),"instanceId":parent(id),"displayGeometry":false}),
                )
            }
        }
        _ => return Err("features 需指定一个 partIndex 或完整 id。".into()),
    };
    let t = m
        .bodies
        .definitions
        .get(leaf(path))
        .ok_or("该对象没有可读取的原生 SAT/SAB 拓扑。")?;
    let block = if parent(path).is_none() {
        Some(Frame::id())
    } else {
        m.container(path).map(|c| c.frame)
    };
    let world = block.map(|b| b.then(t.placement));
    let (range, mut res) = page_range(a, t.features.len(), 40)?;
    res["object"] = object;
    res["scope"] = json!("unclipped_source_definition_records");
    res["parameterFrame"] = json!("modeler_local");
    res["modelerToWorld"] = json!(world.map(frame));
    res["format"] = json!(t.format);
    res["recordsLimited"] = json!(t.incomplete);
    res["features"] = json!(
        t.features[range]
            .iter()
            .map(|r| feature_value(r, world))
            .collect::<Vec<_>>()
    );
    Ok(res)
}

pub(super) fn feature_value(r: &crate::spatial_acis::Feature, world: Option<Frame>) -> Value {
    use crate::spatial_acis::Fields;

    let fields = match &r.fields {
        Fields::Links {
            to,
            reversed,
            interval,
        } => {
            let refs = to
                .iter()
                .map(|&(k, n)| (k.to_owned(), json!(n)))
                .collect::<serde_json::Map<_, _>>();
            json!({"references":refs,"reversed":reversed,"edgeParameters":interval})
        }
        Fields::Vertex { point, position } => {
            json!({"pointRecord":(*point>=0).then_some(*point),"position":position.map(xyz),
                "worldPosition":position.zip(world).map(|(q,f)|xyz(f.at(q)))})
        }
        Fields::Line { origin, direction } => {
            json!({"origin":xyz(*origin),"direction":xyz(*direction)})
        }
        Fields::Plane { origin, normal, u } => {
            json!({"origin":xyz(*origin),"normal":xyz(*normal),"uAxis":u.map(xyz)})
        }
        Fields::Ellipse {
            center,
            normal,
            major,
            ratio,
        } => json!({"center":xyz(*center),"normal":xyz(*normal),
                "majorAxis":xyz(*major),"minorToMajor":ratio}),
        Fields::Cone {
            center,
            axis,
            major,
            ratio,
            sin_half,
            cos_half,
            radius,
        } => json!({
                "center":xyz(*center),"axis":xyz(*axis),"majorAxis":xyz(*major),"minorToMajor":ratio,
                "sinHalfAngle":sin_half,"cosHalfAngle":cos_half,"radiusParameter":radius,
                "cylindrical":sin_half.abs()<1e-12&&(cos_half.abs()-1.).abs()<1e-10}),
        Fields::Sphere { center, radius } => json!({"center":xyz(*center),"radius":radius}),
        Fields::Torus {
            center,
            axis,
            major,
            minor,
        } => {
            json!({"center":xyz(*center),"axis":xyz(*axis),"majorRadius":major,"minorRadius":minor})
        }
        Fields::Untyped => Value::Null,
    };
    json!({"recordIndex":r.index,"recordType":r.kind,"fields":fields})
}
