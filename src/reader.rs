use crate::{geo::*, scene::*};
use acadrust::{
    CadDocument, Color, DwgReader, DxfReader, EntityType as E, Vector3 as V,
    entities::{ExtendedEntityData as X, hatch::BoundaryEdge as HE, mtext_format::parse_mtext},
};
use std::{collections::HashSet, f64::consts::TAU, fs, io::Cursor, path::Path, time::Instant};
pub type Res<T> = Result<T, String>;
pub fn sha(bytes: &[u8]) -> Res<String> {
    use windows_sys::Win32::Security::Cryptography::*;
    let mut out = [0u8; 32];
    if bytes.len() > u32::MAX as usize {
        return Err("文件超过长度限制".into());
    }
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            out.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err("系统无法校验文件内容。".into());
    }
    Ok(out.iter().map(|n| format!("{n:02x}")).collect())
}
pub fn open(path: &Path) -> Res<Scene> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if path.is_dir() || matches!(ext.as_str(), "json" | "jsonl") {
        return crate::parsed::open(path);
    }
    if ext == "typroj" {
        return crate::project::open(path, None, None, None);
    }
    if ext == "tyshare" {
        return crate::delivery::read_bundle(path);
    }
    if ext == "pdf" {
        return crate::pdf_io::open(path);
    }
    open_pinned(path, None)
}
pub fn open_pinned(path: &Path, expected: Option<&str>) -> Res<Scene> {
    open_snapshot(path, expected, false)
}
pub fn open_snapshot(path: &Path, expected: Option<&str>, keep_block_frames: bool) -> Res<Scene> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if !matches!(ext.as_str(), "dwg" | "dxf" | "bin" | "octet-stream") {
        return Err("请选择 DWG、DXF 或 DwgDirect 解析结果。".into());
    }
    let meta = fs::metadata(path).map_err(|e| format!("找不到图纸。{e}"))?;
    if meta.len() > 1024 * 1024 * 1024 {
        return Err("文件超过 1 GB，请先拆分图纸。".into());
    }
    let data = fs::read(path).map_err(|e| e.to_string())?;
    decode_snapshot(path, &ext, data, expected, None, keep_block_frames)
}
pub fn from_bytes(
    path: &Path,
    ext: &str,
    data: Vec<u8>,
    expected: Option<&str>,
    space: Option<&str>,
) -> Res<Scene> {
    decode_snapshot(path, ext, data, expected, space, false)
}
fn decode_snapshot(
    path: &Path,
    ext: &str,
    data: Vec<u8>,
    expected: Option<&str>,
    space: Option<&str>,
    keep_block_frames: bool,
) -> Res<Scene> {
    let t = Instant::now();
    let ext = if matches!(ext, "bin" | "octet-stream") {
        if data.len() >= 6 && data.starts_with(b"AC") && data[2..6].iter().all(u8::is_ascii_digit) {
            "dwg"
        } else {
            let header = &data[..data.len().min(16384)];
            let is_dxf = header.starts_with(b"AutoCAD Binary DXF")
                || (header.windows(7).any(|s| s == b"SECTION")
                    && header
                        .split(|&c| c == b'\n')
                        .take(40)
                        .any(|line| line.trim_ascii() == b"0"));
            if !is_dxf {
                return Err("该附件没有识别出 DWG 或 DXF 文件头，请确认文件用途。".into());
            }
            "dxf"
        }
    } else {
        ext
    };
    if data.len() < 16 || (ext == "dwg" && !data.starts_with(b"AC")) {
        return Err("图纸文件头无效或数据不完整。".into());
    }
    let hash = sha(&data)?;
    if expected.is_some_and(|digest| digest != hash) {
        return Err("图纸指纹已改变，已拒绝读取。请重新打开原图并复制 MCP 配置。".into());
    }
    let out = if ext == "dwg" {
        DwgReader::from_stream(Cursor::new(data)).read_with_stats()
    } else {
        DxfReader::from_reader(Cursor::new(data)).and_then(|r| r.read_with_stats())
    }
    .map_err(|e| format!("无法解码这张图纸。{e}"))?;
    let d = &out.document;
    let mut s = Scene {
        src: path.to_path_buf(),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        hash,
        version: out.stats.source_version.clone(),
        unit_code: d.header.insertion_units,
        code_page: d.header.code_page.clone(),
        raw: d.entities().count(),
        read_ms: t.elapsed().as_secs_f64() * 1000.,
        ..Scene::default()
    };
    s.model.sampling.set_unit(s.unit().1);
    s.model.requested = space.is_none()
        && (d.entities().any(crate::spatial_input::spatial_entity)
            || d.block_records.iter().any(|b| b.base_point.z.abs() > 1e-9));
    if out.stats.skipped_source_records > 0 || out.stats.recovered_errors > 0 {
        s.note(
            "读取时有跳过或恢复的记录",
            format!(
                "跳过 {}，恢复 {}",
                out.stats.skipped_source_records, out.stats.recovered_errors
            ),
        );
    }
    for diag in out.stats.diagnostics.iter().take(60) {
        s.note("文件结构提示", format!("{}  {}", diag.code, diag.message));
    }
    for style in d.text_styles.iter() {
        let short = |s: &str| {
            s.rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .chars()
                .take(255)
                .collect::<String>()
        };
        let main = short(&style.font_file);
        let large = short(&style.big_font_file);
        let family = font_family(style);
        s.fonts.push((style.name.clone(), main, large, family));
    }
    for l in d.layers.iter() {
        let idx = s.layer(
            &l.name,
            ink(l.color, 0xffffff, 0xffffff),
            !l.is_off() && !l.is_frozen(),
        );
        let row = &mut s.layers[idx];
        row.source_off = l.is_off();
        row.source_frozen = l.is_frozen();
        row.frozen = l.is_frozen();
        row.on = !l.is_off();
        row.source_locked = l.is_locked();
    }
    for entity in d.entities() {
        if proxy_name(entity).is_some() {
            s.proxy += 1;
        }
    }
    for b in d.block_records.iter().filter(|b| b.is_paper_space()) {
        let title = if let Some(acadrust::objects::ObjectType::Layout(l)) = d.objects.get(&b.layout)
        {
            l.name.clone()
        } else {
            b.name.clone()
        };
        s.layouts
            .push((title, b.name.clone(), b.entity_handles.len()));
    }
    s.layouts.sort_by(|a, b| a.0.cmp(&b.0));
    let model = d
        .block_records
        .iter()
        .find(|b| space.map_or_else(|| b.is_model_space(), |name| name == b.name))
        .ok_or("未找到指定图纸空间。")?;
    if let Some(name) = space {
        s.name = format!(
            "{} · {}",
            s.name,
            s.layouts
                .iter()
                .find(|x| x.1 == name)
                .map(|x| x.0.as_str())
                .unwrap_or(name)
        );
        s.space = Some(name.into());
        s.source_hash = Some(s.hash.clone());
        s.hash = sha(format!("{}|layout|{}", s.hash, name).as_bytes())?;
        s.unit_code = 0;
        s.note(
            "布局处于纸空间，请校准所量视口比例",
            "不同视口可能采用不同的比例，不能将纸面长度直接用于施工。".into(),
        );
    }
    let mut ctx = Build {
        d,
        s: &mut s,
        stack: HashSet::new(),
        visits: 0,
    };
    ctx.walk(
        model,
        Frame::id(),
        &Meta {
            color: 0xffffff,
            ..Meta::default()
        },
        true,
    )?;
    if space.is_some() {
        crate::clip::viewport_model(d, model, &mut s)?
    }
    if s.model.requested && space.is_none() {
        crate::spatial_input::compile(out.document, &mut s);
    } else {
        // Purely planar geometry does not need a duplicate mesh. An export
        // still needs the per-occurrence transforms of its 2D blocks.
        let raw = std::mem::take(&mut s.model);
        if keep_block_frames && space.is_none() {
            s.model.placements = raw.placements;
            s.model.placement_limit = raw.placement_limit;
            s.model.sampling.set_unit(s.unit().1);
        }
    }
    if s.raw > 0 && s.items.is_empty() && !s.model.has_geometry() {
        s.note("模型空间没有可显示的图元", String::new());
    }
    s.finish();
    s.ms = t.elapsed().as_secs_f64() * 1000.;
    Ok(s)
}
pub fn model_scene(doc: &CadDocument) -> Res<Scene> {
    let mut scene = Scene::default();
    scene.code_page = doc.header.code_page.clone();
    scene.unit_code = doc.header.insertion_units;
    scene.model.sampling.set_unit(scene.unit().1);
    for l in doc.layers.iter() {
        let idx = scene.layer(
            &l.name,
            ink(l.color, 0xffffff, 0xffffff),
            !l.is_off() && !l.is_frozen(),
        );
        let row = &mut scene.layers[idx];
        row.source_off = l.is_off();
        row.source_frozen = l.is_frozen();
        row.frozen = l.is_frozen();
        row.on = !l.is_off();
        row.source_locked = l.is_locked();
    }
    let model = doc
        .block_records
        .iter()
        .find(|b| b.is_model_space())
        .ok_or("未找到模型空间。")?;
    let mut ctx = Build {
        d: doc,
        s: &mut scene,
        stack: HashSet::new(),
        visits: 0,
    };
    ctx.walk(
        model,
        Frame::id(),
        &Meta {
            color: 0xffffff,
            ..Meta::default()
        },
        true,
    )?;
    scene.finish();
    Ok(scene)
}
pub fn ink(c: Color, layer: u32, block: u32) -> u32 {
    match c {
        Color::ByBlock => block,
        Color::ByLayer | Color::None => layer,
        Color::Index(7) => 0xffffff,
        _ => c
            .rgb()
            .map(|(r, g, b)| ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
            .unwrap_or(layer),
    }
}
pub(crate) fn proxy_name(e: &E) -> Option<&str> {
    match e {
        E::Unknown(u) => Some(&u.dxf_name),
        E::Extended(ex) => match &ex.data {
            X::Arch(a) => Some(&a.dxf_name),
            X::RegisteredClass(c) => Some(&c.dxf_name),
            X::Proxy(p) => Some(&p.dxf_subclass),
            _ => None,
        },
        _ => None,
    }
}
pub fn handle(x: acadrust::Handle) -> String {
    format!("{:X}", x.value())
}
pub fn insert_frame(
    normal: V,
    angle: f64,
    scale: V,
    point: V,
    base: V,
    offset: Pt,
    ocs_position: bool,
) -> Frame {
    let a = Frame::basis(normal);
    let (sn, cs) = angle.sin_cos();
    let u = a.x * cs + a.y * sn;
    let v = a.y * cs - a.x * sn;
    let mut b = Frame {
        x: u * scale.x,
        y: v * scale.y,
        z: a.z * scale.z,
        o: V::ZERO,
    };
    b.o =
        if ocs_position { a.dir(point) } else { point } + u * offset.x + v * offset.y - b.dir(base);
    b
}
struct Build<'a> {
    d: &'a CadDocument,
    s: &'a mut Scene,
    stack: HashSet<u64>,
    visits: usize,
}
impl Build<'_> {
    fn walk(
        &mut self,
        block: &acadrust::tables::BlockRecord,
        f: Frame,
        parent: &Meta,
        model: bool,
    ) -> Res<()> {
        let key = block.handle.value();
        if self.stack.len() > 36 || !self.stack.insert(key) {
            self.s.note("嵌套块异常", parent.id.clone());
            return Ok(());
        }
        for &h in &block.entity_handles {
            self.visits += 1;
            if self.visits > 2_000_000 {
                return Err("图纸展开后过大，请分图后查看。".into());
            }
            let Some(e) = self.d.get_entity(h) else {
                self.s.note("找不到块成员", handle(h));
                continue;
            };
            let c = e.common();
            if c.invisible {
                continue;
            }
            let layer = if c.layer == "0" && !model {
                parent.layer
            } else {
                self.s.layer(&c.layer, 0xffffff, true)
            };
            let color = ink(c.color, self.s.layers[layer].color, parent.color);
            let mut m = Meta {
                id: if model {
                    handle(h)
                } else {
                    format!("{}/{}", parent.id, handle(h))
                },
                layer,
                color,
                parents: parent.parents.clone(),
                block: parent.block.clone(),
                proxy: String::new(),
                reference: None,
            };
            if let E::Insert(ins) = e {
                let Some(def) = self.d.block_records.get(&ins.block_name) else {
                    self.s
                        .note("找不到块定义", format!("#{}  {}", m.id, ins.block_name));
                    continue;
                };
                if def.flags.is_xref || def.flags.is_xref_overlay {
                    self.s.note("外部参照未加载", def.name.clone());
                }
                let cols = ins.column_count.max(1) as usize;
                let rows = ins.row_count.max(1) as usize;
                if rows * cols > 100_000 {
                    return Err("块阵列过大，请分图后查看。".into());
                }
                let source = m.id.clone();
                if rows > 1 || cols > 1 || ins.row_count == 0 || ins.column_count == 0 {
                    self.s.model.arrays.insert(h);
                }
                let clip = crate::spatial_instances::clipped(self.d, ins.common.xdictionary_handle);
                m.block = ins.block_name.clone();
                if !m.parents.contains(&layer) {
                    m.parents.push(layer);
                }
                for row in 0..rows {
                    for col in 0..cols {
                        self.s.inserts += 1;
                        m.id = crate::spatial_instances::cell_id(&source, row, col);
                        let b = insert_frame(
                            ins.normal,
                            ins.rotation,
                            vec3(ins.x_scale(), ins.y_scale(), ins.z_scale()),
                            ins.insert_point,
                            def.base_point,
                            p(
                                ins.column_spacing * col as f64,
                                ins.row_spacing * row as f64,
                            ),
                            true,
                        );
                        if def.flags.is_xref || def.flags.is_xref_overlay {
                            self.s.references.push(Reference {
                                name: def.name.clone(),
                                path: def.xref_path.clone(),
                                frame: f.then(b),
                                parent: m.clone(),
                                loaded: None,
                            });
                            continue;
                        }
                        let world = f.then(b);
                        self.s
                            .model
                            .place(&m, world, [row, col], [rows, cols], clip);
                        self.walk(def, world, &m, false)?;
                    }
                }
                for a in &ins.attributes {
                    if !a.flags.invisible && !a.common.invisible {
                        let mut am = m.clone();
                        am.id = format!("{source}/{}", handle(a.common.handle));
                        if a.common.layer != "0" {
                            am.layer = self.s.layer(&a.common.layer, 0xffffff, true);
                        }
                        self.s.push(text(
                            &am,
                            "ATTRIB",
                            f.then(Frame::basis(a.normal)),
                            a.insertion_point,
                            a.height,
                            a.rotation,
                            a.width_factor,
                            &a.value,
                            0,
                            0,
                        ))?;
                    }
                }
                continue;
            }
            if self.s.model.requested {
                crate::spatial_input::add_thickness(&mut self.s.model, e, &m, f);
            }
            if self.s.model.requested && crate::spatial_input::dedicated(e) {
                crate::spatial_input::retain_instance(&mut self.s.model, e, &m, f);
            }
            if let E::Ole2Frame(ole) = e {
                let a = ole.upper_left_corner;
                let c = ole.lower_right_corner;
                let quad = [vec3(a.x, c.y, a.z), c, vec3(c.x, a.y, c.z), a].map(|pt| xy(f.at(pt)));
                let preview = if self.s.image_bytes < 256 * 1024 * 1024 {
                    crate::raster::ole(ole)
                } else {
                    None
                };
                if preview.is_none() {
                    self.s.note(
                        "嵌入对象缺少可用的位图预览",
                        format!("#{}  {}", m.id, ole.source_application),
                    );
                }
                self.s.push(crate::raster::shape(
                    &m,
                    "OLE2FRAME",
                    quad,
                    preview,
                    ole.source_application.clone(),
                ))?;
                continue;
            }
            if let E::RasterImage(img) = e {
                let points = img.corners().map(|pt| xy(f.at(pt)));
                let name = img
                    .file_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                self.s.note(
                    "存在外链图片，可手动指定文件",
                    format!("#{}  {}", m.id, name),
                );
                if img.clipping_enabled {
                    self.s.note("影像裁剪边界未还原", format!("#{}", m.id));
                }
                self.s
                    .push(crate::raster::shape(&m, "IMAGE", points, None, name))?;
                continue;
            }
            if let Some(name) = proxy_name(e) {
                m.proxy = if name.is_empty() {
                    "代理对象".into()
                } else {
                    name.into()
                };
                let cache = crate::t3_primitives::graphics(e);
                crate::proxy::display(self.s, &m, f, cache.as_deref())?;
                continue;
            }
            match entity(e, &m, f) {
                Some(mut item) => {
                    if let E::Hatch(h) = e {
                        if let Err(why) = crate::quantity::apply_style(&mut item, h.style as u8) {
                            item.hatch_uncertain = true;
                            item.approx = true;
                            item.filled = false;
                            item.hatch = None;
                            self.s
                                .note("填充孤岛无法判定，保留轮廓", format!("#{}  {}", m.id, why));
                        }
                    }
                    if let Some(label) = item.label.as_mut() {
                        let style = match e {
                            E::Text(a) => Some(&a.style),
                            E::MText(a) => Some(&a.style),
                            _ => None,
                        };
                        if let Some(style) = style.and_then(|name| self.d.text_styles.get(name)) {
                            label.family = font_family(style);
                        }
                    }
                    if let E::LwPolyline(poly) = e {
                        let width = poly
                            .vertices
                            .iter()
                            .map(|v| v.start_width.max(v.end_width))
                            .fold(poly.constant_width, f64::max);
                        item.stroke = width.abs() * xy(f.x).len();
                    }
                    self.s.push(item)?
                }
                None if matches!(
                    e,
                    E::Block(_) | E::BlockEnd(_) | E::Seqend(_) | E::Viewport(_)
                ) => {}
                None if c.graphic_data.is_some() => {
                    m.proxy = e.as_entity().entity_type().to_owned();
                    let cache = crate::t3_primitives::graphics(e);
                    crate::proxy::display(self.s, &m, f, cache.as_deref())?;
                }
                None if self.s.model.requested && crate::spatial_input::dedicated(e) => {}
                None => self.s.note(
                    &format!("未绘制 {}", e.as_entity().entity_type()),
                    format!("#{}", m.id),
                ),
            }
        }
        self.stack.remove(&key);
        Ok(())
    }
}
pub fn clean(s: &str) -> String {
    let bare = if s.contains('\\') || s.contains('{') {
        parse_mtext(s, true).to_plain_text()
    } else {
        s.into()
    };
    bare.replace("%%d", "°")
        .replace("%%D", "°")
        .replace("%%c", "Ø")
        .replace("%%C", "Ø")
        .replace("%%p", "±")
        .replace("%%P", "±")
        .replace('\0', "")
        .trim()
        .to_owned()
}
pub fn text(
    m: &Meta,
    kind: &str,
    f: Frame,
    o: V,
    height: f64,
    angle: f64,
    width: f64,
    value: &str,
    align: i8,
    valign: i8,
) -> Shape {
    let (sn, cs) = angle.sin_cos();
    let u = xy(f.x * cs + f.y * sn);
    let v = xy(f.y * cs - f.x * sn);
    let size = (v.len() * height).abs().min(1e10);
    Shape::text(
        m,
        kind,
        Label {
            family: String::new(),
            value: clean(value),
            origin: f.pt(o),
            angle: u.angle(),
            size,
            width: (width * u.len() / v.len().max(1e-12))
                .abs()
                .clamp(0.05, 20.),
            align,
            valign,
        },
    )
}
pub fn poly(m: &Meta, kind: &str, f: Frame, knots: Vec<(V, f64)>, closed: bool) -> Shape {
    if let Some(sc) = f.similarity() {
        return Shape::path(
            m,
            kind,
            Track {
                closed,
                knots: knots
                    .iter()
                    .map(|(v, b)| Knot {
                        pt: f.pt(*v),
                        bulge: b * sc.signum(),
                    })
                    .collect(),
            },
        );
    }
    let mut ps = Vec::new();
    let mut anchors = Vec::new();
    for (i, &(a, bulge)) in knots.iter().enumerate() {
        ps.push(f.pt(a));
        anchors.push(("端点".into(), f.pt(a)));
        if (closed || i + 1 < knots.len())
            && let Some(arc) = Arc2::between(xy(a), xy(knots[(i + 1) % knots.len()].0), bulge)
        {
            let n = arc.steps(arc.r * 1e-5);
            for j in 1..n {
                let q = arc.at(j as f64 / n as f64);
                ps.push(f.pt(vec3(q.x, q.y, a.z)))
            }
        }
    }
    let mut s = Shape::path(m, kind, Track::new(ps, closed));
    s.anchors = anchors;
    s.approx = true;
    s
}
pub fn round(m: &Meta, kind: &str, f: Frame, c: V, r: f64, start: f64, sweep: f64) -> Shape {
    Shape::ellipse(m, kind, f.pt(c), xy(f.x * r), xy(f.y * r), start, sweep)
}
/// acadrust stores clockwise hatch edges with mirrored angles: a clockwise edge
/// from 90° to 270° is stored as 270° and 90°, so its geometry starts at
/// `-start_angle`. Counter-clockwise edges keep the stored angles.
fn hatch_edge_angles(start: f64, end: f64, counter_clockwise: bool) -> (f64, f64) {
    if counter_clockwise {
        (start, end)
    } else {
        (-start, -end)
    }
}
// An explicit full turn and a coincident pair are different in a HATCH.
// Do not turn short arcs at a large radius into a drawing-sized disk.
fn hatch_arc(start: f64, end: f64, ccw: bool) -> Option<(f64, f64)> {
    let (a, b) = hatch_edge_angles(start, end, ccw);
    let sign = if ccw { 1. } else { -1. };
    let delta = (b - a) * sign;
    if !delta.is_finite() || delta == 0. {
        return None;
    }
    let span = delta.rem_euclid(TAU);
    // A negative delta just above -TAU is a short edge across the seam.
    let span = if span == 0. || (delta >= TAU && span <= 1e-11) {
        TAU
    } else {
        span
    };
    Some((a, sign * span))
}
pub fn sweep(a: f64, b: f64, ccw: bool) -> f64 {
    let sign = if ccw { 1. } else { -1. };
    let diff = ((b - a) * sign).rem_euclid(TAU);
    sign * if diff < 1e-11 { TAU } else { diff }
}
pub(crate) fn entity(e: &E, m: &Meta, f: Frame) -> Option<Shape> {
    let pos = |v: V| f.pt(v);
    Some(match e {
        E::Line(l) => Shape::path(m, "LINE", Track::line(pos(l.start), pos(l.end))),
        E::Point(a) => Shape::path(m, "POINT", Track::new(vec![pos(a.location)], false)),
        E::Arc(a) => round(
            m,
            "ARC",
            f.then(Frame::basis(a.normal)),
            a.center,
            a.radius,
            a.start_angle,
            a.sweep_angle(),
        ),
        E::Circle(a) => round(
            m,
            "CIRCLE",
            f.then(Frame::basis(a.normal)),
            a.center,
            a.radius,
            0.,
            TAU,
        ),
        E::Ellipse(a) => {
            let v = cross(unit(a.normal), a.major_axis) * a.minor_axis_ratio;
            Shape::ellipse(
                m,
                "ELLIPSE",
                f.pt(a.center),
                xy(f.dir(a.major_axis)),
                xy(f.dir(v)),
                a.start_parameter,
                sweep(a.start_parameter, a.end_parameter, true),
            )
        }
        E::LwPolyline(a) => poly(
            m,
            "LWPOLYLINE",
            f.then(Frame::basis(a.normal)),
            a.vertices
                .iter()
                .map(|v| (vec3(v.location.x, v.location.y, a.elevation), v.bulge))
                .collect(),
            a.is_closed,
        ),
        E::Polyline2D(a) => poly(
            m,
            "POLYLINE",
            f.then(Frame::basis(a.normal)),
            a.vertices
                .iter()
                .map(|v| (vec3(v.location.x, v.location.y, a.elevation), v.bulge))
                .collect(),
            a.is_closed(),
        ),
        E::Polyline3D(a) => Shape::path(
            m,
            "POLYLINE3D",
            Track::new(
                a.vertices.iter().map(|v| pos(v.position)).collect(),
                a.is_closed(),
            ),
        ),
        E::Polyline(a) => Shape::path(
            m,
            "POLYLINE",
            Track::new(
                a.vertices.iter().map(|v| pos(v.location)).collect(),
                a.is_closed(),
            ),
        ),
        E::Solid(a) => {
            let b = f.then(Frame::basis(a.normal));
            let mut s = Shape::path(
                m,
                "SOLID",
                Track::new(
                    [
                        a.first_corner,
                        a.second_corner,
                        a.fourth_corner,
                        a.third_corner,
                    ]
                    .map(|v| b.pt(v))
                    .to_vec(),
                    true,
                ),
            );
            s.filled = true;
            s
        }
        E::Face3D(a) => Shape::path(
            m,
            "3DFACE",
            Track::new(
                [
                    a.first_corner,
                    a.second_corner,
                    a.third_corner,
                    a.fourth_corner,
                ]
                .map(pos)
                .to_vec(),
                true,
            ),
        ),
        E::Text(a) => {
            use acadrust::entities::text::{
                TextHorizontalAlignment as H, TextVerticalAlignment as A,
            };
            let al = match a.horizontal_alignment {
                H::Center | H::Middle => 1,
                H::Right => 2,
                _ => 0,
            };
            let va = match a.vertical_alignment {
                A::Middle => 1,
                A::Top => 2,
                _ => 0,
            };
            let b = f.then(Frame::basis(a.normal));
            let mut s = text(
                m,
                "TEXT",
                b,
                if al + va > 0 {
                    a.alignment_point.unwrap_or(a.insertion_point)
                } else {
                    a.insertion_point
                },
                a.height,
                a.rotation,
                a.width_factor,
                &a.value,
                al,
                va,
            );
            s.anchors[0].1 = b.pt(a.insertion_point);
            s
        }
        E::MText(a) => {
            let alignment = a.attachment_point as i8 - 1;
            text(
                m,
                "MTEXT",
                f,
                a.insertion_point,
                a.height,
                a.rotation,
                1.,
                &a.value,
                alignment % 3,
                2 - alignment / 3,
            )
        }
        E::Dimension(a) => {
            let b = a.base();
            let measure = a.measurement();
            let raw = b.user_text.as_deref().unwrap_or(&b.text);
            let value = if raw.is_empty() || raw == "<>" {
                crate::measure::num(measure)
            } else {
                raw.replace("<>", &crate::measure::num(measure))
            };
            let mut s = text(
                m,
                "DIMENSION",
                f.then(Frame::basis(b.normal)),
                b.text_middle_point,
                if measure.abs() > 2. {
                    (measure.abs() * 0.045).clamp(30., 220.)
                } else {
                    2.5
                },
                b.text_rotation,
                1.,
                &value,
                1,
                1,
            );
            s.actual = Some(measure);
            s
        }
        E::AttributeEntity(a) if !a.flags.invisible => text(
            m,
            "ATTRIB",
            f.then(Frame::basis(a.normal)),
            a.insertion_point,
            a.height,
            a.rotation,
            a.width_factor,
            &a.value,
            0,
            0,
        ),
        E::Spline(a) => {
            let mut s = Shape::path(
                m,
                "SPLINE",
                Track::new(
                    spline(
                        &a.control_points,
                        &a.knots,
                        &a.weights,
                        a.degree,
                        &a.fit_points,
                    )
                    .into_iter()
                    .map(pos)
                    .collect(),
                    a.flags.closed,
                ),
            );
            s.approx = true;
            s
        }
        E::Hatch(a) => {
            let b = f.then(Frame::basis(a.normal));
            let z = a.elevation;
            let mut s = Shape::new(m, "HATCH");
            s.filled = a.is_solid;
            if !a.is_solid
                && let Some(line) = a.pattern.lines.first()
            {
                let v = xy(b.dir(vec3(line.angle.cos(), line.angle.sin(), 0.)));
                let off = xy(b.dir(vec3(line.offset.x, line.offset.y, 0.)));
                let spacing = v.unit().cross(off).abs();
                if spacing > 1e-8 {
                    s.hatch = Some((v.angle(), spacing))
                }
            }
            for path in &a.paths {
                let before = s.paths.len();
                let mut k: Vec<Knot> = Vec::new();
                for e in &path.edges {
                    let v2 = |v: acadrust::Vector2| vec3(v.x, v.y, z);
                    let seg = match e {
                        HE::Line(l) => Track::line(b.pt(v2(l.start)), b.pt(v2(l.end))),
                        HE::Polyline(l) => {
                            let sh = poly(
                                m,
                                "HATCH",
                                b,
                                l.vertices
                                    .iter()
                                    .map(|v| (vec3(v.x, v.y, z), v.z))
                                    .collect(),
                                l.is_closed,
                            );
                            s.approx |= sh.approx;
                            s.paths.extend(sh.paths);
                            continue;
                        }
                        HE::CircularArc(l) => {
                            let Some((start, span)) =
                                hatch_arc(l.start_angle, l.end_angle, l.counter_clockwise)
                                    .filter(|_| l.radius.is_finite() && l.radius > 0.)
                            else {
                                s.hatch_uncertain = true;
                                continue;
                            };
                            let mut arc = round(m, "HATCH", b, v2(l.center), l.radius, start, span);
                            s.approx |= arc.approx;
                            arc.paths.remove(0)
                        }
                        HE::EllipticArc(l) => {
                            s.approx = true;
                            let u = vec3(l.major_axis_endpoint.x, l.major_axis_endpoint.y, 0.);
                            let v = vec3(-u.y, u.x, 0.) * l.minor_axis_ratio;
                            let Some((start, span)) =
                                hatch_arc(l.start_angle, l.end_angle, l.counter_clockwise).filter(
                                    |_| {
                                        l.minor_axis_ratio.is_finite()
                                            && l.minor_axis_ratio > 0.
                                            && xy(u).valid()
                                            && xy(u).len() > 0.
                                    },
                                )
                            else {
                                s.hatch_uncertain = true;
                                continue;
                            };
                            Shape::ellipse(
                                m,
                                "HATCH",
                                b.pt(v2(l.center)),
                                xy(b.dir(u)),
                                xy(b.dir(v)),
                                start,
                                span,
                            )
                            .paths
                            .remove(0)
                        }
                        HE::Spline(l) => {
                            s.approx = true;
                            Track::new(
                                spline(
                                    &l.control_points
                                        .iter()
                                        .map(|v| vec3(v.x, v.y, z))
                                        .collect::<Vec<_>>(),
                                    &l.knots,
                                    &[],
                                    l.degree,
                                    &[],
                                )
                                .into_iter()
                                .map(|v| b.pt(v))
                                .collect(),
                                false,
                            )
                        }
                    };
                    if seg.knots.len() < 2 {
                        s.hatch_uncertain = true;
                    }
                    if seg.closed {
                        s.paths.push(seg);
                        continue;
                    }
                    if let (Some(prev), Some(next)) = (k.last(), seg.knots.first()) {
                        let gap = prev.pt.dist(next.pt);
                        if gap < 1e-6 {
                            s.approx |= gap > 1e-10;
                            k.pop();
                        } else {
                            if k.len() > 1 {
                                s.paths.push(Track {
                                    knots: std::mem::take(&mut k),
                                    closed: false,
                                });
                            }
                            s.approx = true;
                            k.clear();
                        }
                    }
                    k.extend(seg.knots);
                }
                if k.len() > 1 {
                    let gap = k[0].pt.dist(k.last().unwrap().pt);
                    let closed = gap < 1e-5;
                    s.approx |= gap > 1e-10;
                    if closed {
                        k.pop();
                    }
                    s.paths.push(Track { knots: k, closed })
                } else if !k.is_empty() {
                    s.hatch_uncertain = true;
                }
                // A source boundary must yield exactly one usable ring. Otherwise
                // a missing inner boundary can silently inflate the reported area.
                if s.paths.len() != before + 1 || s.paths[before].knots.len() < 2 {
                    s.hatch_uncertain = true;
                }
            }
            s
        }
        E::Leader(a) => Shape::path(
            m,
            "LEADER",
            Track::new(a.vertices.iter().copied().map(pos).collect(), false),
        ),
        _ => return None,
    })
}
pub fn spline(cp: &[V], knots: &[f64], weights: &[f64], degree: i32, fit: &[V]) -> Vec<V> {
    let d = degree.clamp(1, 24) as usize;
    let n = cp.len();
    if n <= d || knots.len() < n + d + 1 || knots[n] <= knots[d] {
        return if fit.len() >= 2 {
            fit.to_vec()
        } else {
            cp.to_vec()
        };
    }
    let steps = (n.saturating_mul(10)).clamp(36, 3000);
    let mut out = Vec::with_capacity(steps + 1);
    let mut span = d;
    for i in 0..=steps {
        let t = knots[d] + (knots[n] - knots[d]) * i as f64 / steps as f64;
        while span + 1 < n && t >= knots[span + 1] {
            span += 1
        }
        let mut a = Vec::with_capacity(d + 1);
        for j in span - d..=span {
            let w = weights.get(j).copied().unwrap_or(1.);
            a.push((cp[j] * w, w));
        }
        for r in 1..=d {
            for j in (r..=d).rev() {
                let k = span - d + j;
                let denom = knots[k + d + 1 - r] - knots[k];
                let alpha = if denom.abs() > 1e-14 {
                    (t - knots[k]) / denom
                } else {
                    0.
                };
                let (q, w) = a[j - 1];
                let (v, h) = a[j];
                a[j] = (q * (1. - alpha) + v * alpha, w * (1. - alpha) + h * alpha);
            }
        }
        if a[d].1.abs() > 1e-16 {
            out.push(a[d].0 * (1. / a[d].1))
        }
    }
    out
}

fn font_family(style: &acadrust::tables::TextStyle) -> String {
    if !style.true_type_font.trim().is_empty() {
        return style.true_type_font.trim().chars().take(128).collect();
    }
    let file = style
        .font_file
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    match file.as_str() {
        "simsun.ttf" | "simsun.ttc" => "SimSun".into(),
        "simhei.ttf" => "SimHei".into(),
        "simfang.ttf" => "FangSong".into(),
        "simkai.ttf" => "KaiTi".into(),
        "msyh.ttc" | "msyh.ttf" => "Microsoft YaHei".into(),
        "times.ttf" => "Times New Roman".into(),
        "arial.ttf" => "Arial".into(),
        a if a.ends_with(".ttf") || a.ends_with(".otf") || a.ends_with(".ttc") => {
            a[..a.len() - 4].chars().take(128).collect()
        }
        _ => String::new(),
    }
}
