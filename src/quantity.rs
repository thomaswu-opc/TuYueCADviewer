//! Lines and circular arcs are classified directly. Only offset construction uses a tessellated buffer.
//! Length and area are always integrated from the original signed circular bulges.
use crate::{
    geo::*,
    measure::*,
    reader::Res,
    scene::*,
    topology::{Loop, nesting},
};
use ::geo::{
    Buffer, LineString, Polygon, Validation,
    algorithm::buffer::{BufferStyle, LineJoin},
};

impl Review {
    pub fn validate(&self) -> Res<()> {
        if self.marks.len() > 5000
            || !self.scale.valid()
            || self.views.len() > 150
            || self.groups.len() > 128
            || self.views.iter().any(|(name, c)| {
                name.trim().is_empty()
                    || name.len() > 256
                    || !c.center.valid()
                    || !(1e-11..=1e10).contains(&c.scale)
                    || !c.angle.is_finite()
            })
            || self
                .groups
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 256)
        {
            return Err("标注、视点或分类超出范围。".into());
        }
        for mark in &self.marks {
            mark.check()?;
        }
        Ok(())
    }
}
fn ring(knots: &[Knot], tolerance: Option<f64>) -> Res<LineString<f64>> {
    if knots.len() < 2
        || knots.len() > 8192
        || knots
            .iter()
            .any(|k| !k.pt.valid() || !k.bulge.is_finite() || k.bulge.abs() > 1e9)
    {
        return Err("填充边界无效或超过 8192 个节点。".into());
    }
    let mut b = Bounds::default();
    for k in knots {
        b.extend(k.pt)
    }
    let tol = tolerance.unwrap_or_else(|| (b.span() * 0.000002).max(1e-9));
    let mut pts = flatten(knots, true, tol);
    pts.dedup_by(|a, b| a.dist(*b) < 1e-10);
    if pts.len() > 100_000
        || pts.len() < 4
        || pts.first().unwrap().dist(*pts.last().unwrap()) > 1e-7
        || pts.iter().any(|q| !q.valid())
    {
        return Err("边界不闭合、退化或过于复杂。".into());
    }
    let ls = LineString::from(pts.into_iter().map(|q| (q.x, q.y)).collect::<Vec<_>>());
    if !Polygon::new(ls.clone(), vec![]).is_valid() {
        return Err("边界自交或不形成有效面积。".into());
    }
    Ok(ls)
}
fn polygon(mark: &Mark, tolerance: Option<f64>) -> Res<Polygon<f64>> {
    let ext = ring(&mark.nodes, tolerance)?;
    let holes = mark
        .holes
        .iter()
        .map(|k| ring(k, tolerance))
        .collect::<Res<Vec<_>>>()?;
    let poly = Polygon::new(ext, holes);
    if !poly.is_valid() {
        return Err("请检查内环，可能交叉、重叠或位于外轮廓之外。".into());
    }
    Ok(poly)
}
pub fn validate_holes(mark: &Mark) -> Res<()> {
    let rings = std::iter::once(&mark.nodes)
        .chain(&mark.holes)
        .map(|k| Loop::new(k))
        .collect::<Res<Vec<_>>>()?;
    let (parents, depth) = nesting(&rings)?;
    if depth[0] != 0 || parents.iter().skip(1).any(|p| *p != Some(0)) {
        return Err("内环应分别位于外轮廓内，不能互相包含或重叠。".into());
    }
    Ok(())
}

fn knots(t: &Track) -> Res<Vec<Knot>> {
    let mut k = t.knots.clone();
    if k.len() < 2 {
        return Err("无法从点图元测量长度。".into());
    }
    if t.closed && k.len() > 2 && k[0].pt.dist(k.last().unwrap().pt) < 1e-10 {
        k.pop();
    }
    if k.len() < 2 {
        return Err("轮廓退化，无法测量。".into());
    }
    Ok(k)
}
// Normal uses all loops. Outer stops after the first hole. Ignore fills only the outermost boundaries.
// Only prune once the entire containment tree has been resolved, leaving the original source bytes intact.
pub fn apply_style(s: &mut Shape, style: u8) -> Res<()> {
    s.hatch_style = style;
    if s.hatch_uncertain {
        return Err("填充原始边界有缺失或被拆成多段，无法确定孤岛。".into());
    }
    if style > 2 {
        return Err("未知的孤岛填充规则。".into());
    }
    if s.paths.is_empty() || s.paths.iter().any(|t| !t.closed) {
        return Err("填充边界为空或未闭合。".into());
    }
    if s.paths.len() > 513 {
        return Err("填充环数超过 513。".into());
    }
    if style == 0 || s.paths.len() == 1 {
        return Ok(());
    }
    let mut rings = Vec::with_capacity(s.paths.len());
    let mut total = 0usize;
    for t in &s.paths {
        let k = knots(t)?;
        let poly = Loop::new(&k)?;
        total += k.len();
        if total > 250_000 {
            return Err("填充拓扑过于复杂，已保留原轮廓。".into());
        }
        rings.push(poly);
    }
    let (_, depth) = nesting(&rings)?;
    let mut i = 0usize;
    let before = s.paths.len();
    s.paths.retain(|_| {
        let keep = depth[i] == 0 || (style == 1 && depth[i] == 1);
        i += 1;
        keep
    });
    s.hatch_ignored_loops = before - s.paths.len();
    Ok(())
}
pub fn measure_shape(s: &Shape, color: u32) -> Res<Vec<Mark>> {
    if s.hatch_uncertain {
        return Err("填充孤岛或边界未能可靠判定，无法自动量取净面积。".into());
    }
    if s.picture_frame() {
        return Err("影像边框不能作为图纸中的实测轮廓。".into());
    }
    if s.paths.is_empty() {
        return Err("该图元没有可测的几何轮廓。".into());
    }
    if s.paths.len() > 513 {
        return Err("该图元的轮廓过多，请分段复核。".into());
    }
    if s.kind == "HATCH" && s.paths.iter().any(|t| !t.closed) {
        return Err("填充中有未闭合的环，已停止净面积计算。".into());
    }
    let mut marks = vec![];
    let mut rings = vec![];
    let mut inputs = vec![];
    let mut total = 0usize;
    for t in &s.paths {
        let k = knots(t)?;
        if !t.closed || s.paths.len() == 1 || s.kind != "HATCH" {
            let mut m = Mark::new(if t.closed { Tool::Area } else { Tool::Length }, k, color);
            m.approx = s.approx;
            m.source = s.meta.id.clone();
            m.check()?;
            marks.push(m);
        } else {
            let poly = Loop::new(&k)?;
            total += k.len();
            if total > 250_000 {
                return Err("填充拓扑过于复杂，请分段复核。".into());
            }
            rings.push(poly);
            inputs.push(k);
        }
    }
    if rings.is_empty() {
        return Ok(marks);
    }
    // Even depths are solid faces. Each immediate odd-depth child is a hole of that face.
    let (parents, depth) = nesting(&rings)?;
    for (i, nodes) in inputs.iter().enumerate() {
        if depth[i] % 2 == 1 {
            continue;
        }
        let mut m = Mark::new(Tool::Area, nodes.clone(), color);
        m.source = s.meta.id.clone();
        m.approx = s.approx;
        m.holes = inputs
            .iter()
            .enumerate()
            .filter_map(|(j, k)| {
                (parents[j] == Some(i) && depth[j] == depth[i] + 1).then(|| k.clone())
            })
            .collect();
        m.check()?;
        marks.push(m);
    }
    if marks.is_empty() {
        return Err("没有明确的外轮廓，无法计算净面积。".into());
    }
    Ok(marks)
}
pub fn side_area(m: &Mark, text: &str, u: Scale) -> Res<Mark> {
    if u.mm.is_none() {
        return Err("请先按实际尺寸校准图纸。".into());
    }
    if !matches!(
        m.tool,
        Tool::Distance | Tool::Perpendicular | Tool::Length | Tool::Area
    ) {
        return Err("请选择一个长度或面积记录。".into());
    }
    let mut out = m.clone();
    out.looped = m.closed();
    out.tool = Tool::Side;
    let mut hs = text
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | '、' | '|'))
        .filter(|s| !s.is_empty())
        .map(crate::studio::value)
        .collect::<Res<Vec<_>>>()?;
    if hs.len() == 1 {
        out.height_mm = hs[0];
    } else {
        let n = segments(m).count();
        if hs.len() != n {
            return Err(format!(
                "这条记录有 {n} 段，请输入一个统一高度或 {n} 个高度。按分段清单排列，0 表示跳过。"
            ));
        }
        out.height_mm = 0.;
        out.heights_mm = std::mem::take(&mut hs);
    }
    out.check()?;
    Ok(out)
}
pub fn offset(original: &Mark, distance_mm: f64, u: Scale) -> Res<Vec<Mark>> {
    if original.tool != Tool::Area {
        return Err("请先选取一条面积记录。".into());
    }
    if !distance_mm.is_finite() || distance_mm.abs() < 1e-9 || distance_mm.abs() > 1e9 {
        return Err("请输入非零的偏移毫米数。".into());
    }
    let mm = u.mm.ok_or("图纸单位不明，请先校准。")? * original.factor;
    let distance = distance_mm / mm;
    let tol = (0.025 / mm).min(original.bounds().span() * 1e-4).max(1e-10);
    let poly = polygon(original, Some(tol))?;
    let out = poly.buffer_with_style(BufferStyle::new(distance).line_join(LineJoin::Miter(0.25)));
    let mut marks = Vec::new();
    let convert = |ring: &LineString<f64>| {
        ring.0
            .iter()
            .take(ring.0.len().saturating_sub(1))
            .map(|c| Knot::from(p(c.x, c.y)))
            .collect::<Vec<_>>()
    };
    for face in out {
        let mut m = original.clone();
        m.nodes = convert(face.exterior());
        m.holes = face.interiors().iter().map(convert).collect();
        m.approx = true;
        m.text = format!("偏移 {} mm", num(distance_mm));
        m.check()?;
        marks.push(m)
    }
    if marks.is_empty() {
        return Err("内缩距离过大，剩余区域为空。".into());
    }
    Ok(marks)
}
pub fn segments(m: &Mark) -> impl Iterator<Item = (usize, usize, Pt, Pt, f64, bool)> + '_ {
    std::iter::once(&m.nodes)
        .chain(m.holes.iter())
        .enumerate()
        .flat_map(move |(ring, k)| {
            edges(k, m.closed()).enumerate().map(move |(i, (a, b))| {
                let arc = Arc2::between(a.pt, b, a.bulge);
                (
                    ring,
                    i,
                    a.pt,
                    b,
                    arc.map_or_else(|| a.pt.dist(b), |c| c.length()),
                    arc.is_some(),
                )
            })
        })
}
