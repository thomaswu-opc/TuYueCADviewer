//! File-based access to the same snapshot and geometry types as MCP.
//! No dialog, application window, connection or model inference is involved.
use super::{Scope, Server, catalog, query, spatial};
use crate::{
    geo::{Frame, p},
    page::Page,
    reader::{self, Res},
    scene::Shape,
    spatial::V,
    spatial_instances::{leaf, parent},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

pub fn open(file: &Path, expected: Option<&str>) -> Res<Page> {
    if !super::is_drawing(file) || !file.is_file() {
        return Err("输入必须是可读取的 DWG 或 DXF 文件。".into());
    }
    let s = reader::open_snapshot(file, expected, true)?;
    Ok(Page::new(s, p(1024., 768.)))
}
pub fn summary(page: &Page) -> Value {
    let s = &page.s;
    let mut out = query::summary(page);
    out["source"] = json!({"file":s.name,"sha256":s.hash,"drawingUnit":s.unit().0,"mmPerUnit":s.unit().1,
        "space":"model","reader":"acadrust 0.6.9","calibrationApplied":false});
    out["issueDetails"] = json!(s.details);
    out["layoutCount"] = json!(s.layouts.len());
    out["referenceCount"] = json!(s.references.len());
    out["proxyOccurrences"] = json!(s.proxy_occurrences);
    out["proxyRecords"] = json!(s.proxy_log.len());
    out["proxyListLimited"] = json!(s.proxy_occurrences > s.proxy_log.len());
    out["hiddenLayersIncluded"] = json!(true);
    out["elapsedMs"] = json!(s.ms);
    out
}
pub fn flags(d: &Page) -> Vec<&'static str> {
    let s = &d.s;
    let m = &s.model;
    let q = &m.sampling;
    let mut flags = Vec::new();
    for (yes, key) in [
        (!s.issues.is_empty(), "reader_notices"),
        (s.unit().1.is_none(), "unknown_units"),
        (
            s.proxy_occurrences > s.proxy_log.len(),
            "proxy_list_limited",
        ),
        (s.missing > 0, "incomplete_proxy_display"),
        (
            s.proxy_log.iter().any(|p| p.status == "review"),
            "proxy_review",
        ),
        (!s.references.is_empty(), "external_references"),
        (
            m.truncated || m.instance_limit || m.array_limit || m.placement_limit,
            "model_limits",
        ),
        (m.bodies.limited_definitions > 0, "native_features_limited"),
        (
            m.missing > 0 || m.bodies.errors > 0 || m.bodies.clipped_unresolved > 0,
            "missing_or_unresolved_3d",
        ),
        (m.wire_only > 0, "wire_only"),
        (
            q.limited > 0 || q.unverified > 0 || q.solid_floor,
            "unverified_chords",
        ),
    ] {
        if yes {
            flags.push(key)
        }
    }
    flags
}

struct Lines {
    writer: BufWriter<File>,
    count: usize,
    name: &'static str,
}
impl Lines {
    fn create(dir: &Path, name: &'static str) -> Res<Self> {
        let f = File::create_new(dir.join(name)).map_err(|e| format!("{name} 无法新建。{e}"))?;
        Ok(Self {
            writer: BufWriter::with_capacity(256 * 1024, f),
            count: 0,
            name,
        })
    }
    fn row<T: Serialize>(&mut self, row: &T) -> Res<()> {
        serde_json::to_writer(&mut self.writer, row)
            .map_err(|e| format!("{} 写入失败。{e}", self.name))?;
        self.writer
            .write_all(b"\n")
            .map_err(|e| format!("{} 写入失败。{e}", self.name))?;
        self.count += 1;
        Ok(())
    }
    fn finish(mut self, map: &mut BTreeMap<&'static str, usize>) -> Res<()> {
        self.writer
            .flush()
            .and_then(|_| self.writer.get_ref().sync_all())
            .map_err(|e| format!("{} 保存失败。{e}", self.name))?;
        map.insert(self.name, self.count);
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entity<'a> {
    index: usize,
    id: &'a str,
    layer: &'a str,
    visible: bool,
    proxy_record: Option<usize>,
    raster_present: bool,
    #[serde(flatten)]
    shape: &'a Shape,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Geometry<const N: usize> {
    part_index: u32,
    #[serde(serialize_with = "serialize_points")]
    xyz: [[f64; 3]; N],
}
fn serialize_points<S: serde::Serializer, const N: usize>(
    pts: &[[f64; 3]; N],
    s: S,
) -> Result<S::Ok, S::Error> {
    pts.as_slice().serialize(s)
}
fn xyz(q: V) -> [f64; 3] {
    [q.x, q.y, q.z]
}

pub fn dump(d: &Page, dir: &Path) -> Res<Value> {
    let s = &d.s;
    let m = &s.model;
    let mut files = BTreeMap::new();
    let mut w = Lines::create(dir, "layers.jsonl")?;
    for (index, l) in s.layers.iter().enumerate() {
        w.row(&json!({"index":index,"layer":l,"active":l.active()}))?;
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "geometry.jsonl")?;
    for (index, t) in s.items.iter().enumerate() {
        w.row(&Entity {
            index,
            id: &t.meta.id,
            layer: &s.layers[t.meta.layer].name,
            visible: t.visible(&s.layers),
            proxy_record: t.proxy_origin,
            raster_present: t.raster.is_some(),
            shape: t,
        })?;
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "proxies.jsonl")?;
    for (index, rec) in s.proxy_log.iter().enumerate() {
        w.row(&json!({"index":index,"proxy":rec}))?;
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "instances.jsonl")?;
    for (id, t) in &m.placements {
        w.row(&json!({"instanceId":id,"parentInstanceId":parent(id),"insertHandle":leaf(id).split('[').next(),
            "block":t.block,"layer":s.layers[t.layer].name,"cell":spatial::grid(t),"isArray":t.array(),
            "hasClip":t.clipped,"blockToWorld":spatial::frame(t.frame)}))?;
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "objects3d.jsonl")?;
    for (i, t) in m.parts.iter().enumerate() {
        if !t.bounds.ok() {
            continue;
        }
        let mut obj = spatial::describe(d, i);
        let b = if parent(&t.id).is_none() {
            Some(Frame::id())
        } else {
            m.container(&t.id).map(|r| r.frame)
        };
        if let Some(native) = m.bodies.definitions.get(leaf(&t.id)) {
            obj["modelerToWorld"] = json!(b.map(|v| spatial::frame(v.then(native.placement))));
        }
        w.row(&obj)?;
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "edges3d.jsonl")?;
    for e in &m.lines {
        w.row(&Geometry {
            part_index: e.key,
            xyz: [xyz(e.a), xyz(e.b)],
        })?
    }
    w.finish(&mut files)?;
    let mut w = Lines::create(dir, "triangles3d.jsonl")?;
    for f in &m.faces {
        w.row(&Geometry {
            part_index: f.key,
            xyz: f.p.map(xyz),
        })?
    }
    w.finish(&mut files)?;
    let mut defs = Lines::create(dir, "solid-definitions.jsonl")?;
    let mut feat = Lines::create(dir, "solid-features.jsonl")?;
    let mut keys = m.bodies.definitions.keys().collect::<Vec<_>>();
    keys.sort_unstable();
    for key in keys {
        let t = &m.bodies.definitions[key];
        defs.row(&json!({"sourceHandle":key,"format":t.format,"featureRecords":t.features.len(),
            "recordsLimited":t.incomplete,"alternateEncoding":t.alternate,"modelerToBlock":spatial::frame(t.placement),
            "bodies":t.bodies,"lumps":t.lumps,"shells":t.shells,"faces":t.faces,"loops":t.loops,"edges":t.edges,
            "vertices":t.vertices,"surfaceTypes":t.surfaces,"curveTypes":t.curves,
            "requestedChordLocalUnits":t.request,"chordFloorReached":t.floor}))?;
        for r in &t.features {
            let mut f = spatial::feature_value(r, None);
            f["sourceHandle"] = json!(key);
            feat.row(&f)?;
        }
    }
    defs.finish(&mut files)?;
    feat.finish(&mut files)?;
    let mut w = Lines::create(dir, "missing3d.jsonl")?;
    for (meta, kind) in &m.bodies.missing_ids {
        let id = &meta.id;
        let h = leaf(id);
        let b = if parent(id).is_none() {
            Some(Frame::id())
        } else {
            m.container(id).map(|r| r.frame)
        };
        let native = m.bodies.definitions.get(h);
        w.row(
            &json!({"id":id,"sourceHandle":h,"layer":s.layers[meta.layer].name,"kind":kind,
        "reason":"no_display_faces_or_edges","hasSourceTopology":native.is_some(),
        "modelerToWorld":native.zip(b).map(|(t,b)|spatial::frame(b.then(t.placement)))}),
        )?;
    }
    w.finish(&mut files)?;
    Ok(
        json!({"rows":files,"encoding":"UTF-8","format":"JSON Lines","indices":"zero_based",
        "geometry":"model_xy_drawing_units","edgesAndTriangles":"model_xyz_drawing_units",
        "features":"unclipped_modeler_local","completeMissingList":m.bodies.missing_ids.len()<4096&&!m.instance_limit&&!m.truncated,
        "closedSolidVerified":false}),
    )
}

pub fn tools() -> Value {
    json!({"tools":catalog::tools()})
}
pub fn request(file: &Path, expected: Option<String>, request: &Value) -> Res<Value> {
    let drawing = file
        .canonicalize()
        .map_err(|e| format!("无法打开原图。{e}"))?;
    let mut server = Server {
        scope: Scope {
            drawing,
            expected,
            notes: None,
        },
        page: None,
        t3_audit: None,
    };
    let empty = json!({});
    let calls = match request.as_array() {
        None => std::slice::from_ref(request),
        Some(a) if (1..=128).contains(&a.len()) => a.as_slice(),
        _ => return Err("查询须为单个对象或 1 至 128 条请求的数组。".into()),
    };
    let mut out = Vec::new();
    let mut size = 0usize;
    for (i, req) in calls.iter().enumerate() {
        let row = req.as_object().ok_or("查询必须是 JSON 对象。")?;
        if row
            .keys()
            .any(|k| !matches!(k.as_str(), "name" | "arguments"))
        {
            return Err("查询仅接受 name 和 arguments 字段。".into());
        }
        let name = req["name"].as_str().ok_or("缺少工具名称 name。")?;
        let args = row.get("arguments").unwrap_or(&empty);
        let response = server
            .call(name, args)
            .map_err(|e| format!("查询项 {}。{e}", i + 1))?;
        let mut value = json!({"name":name,"data":response.data});
        if let Some(png) = response.image {
            value["pngBase64"] = Value::String(png)
        }
        size += serde_json::to_vec(&value).map_err(|e| e.to_string())?.len();
        if size > 64 * 1024 * 1024 {
            return Err("查询结果超过 64 MiB，请分页或使用 export。".into());
        }
        out.push(value)
    }
    let page = server.page.as_ref().ok_or("缺少图纸快照。")?;
    Ok(json!({"results":out,"warnings":flags(page),"sourceSha256":page.s.hash}))
}
