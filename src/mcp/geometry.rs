use super::{
    Reply,
    catalog::{flag_on, get},
    query::{box_arg, contour, item, page_range},
};
use crate::{
    draw::{Canvas, GdiPlus, r},
    geo::*,
    measure::{Mark, Tool},
    page::Page,
    reader::Res,
    render,
    scene::Shape,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn point(v: &Value) -> Res<Pt> {
    let q = p(
        v[0].as_f64().ok_or("需要 X 坐标。")?,
        v[1].as_f64().ok_or("需要 Y 坐标。")?,
    );
    if !q.valid() {
        return Err("坐标超出可用范围。".into());
    }
    Ok(q)
}
pub(super) fn snap(d: &Page, a: &Value) -> Res<Value> {
    let q = point(&a["point"])?;
    let tol = a["tolerance"].as_f64().unwrap();
    let snapped =
        d.s.snap(q, tol)
            .map(|(kind, pt)| json!({"kind":kind,"point":pt,"distance":q.dist(pt)}));
    let hit=d.s.hit(q,tol,false).map(|h|{
    let it=&d.s.items[h.item];
    json!({"index":h.item,"id":it.meta.id,"kind":it.kind,"approximate":it.approx,"proxy":!it.meta.proxy.is_empty(),
        "pickPoint":h.pt,"track":(!it.paths.is_empty()).then_some(h.track),"segment":(!it.paths.is_empty()).then_some(h.seg)})
 });
    Ok(
        json!({"input":q,"tolerance":tol,"snap":snapped,"nearbyHit":hit,"hitIdentifiesSnapSource":false}),
    )
}

fn lengths(d: &Page, length: f64, area: Option<f64>) -> Value {
    let k = d.scale().mm;
    json!({"length":length,"lengthMm":k.map(|v|v*length),"area":area,
     "areaMm2":area.zip(k).map(|(area,v)|area*v*v),"areaM2":area.zip(k).map(|(area,v)|area*(v/1000.).powi(2))})
}
pub(super) fn measure(d: &Page, a: &Value) -> Res<Value> {
    let mode = a["mode"].as_str().unwrap();
    if mode == "entity" {
        if a.get("points").is_some() || a.get("bulges").is_some() {
            return Err("量图元时只需 index 和可选的 track。".into());
        }
        let i = a["index"].as_u64().ok_or("请提供图元 index。")? as usize;
        let s = item(d, i)?;
        if s.picture_frame() {
            return Err("不能将图片边界用作实测线段。".into());
        }
        if s.hatch_uncertain {
            return Err("填充孤岛边界不确定，不能直接测量。".into());
        }
        let t = contour(s, a)?;
        if t.knots.len() < 2 {
            return Err("点图元没有可测长度。".into());
        }
        let (length, area) = measures(&t.knots, t.closed);
        let valid_area = t.closed && area > 1e-16 && t.knots.len() <= 8192 && simple(&t.knots);
        let mut data = lengths(d, length, valid_area.then_some(area));
        data["geometry"] = json!({"index":i,"id":s.meta.id,"track":get(a,"track",0),"trackCount":s.paths.len(),"closed":t.closed,
       "approximate":s.approx,"proxyClass":(!s.meta.proxy.is_empty()).then_some(&s.meta.proxy),"radius":s.radius,"radiusMm":s.radius.zip(d.scale().mm).map(|(v,k)|v*k)});
        if t.closed && !valid_area {
            data["areaWarning"] = json!("轮廓退化、自交或过于复杂，未给出面积。")
        }
        if valid_area && s.paths.len() > 1 {
            data["areaWarning"] = json!("仅为选中轮廓的面积，未扣除其他轮廓或孔洞。")
        }
        return Ok(data);
    }
    if a.get("index").is_some() || a.get("track").is_some() {
        return Err("只有 entity 模式接受 index 和 track。".into());
    }
    let points = a["points"].as_array().ok_or("请提供原图坐标 points。")?;
    let mut nodes = points
        .iter()
        .map(|v| point(v).map(Knot::from))
        .collect::<Res<Vec<_>>>()?;
    let tool = match mode {
        "distance" => Tool::Distance,
        "length" => Tool::Length,
        "area" => Tool::Area,
        "angle" => Tool::Angle,
        "perpendicular" => Tool::Perpendicular,
        _ => return Err("未知测量模式。".into()),
    };
    if tool == Tool::Area && nodes.len() > 2 && nodes[0].pt == nodes.last().unwrap().pt {
        nodes.pop();
    }
    if let Some(bulges) = a["bulges"].as_array() {
        if !matches!(tool, Tool::Length | Tool::Area) {
            return Err("仅连续长度和面积模式允许指定弧凸度。".into());
        }
        let n = if tool == Tool::Area {
            nodes.len()
        } else {
            nodes.len() - 1
        };
        if n != bulges.len() {
            return Err(format!("每条边对应一个凸度，本次需要 {n} 个。"));
        }
        for (k, b) in nodes.iter_mut().zip(bulges) {
            k.bulge = b.as_f64().unwrap();
        }
    }
    if tool == Tool::Perpendicular {
        if nodes.len() != 3 {
            return Err("垂距测量依次需要一个点和定义直线的两个点。".into());
        }
        let (q, start, end) = (nodes[0].pt, nodes[1].pt, nodes[2].pt);
        if start.dist(end) < 1e-10 {
            return Err("定义直线的两点不能重合。".into());
        }
        let foot = project(start, end, q, false);
        let mut data = lengths(d, q.dist(foot), None);
        data["foot"] = json!(foot);
        data["onSegment"] = json!(Bounds::new(start, end).grow(1e-9).contains(foot));
        return Ok(data);
    }
    let m = Mark::new(tool, nodes, 0);
    m.check()?;
    if tool == Tool::Angle {
        return Ok(json!({"angleDegrees":m.angle(),"vertex":m.nodes[1].pt}));
    }
    let (len, area) = m.values();
    let mut data = lengths(d, len, m.closed().then_some(area));
    if tool == Tool::Distance {
        data["delta"] = json!(m.delta());
        data["bearingDegreesFromX"] = json!(m.angle());
    }
    data["closed"] = json!(m.closed());
    Ok(data)
}

pub(super) fn preview(d: &mut Page, a: &Value) -> Res<Reply> {
    let bounds = box_arg(a)?;
    if bounds.is_some() && flag_on(a, "full") {
        return Err("bbox 与 full 不能同时使用。".into());
    }
    let width = get(a, "width", 1024) as i32;
    let height = get(a, "height", 768) as i32;
    let target = bounds.unwrap_or(if flag_on(a, "full") {
        d.s.all
    } else {
        d.s.focus
    });
    if bounds.is_some() && target.span() < 1e-10 {
        return Err("预览范围过小。".into());
    }
    let notes = flag_on(a, "includeAnnotations");
    if notes && d.annotation.is_none() {
        return Err("此配置没有附带已保存标注。".into());
    }
    let _gdi = GdiPlus::init()?;
    let canvas = Canvas::create(width, height, 1.)?;
    let view = r(0., 0., width as f64, height as f64);
    let paper = flag_on(a, "paper");
    d.cam.fit(target, view.size(), 14.);
    render::base(&canvas, d, view, paper, true);
    if notes {
        render::overlay(&canvas, d, view, paper, p(-1., -1.), None);
    }
    let png = canvas.png_bytes()?;
    if png.len() > 4 * 1024 * 1024 {
        return Err("预览超过 4 MiB，请降低宽高。".into());
    }
    Ok(Reply {
        data: json!({"mimeType":"image/png","width":width,"height":height,"pixelOrigin":"upper_left","axisY":"down",
   "worldBounds":d.cam.visible(view.mid(),view.size()),"drawingUnitsPerPixel":1./d.cam.scale,
   "annotationsShown":notes,"incompleteProxyOccurrences":d.s.missing}),
        image: Some(STANDARD.encode(png)),
    })
}

fn exclusion(s: &Shape, a: &Value) -> Option<&'static str> {
    if !s.meta.proxy.is_empty() && !flag_on(a, "includeProxy") {
        return Some("proxy_display");
    }
    if s.approx && !flag_on(a, "includeApproximate") {
        return Some("approximate");
    }
    if !matches!(
        s.kind.as_str(),
        "LINE" | "ARC" | "CIRCLE" | "POLYLINE" | "LWPOLYLINE" | "POLYLINE3D" | "ELLIPSE" | "SPLINE"
    ) {
        return Some("not_curve_geometry");
    }
    if s.paths.iter().all(|t| t.knots.len() < 2) {
        return Some("no_curve");
    }
    if s.paths
        .iter()
        .any(|t| edges(&t.knots, t.closed).any(|(k, b)| k.pt.dist(b) < 1e-12))
    {
        return Some("degenerate_edge");
    }
    None
}

/// Match RevitBridge's Segment fields. This is not an operation plan or an instruction to place elements.
fn segment(k: Knot, b: Pt, mm: f64) -> Value {
    let xy = |v: Pt| [v.x * mm, v.y * mm];
    let mut curve = json!({"a":xy(k.pt),"b":xy(b)});
    if let Some(arc) = Arc2::between(k.pt, b, k.bulge) {
        curve["mid"] = json!(xy(arc.at(0.5)))
    }
    curve
}
pub(super) fn bim(d: &Page, a: &Value) -> Res<Value> {
    let mm = d
        .scale()
        .mm
        .ok_or("图纸单位未知。请先在图阅中按已知长度校准，保存标注后用带标注的配置重新连接。")?;
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    let mut excluded = Vec::new();
    let mut total = 0;
    for index in a["indices"].as_array().unwrap() {
        let i = index.as_u64().unwrap() as usize;
        if !seen.insert(i) {
            return Err(format!("重复的图元序号 {i}。"));
        }
        let s = item(d, i)?;
        if let Some(reason) = exclusion(s, a) {
            excluded.push(json!({"index":i,"id":s.meta.id,"reason":reason,"proxyEvidence":super::query::evidence(d,i)}));
            continue;
        }
        for (track, t) in s.paths.iter().enumerate() {
            if t.knots.len() < 2 {
                continue;
            }
            let n = if t.closed {
                t.knots.len()
            } else {
                t.knots.len() - 1
            };
            selected.push((i, track, total, n));
            total += n;
        }
    }
    let (range, mut data) = page_range(a, total, 100)?;
    let mut parts = Vec::new();
    for (i, track, start, n) in selected {
        if start >= range.end || start + n <= range.start {
            continue;
        }
        let shape = &d.s.items[i];
        let path = &shape.paths[track];
        let first = range.start.saturating_sub(start);
        let end = (range.end - start).min(n);
        let segments = (first..end)
            .map(|j| segment(path.knots[j], path.knots[(j + 1) % path.knots.len()].pt, mm))
            .collect::<Vec<_>>();
        parts.push(json!({"index":i,"id":shape.meta.id,"kind":shape.kind,"layer":d.s.layers[shape.meta.layer].name,
      "block":shape.meta.block,"visible":shape.visible(&d.s.layers),"approximate":shape.approx,
      "proxyClass":(!shape.meta.proxy.is_empty()).then_some(&shape.meta.proxy),"proxyEvidence":super::query::evidence(d,i),"track":track,"closed":path.closed,
      "firstSegment":first,"segmentCount":n,"completeTrack":first==0&&end==n,"segments":segments}));
    }
    data["schema"] = json!("tuyue.curves.xy.v1");
    data["unit"] = json!("mm");
    data["coordinateFrame"] = json!("source_model_xy");
    data["parts"] = Value::Array(parts);
    data["excluded"] = Value::Array(excluded);
    data["quality"] = json!({"unresolvedProxyOccurrences":d.s.missing,"readerIssues":d.s.issues,
     "semanticClassification":false,"placementDefined":false,"reviewRequired":true,"proxyLogTruncated":d.s.proxy_occurrences>d.s.proxy_log.len()});
    Ok(data)
}
