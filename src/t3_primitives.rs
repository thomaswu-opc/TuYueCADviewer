//! Turn a checked display list into editable DWG primitives in the owning block's
//! coordinate system. Never interpret the private TCH data stream as graphics.
use crate::{
    geo::*,
    reader::Res,
    scene::{Meta, Shape, Track},
};
use acadrust::{
    Color, EntityType as E, LineWeight, Text, Vector2, Vector3 as V,
    entities::{
        EntityCommon, ExtendedEntityData as X,
        hatch::{BoundaryEdge, BoundaryPath, Hatch, PolylineEdge},
        proxy_graphics::{
            CheckedProxyGraphicRecord as R, CheckedProxyGraphics, ProxyGraphicCommand as C,
        },
    },
};
use std::{borrow::Cow, collections::BTreeSet, f64::consts::TAU};

const CACHE_LIMIT: usize = 32 * 1024 * 1024;
const OUT_OF_PLANE: &str = "缓存包含倾斜或非平面几何，需专业导出";
pub fn graphics(entity: &E) -> Option<Cow<'_, [u8]>> {
    if let Some(bytes) = entity
        .common()
        .graphic_data
        .as_deref()
        .filter(|b| !b.is_empty())
    {
        return Some(Cow::Borrowed(bytes));
    }
    if let E::Extended(ex) = entity
        && let X::Proxy(p) = &ex.data
    {
        let bits = p.graphics.bit_count as usize;
        if bits > 0 && bits % 8 == 0 && bits / 8 <= CACHE_LIMIT {
            // The library's proxy graphics field is distinct from its private
            // binary payload. Validate all chunks before joining.
            let mut at = 0usize;
            for (i, r) in p.graphics.records.iter().enumerate() {
                if r.sequence as usize != i
                    || r.bit_offset as usize != at
                    || r.bit_count as usize != r.data.len().checked_mul(8)?
                {
                    return None;
                }
                at = at.checked_add(r.bit_count as usize)?;
            }
            if at == bits {
                return Some(Cow::Owned(p.graphics.data()));
            }
        }
    }
    None
}
fn safe(v: V) -> bool {
    xy(v).valid() && v.z.abs() < 1e15
}
fn direction(v: V) -> bool {
    safe(v) && v.x.hypot(v.y).hypot(v.z) > 1e-12
}
fn horizontal(v: V) -> bool {
    safe(v) && xy(v).len() > 1e-12 && v.z.abs() <= xy(v).len() * 1e-9
}
fn plane(p: V, q: V) -> bool {
    (p.z - q.z).abs() <= 1e-8 + 1e-13 * p.z.abs().max(q.z.abs())
}
fn segment(shape: Shape, z: f64) -> Res<E> {
    if shape.approx || shape.radius.is_none() || shape.paths.len() != 1 || !z.is_finite() {
        return Err("圆弧发生非等比变换或退化，需专业导出".into());
    }
    let mut out = crate::cad_io::path_to_entity(&shape, &shape.paths[0])?;
    match &mut out {
        E::Circle(v) => v.center.z = z,
        E::Arc(v) => v.center.z = z,
        _ => return Err("圆弧未能保留原始曲率".into()),
    }
    Ok(out)
}
fn polygon(v: Vec<V>, g: Frame, closed: bool, fill: bool) -> Res<E> {
    if v.len() < 2 || v.len() > 100_000 {
        return Err("线列退化或超过 10 万个顶点".into());
    }
    let mut pts: Vec<_> = v.into_iter().map(|v| g.at(v)).collect();
    let first = pts[0];
    if pts.iter().any(|q| !safe(*q) || !plane(first, *q)) {
        return Err(OUT_OF_PLANE.into());
    }
    let repeat = xy(first).dist(xy(*pts.last().unwrap())) < 1e-10;
    if repeat {
        pts.pop();
    }
    let closed = closed || repeat;
    if pts.len() < 2 || closed && pts.len() < 3 {
        return Err("多段线顶点不足".into());
    }
    let track = Track::new(pts.into_iter().map(xy).collect(), closed);
    if edges(&track.knots, closed).any(|(a, b)| a.pt.dist(b) < 1e-12) {
        return Err("多段线有退化边".into());
    }
    if fill && closed {
        crate::topology::Loop::new(&track.knots)?;
        let verts = track
            .knots
            .iter()
            .map(|p| Vector2::new(p.pt.x, p.pt.y))
            .collect();
        let mut path = BoundaryPath::external();
        path.add_edge(BoundaryEdge::Polyline(PolylineEdge::new(verts, true)));
        let mut hatch = Hatch::solid().with_elevation(first.z);
        hatch.paths.push(path);
        return Ok(E::Hatch(Box::new(hatch)));
    }
    let mut out = crate::cad_io::path_to_entity(&Shape::default(), &track)?;
    match &mut out {
        E::Line(l) => {
            l.start.z = first.z;
            l.end.z = first.z;
        }
        E::LwPolyline(p) => p.elevation = first.z,
        _ => return Err("无法生成普通线段或多段线".into()),
    }
    Ok(out)
}
#[allow(clippy::too_many_arguments)]
fn literal(
    g: Frame,
    pos: V,
    normal: V,
    dir: V,
    h: f64,
    w: f64,
    angle: f64,
    flags: [bool; 5],
    text: &str,
) -> Res<E> {
    if !direction(normal) || !direction(dir) || !direction(cross(unit(normal), unit(dir))) {
        return Err("文字方向或法向无效".into());
    }
    let pos = g.at(pos);
    let u = g.dir(unit(dir));
    let v = g.dir(unit(cross(normal, dir)));
    if !safe(pos) || !horizontal(u) || !horizontal(v) {
        return Err(OUT_OF_PLANE.into());
    }
    let (x, y) = (xy(u), xy(v));
    if x.dot(y).abs() > 1e-9 * x.len() * y.len() || !angle.is_finite() || angle.abs() > 1.49 {
        return Err("文字变换含剪切或异常倾角".into());
    }
    let height = h * y.len();
    let width = w * x.len() / y.len();
    let value = text.trim_end_matches('\0');
    if !(1e-9..1e12).contains(&height)
        || !(1e-8..1e8).contains(&width)
        || value.trim().is_empty()
        || value.len() > 32_767
        || value.chars().any(|c| c.is_control())
        || value.contains('\u{fffd}')
    {
        return Err("文字内容、字高或宽度无法可靠保留".into());
    }
    if flags[2] {
        return Err("竖排文字需由专业软件处理".into());
    }
    let mut t = Text::with_value(value, pos)
        .with_rotation(x.angle())
        .with_height(height);
    t.width_factor = width;
    t.oblique_angle = angle;
    t.generation_flags =
        if flags[0] { 2 } else { 0 } | if flags[1] ^ (x.cross(y) < 0.) { 4 } else { 0 };
    Ok(E::Text(t))
}

// A lone frame matching the recorded extents can be an AutoCAD proxy
// placeholder. A real rectangular column can look the same, so refer it
// for professional export instead of silently producing a fake outline.
fn envelope_only(pieces: &[E], bounds: Bounds) -> bool {
    if !bounds.valid() || pieces.len() > 6 {
        return false;
    }
    let lo = bounds.lo;
    let hi = bounds.hi;
    let eps = 1e-8
        + 1e-13
            * [lo.x, lo.y, hi.x, hi.y]
                .into_iter()
                .map(f64::abs)
                .fold(0., f64::max);
    if hi.x - lo.x <= 2. * eps || hi.y - lo.y <= 2. * eps {
        return false;
    }
    let corner = |q: Pt| {
        [lo, p(hi.x, lo.y), hi, p(lo.x, hi.y)]
            .into_iter()
            .position(|v| q.dist(v) <= eps)
    };
    let mut edges = 0u8;
    let mut record = |a: Pt, b: Pt| {
        let (Some(i), Some(j)) = (corner(a), corner(b)) else {
            return false;
        };
        let bit = match (i.min(j), i.max(j)) {
            (0, 1) => 1,
            (1, 2) => 2,
            (2, 3) => 4,
            (0, 3) => 8,
            (0, 2) => 16,
            (1, 3) => 32,
            _ => return false,
        };
        edges |= bit;
        true
    };
    for piece in pieces {
        match piece {
            E::Line(l) => {
                if !record(xy(l.start), xy(l.end)) {
                    return false;
                }
            }
            E::LwPolyline(v) if (2..=6).contains(&v.vertices.len()) => {
                let n = v.vertices.len();
                for i in 0..n - 1 + usize::from(v.is_closed) {
                    let a = &v.vertices[i];
                    let b = &v.vertices[(i + 1) % n];
                    if a.bulge != 0.
                        || !record(p(a.location.x, a.location.y), p(b.location.x, b.location.y))
                    {
                        return false;
                    }
                }
            }
            _ => return false,
        }
    }
    edges & 15 == 15
}
pub struct Breakdown {
    pub pieces: Vec<E>,
    pub warnings: BTreeSet<&'static str>,
}
pub fn explode(src: &E, raw: &[u8], codepage: &str, class: &str, cpp: &str) -> Res<Breakdown> {
    if raw.len() > CACHE_LIMIT || raw.len() < 8 {
        return Err("缓存不完整或超过 32 MiB".into());
    }
    if u32::from_le_bytes(raw[4..8].try_into().unwrap()) > 100_000 {
        return Err("单个缓存超过 10 万条记录".into());
    }
    let stream =
        CheckedProxyGraphics::decode_checked(raw).map_err(|e| format!("缓存记录不完整：{e}"))?;
    let mut frames = vec![Frame::id()];
    let c = src.common();
    let (mut color, mut weight, mut lt_scale) = (c.color, c.line_weight, c.linetype_scale);
    let mut fill = false;
    let mut pieces = Vec::new();
    let mut warnings = BTreeSet::new();
    let meta = Meta::default();
    let mut nodes = 0usize;
    let mut extents = Bounds::default();
    for r in stream.records {
        let g = *frames.last().unwrap();
        let mut e = match r {
            R::FillOff => {
                fill = false;
                continue;
            }
            R::UnicodeText(t) => literal(
                g,
                t.position,
                t.normal,
                t.direction,
                t.height,
                t.width_factor,
                t.oblique_angle,
                [false; 5],
                &t.text,
            )?,
            R::Unknown {
                record_type: 34,
                data,
            } if data == [0; 8] => {
                warnings.insert("记录 34 的空控制信息未应用");
                continue;
            }
            R::Unknown { record_type, .. } => {
                return Err(format!("不支持的缓存记录 {record_type}"));
            }
            R::Command(cmd) => match cmd {
                C::Extents([a, b]) => {
                    for x in [a.x, b.x] {
                        for y in [a.y, b.y] {
                            for z in [a.z, b.z] {
                                let q = g.at(vec3(x, y, z));
                                if !safe(q) {
                                    return Err("无效的缓存范围".into());
                                }
                                extents.extend(xy(q));
                            }
                        }
                    }
                    continue;
                }
                C::SelectionMarker(_) => continue,
                C::Compatibility51Zero => {
                    warnings.insert("记录 51 控制信息未应用");
                    continue;
                }
                C::ColorIndex(i) if i <= 256 => {
                    color = Color::from_index(i as i16);
                    continue;
                }
                C::EncodedColor(n) => {
                    color = match n >> 24 {
                        0xc0 => Color::ByLayer,
                        0xc1 => Color::ByBlock,
                        0xc2 => Color::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8),
                        0xc3 if n & 0xffff <= 256 => Color::from_index((n & 0xffff) as i16),
                        _ => return Err("未识别颜色数据".into()),
                    };
                    continue;
                }
                C::LayerIndex(_) => {
                    warnings.insert("局部图层索引未解析，沿用源图层");
                    continue;
                }
                C::LineTypeIndex(_) => {
                    warnings.insert("局部线型索引未解析，沿用源线型");
                    continue;
                }
                C::LineWeight(w) if (-3..=211).contains(&w) => {
                    weight = LineWeight::from_value(w as i16);
                    continue;
                }
                C::LineTypeScale(v) if (1e-12..1e12).contains(&v) => {
                    lt_scale = v;
                    continue;
                }
                C::Thickness(v) if v.abs() < 1e-12 => continue,
                C::Fill(b) => {
                    fill = b;
                    continue;
                }
                C::PushTransform(a) => {
                    if frames.len() > 128
                        || a.iter().any(|v| !v.is_finite())
                        || (a[15] - 1.).abs() > 1e-9
                        || (a[3].abs() + a[7].abs() + a[11].abs() > 1e-10
                            && a[12].abs() + a[13].abs() + a[14].abs() > 1e-10)
                    {
                        return Err("矩阵不是受支持的仿射变换".into());
                    }
                    let local = crate::proxy::proxy_matrix(a);
                    let next = g.then(local);
                    if !safe(next.o) || !safe(next.x) || !safe(next.y) || !safe(next.z) {
                        return Err("矩阵超出范围".into());
                    }
                    frames.push(next);
                    continue;
                }
                C::PopTransform => {
                    if frames.len() < 2 {
                        return Err("矩阵出栈不平衡".into());
                    }
                    frames.pop();
                    continue;
                }
                C::Polyline(v) | C::PolylineWithNormal { vertices: v, .. } => {
                    polygon(v, g, false, fill)?
                }
                C::Polygon(v) => polygon(v, g, true, fill)?,
                C::Circle {
                    center,
                    radius,
                    normal,
                } => {
                    if !direction(normal) {
                        return Err("圆法向无效".into());
                    }
                    let mut plane = g.then(Frame::basis(normal));
                    plane.o = g.at(center);
                    if !horizontal(plane.x)
                        || !horizontal(plane.y)
                        || !safe(plane.o)
                        || !(1e-10..1e14).contains(&radius)
                    {
                        return Err(OUT_OF_PLANE.into());
                    }
                    segment(
                        crate::reader::round(&meta, "CIRCLE", plane, V::ZERO, radius, 0., TAU),
                        plane.o.z,
                    )?
                }
                C::CircularArc {
                    center,
                    radius,
                    normal,
                    start_direction,
                    sweep_angle,
                    arc_type: 0,
                } => {
                    if !direction(normal)
                        || !direction(start_direction)
                        || !direction(cross(unit(normal), unit(start_direction)))
                    {
                        return Err("弧方向或法向无效".into());
                    }
                    let center = g.at(center);
                    let u = g.dir(unit(start_direction) * radius);
                    let v = g.dir(unit(cross(normal, start_direction)) * radius);
                    if !safe(center)
                        || !horizontal(u)
                        || !horizontal(v)
                        || !(1e-10..1e14).contains(&radius)
                        || !(1e-11..TAU - 1e-10).contains(&sweep_angle.abs())
                    {
                        return Err("弧参数或投影不适合平面转换".into());
                    }
                    segment(
                        Shape::ellipse(&meta, "ARC", xy(center), xy(u), xy(v), 0., sweep_angle),
                        center.z,
                    )?
                }
                C::Circle3([a, b, d])
                | C::CircularArc3 {
                    points: [a, b, d],
                    arc_type: 0,
                } => {
                    let p = g.at(a);
                    let q = g.at(b);
                    let r = g.at(d);
                    if !safe(p) || !safe(q) || !safe(r) || !plane(p, q) || !plane(p, r) {
                        return Err(OUT_OF_PLANE.into());
                    }
                    let full = matches!(cmd, C::Circle3(_));
                    let sh = crate::proxy::circle3(&meta, g, a, b, d, full).ok_or("三点弧退化")?;
                    segment(sh, p.z)?
                }
                C::StyledUnicodeText(t) => {
                    if t.text_flags[3]
                        || t.text_flags[4]
                        || t.bold
                        || t.italic
                        || !t.font_file.is_empty()
                        || !t.big_font_file.is_empty()
                        || !t.family.is_empty()
                        || (t.tracking - 1.).abs() > 1e-8
                    {
                        warnings.insert("文字保留内容，字体及装饰需核对");
                    }
                    literal(
                        g,
                        t.position,
                        t.normal,
                        t.direction,
                        t.height,
                        t.width_factor,
                        t.oblique_angle,
                        t.text_flags,
                        &t.text,
                    )?
                }
                C::LegacyText(t) => {
                    let (text, uncertain) = crate::proxy::legacy_text(&t.text, codepage);
                    if uncertain {
                        return Err("旧版代理文字代码页无法确定".into());
                    }
                    let flags = if let Some(st) = t.styling {
                        warnings.insert("旧式文字字体及装饰需核对");
                        st.text_flags
                    } else {
                        [false; 5]
                    };
                    literal(
                        g,
                        t.position,
                        t.normal,
                        t.direction,
                        t.height,
                        t.width_factor,
                        t.oblique_angle,
                        flags,
                        &text,
                    )?
                }
                other => return Err(format!("无法无遗漏展开缓存类型 {}", other.record_type())),
            },
        };
        if let E::Text(t) = &e {
            let s = t
                .value
                .trim()
                .split(['(', '（'])
                .next()
                .unwrap_or("")
                .trim();
            if s.eq_ignore_ascii_case(class)
                || !cpp.is_empty() && s.eq_ignore_ascii_case(cpp)
                || s.eq_ignore_ascii_case("ACAD_PROXY_ENTITY")
            {
                return Err("只有代理类名或占位标识，需专业导出".into());
            }
        }
        nodes += match &e {
            E::LwPolyline(p) => p.vertices.len(),
            E::Hatch(h) => h
                .paths
                .iter()
                .flat_map(|p| &p.edges)
                .map(|e| match e {
                    BoundaryEdge::Polyline(p) => p.vertices.len(),
                    _ => 0,
                })
                .sum(),
            _ => 2,
        };
        if pieces.len() >= 25_000 || nodes > 250_000 {
            return Err("单个对象展开数据过大".into());
        }
        // Transfer only documented common properties. Never copy the raw custom
        // entity bytes onto a primitive. Retain owner links on the first part.
        let p = e.common_mut();
        *p = EntityCommon::default();
        p.layer = c.layer.clone();
        p.layer_handle = c.layer_handle;
        p.owner_handle = c.owner_handle;
        p.entity_mode = c.entity_mode;
        p.color = color;
        p.line_weight = weight;
        p.linetype = c.linetype.clone();
        p.linetype_handle = c.linetype_handle;
        p.linetype_scale = lt_scale;
        p.transparency = c.transparency;
        p.invisible = c.invisible;
        p.plotstyle_flags = c.plotstyle_flags;
        p.plotstyle_handle = c.plotstyle_handle;
        p.material_flags = c.material_flags;
        p.material_handle = c.material_handle;
        if pieces.is_empty() {
            p.handle = c.handle;
            p.reactors = c.reactors.clone();
            p.xdictionary_handle = c.xdictionary_handle;
            p.extended_data = c.extended_data.clone();
            if !p.reactors.is_empty() || p.xdictionary_handle.is_some() {
                warnings.insert("扩展字典或关联仍依附首个普通图元");
            }
        }
        pieces.push(e);
    }
    if frames.len() != 1 {
        return Err("矩阵栈未闭合".into());
    }
    if pieces.is_empty() {
        return Err("缓存未包含可转换图元".into());
    }
    if envelope_only(&pieces, extents) {
        return Err("只找到与缓存范围重合的矩形外框，无法排除代理占位图，需专业导出".into());
    }
    Ok(Breakdown { pieces, warnings })
}
