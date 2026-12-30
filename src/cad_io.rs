//! CAD interchange. Source re-encoding and visible XY export are deliberately distinct.
use crate::{
    geo::*,
    measure::write_checked,
    page::Page,
    reader::{self, Res},
    scene::{Scene, Shape, Track},
    studio::*,
};
use acadrust::{
    Arc, CadDocument, Circle, Color, DwgReader, DwgWriter, DxfReader, DxfVersion, DxfWriter,
    EntityType as E, Layer, Line, LwPolyline, Point, Text, Vector2, Vector3,
    entities::text::{TextHorizontalAlignment as H, TextVerticalAlignment as V},
};
use std::{
    collections::HashMap,
    f64::consts::TAU,
    fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn version(year: u16) -> Res<DxfVersion> {
    Ok(match year {
        2000 => DxfVersion::AC1015,
        2004 => DxfVersion::AC1018,
        2007 => DxfVersion::AC1021,
        2010 => DxfVersion::AC1024,
        2013 => DxfVersion::AC1027,
        2018 => DxfVersion::AC1032,
        _ => return Err("不支持的输出版本。".into()),
    })
}
pub(crate) fn data(file: &Path, expected: &str) -> Res<Vec<u8>> {
    if !crate::mcp::is_drawing(file) || fs::metadata(file).map_err(err)?.len() > 1024 * 1024 * 1024
    {
        return Err("此操作需要 1 GiB 以内的原始 DWG 或 DXF。".into());
    }
    let bytes = fs::read(file).map_err(err)?;
    if reader::sha(&bytes)? != expected {
        return Err("原图内容已改变，请重新打开再操作。".into());
    }
    Ok(bytes)
}
pub fn convert(src: &Path, expected: &str, dst: &Path, year: u16) -> Res<(String, Report)> {
    let bytes = data(src, expected)?;
    let result = if src
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("dwg"))
    {
        DwgReader::from_stream(Cursor::new(bytes)).read_with_stats()
    } else {
        DxfReader::from_reader(Cursor::new(bytes)).and_then(|r| r.read_with_stats())
    }
    .map_err(err)?;
    if result.stats.skipped_source_records != 0 || result.stats.recovered_errors != 0 {
        return Err(format!(
            "原图有 {} 条跳过记录、{} 项恢复错误。已停止整图转版，可改为另存二维图形。",
            result.stats.skipped_source_records, result.stats.recovered_errors
        ));
    }
    let mut doc = result.document;
    let out = version(year)?;
    if doc.version != out {
        doc.version = out;
        doc.maintenance_version = 0;
    }
    let diagnostics = writer_notes(&doc);
    let payload = DwgWriter::write_to_vec(&doc).map_err(err)?;
    let checked = crate::interchange::readback(&doc, payload, true, diagnostics)?;
    write_checked(dst, &checked.bytes, "dwg")?;
    Ok((
        format!(
            "已另存 DWG {year} · 回读有 {} 项提示或差异，详见清单。",
            checked.alerts
        ),
        checked.report,
    ))
}
pub(crate) fn writer_notes(doc: &CadDocument) -> Vec<String> {
    DwgWriter::write_diagnostics(doc)
        .into_iter()
        .map(|n| {
            format!(
                "{} · {} #{}  {}",
                n.code,
                n.table,
                reader::handle(n.handle),
                n.message
            )
        })
        .collect()
}
pub fn layout(src: &Path, expected: &str, name: &str) -> Res<Scene> {
    if src
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("tyshare"))
    {
        return crate::delivery::bundle_layout(src, expected, name);
    }
    let bytes = if src
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("bin") || x.eq_ignore_ascii_case("octet-stream"))
    {
        if fs::metadata(src).map_err(err)?.len() > 1024 * 1024 * 1024 {
            return Err("图纸过大。".into());
        }
        let v = fs::read(src).map_err(err)?;
        if reader::sha(&v)? != expected {
            return Err("文件已变化。".into());
        }
        v
    } else {
        data(src, expected)?
    };
    let ext = src
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    reader::from_bytes(src, &ext, bytes, None, Some(name))
}
fn cad_color(v: u32) -> Color {
    if v == 0xffffff || v == 0 {
        Color::from_index(7)
    } else {
        Color::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
}
fn line_layer(layer: &str, idx: usize) -> String {
    let name = layer
        .chars()
        .map(|c| {
            if c.is_control() || "<>/\\\":;?*|,=".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(200)
        .collect::<String>();
    if name.trim().is_empty() {
        format!("TY-{idx}")
    } else {
        name
    }
}
pub(crate) fn path_to_entity(s: &Shape, t: &Track) -> Res<E> {
    if t.knots.is_empty() {
        return Err("没有有效顶点。".into());
    }
    let a = t.knots[0].pt;
    if t.knots.len() == 1 {
        return Ok(E::Point(Point::from_coords(a.x, a.y, 0.)));
    }
    if s.kind == "CIRCLE"
        && t.closed
        && let Some(r) = s.radius
        && let Some((_, q)) = s.anchors.iter().find(|(k, _)| k == "圆心")
    {
        return Ok(E::Circle(Circle::from_coords(q.x, q.y, 0., r)));
    }
    if t.knots.len() == 2 && !t.closed && s.stroke == 0. {
        let b = t.knots[1].pt;
        if let Some(arc) = Arc2::between(a, b, t.knots[0].bulge) {
            let first = if arc.sweep > 0. {
                arc.start
            } else {
                arc.start + arc.sweep
            };
            return Ok(E::Arc(Arc::from_coords(
                arc.c.x,
                arc.c.y,
                0.,
                arc.r,
                first.rem_euclid(TAU),
                (first + arc.sweep.abs()).rem_euclid(TAU),
            )));
        }
        if a.dist(b) < 1e-12 {
            return Err("零长度线段。".into());
        }
        return Ok(E::Line(Line::from_coords(a.x, a.y, 0., b.x, b.y, 0.)));
    }
    let mut p = LwPolyline::new();
    p.is_closed = t.closed;
    p.constant_width = s.stroke;
    for k in &t.knots {
        p.add_point_with_bulge(Vector2::new(k.pt.x, k.pt.y), k.bulge)
    }
    Ok(E::LwPolyline(p))
}
#[derive(Default)]
pub struct Output {
    pub entities: usize,
    pub proxies: usize,
    pub approximations: usize,
    pub skipped: usize,
    pub alerts: usize,
    pub readback: Report,
}
pub fn flattened(
    scene: &Scene,
    region: Option<&Region>,
    dwg: bool,
) -> Res<(std::sync::Arc<[u8]>, Output)> {
    let mut doc = CadDocument::with_version(DxfVersion::AC1032);
    doc.header.insertion_units = scene.unit_code;
    let mut layers = HashMap::<usize, String>::new();
    let mut summary = Output::default();
    for original in scene.items.iter().filter(|s| s.visible(&scene.layers)) {
        if original.picture_frame() {
            if region.is_none_or(|r| r.bounds.touches(original.bounds)) {
                summary.skipped += 1
            }
            continue;
        }
        let cropped;
        let shape = if let Some(reg) = region {
            let Some(item) = crate::clip::shape(original, reg) else {
                continue;
            };
            cropped = item;
            &cropped
        } else {
            original
        };
        let source = shape.meta.layer;
        if let std::collections::hash_map::Entry::Vacant(entry) = layers.entry(source) {
            let l = &scene.layers[source];
            let mut name = line_layer(&l.name, source);
            if name != "0" {
                if doc.layers.get(&name).is_some() {
                    name = format!("{name}_{source}")
                }
                doc.layers
                    .add(Layer::with_color(name.clone(), cad_color(l.color)))
                    .map_err(err)?;
            }
            entry.insert(name);
        }
        let layer = &layers[&source];
        let mut add = |mut e: E| -> Res<()> {
            e.common_mut().layer = layer.clone();
            e.common_mut().color = cad_color(shape.meta.color);
            doc.add_entity(e).map_err(err)?;
            summary.entities += 1;
            Ok(())
        };
        if !shape.meta.proxy.is_empty() {
            summary.proxies += 1
        }
        if shape.approx || shape.kind == "HATCH" {
            summary.approximations += 1
        }
        if let Some(l) = &shape.label {
            let count = l.value.lines().count().max(1) as f64;
            for (idx, line) in l.value.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let shift = (count - 1.) * (1. - l.valign as f64 / 2.) - idx as f64;
                let pt = l.origin + p(0., l.size * shift * 1.38).rotate(l.angle);
                let at = Vector3::new(pt.x, pt.y, 0.);
                let mut t = Text::with_value(line, at)
                    .with_height(l.size.max(1e-6))
                    .with_rotation(l.angle);
                t.width_factor = l.width;
                t.horizontal_alignment = match l.align {
                    1 => H::Center,
                    2 => H::Right,
                    _ => H::Left,
                };
                t.vertical_alignment = match l.valign {
                    1 => V::Middle,
                    2 => V::Top,
                    _ => V::Baseline,
                };
                if l.align != 0 || l.valign != 0 {
                    t.alignment_point = Some(at)
                }
                add(E::Text(t))?
            }
        }
        for track in &shape.paths {
            match path_to_entity(shape, track) {
                Ok(e) => add(e)?,
                Err(_) => summary.skipped += 1,
            }
        }
    }
    if summary.entities == 0 {
        return Err("范围内没有可导出的有效图元。".into());
    }
    let bytes = if dwg {
        DwgWriter::write_to_vec(&doc)
    } else {
        DxfWriter::new(&doc).write_to_vec()
    }
    .map_err(err)?;
    let checked = crate::interchange::readback(
        &doc,
        bytes,
        dwg,
        if dwg { writer_notes(&doc) } else { vec![] },
    )?;
    summary.alerts = checked.alerts;
    summary.readback = checked.report;
    Ok((checked.bytes, summary))
}
pub fn export(page: &mut Page, dest: &Path, dwg: bool) -> Res<String> {
    let (bytes, stats) = flattened(&page.s, page.studio.region.as_ref(), dwg)?;
    write_checked(dest, &bytes, if dwg { "dwg" } else { "dxf" })?;
    if page.studio.region.is_none()
        && page.visible == page.s.items.iter().filter(|s| !s.suppressed).count()
        && stats.skipped == 0
        && stats.alerts == 0
    {
        page.studio.editor.exported()
    }
    page.report(stats.readback);
    Ok(format!(
        "已写入 {} 个图元 · 代理 {} · 近似 {} · 跳过 {} · 回读提示 {}",
        stats.entities, stats.proxies, stats.approximations, stats.skipped, stats.alerts
    ))
}
pub fn split(page: &Page, dest: &Path, dwg: bool) -> Res<()> {
    if page.studio.frames.is_empty() {
        return Err("请先识别图框，或手动加入矩形范围。".into());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut manifest = String::from(
        "\u{feff}图框,左下 X,左下 Y,右上 X,右上 Y,图元数,代理图形,近似或边界,跳过,回读提示数\r\n",
    );
    let mut total = 0;
    let mut success = 0;
    for (i, &b) in page.studio.frames.iter().enumerate() {
        let reg = Region::rect(b);
        if !page.s.range(b).iter().any(|&j| {
            !page.s.items[j].picture_frame() && crate::clip::shape(&page.s.items[j], &reg).is_some()
        }) {
            manifest.push_str(&format!(
                "{}, {}, {}, {}, {},0,0,0,0,0\r\n",
                i + 1,
                b.lo.x,
                b.lo.y,
                b.hi.x,
                b.hi.y
            ));
            continue;
        }
        let (bytes, o) = flattened(&page.s, Some(&reg), dwg)?;
        total += bytes.len();
        if total > 768 * 1024 * 1024 {
            return Err("分图数据量过大，请减少图框数量。".into());
        }
        zip.start_file(
            format!("sheet-{:03}.{}", i + 1, if dwg { "dwg" } else { "dxf" }),
            opt,
        )
        .map_err(err)?;
        zip.write_all(&bytes).map_err(err)?;
        manifest.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\r\n",
            i + 1,
            b.lo.x,
            b.lo.y,
            b.hi.x,
            b.hi.y,
            o.entities,
            o.proxies,
            o.approximations,
            o.skipped,
            o.alerts
        ));
        success += 1;
    }
    if success == 0 {
        return Err("图框中没有可输出图形。".into());
    }
    zip.start_file("index.csv", opt).map_err(err)?;
    zip.write_all(manifest.as_bytes()).map_err(err)?;
    write_checked(dest, &zip.finish().map_err(err)?.into_inner(), "zip")
}
impl Page {
    pub fn references_report(&mut self) {
        let mut r = Report::new("外部参照", "按原图插入位置手动指定文件，不自动访问外部路径");
        let mut sh = Sheet::new(
            "外部参照",
            &[
                "实例",
                "块名",
                "保存的路径",
                "状态",
                "插入 X",
                "插入 Y",
                "本次指定的文件",
            ],
        );
        for (i, rf) in self.s.references.iter().enumerate() {
            let file = rf
                .loaded
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let state = if rf.loaded.is_some() {
                "已附着"
            } else {
                "指定文件"
            };
            r.row(
                format!("{} · {state}", rf.name),
                if file.is_empty() { &rf.path } else { &file },
                if rf.loaded.is_some() {
                    Jump::None
                } else {
                    Jump::Command(Cmd::LoadRef(i))
                },
            );
            if rf.loaded.is_some() {
                r.row(
                    "卸载此参照",
                    "移除工作副本中的该参照，卸载后可另选路径",
                    Jump::Command(Cmd::DetachRef(i)),
                );
            }
            sh.push(vec![
                (&rf.parent.id).into(),
                (&rf.name).into(),
                (&rf.path).into(),
                state.into(),
                rf.frame.o.x.into(),
                rf.frame.o.y.into(),
                file.into(),
            ]);
        }
        r.row(
            "另行附着 DWG / DXF",
            "按图纸单位换算后，以原点对齐载入",
            Jump::Command(Cmd::ImportRef),
        );
        r.table(sh);
        self.report(r)
    }
    pub fn layouts_report(&mut self) {
        let mut report = Report::new("布局", "展开正交视口或切换 PDF 页面，使用前请核对比例。");
        for (i, (name, _, n)) in self.s.layouts.iter().enumerate() {
            report.row(
                name,
                format!("{n} 条直接记录 · 点击在新页签打开"),
                Jump::Command(Cmd::ReadLayout(i)),
            )
        }
        if self.s.layouts.is_empty() {
            report.row("没有找到可用布局", "需从原始 DWG 或 DXF 读取", Jump::None)
        }
        self.report(report)
    }
    pub fn detach(&mut self, index: usize) -> Res<()> {
        let mut swap = vec![];
        for (j, s) in self.s.items.iter().enumerate() {
            if !s.suppressed && s.meta.reference.as_ref().is_some_and(|(i, _)| *i == index) {
                if self.uneditable(s) {
                    return Err("请先解锁该参照涉及的图层。".into());
                }
                let mut v = s.clone();
                v.suppressed = true;
                swap.push((j, v));
            }
        }
        self.apply_edit(swap, vec![])?;
        self.references_report();
        Ok(())
    }
    pub fn attach(&mut self, other: &Scene, index: Option<usize>) -> Res<usize> {
        if self.s.hash == other.hash {
            return Err("不能把原图自身作为参照。".into());
        }
        let (frame, prefix, parents) = if let Some(i) = index {
            let rf = self.s.references.get(i).ok_or("该参照已失效。")?;
            if rf.loaded.is_some() {
                return Err("该实例已经附着。".into());
            }
            let mut visible = rf.parent.parents.clone();
            if !visible.contains(&rf.parent.layer) {
                visible.push(rf.parent.layer);
            }
            (rf.frame, rf.parent.id.clone(), visible)
        } else {
            let k = match (self.scale().mm, other.unit().1) {
                (Some(a), Some(b)) => b / a,
                (None, None) => 1.,
                _ => return Err("两图缺少可对应的单位，请先校准。".into()),
            };
            let mut f = Frame::id();
            f.x = f.x * k;
            f.y = f.y * k;
            (f, format!("XREF-{}", self.s.items.len()), vec![])
        };
        let k = frame
            .similarity()
            .ok_or("该参照存在非等比或倾斜变换，暂不能可靠附着。")?;
        let tr = crate::edit::Transform::new(
            p(0., 0.),
            xy(frame.o),
            k.abs(),
            xy(frame.x).angle(),
            k < 0.,
        );
        let mut remap = vec![];
        for layer in &other.layers {
            remap.push(self.s.layer(
                &format!("{}|{}", other.name, layer.name),
                layer.color,
                layer.active(),
            ))
        }
        let mut add = vec![];
        let src = std::sync::Arc::new(other.src.clone());
        for s in other.items.iter().filter(|s| !s.suppressed) {
            let mut it = s.clone();
            tr.shape(&mut it)?;
            it.meta.layer = remap[it.meta.layer];
            for n in &mut it.meta.parents {
                *n = remap[*n]
            }
            it.meta.parents.extend_from_slice(&parents);
            it.meta.id = format!("{prefix}/{}", it.meta.id);
            it.meta.reference = index.map(|i| (i, src.clone()));
            if self.uneditable(&it) {
                return Err("参照的目标层已锁定。".into());
            }
            add.push(it)
        }
        let n = add.len();
        self.apply_edit(vec![], add)?;
        for (source, &k) in other.layers.iter().zip(&remap) {
            let l = &mut self.s.layers[k];
            l.source_locked = source.source_locked;
            l.source_off = source.source_off;
            l.source_frozen = source.source_frozen;
            l.frozen = source.frozen;
            l.on = source.on;
            if l.source_locked {
                self.studio.locked.insert(k);
            }
        }
        if other.missing > 0 {
            self.s.note(
                "外参含待复核代理",
                format!("{} · {} 项", other.name, other.missing),
            )
        }
        self.references_report();
        Ok(n)
    }
}
