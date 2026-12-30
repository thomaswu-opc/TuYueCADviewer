use super::catalog::{flag_on, get};
use crate::{
    geo::*,
    page::Page,
    reader::Res,
    scene::{Shape, Track},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ops::Range};

pub(super) fn page_range(a: &Value, total: usize, default: usize) -> Res<(Range<usize>, Value)> {
    let start = get(a, "offset", 0);
    if start > total {
        return Err("offset 超出当前结果范围。".into());
    }
    let end = (start + get(a, "limit", default)).min(total);
    Ok((
        start..end,
        json!({"offset":start,"returned":end-start,"total":total,"nextOffset":(end<total).then_some(end)}),
    ))
}
fn clipped(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
pub(super) fn box_arg(a: &Value) -> Res<Option<Bounds>> {
    let Some(v) = a.get("bbox") else {
        return Ok(None);
    };
    let number = |i: usize| v[i].as_f64().unwrap();
    let b = Bounds {
        lo: p(number(0), number(1)),
        hi: p(number(2), number(3)),
    };
    if !b.valid() {
        return Err("bbox 必须按 minX、minY、maxX、maxY 排列且坐标有效。".into());
    }
    Ok(Some(b))
}
pub(super) fn item<'a>(d: &'a Page, index: usize) -> Res<&'a Shape> {
    d.s.items
        .get(index)
        .ok_or_else(|| "当前图纸中不存在这个图元序号。请先用 cad_entities 查找。".into())
}
pub(super) fn contour<'a>(s: &'a Shape, a: &Value) -> Res<&'a Track> {
    s.paths
        .get(get(a, "track", 0))
        .ok_or_else(|| "图元没有指定的几何轮廓。".into())
}
fn stats(d: &Page) -> Value {
    json!({"sourceCustomObjects":d.s.proxy,"expandedCacheOccurrences":d.s.proxy_occurrences,"displayedOccurrences":d.s.shown,
 "missingOrPartialOccurrences":d.s.missing,"reportedOccurrences":d.s.proxy_log.len(),"reviewOccurrences":d.s.proxy_log.iter().filter(|r|r.status=="review").count(),"recordsTruncated":d.s.proxy_occurrences>d.s.proxy_log.len()})
}
pub(super) fn summary(d: &Page) -> Value {
    let s = &d.s;
    let mut kinds = BTreeMap::new();
    for item in &s.items {
        *kinds.entry(&item.kind).or_insert(0usize) += 1;
    }
    json!({"version":s.version,"drawingUnitCode":s.unit_code,"drawingCodePage":s.code_page,"sourceRecords":s.raw,"expandedShapes":s.items.len(),"visibleShapes":d.visible,
   "insertInstances":s.inserts,"layerCount":s.layers.len(),"visibleLayerCount":s.layers.iter().filter(|l|l.active()).count(),
   "visibleBounds":s.visible_bounds().valid().then_some(s.all),"initialView":s.focus,"types":kinds,
   "model3d":super::spatial::summary(d),"proxy":stats(d),"readerIssues":s.issues,"savedMarkCount":d.annotation.as_ref().map(|_|d.journal.doc.marks.len()),
   "scope":"Model space XY plus an XYZ display inventory under model3d. Native entities and proxy display caches are distinct. No live GUI state, XRef resolution or BIM semantics."})
}
pub(super) fn layers(d: &Page, a: &Value) -> Res<Value> {
    let query = a["query"].as_str().unwrap_or("").to_lowercase();
    let layers =
        d.s.layers
            .iter()
            .enumerate()
            .filter(|(_, l)| query.is_empty() || l.name.to_lowercase().contains(&query))
            .collect::<Vec<_>>();
    let (range, mut result) = page_range(a, layers.len(), 50)?;
    result["layers"]=Value::Array(layers[range].iter().map(|(i,l)|json!({"index":i,"name":l.name,"on":l.initial,"sourceOff":l.source_off,"sourceFrozen":l.source_frozen,"sourceLocked":l.source_locked,"color":format!("#{:06X}",l.color&0xffffff),"shapeCount":l.count})).collect());
    Ok(result)
}
pub(super) fn evidence(d: &Page, i: usize) -> Option<Value> {
    let shape = d.s.items.get(i)?;
    if shape.meta.proxy.is_empty() {
        return None;
    }
    let Some((index, record)) = shape
        .proxy_origin
        .and_then(|idx| d.s.proxy_log.get(idx).map(|r| (idx, r)))
    else {
        return Some(json!({"status":"untracked","reviewRequired":true}));
    };
    Some(
        json!({"occurrence":index,"sourceId":record.id,"status":record.status,
       "unappliedRecords":record.ignored_records,"textEncodingIssues":record.details.text_encoding_issues,"reviewRequired":true}),
    )
}
fn info(d: &Page, i: usize) -> Value {
    let s = &d.s.items[i];
    json!({"index":i,"id":s.meta.id,"kind":s.kind,"layer":d.s.layers[s.meta.layer].name,"visible":s.visible(&d.s.layers),
    "block":s.meta.block,"proxyEvidence":evidence(d,i),"proxyClass":(!s.meta.proxy.is_empty()).then_some(&s.meta.proxy),
    "approximate":s.approx,"bounds":s.bounds,"trackCount":s.paths.len(),"imageFrame":s.picture_frame(),
        "hatchStyle":(s.kind=="HATCH").then_some(match s.hatch_style{0=>"normal",1=>"outer",2=>"ignore",_=>"unknown"}),
        "ignoredLoops":s.hatch_ignored_loops,"unresolvedHatch":s.hatch_uncertain,
    "text":s.label.as_ref().map(|l|clipped(&l.value,180))})
}
pub(super) fn entities(d: &Page, a: &Value) -> Res<Value> {
    let s = &d.s;
    let bounds = box_arg(a)?;
    let hidden = flag_on(a, "includeHidden");
    let mut ids = if let Some(key) = a["query"].as_str() {
        s.search(key)
    } else if let Some(b) = bounds
        && !hidden
    {
        s.range(b)
    } else {
        (0..s.items.len()).collect::<Vec<_>>()
    };
    ids.retain(|&i| {
        let it = &s.items[i];
        (hidden || it.visible(&s.layers))
            && bounds.is_none_or(|b| it.bounds.touches(b))
            && a["layer"]
                .as_str()
                .is_none_or(|n| s.layers[it.meta.layer].name.eq_ignore_ascii_case(n))
            && a["kind"]
                .as_str()
                .is_none_or(|n| it.kind.eq_ignore_ascii_case(n))
            && a["id"]
                .as_str()
                .is_none_or(|n| it.meta.id.eq_ignore_ascii_case(n.trim_start_matches('#')))
            && (!flag_on(a, "proxyOnly") || !it.meta.proxy.is_empty())
    });
    let (range, mut result) = page_range(a, ids.len(), 25)?;
    result["entities"] = Value::Array(ids[range].iter().map(|&i| info(d, i)).collect());
    Ok(result)
}
pub(super) fn entity(d: &Page, a: &Value) -> Res<Value> {
    let i = get(a, "index", 0);
    let s = item(d, i)?;
    let mut data = info(d, i);
    data["radius"] = json!(s.radius);
    data["color"] = json!(format!("#{:06X}", s.meta.color & 0xffffff));
    data["parentLayers"] = json!(
        s.meta
            .parents
            .iter()
            .map(|&i| d.s.layers[i].name.as_str())
            .collect::<Vec<_>>()
    );
    data["dimensionValue"] = json!(s.actual);
    data["label"] = json!(s.label);
    data["totalPathLength"] = json!((!s.picture_frame()).then(|| s.length()));
    if !s.paths.is_empty() {
        let t = contour(s, a)?;
        let (range, mut track) = page_range(a, t.knots.len(), 128)?;
        let (length, area) = measures(&t.knots, t.closed);
        track["index"] = json!(get(a, "track", 0));
        track["closed"] = json!(t.closed);
        track["knots"] = json!(&t.knots[range]);
        track["length"] = json!((!s.picture_frame()).then_some(length));
        track["unsignedContourArea"] = json!(
            (t.closed && !s.picture_frame() && !s.hatch_uncertain && simple(&t.knots))
                .then_some(area)
        );
        data["track"] = track;
    } else if a.get("track").is_some() || a.get("offset").is_some() {
        return Err("此图元没有可分页的轮廓。".into());
    }
    Ok(data)
}
pub(super) fn proxy_report(d: &Page, a: &Value) -> Res<Value> {
    let s = &d.s;
    let status = a["status"].as_str().unwrap_or("all");
    let query = a["query"].as_str().unwrap_or("").to_lowercase();
    let wanted = a
        .get("index")
        .map(|_| {
            item(d, get(a, "index", 0)).and_then(|shape| {
                shape
                    .proxy_origin
                    .ok_or_else(|| "所选图元没有可关联的代理缓存明细。".to_string())
            })
        })
        .transpose()?;
    let rows = s
        .proxy_log
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            wanted.is_none_or(|wanted| *i == wanted)
                && match status {
                    "all" => true,
                    "issues" => r.status != "display",
                    key => r.status == key,
                }
                && (query.is_empty()
                    || [&r.class, &r.layer, &r.id]
                        .into_iter()
                        .any(|q| q.to_lowercase().contains(&query)))
        })
        .collect::<Vec<_>>();
    let (range, mut result) = page_range(a, rows.len(), 25)?;
    result["counts"] = stats(d);
    result["drawingCodePage"] = json!(s.code_page);
    result["occurrences"] = Value::Array(
        rows[range]
            .iter()
            .map(|(i, r)| {
                let mut record = json!(r);
                record["occurrence"] = json!(i);
                record
            })
            .collect(),
    );
    result["matchedOccurrences"] = json!(rows.len());
    result["readerIssues"] = json!(s.issues);
    result["diagnosticSample"] = json!(
        s.details
            .iter()
            .take(12)
            .map(|s| clipped(s, 320))
            .collect::<Vec<_>>()
    );
    result["note"] = json!(
        "Source object counts and expanded occurrences differ. Partial caches also count as displayed. An outline does not establish object semantics."
    );
    Ok(result)
}
pub(super) fn annotations(d: &Page, a: &Value) -> Res<Value> {
    if d.annotation.is_none() {
        return Err(
            "未授权标注文件。请先保存 .tycad，并在 MCP 接入中选择复制图纸和标注配置。".into(),
        );
    }
    let marks = &d.journal.doc.marks;
    let describe = |i: usize| {
        let m = &marks[i];
        json!({"record":i,"tool":m.tool,"text":m.text,"sourceId":m.source,"approximate":m.approx,"display":m.result(d.scale()),
      "nodeCount":m.nodes.len(),"holeCount":m.holes.len(),"category":m.category(),"size":m.size,"lengthFactor":m.factor,"resultPosition":m.result_at,"sideHeightMm":(m.tool==crate::measure::Tool::Side && m.heights_mm.is_empty()).then_some(m.height_mm),"perEdgeHeight":!m.heights_mm.is_empty(),
            "hasPhoto":m.photo.is_some(),"closed":m.closed(),"color":format!("#{:06X}",m.color&0xffffff)})
    };
    if let Some(i) = a["record"].as_u64().map(|n| n as usize) {
        let m = marks.get(i).ok_or("找不到该标注记录。")?;
        let ring = get(a, "ring", 0);
        let nodes = if ring == 0 {
            &m.nodes
        } else {
            m.holes.get(ring - 1).ok_or("不存在这个标注内环。")?
        };
        let (range, mut data) = page_range(a, nodes.len(), 100)?;
        data["annotation"] = describe(i);
        data["ring"] = json!(ring);
        if !m.heights_mm.is_empty() {
            data["edgeHeightsMm"] = json!(
                crate::quantity::segments(m)
                    .zip(&m.heights_mm)
                    .filter_map(|(seg, h)| (seg.0 == ring && range.contains(&seg.1)).then_some(h))
                    .collect::<Vec<_>>()
            );
        }
        data["nodes"] = json!(&nodes[range]);
        return Ok(data);
    }
    if a.get("ring").is_some() {
        return Err("读取内环时请指定 record。".into());
    }
    let (range, mut result) = page_range(a, marks.len(), 25)?;
    result["annotations"] = Value::Array(range.map(describe).collect());
    Ok(result)
}

pub(super) fn spaces(d: &Page, a: &Value) -> Res<Value> {
    let is_layout = a["kind"] == "layouts";
    let count = if is_layout {
        d.s.layouts.len()
    } else {
        d.s.references.len()
    };
    let (range, mut out) = page_range(a, count, 50)?;
    if is_layout {
        out["layouts"] = Value::Array(
            range
                .map(|i| {
                    let (name, block, n) = &d.s.layouts[i];
                    json!({"index":i,"name":name,"paperBlock":block,"sourceRecords":n})
                })
                .collect(),
        );
    } else {
        out["references"]=Value::Array(range.map(|i|{
            let rf=&d.s.references[i];
            // A drawing can include local paths and UNC hosts. Do not forward these to the client.
            let short=rf.name.rsplit(['\\','/']).next().unwrap_or_default();
            json!({"index":i,"name":short,"insertId":rf.parent.id,"origin":xy(rf.frame.o),"basisX":xy(rf.frame.x),"basisY":xy(rf.frame.y),"resolved":false})
        }).collect());
    }
    Ok(out)
}
pub(super) fn fill(d: &Page, a: &Value) -> Res<Value> {
    let index = get(a, "index", 0);
    let s = item(d, index)?;
    if s.paths.iter().any(|p| !p.closed) || (s.kind != "HATCH" && s.paths.len() != 1) {
        return Err("净面积需要填充或单一闭合边界。多条独立曲线请分开测量。".into());
    }
    let faces = crate::quantity::measure_shape(s, 0)?;
    let (range, mut out) = page_range(a, faces.len(), 25)?;
    let k = d.scale().mm;
    let mut length = 0.;
    let mut area = 0.;
    let mut holes = 0;
    let mut rows = vec![];
    for (j, m) in faces.iter().enumerate() {
        let (l, ar) = m.values();
        length += l;
        area += ar;
        holes += m.holes.len();
        if range.contains(&j) {
            rows.push(json!({"face":j,"holeCount":m.holes.len(),"bounds":m.bounds(),
              "netArea":ar,"perimeter":l,"netAreaM2":k.map(|v|ar*v*v/1e6),"perimeterMm":k.map(|v|l*v)}));
        }
    }
    out["entity"] = info(d, index);
    out["faces"] = Value::Array(rows);
    out["totalQuantity"] = json!({"holeCount":holes,"netArea":area,"perimeter":length,"netAreaM2":k.map(|v|area*v*v/1e6),
        "perimeterMm":k.map(|v|length*v),"topology":"style_filtered_even_odd_line_arc_containment","perimeterIncludesHoles":true});
    Ok(out)
}
pub(super) fn similar(d: &Page, a: &Value) -> Res<Value> {
    let index = get(a, "index", 0);
    let reg = box_arg(a)?.map(crate::studio::Region::rect);
    let step = d.scale().mm.map_or(1e-4, |v| 0.1 / v);
    let (ids, title) = crate::analyze::recognize(
        &d.s,
        index,
        reg.as_ref(),
        step,
        super::catalog::flag_on(a, "sameSizeBlock"),
    )?;
    let (range, mut out) = page_range(a, ids.len(), 25)?;
    out["referenceIndex"] = json!(index);
    out["method"] = json!(title);
    out["reviewRequired"] = json!(true);
    out["candidates"] = Value::Array(ids[range].iter().map(|&i| info(d, i)).collect());
    Ok(out)
}
pub(super) fn frames(d: &Page, a: &Value) -> Res<Value> {
    let scope = box_arg(a)?.map(crate::studio::Region::rect);
    let frames = crate::analyze::frame_candidates(&d.s, scope.as_ref(), d.scale().mm)?;
    let (range, mut out) = page_range(a, frames.len(), 20)?;
    out["reviewRequired"] = json!(true);
    out["candidateLimit"] = json!(200);
    out["limitReached"] = json!(frames.len() == 200);
    out["frames"]=Value::Array(range.map(|i|{
        let (b,layer,joined)=frames[i];
        let name=crate::analyze::title_candidate(&d.s,b).map(|(text,j)|json!({"text":text,"index":j,"sourceId":d.s.items[j].meta.id}));
        json!({"frame":i,"bounds":b,"bbox":[b.lo.x,b.lo.y,b.hi.x,b.hi.y],"layer":d.s.layers[layer].name,"method":if joined{"stitched"}else{"closed"},"titleCandidate":name})
    }).collect());
    Ok(out)
}
pub(super) fn table(d: &Page, a: &Value) -> Res<Value> {
    use crate::studio::{Cell, Region};
    let b = box_arg(a)?.ok_or("请指定表格区域。")?;
    let reg = Region::new(vec![b.lo, b.hi])?;
    let rep = crate::analyze::extract_table(&d.s, &reg)?;
    let sheet = rep.sheets.first().ok_or("没有可用表格。")?;
    let part = a["part"].as_str().unwrap_or("cells");
    let data = if part == "source" {
        rep.sheets.get(1).ok_or("没有溯源信息。")?
    } else {
        sheet
    };
    let n = if part == "merges" {
        sheet.merges.len()
    } else {
        data.rows.len()
    };
    let (range, mut out) = page_range(a, n, 10)?;
    out["part"] = json!(part);
    out["dimensions"] = json!({"rows":sheet.rows.len(),"columns":sheet.rows.first().map_or(0,Vec::len),"mergedRanges":sheet.merges.len()});
    out["summary"] = json!(rep.subtitle);
    if let Some(row) = rep.sheets.get(2).and_then(|s| s.rows.first()) {
        let number = |i| {
            if let Some(Cell::Number(v)) = row.get(i) {
                Some(*v)
            } else {
                None
            }
        };
        out["grid"] = json!({"angleDeg":number(0),"origin":[number(1),number(2)],"warnings":number(5),"assignedText":number(6),"tolerance":number(7)});
    }
    out["reviewRequired"] = json!(true);
    if part == "merges" {
        out["ranges"] = json!(&sheet.merges[range]);
        out["rangeFormat"] =
            json!("firstRow, firstColumn, lastRow, lastColumn (zero-based, inclusive)");
    } else {
        if part == "source" {
            out["columns"] = json!(data.headers);
            out["cellNumberBase"] = json!(1);
        }
        out["rows"] = Value::Array(
            data.rows[range]
                .iter()
                .map(|r| {
                    Value::Array(
                        r.iter()
                            .map(|v| match v {
                                Cell::Empty => Value::Null,
                                Cell::Number(n) => json!(n),
                                Cell::Text(t) => json!(t),
                            })
                            .collect(),
                    )
                })
                .collect(),
        );
    }
    Ok(out)
}
pub(super) fn statistics(d: &Page, a: &Value) -> Res<Value> {
    use crate::measure::Tool;
    if d.annotation.is_none() {
        return Err("汇总必须单独授权与原图匹配的 .tycad 文件。".into());
    }
    let b = box_arg(a)?;
    let mode = a["groupBy"].as_str().unwrap_or("category");
    #[derive(Default)]
    struct Totals {
        n: usize,
        counts: usize,
        approx: usize,
        l: f64,
        perim: f64,
        area: f64,
        side: f64,
        side_unscaled: usize,
    }
    let mut sums = BTreeMap::<String, Totals>::new();
    for m in &d.journal.doc.marks {
        if b.is_some_and(|r| !r.contains(m.nodes[0].pt)) {
            continue;
        }
        let id = match mode {
            "tool" => m.tool.title().to_owned(),
            "color" => format!("#{:06X}", m.color & 0xffffff),
            _ => m.category().to_owned(),
        };
        let e = sums.entry(id).or_default();
        e.n += 1;
        e.approx += usize::from(m.approx);
        match m.tool {
            Tool::Count => e.counts += 1,
            Tool::Distance | Tool::Length | Tool::Perpendicular => e.l += m.values().0,
            Tool::Area => {
                let (l, v) = m.values();
                e.perim += l;
                e.area += v;
            }
            Tool::Side => {
                if let Some(v) = m.side_m2(d.scale()) {
                    e.side += v
                } else {
                    e.side_unscaled += 1
                }
            }
            _ => (),
        }
    }
    let (range, mut out) = page_range(a, sums.len(), 25)?;
    let k = d.scale().mm;
    out["groupBy"] = json!(mode);
    out["anchorFilter"] = json!("first_node");
    out["groups"]=Value::Array(sums.into_iter().skip(range.start).take(range.len()).map(|(key,e)|json!({
        "key":key,"records":e.n,"approximateRecords":e.approx,"countMarks":e.counts,"length":e.l,"perimeter":e.perim,"netArea":e.area,
        "lengthMm":k.map(|v|v*e.l),"perimeterMm":k.map(|v|v*e.perim),"netAreaM2":k.map(|v|v*v*e.area/1e6),
        "sideAreaM2":(e.side_unscaled==0).then_some(e.side),"unscaledSideRecords":e.side_unscaled
    })).collect());
    Ok(out)
}

pub(super) fn pattern(d: &Page, a: &Value) -> Res<Value> {
    let b = box_arg(a)?.ok_or("请指定组合范围。")?;
    let sample = crate::studio::Region::new(vec![b.lo, b.hi])?;
    let tol = d.scale().mm.map_or(1e-4, |v| 0.1 / v);
    let rows = crate::pattern::recognize(
        &d.s,
        &sample,
        tol,
        super::catalog::flag_on(a, "includeMirrored"),
    )?;
    let (range, mut out) = page_range(a, rows.len(), 20)?;
    out["reviewRequired"] = json!(true);
    out["toleranceDrawingUnits"] = json!(tol);
    out["includesSample"] = json!(true);
    out["occurrences"]=Value::Array(range.map(|i|{
        let row=&rows[i];
        let approximate=row.ids.iter().any(|&j|d.s.items[j].approx||!d.s.items[j].meta.proxy.is_empty());
        json!({"number":i,"indices":row.ids,"bounds":row.bounds,"angleDeg":row.angle.to_degrees().rem_euclid(360.),"mirrored":row.mirrored,"proxyOrApproximate":approximate})
    }).collect());
    Ok(out)
}
