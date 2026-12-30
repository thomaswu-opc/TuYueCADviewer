//! Optional input adapter for the project's existing DwgDirect JSONL archives.
//! No managed reader or JSON conversion runs when opening a DWG directly.
use crate::{
    geo::*,
    reader::{Res, ink, insert_frame, poly, sha, spline, sweep, text},
    scene::*,
};
use acadrust::{Color, Vector3 as V};
use serde_json::Value as J;
use std::{
    collections::{HashMap, HashSet},
    f64::consts::TAU,
    fs,
    io::{BufRead, BufReader},
    path::Path,
    time::Instant,
};
fn rows(j: &J) -> &[J] {
    j.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn n(j: &J) -> f64 {
    j.as_f64().unwrap_or_default()
}
fn yes(j: &J) -> bool {
    j.as_bool().unwrap_or(false)
}
fn name(j: &J) -> &str {
    j.as_str().unwrap_or("")
}
fn v(j: &J) -> Option<V> {
    let a = rows(j);
    if a.len() < 2 {
        return None;
    }
    Some(vec3(
        a[0].as_f64()?,
        a[1].as_f64()?,
        a.get(2).map(n).unwrap_or(0.),
    ))
}
fn normal(j: &J) -> V {
    v(&j["normal"]).unwrap_or(vec3(0., 0., 1.))
}
fn json(file: &Path) -> Res<J> {
    let r = fs::File::open(file).map_err(|e| e.to_string())?;
    serde_json::from_reader(BufReader::new(r)).map_err(|e| e.to_string())
}
fn read_lines(file: &Path, mut f: impl FnMut(J)) -> Res<()> {
    if !file.exists() {
        return Ok(());
    }
    let r = BufReader::new(fs::File::open(file).map_err(|e| e.to_string())?);
    for (i, line) in r.lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        f(serde_json::from_str(line).map_err(|e| {
            format!(
                "{} 第 {} 行无效。{e}",
                file.file_name().unwrap_or_default().to_string_lossy(),
                i + 1
            )
        })?);
    }
    Ok(())
}
#[derive(Default)]
struct Source {
    model: String,
    blocks: HashMap<String, (V, String)>,
    groups: HashMap<String, Vec<J>>,
    cache: HashMap<String, J>,
    count: usize,
}
impl Source {
    fn row(&mut self, row: J) {
        let e = &row["entity"];
        let b = name(&e["block"]).to_owned();
        if name(&e["blockName"]).eq_ignore_ascii_case("*model_space") {
            self.model = b.clone();
        }
        self.groups.entry(b).or_default().push(row);
        self.count += 1;
    }
    fn visit(
        &self,
        g: &str,
        s: &mut Scene,
        frame: Frame,
        parent: &Meta,
        stack: &mut HashSet<String>,
        visited: &mut usize,
    ) -> Res<()> {
        if stack.len() > 36 || !stack.insert(g.into()) {
            s.note("循环块或层级过深", parent.id.clone());
            return Ok(());
        }
        let Some(group) = self.groups.get(g) else {
            s.note("空块或缺少块定义", parent.id.clone());
            stack.remove(g);
            return Ok(());
        };
        for row in group {
            *visited += 1;
            if *visited > 2_000_000 {
                return Err("图纸展开后过大。".into());
            }
            let e = &row["entity"];
            let geom = &row["geometry"];
            let kind = name(&e["type"]);
            let id = name(&e["handle"]);
            if yes(&e["invisible"]) {
                continue;
            }
            let ln = name(&e["layer"]);
            let layer = if ln == "0" && g != self.model {
                parent.layer
            } else {
                s.layer(ln, 0xffffff, true)
            };
            let color = ink(
                Color::from_index(e["color"].as_i64().unwrap_or(256) as i16),
                s.layers[layer].color,
                parent.color,
            );
            let mut m = Meta {
                id: if parent.id.is_empty() {
                    id.into()
                } else {
                    format!("{}/{}", parent.id, id)
                },
                layer,
                color,
                parents: parent.parents.clone(),
                block: parent.block.clone(),
                proxy: String::new(),
                reference: None,
            };
            if kind == "INSERT" {
                let k = name(&geom["definition"]);
                let base = self.blocks.get(k).map_or(V::ZERO, |b| b.0);
                let Some(pt) = v(&geom["position"]) else {
                    s.note("缺少插入点", m.id);
                    continue;
                };
                let scale = v(&geom["scale"]).unwrap_or(vec3(1., 1., 1.));
                let nx = geom["ColumnCount"].as_u64().unwrap_or(1).max(1);
                let ny = geom["RowCount"].as_u64().unwrap_or(1).max(1);
                if nx.saturating_mul(ny) > 100_000 {
                    return Err("块阵列过大".into());
                }
                let orig = m.id.clone();
                m.block = name(&geom["name"]).into();
                if !m.parents.contains(&layer) {
                    m.parents.push(layer)
                }
                for y in 0..ny {
                    for x in 0..nx {
                        let off = p(
                            x as f64 * n(&geom["ColumnSpacing"]),
                            y as f64 * n(&geom["RowSpacing"]),
                        );
                        m.id = crate::spatial_instances::cell_id(&orig, y as usize, x as usize);
                        let child = insert_frame(
                            normal(geom),
                            n(&geom["rotation"]),
                            scale,
                            pt,
                            base,
                            off,
                            false,
                        );
                        s.inserts += 1;
                        let world = frame.then(child);
                        s.model.place(
                            &m,
                            world,
                            [y as usize, x as usize],
                            [ny as usize, nx as usize],
                            false,
                        );
                        self.visit(k, s, world, &m, stack, visited)?;
                    }
                }
                for (j, val) in rows(&geom["attributes"]).iter().enumerate() {
                    if let Some(pos) = v(&val["position"]) {
                        let mut mm = m.clone();
                        mm.id = format!("{orig}/attr{j}");
                        s.push(text(
                            &mm,
                            "ATTRIB",
                            frame,
                            pos,
                            2.5 * scale.y.abs(),
                            n(&geom["rotation"]),
                            1.,
                            name(&val["value"]),
                            0,
                            0,
                        ))?;
                    }
                }
                continue;
            }
            if geom.is_object()
                && let Some(item) = adapt(s, &m, frame, kind, geom)
            {
                s.push(item)?;
                continue;
            }
            if let Some(cache) = self.cache.get(id) {
                if !matches!(name(&cache["status"]), "geometry" | "partial") {
                    continue;
                }
                m.proxy = name(&cache["source"]["originalDxf"]).to_string();
                if m.proxy.is_empty() {
                    m.proxy = kind.into()
                }
                let mut drawn = false;
                let orig = m.id.clone();
                for (index, op) in rows(&cache["primitives"]).iter().enumerate() {
                    if n(&op["clipDepth"]) > 0. {
                        s.note("未应用图形剪裁", orig.clone());
                        continue;
                    }
                    let mut f = frame;
                    for mat in rows(&op["matrices"]) {
                        let mr = rows(mat);
                        if mr.len() != 16 {
                            return Err("代理矩阵应有 16 个数。".into());
                        }
                        let mut a = [0.; 16];
                        for (j, x) in mr.iter().enumerate() {
                            a[j] = x.as_f64().ok_or("代理矩阵含无效数值。")?;
                        }
                        f = f.then(crate::proxy::proxy_matrix(a));
                    }
                    let pg = &op["geometry"];
                    let k = name(&pg["type"]);
                    m.id = format!("{orig}:{}", index + 1);
                    if let Some(item) = adapt(
                        s,
                        &m,
                        f,
                        k,
                        if pg["data"].is_object() {
                            &pg["data"]
                        } else {
                            pg
                        },
                    ) {
                        s.push(item)?;
                        drawn = true
                    } else {
                        s.note("未知代理图形", format!("{orig}  {k}"))
                    }
                }
                if drawn {
                    s.shown += 1
                }
            } else {
                s.note(&format!("未绘制 {kind}"), m.id)
            }
        }
        stack.remove(g);
        Ok(())
    }
}
pub fn open(path: &Path) -> Res<Scene> {
    let now = Instant::now();
    let dir = if path.is_dir() {
        path
    } else {
        if ![
            "summary.json",
            "entities.jsonl",
            "blocks.jsonl",
            "layers.json",
            "proxies.jsonl",
        ]
        .iter()
        .any(|n| path.file_name().is_some_and(|v| v.eq_ignore_ascii_case(n)))
        {
            return Err("请选择 DwgDirect 解析目录或 summary.json。".into());
        }
        path.parent().ok_or("无效的目录。")?
    };
    let stats = dir.join("summary.json");
    let data = dir.join("entities.jsonl");
    if !stats.is_file() || !data.is_file() {
        return Err("缺少 summary.json 或 entities.jsonl，请选择完整解析目录。".into());
    }
    let j = json(&stats)?;
    if yes(&j["summaryOnly"]) {
        return Err("此文件只有统计摘要，请打开原始 DWG。".into());
    }
    let mut hash = name(&j["sourceSha256"]).to_ascii_lowercase();
    if hash.len() != 64 || !hash.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        hash = sha(&fs::read(&data).map_err(|e| e.to_string())?)?
    }
    let unit = match name(&j["units"]) {
        "Inches" => 1,
        "Feet" => 2,
        "Miles" => 3,
        "Millimeters" => 4,
        "Centimeters" => 5,
        "Meters" => 6,
        "Kilometers" => 7,
        "Yards" => 10,
        "Microns" => 13,
        "Decimeters" => 14,
        _ => 0,
    };
    let mut scene = Scene {
        src: path.into(),
        name: name(&j["file"]).to_string(),
        version: format!("{} · 解析目录", name(&j["version"])),
        hash,
        unit_code: unit,
        raw: n(&j["entities"]) as usize,
        proxy: n(&j["customEntities"]) as usize,
        ..Scene::default()
    };
    let mut src = Source::default();
    if dir.join("layers.json").exists() {
        for layer in rows(&json(&dir.join("layers.json"))?) {
            let color = ink(
                Color::from_index(n(&layer["color"]) as i16),
                0xffffff,
                0xffffff,
            );
            scene.layer(
                name(&layer["name"]),
                color,
                layer["on"].as_bool().unwrap_or(true) && !yes(&layer["frozen"]),
            );
        }
    }
    read_lines(&dir.join("blocks.jsonl"), |b| {
        let k = name(&b["handle"]).to_owned();
        let label = name(&b["name"]);
        if label.eq_ignore_ascii_case("*model_space") {
            src.model = k.clone();
        }
        if yes(&b["external"]) {
            scene.note("外部参照未加载", label.into());
        }
        src.blocks
            .insert(k, (v(&b["basePoint"]).unwrap_or(V::ZERO), label.into()));
    })?;
    read_lines(&data, |r| src.row(r))?;
    read_lines(&dir.join("proxies.jsonl"), |r| {
        let h = name(&r["entity"]["handle"]).to_owned();
        if name(&r["kind"]) == "customOrProxy" {
            src.row(r.clone());
        }
        if name(&r["status"]) != "geometry" {
            scene.missing += 1;
            scene.note(
                "代理缓存不足",
                format!(
                    "#{h}  {}  {}",
                    name(&r["source"]["originalDxf"]),
                    name(&r["status"])
                ),
            );
        }
        src.cache.insert(h, r);
    })?;
    if src.count != scene.raw {
        scene.note(
            "记录数与摘要不符",
            format!("记录 {} / 摘要 {}", src.count, scene.raw),
        );
    }
    if src.model.is_empty() && src.count > 0 {
        return Err("解析结果中找不到模型空间。".into());
    }
    scene.model.sampling.set_unit(scene.unit().1);
    scene.model.requested = src
        .groups
        .values()
        .flatten()
        .any(|row| signal(name(&row["entity"]["type"]), &row["geometry"]))
        || src.blocks.values().any(|(q, _)| q.z.abs() > 1e-9)
        || src.cache.values().any(|cache| {
            rows(&cache["primitives"]).iter().any(|op| {
                let g = &op["geometry"];
                !rows(&op["matrices"]).is_empty()
                    || signal(
                        name(&g["type"]),
                        if g["data"].is_object() { &g["data"] } else { g },
                    )
            })
        });
    scene.read_ms = now.elapsed().as_secs_f64() * 1000.;
    src.visit(
        &src.model,
        &mut scene,
        Frame::id(),
        &Meta {
            color: 0xffffff,
            ..Meta::default()
        },
        &mut HashSet::new(),
        &mut 0,
    )?;
    if scene.model.requested {
        crate::spatial_input::finish(&mut scene);
    }
    scene.finish();
    scene.ms = now.elapsed().as_secs_f64() * 1000.;
    Ok(scene)
}
fn shape(m: &Meta, f: Frame, kind: &str, g: &J) -> Option<Shape> {
    let pt = |key: &str| v(&g[key]).map(|a| f.pt(a));
    let ocs = f.then(Frame::basis(normal(g)));
    Some(match kind {
        "LINE" => Shape::path(m, kind, Track::line(pt("start")?, pt("end")?)),
        "POINT" => Shape::path(m, kind, Track::new(vec![pt("location")?], false)),
        "CIRCLE" | "ARC" => {
            let r = g["radius"].as_f64()?;
            let mut a = n(&g["startAngle"]);
            let mut span = if kind == "CIRCLE" {
                TAU
            } else {
                sweep(a, n(&g["endAngle"]), true)
            };
            let (u, w) = if let Some(dir) = v(&g["startDirection"]) {
                a = 0.;
                span = g["sweep"].as_f64()?;
                let x = unit(dir);
                (f.dir(x), f.dir(cross(unit(normal(g)), x)))
            } else {
                (ocs.x, ocs.y)
            };
            Shape::ellipse(m, kind, pt("center")?, xy(u * r), xy(w * r), a, span)
        }
        "ELLIPSE" => {
            let a = g["StartParameter"].as_f64().unwrap_or(0.);
            let u = v(&g["major"])?;
            let w = cross(unit(normal(g)), u) * g["RadiusRatio"].as_f64().unwrap_or(1.);
            Shape::ellipse(
                m,
                kind,
                pt("center")?,
                xy(f.dir(u)),
                xy(f.dir(w)),
                a,
                sweep(a, n(&g["EndParameter"]), true),
            )
        }
        "CIRCLE3P" | "ARC3P" => {
            let a = rows(&g["points"]);
            if a.len() != 3 {
                return None;
            }
            let arc = Arc2::three(f.pt(v(&a[0])?), f.pt(v(&a[1])?), f.pt(v(&a[2])?))?;
            Shape::ellipse(
                m,
                kind,
                arc.c,
                p(arc.r, 0.),
                p(0., arc.r),
                arc.start,
                if kind == "CIRCLE3P" { TAU } else { arc.sweep },
            )
        }
        "LWPOLYLINE" | "POLYLINE" | "POLYLINE2D" | "POLYLINE3D" | "POLYGON" => {
            let closed = yes(&g["closed"]) || kind == "POLYGON";
            if let Some(points) = g["points"].as_array() {
                poly(
                    m,
                    kind,
                    f,
                    points
                        .iter()
                        .filter_map(|q| v(q).map(|v| (v, 0.)))
                        .collect(),
                    closed,
                )
            } else {
                let vs = rows(&g["xyBulgeWidths"]).iter().chain(rows(&g["xyBulge"]));
                poly(
                    m,
                    kind,
                    ocs,
                    vs.filter_map(|q| v(q).map(|a| (vec3(a.x, a.y, n(&g["elevation"])), a.z)))
                        .collect(),
                    closed,
                )
            }
        }
        "SOLID" | "3DFACE" => {
            let mut pts: Vec<_> = rows(&g["corners"])
                .iter()
                .filter_map(|q| v(q).map(|a| f.pt(a)))
                .collect();
            if pts.len() == 4 && kind == "SOLID" {
                pts.swap(2, 3)
            }
            let mut sh = Shape::path(m, kind, Track::new(pts, true));
            sh.filled = kind == "SOLID";
            sh
        }
        "TEXT" | "MTEXT" | "ATTRIB" | "ATTDEF" => text(
            m,
            kind,
            f,
            v(&g["position"])?,
            g["height"].as_f64().unwrap_or(1.),
            v(&g["direction"])
                .map(|a| xy(a).angle())
                .unwrap_or_else(|| n(&g["rotation"])),
            1.,
            name(&g["text"]),
            0,
            if kind == "MTEXT" { 2 } else { 0 },
        ),
        "DIMENSION" => {
            let value = n(&g["measurement"]);
            let txt = if matches!(name(&g["text"]), "" | "<>") {
                crate::measure::num(value)
            } else {
                name(&g["text"]).to_owned()
            };
            let mut item = text(
                m,
                kind,
                f,
                v(&g["textPoint"])?,
                if value.abs() > 2. {
                    (value.abs() * 0.045).clamp(30., 220.)
                } else {
                    2.5
                },
                0.,
                1.,
                &txt,
                1,
                1,
            );
            item.actual = g["measurement"].as_f64();
            item
        }
        "SPLINE" => {
            let cp = spline_rows(g, "controlPoints", "control")
                .iter()
                .filter_map(v)
                .collect::<Vec<_>>();
            let fit = spline_rows(g, "fitPoints", "fit")
                .iter()
                .filter_map(v)
                .collect::<Vec<_>>();
            let knots = rows(&g["knots"]).iter().map(n).collect::<Vec<_>>();
            let weights = rows(&g["weights"]).iter().map(n).collect::<Vec<_>>();
            let mut item = Shape::path(
                m,
                kind,
                Track::new(
                    spline(&cp, &knots, &weights, n(&g["degree"]) as i32, &fit)
                        .iter()
                        .map(|&v| f.pt(v))
                        .collect(),
                    yes(&g["closed"]),
                ),
            );
            item.approx = true;
            item
        }
        "HATCH" => {
            let mut item = Shape::new(m, kind);
            item.filled = yes(&g["solid"]);
            let z = n(&g["elevation"]);
            let at = |q: &J| v(q).map(|v| ocs.pt(vec3(v.x, v.y, z)));
            for path in rows(&g["paths"]) {
                let mut k = Vec::<Knot>::new();
                for edge in rows(&path["edges"]) {
                    let chunk = match name(&edge["type"]) {
                        "POLYLINE" => {
                            let verts = rows(&edge["vertices"])
                                .iter()
                                .filter_map(|a| v(a).map(|p| (vec3(p.x, p.y, z), p.z)))
                                .collect();
                            item.paths.extend(poly(m, "HATCH", ocs, verts, true).paths);
                            continue;
                        }
                        "LINE" => Track::line(at(&edge["start"])?, at(&edge["end"])?),
                        "ARC" | "ELLIPSE" => {
                            let u = if let Some(v) = v(&edge["major"]) {
                                v
                            } else {
                                vec3(n(&edge["Radius"]), 0., 0.)
                            };
                            let w =
                                vec3(-u.y, u.x, 0.) * edge["RadiusRatio"].as_f64().unwrap_or(1.);
                            let a = n(&edge["StartAngle"]);
                            Shape::ellipse(
                                m,
                                kind,
                                at(&edge["center"])?,
                                xy(ocs.dir(u)),
                                xy(ocs.dir(w)),
                                a,
                                sweep(
                                    a,
                                    n(&edge["EndAngle"]),
                                    edge["CounterClockWise"].as_bool().unwrap_or(true),
                                ),
                            )
                            .paths
                            .remove(0)
                        }
                        _ => continue,
                    };
                    if chunk.closed {
                        item.paths.push(chunk);
                        continue;
                    }
                    if let (Some(a), Some(b)) = (k.last(), chunk.knots.first())
                        && a.pt.dist(b.pt) < 1e-6
                    {
                        k.pop();
                    }
                    k.extend(chunk.knots);
                }
                if k.len() > 1 {
                    let close = k[0].pt.dist(k.last()?.pt) < 1e-5;
                    if close {
                        k.pop();
                    }
                    item.paths.push(Track {
                        knots: k,
                        closed: close,
                    })
                }
            }
            item
        }
        _ => return None,
    })
}

fn spline_rows<'a>(g: &'a J, primary: &str, alias: &str) -> &'a [J] {
    if g[primary].is_array() {
        rows(&g[primary])
    } else {
        rows(&g[alias])
    }
}
fn signal(kind: &str, g: &J) -> bool {
    let tilted = normal(g);
    let high = |x: &J| v(x).is_some_and(|q| q.z.abs() > 1e-9);
    matches!(
        kind,
        "MESH" | "SHELL" | "POLYLINE3D" | "3DFACE" | "3DSOLID" | "BODY" | "SURFACE"
    ) || tilted.x.abs() + tilted.y.abs() > 1e-10
        || n(&g["elevation"]).abs() > 1e-9
        || ["center", "start", "end", "location", "major", "position"]
            .iter()
            .any(|&key| high(&g[key]))
        || [
            "points",
            "corners",
            "controlPoints",
            "fitPoints",
            "control",
            "fit",
        ]
        .iter()
        .any(|&key| rows(&g[key]).iter().any(high))
}
fn mesh_json(kind: &str, f: Frame, g: &J) -> Option<crate::spatial_mesh::Mesh> {
    use crate::spatial_mesh::Mesh;
    let verts = rows(&g["points"]);
    if verts.len() > 300_000 {
        return None;
    }
    let points = verts
        .iter()
        .map(|q| Some(f.at(v(q)?)))
        .collect::<Option<Vec<_>>>()?;
    if kind == "MESH" {
        return Mesh::grid(
            points,
            g["RowCount"].as_u64()? as usize,
            g["ColumnCount"].as_u64()? as usize,
        );
    }
    let holes = rows(&g["holes"])
        .iter()
        .map(|q| Some(q.as_u64()? as usize))
        .collect::<Option<HashSet<_>>>()?;
    let rings = rows(&g["faces"]);
    if holes.iter().any(|&k| k >= rings.len()) || rings.len() > 375_000 {
        return None;
    }
    let mut used = 0;
    let mut faces = vec![];
    for (i, row) in rings.iter().enumerate() {
        let ids = rows(row);
        used += 1 + ids.len();
        if used > 1_500_000 {
            return None;
        }
        faces.push((
            holes.contains(&i),
            ids.iter()
                .map(|q| Some(q.as_u64()? as usize))
                .collect::<Option<Vec<_>>>()?,
        ));
    }
    Mesh::shell(points, faces)
}
fn adapt(s: &mut Scene, m: &Meta, f: Frame, kind: &str, g: &J) -> Option<Shape> {
    if matches!(kind, "SHELL" | "MESH") {
        let Some(mesh) = mesh_json(kind, f, g) else {
            s.note("三维网格的索引或维度无效", m.id.clone());
            s.model.missing += 1;
            return None;
        };
        let (item, complete) = mesh.emit(&mut s.model, m);
        if !complete {
            s.note("三维网格有未能三角化的面", m.id.clone());
        }
        return Some(item);
    }
    if s.model.requested && !s.model.truncated {
        let _ = spatial_record(&mut s.model, m, f, kind, g);
    }
    shape(m, f, kind, g)
}
fn spatial_record(
    out: &mut crate::spatial::Model,
    m: &Meta,
    f: Frame,
    kind: &str,
    g: &J,
) -> Option<()> {
    let pt = |key: &str| v(&g[key]).map(|q| f.at(q));
    let basis = f.then(Frame::basis(normal(g)));
    let key = |s: &mut crate::spatial::Model| s.piece(m, kind);
    match kind {
        "LINE" => {
            let (a, b) = (pt("start")?, pt("end")?);
            let k = key(out);
            out.line(k, a, b)
        }
        "POINT" => {
            let q = pt("location")?;
            let k = key(out);
            out.line(k, q, q)
        }
        "CIRCLE" | "ARC" => {
            let center = pt("center")?;
            let radius = g["radius"].as_f64()?;
            let a = n(&g["startAngle"]);
            let (u, w, start, span) = if let Some(d) = v(&g["startDirection"]) {
                (
                    f.dir(unit(d)),
                    f.dir(unit(cross(normal(g), d))),
                    0.,
                    g["sweep"].as_f64()?,
                )
            } else {
                (
                    basis.x,
                    basis.y,
                    a,
                    if kind == "CIRCLE" {
                        TAU
                    } else {
                        sweep(a, n(&g["endAngle"]), true)
                    },
                )
            };
            let k = key(out);
            out.ellipse(k, center, u * radius, w * radius, start, span)
        }
        "ELLIPSE" => {
            let center = pt("center")?;
            let u = v(&g["major"])?;
            let w = cross(unit(normal(g)), u) * g["RadiusRatio"].as_f64().unwrap_or(1.);
            let a = n(&g["StartParameter"]);
            let k = key(out);
            out.ellipse(
                k,
                center,
                f.dir(u),
                f.dir(w),
                a,
                sweep(a, n(&g["EndParameter"]), true),
            );
        }
        "CIRCLE3P" | "ARC3P" => {
            let [a, b, c] = rows(&g["points"]) else {
                return None;
            };
            let pts = [v(a)?, v(b)?, v(c)?];
            let k = key(out);
            crate::spatial_input::arc_three(out, k, f, pts, kind == "CIRCLE3P")
        }
        "LWPOLYLINE" | "POLYLINE" | "POLYLINE2D" | "POLYLINE3D" | "POLYGON" => {
            let closed = yes(&g["closed"]) || kind == "POLYGON";
            if let Some(points) = g["points"].as_array() {
                let vertices = points
                    .iter()
                    .map(|q| Some(f.at(v(q)?)))
                    .collect::<Option<Vec<_>>>()?;
                let k = key(out);
                out.path(k, &vertices, closed);
            } else {
                let z = n(&g["elevation"]);
                let data = rows(&g["xyBulgeWidths"]).iter().chain(rows(&g["xyBulge"]));
                let pts = data
                    .map(|item| {
                        let q = v(item)?;
                        Some((vec3(q.x, q.y, z), q.z))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let k = key(out);
                let path =
                    crate::spatial_input::bulge_points(basis, &pts, closed, &mut out.sampling);
                out.path(k, &path, closed)
            }
        }
        "SOLID" | "3DFACE" => {
            let mut pts = rows(&g["corners"])
                .iter()
                .map(|q| Some(f.at(v(q)?)))
                .collect::<Option<Vec<_>>>()?;
            if !(3..=4).contains(&pts.len()) {
                return None;
            }
            if kind == "SOLID" && pts.len() == 4 {
                pts.swap(2, 3)
            }
            if pts[2] == *pts.last()? && pts.len() == 4 {
                pts.pop();
            }
            let k = key(out);
            let hidden = g["invisibleEdges"].as_u64().unwrap_or(0);
            for i in 0..pts.len() {
                if hidden & (1 << i) == 0 {
                    out.line(k, pts[i], pts[(i + 1) % pts.len()])
                }
            }
            out.face(k, [pts[0], pts[1], pts[2]]);
            if pts.len() == 4 {
                out.face(k, [pts[0], pts[2], pts[3]]);
            }
        }
        "SPLINE" => {
            let cp = spline_rows(g, "controlPoints", "control")
                .iter()
                .filter_map(v)
                .collect::<Vec<_>>();
            let fit = spline_rows(g, "fitPoints", "fit")
                .iter()
                .filter_map(v)
                .collect::<Vec<_>>();
            let knots = rows(&g["knots"]).iter().map(n).collect::<Vec<_>>();
            let weights = rows(&g["weights"]).iter().map(n).collect::<Vec<_>>();
            let k = key(out);
            let degree = n(&g["degree"]) as i32;
            let world: Vec<_> = cp.iter().map(|q| f.at(*q)).collect();
            if out.nurbs(k, &world, &knots, &weights, degree, yes(&g["closed"])) {
                return Some(());
            }
            out.sampling.unverified += 1;
            let pts = spline(&cp, &knots, &weights, degree, &fit)
                .into_iter()
                .map(|q| f.at(q))
                .collect::<Vec<_>>();
            out.path(k, &pts, yes(&g["closed"]));
        }
        _ => return None,
    }
    Some(())
}
