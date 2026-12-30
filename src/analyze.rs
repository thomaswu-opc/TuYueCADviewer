//! Local deterministic recognition for visible shapes. No OCR or network calls.
use crate::{geo::*, measure::*, page::Page, reader::Res, scene::*, studio::*};
use std::collections::{BTreeMap, HashSet};

pub(crate) fn sort_text(s: &Scene, ids: &mut [usize]) {
    ids.sort_by(|&a, &b| {
        let (a, b) = (&s.items[a], &s.items[b]);
        let pa = a.label.as_ref().map_or(a.bounds.center(), |l| l.origin);
        let pb = b.label.as_ref().map_or(b.bounds.center(), |l| l.origin);
        pb.y.total_cmp(&pa.y)
            .then_with(|| pa.x.total_cmp(&pb.x))
            .then_with(|| a.meta.id.cmp(&b.meta.id))
    })
}
pub fn item_report(s: &Scene, title: &str, ids: &[usize]) -> Report {
    let mut r = Report::new(
        title,
        format!("{} 项 · 点击定位，复制或导出完整清单", ids.len()),
    );
    let mut sh = Sheet::new(
        "图元清单",
        &[
            "序号",
            "内容",
            "完整路径",
            "类型",
            "图层",
            "块名",
            "X",
            "Y",
            "角度 °",
            "高度",
            "代理类",
            "近似",
        ],
    );
    for (n, &i) in ids.iter().enumerate() {
        let it = &s.items[i];
        let layer = &s.layers[it.meta.layer].name;
        let l = it.label.as_ref();
        let pt = l.map_or_else(|| it.bounds.center(), |l| l.origin);
        let label = l
            .map(|l| l.value.as_str())
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| {
                if it.meta.block.is_empty() {
                    it.name()
                } else {
                    &it.meta.block
                }
            });
        if n < 50_000 {
            r.row(
                label,
                format!("{}   #{}", layer, it.meta.id),
                Jump::Shape(i),
            )
        }
        sh.push(vec![
            (n + 1).into(),
            label.into(),
            (&it.meta.id).into(),
            (&it.kind).into(),
            layer.into(),
            (&it.meta.block).into(),
            pt.x.into(),
            pt.y.into(),
            l.map(|v| v.angle.to_degrees()).into(),
            l.map(|v| v.size).into(),
            (&it.meta.proxy).into(),
            (if it.approx { "是" } else { "否" }).into(),
        ]);
    }
    if ids.len() > 50_000 {
        r.row("窗口仅显示前 50,000 项", "导出包含全部记录", Jump::None)
    }
    r.table(sh);
    r
}
fn block_id(s: &Shape) -> Option<&str> {
    if s.meta.block.is_empty() {
        return None;
    }
    s.meta.id.rsplit_once('/').map(|(id, _)| id)
}
/// A named block may be inserted at several scales. In strict mode the
/// complete visible instance must superimpose without rescaling.
pub fn recognize(
    s: &Scene,
    template: usize,
    region: Option<&Region>,
    step: f64,
    same_size: bool,
) -> Res<(Vec<usize>, String)> {
    let t = s.items.get(template).ok_or("找不到作为样本的图元。")?;
    if t.picture_frame() {
        return Err("图片边框不能作为几何识别样本。".into());
    }
    let block = block_id(t).is_some();
    let mut work = 0usize;
    if block && same_size {
        let sample = block_id(t).unwrap();
        let mut groups = std::collections::BTreeMap::<&str, Vec<usize>>::new();
        for (i, v) in s.items.iter().enumerate() {
            if v.visible(&s.layers)
                && v.meta.block.eq_ignore_ascii_case(&t.meta.block)
                && let Some(id) = block_id(v)
            {
                groups.entry(id).or_default().push(i);
            }
        }
        let base = groups.get(sample).ok_or("样本块不可见。")?;
        if base.iter().any(|&i| s.items[i].picture_frame()) {
            return Err("块中含图片边框，请先隔离实际几何或改用同名检索。".into());
        }
        let mut result = vec![];
        for members in groups.values() {
            if region.is_some_and(|reg| members.iter().any(|&i| !reg.covers(&s.items[i]))) {
                continue;
            }
            if crate::pattern::congruent(s, base, members, step, &mut work)? {
                result.push(members[0]);
            }
        }
        result.sort_unstable();
        return Ok((result, format!("同名同尺寸 · {}", t.meta.block)));
    }
    if !block && t.paths.iter().any(|p| p.knots.len() > 4096) {
        return Err("样本轮廓过于复杂，请改选块实例。".into());
    }
    let mut seen = HashSet::new();
    let mut ids = vec![];
    for (i, it) in s.items.iter().enumerate() {
        if !it.visible(&s.layers) || region.is_some_and(|r| !r.covers(it)) {
            continue;
        }
        if block {
            if !it.meta.block.eq_ignore_ascii_case(&t.meta.block) {
                continue;
            }
            if let Some(parent) = block_id(it)
                && seen.insert(parent)
            {
                ids.push(i)
            }
        } else if !it.picture_frame()
            && crate::pattern::congruent(s, &[template], &[i], step, &mut work)?
        {
            ids.push(i)
        }
    }
    let title = if block {
        format!("同名块 · {}", t.meta.block)
    } else {
        format!("相似{}候选", t.name())
    };
    Ok((ids, title))
}

impl Page {
    pub fn items_report(&mut self, title: &str, ids: Vec<usize>) -> Res<()> {
        if ids.len() > 400_000 {
            return Err("超过 40 万条记录，请先划定更小的范围。".into());
        }
        let r = item_report(&self.s, title, &ids);
        self.studio.matches = ids;
        self.report(r);
        Ok(())
    }
    pub fn extract_text(&mut self) -> Res<()> {
        let mut ids = self
            .scope()
            .into_iter()
            .filter(|&i| self.s.items[i].label.is_some())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Err("范围内没有可读文字。已炸成线条的字需要另行识别。".into());
        }
        sort_text(&self.s, &mut ids);
        self.items_report("提取文字", ids)
    }
    pub fn find_similar(&mut self, same_size: bool) -> Res<()> {
        let template = self.sel.ok_or("请先单击一个图块、圆或线形图元作为样本。")?;
        let (ids, title) = recognize(
            &self.s,
            template,
            self.studio.region.as_ref(),
            self.scale().mm.map_or(1e-4, |v| 0.1 / v),
            same_size,
        )?;
        self.items_report(&title, ids)
    }
    pub fn batch_lengths(&mut self) -> Res<usize> {
        if self.studio.region.is_none() && self.studio.matches.is_empty() {
            return Err("先框选范围、用 Ctrl 单击增减图元，或生成一组识别结果。".into());
        }
        let ids = if self.studio.matches.is_empty() {
            self.scope()
        } else {
            self.studio.matches.clone()
        };
        let mut marks = vec![];
        let mut skipped = 0;
        let mut report = Report::new("批量测量", "");
        let mut sh = Sheet::new(
            "批量测量",
            &[
                "图元",
                "状态",
                "长度或周长",
                "长度单位",
                "净面积",
                "面积单位",
                "备注",
            ],
        );
        let scale = self.scale();
        for i in ids {
            let s = &self.s.items[i];
            if !s.visible(&self.s.layers) || !self.within(s) {
                continue;
            }
            let measured = if s.approx || !s.meta.proxy.is_empty() {
                Err("代理或离散曲线，需单独确认。".into())
            } else if !matches!(
                s.kind.as_str(),
                "LINE" | "ARC" | "CIRCLE" | "POLYLINE" | "LWPOLYLINE" | "HATCH"
            ) {
                continue;
            } else {
                crate::quantity::measure_shape(s, self.color)
            };
            match measured {
                Ok(list) => {
                    for m in list {
                        let (len, area) = m.values();
                        sh.push(vec![
                            (&s.meta.id).into(),
                            m.tool.title().into(),
                            (len * scale.factor()).into(),
                            scale.unit().into(),
                            m.closed().then_some(area * scale.area_factor()).into(),
                            scale.area_unit().into(),
                            Cell::Empty,
                        ]);
                        report.row(
                            m.result(scale),
                            format!("{}   #{}", s.name(), s.meta.id),
                            Jump::Shape(i),
                        );
                        marks.push(m)
                    }
                }
                Err(reason) => {
                    skipped += 1;
                    sh.push(vec![
                        (&s.meta.id).into(),
                        "待核".into(),
                        Cell::Empty,
                        Cell::Empty,
                        Cell::Empty,
                        Cell::Empty,
                        (&reason).into(),
                    ]);
                    report.row(format!("待核 · #{}", s.meta.id), reason, Jump::Shape(i));
                    report.color(0xbd612d);
                }
            }
            if marks.len() + self.journal.doc.marks.len() > 5000 {
                return Err("本次测量会超过 5000 条。请缩小选区，尚未写入记录。".into());
            }
        }
        let n = marks.len();
        if !marks.is_empty() {
            self.add_marks(marks)?
        }
        report.subtitle = format!("{n} 条已加入测量记录，{skipped} 项待核");
        report.table(sh);
        self.report(report);
        Ok(n)
    }
    pub fn circle_report(&mut self) -> Res<()> {
        let i = self.sel.ok_or("请先单击一个圆或圆弧。")?;
        let s = &self.s.items[i];
        let r = s.radius.ok_or("选中的图元没有可用的圆半径。")?;
        let scale = self.scale();
        let mut report = Report::new("圆与弧", format!("{}   #{}", s.name(), s.meta.id));
        let mut sh = Sheet::new("圆与弧", &["项目", "值", "单位"]);
        for (key, v) in [
            ("半径", r),
            ("直径", r * 2.),
            ("整圆周长", r * std::f64::consts::TAU),
            ("图元长度", s.length()),
        ] {
            report.row(key, scale.length(v), Jump::Shape(i));
            sh.push(vec![
                key.into(),
                (v * scale.factor()).into(),
                scale.unit().into(),
            ]);
        }
        let area = std::f64::consts::PI * r * r;
        report.row("整圆面积", scale.area(area), Jump::Shape(i));
        sh.push(vec![
            "整圆面积".into(),
            (area * scale.area_factor()).into(),
            scale.area_unit().into(),
        ]);
        if let Some((_, center)) = s.anchors.iter().find(|(k, _)| k == "圆心") {
            report.row(
                "圆心",
                format!("{} , {}", num(center.x), num(center.y)),
                Jump::Shape(i),
            );
            sh.push(vec!["圆心 X".into(), center.x.into(), "图纸单位".into()]);
            sh.push(vec!["圆心 Y".into(), center.y.into(), "图纸单位".into()]);
        }
        report.table(sh);
        self.report(report);
        Ok(())
    }
    pub fn detect_frames(&mut self) -> Res<()> {
        let frames = frame_candidates(&self.s, self.studio.region.as_ref(), self.scale().mm)?;
        if frames.is_empty() {
            return Err("未识别到矩形图框。可框选单张图的范围再加入清单。".into());
        }
        self.studio.frames = frames.iter().map(|r| r.0).collect();
        self.studio.frame_sources = frames;
        self.frame_report();
        Ok(())
    }
    pub fn frame_report(&mut self) {
        let mut result = Report::new(
            "图框候选",
            format!("{} 个矩形，点击定位并设为选区", self.studio.frames.len()),
        );
        let mut sheet = Sheet::new(
            "图框",
            &[
                "序号",
                "左下 X",
                "左下 Y",
                "右上 X",
                "右上 Y",
                "识别方式",
                "图层",
                "图名候选",
                "标题来源路径",
            ],
        );
        for (i, b) in self.studio.frames.iter().enumerate() {
            let (source, layer) = self.studio.frame_sources.iter().find(|r| r.0 == *b).map_or(
                ("手工范围", ""),
                |r| {
                    (
                        if r.2 { "散线闭合" } else { "闭合轮廓" },
                        self.s.layers[r.1].name.as_str(),
                    )
                },
            );
            let (title, path) = title_candidate(&self.s, *b)
                .map(|(label, j)| (label, self.s.items[j].meta.id.clone()))
                .unwrap_or_default();
            result.row(
                format!("图框 {:02}  {}", i + 1, title),
                format!("{} · {} × {}", source, num(b.size().x), num(b.size().y)),
                Jump::Command(Cmd::UseFrame(i)),
            );
            sheet.push(vec![
                (i + 1).into(),
                b.lo.x.into(),
                b.lo.y.into(),
                b.hi.x.into(),
                b.hi.y.into(),
                source.into(),
                layer.into(),
                title.into(),
                path.into(),
            ])
        }
        result.table(sheet);
        self.report(result)
    }
}
/// Return (bounds, originating layer, stitched). Only complete visible
/// edges on a common layer can close an exploded axis-aligned sheet.
pub fn frame_candidates(
    scene: &Scene,
    region: Option<&Region>,
    mm: Option<f64>,
) -> Res<Vec<(Bounds, usize, bool)>> {
    let span = region
        .map_or(scene.focus.span(), |r| r.bounds.span())
        .max(1e-6);
    let minimum = span * 0.012;
    let eps = mm
        .map_or(span * 1e-8, |v| 0.01 / v)
        .min(span * 1e-5)
        .max(1e-9);
    let mut closed = Vec::new();
    let mut by_layer = BTreeMap::<usize, (Vec<Stroke>, Vec<Stroke>)>::new();
    let mut count = 0usize;
    let valid = |b: Bounds| {
        let size = b.size();
        b.valid()
            && b.span() >= minimum
            && size.x.min(size.y) > eps * 4.
            && (1.05..=4.).contains(&(size.x.max(size.y) / size.x.min(size.y)))
    };
    for s in &scene.items {
        if !s.visible(&scene.layers)
            || s.picture_frame()
            || s.kind == "HATCH"
            || s.approx
            || s.paths.len() != 1
            || region.is_some_and(|r| !r.covers(s))
        {
            continue;
        }
        let path = &s.paths[0];
        if path.knots.len() < 2 {
            continue;
        }
        let n = path.knots.len();
        let b = s.bounds;
        let looped = path.closed || path.knots[0].pt.dist(path.knots[n - 1].pt) <= eps;
        if looped
            && (4..=257).contains(&n)
            && valid(b)
            && edges(&path.knots, path.closed).all(|(k, q)| {
                k.bulge.abs() <= 1e-10 && (k.pt.x - q.x).abs().min((k.pt.y - q.y).abs()) <= eps
            })
            && (measures(&path.knots, true).1 - b.size().x * b.size().y).abs()
                <= b.size().x * b.size().y * 1e-5
        {
            closed.push((b, s.meta.layer, false));
            continue;
        }
        if looped
            || !matches!(
                s.kind.as_str(),
                "LINE" | "LWPOLYLINE" | "POLYLINE" | "POLYLINE3D"
            )
        {
            continue;
        }
        for (k, q) in edges(&path.knots, false) {
            let a = k.pt;
            let delta = q - a;
            if k.bulge.abs() > 1e-10
                || delta.len() < eps * 5.
                || delta.x.abs().min(delta.y.abs()) > eps
            {
                continue;
            }
            count += 1;
            if count > 900_000 {
                return Err("可拼接边线超过 90 万条，请限定图层或范围后识别图框。".into());
            }
            let (h, v) = by_layer.entry(s.meta.layer).or_default();
            if delta.y.abs() <= eps {
                h.push(Stroke {
                    constant: (a.y + q.y) / 2.,
                    lo: a.x.min(q.x),
                    hi: a.x.max(q.x),
                });
            } else {
                v.push(Stroke {
                    constant: (a.x + q.x) / 2.,
                    lo: a.y.min(q.y),
                    hi: a.y.max(q.y),
                });
            }
        }
    }
    for (layer, (h, v)) in by_layer {
        if h.len() < 2 || v.len() < 2 {
            continue;
        }
        let (h, v) = (rails(h, eps), rails(v, eps));
        // Scan in both directions to allow neighbouring sheets with a shared border.
        for (rows, cols, transpose) in [(&h, &v, false), (&v, &h, true)] {
            let near = |x: f64| {
                let j = cols.partition_point(|l| l.axis < x - eps);
                [j, j + 1]
                    .into_iter()
                    .filter(|&k| k < cols.len() && (cols[k].axis - x).abs() <= eps)
                    .min_by(|&i, &j| {
                        (cols[i].axis - x)
                            .abs()
                            .total_cmp(&(cols[j].axis - x).abs())
                    })
            };
            let mut pairs = BTreeMap::<(usize, usize), f64>::new();
            for row in rows {
                for &(lo, hi) in &row.intervals {
                    if hi - lo < minimum * 0.25 {
                        continue;
                    }
                    let (Some(a), Some(b)) = (near(lo), near(hi)) else {
                        continue;
                    };
                    if a >= b {
                        continue;
                    }
                    let Some(prev) = pairs.insert((a, b), row.axis) else {
                        continue;
                    };
                    if !cols[a].covers(prev, row.axis, eps) || !cols[b].covers(prev, row.axis, eps)
                    {
                        continue;
                    }
                    let rect = if transpose {
                        Bounds::new(p(prev, cols[a].axis), p(row.axis, cols[b].axis))
                    } else {
                        Bounds::new(p(cols[a].axis, prev), p(cols[b].axis, row.axis))
                    };
                    if valid(rect) {
                        closed.push((rect, layer, true));
                    }
                }
            }
        }
    }
    closed.sort_by(|a, b| b.0.span().total_cmp(&a.0.span()).then(a.2.cmp(&b.2)));
    let mut keep = Vec::<(Bounds, usize, bool)>::new();
    for (b, layer, stitched) in closed {
        if !keep.is_empty() && b.span() < keep[0].0.span() * 0.16 {
            break;
        }
        if keep
            .iter()
            .any(|&(big, _, _)| big.grow(eps).contains(b.lo) && big.grow(eps).contains(b.hi))
        {
            continue;
        }
        keep.push((b, layer, stitched));
        if keep.len() == 200 {
            break;
        }
    }
    keep.sort_by(|a, b| {
        b.0.hi
            .y
            .total_cmp(&a.0.hi.y)
            .then_with(|| a.0.lo.x.total_cmp(&b.0.lo.x))
    });
    Ok(keep)
}
pub fn title_candidate(scene: &Scene, b: Bounds) -> Option<(String, usize)> {
    let mut candidates = vec![];
    let extent = b.size();
    if extent.x <= 0. || extent.y <= 0. {
        return None;
    }
    for i in scene.range(b) {
        let it = &scene.items[i];
        let Some(l) = it.label.as_ref() else {
            continue;
        };
        if !b.contains(l.origin) || !it.visible(&scene.layers) {
            continue;
        }
        let (u, v) = (
            (l.origin.x - b.lo.x) / extent.x,
            (l.origin.y - b.lo.y) / extent.y,
        );
        if !(v < 0.32 || u > 0.7 && v < 0.6) {
            continue;
        }
        let value = l.value.trim();
        if value.chars().count() > 80
            || value.chars().count() < 3
            || ![
                "平面图",
                "立面图",
                "剖面图",
                "大样图",
                "系统图",
                "布置图",
                "节点图",
                "详图",
                "示意图",
                "流程图",
                "设计说明",
                "图纸目录",
                "门窗表",
                "材料表",
            ]
            .iter()
            .any(|x| value.contains(x))
        {
            continue;
        }
        let score = (if u > 0.62 && v < 0.24 { 4. } else { 0. })
            + l.size.min(extent.y * 0.08) / extent.y * 20.
            + 1.
            - v;
        candidates.push((score, i, value));
    }
    candidates
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, i, v)| (v.replace(['\n', '\r'], " "), i))
}

/// A connected-component grid recognizer. Missing interior borders are merged only when
/// every elementary cell of the resulting rectangle belongs to the same component.
#[derive(Clone, Copy)]
struct Stroke {
    constant: f64,
    lo: f64,
    hi: f64,
}
/// A sorted union of touching intervals per support line. Once sorted, checking a
/// border is logarithmic in that line's fragment count instead of scanning the whole table.
struct Rail {
    axis: f64,
    intervals: Vec<(f64, f64)>,
}
fn rails(mut lines: Vec<Stroke>, eps: f64) -> Vec<Rail> {
    lines.sort_unstable_by(|a, b| a.constant.total_cmp(&b.constant));
    let mut groups = Vec::<Rail>::new();
    for l in lines {
        if groups
            .last()
            .is_none_or(|prev| l.constant - prev.axis > eps)
        {
            groups.push(Rail {
                axis: l.constant,
                intervals: vec![],
            });
        }
        groups.last_mut().unwrap().intervals.push((l.lo, l.hi));
    }
    for g in &mut groups {
        let mut spans = std::mem::take(&mut g.intervals);
        spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for span in spans {
            if let Some(last) = g.intervals.last_mut()
                && span.0 <= last.1 + eps
            {
                last.1 = last.1.max(span.1);
            } else {
                g.intervals.push(span);
            }
        }
    }
    groups
}
impl Rail {
    fn covers(&self, lo: f64, hi: f64, eps: f64) -> bool {
        let k = self.intervals.partition_point(|&(_, end)| end < hi - eps);
        self.intervals
            .get(k)
            .is_some_and(|&(start, _)| start <= lo + eps)
    }
}
/// Recover the local axes of a rotated rectangular grid. Perpendicular border
/// directions vote for the same family. Readable labels resolve the quadrant.
fn grid_angle(segments: &[(Pt, Pt)], scene: &Scene, labels: &[usize]) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let mut bins = [(0f64, 0f64, 0f64); 360];
    for &(a, b) in segments {
        let v = b - a;
        let angle = v.angle();
        let k = ((angle.rem_euclid(FRAC_PI_2) * 360. / FRAC_PI_2).round() as usize) % 360;
        let len = v.len();
        bins[k].0 += len;
        if len > bins[k].1 {
            bins[k].1 = len;
            bins[k].2 = angle;
        }
    }
    let dominant = bins.iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().2;
    let axis = dominant - (dominant / FRAC_PI_2).round() * FRAC_PI_2;
    let mut votes = [0usize; 4];
    for &i in labels {
        let text = scene.items[i].label.as_ref().unwrap();
        let q = (text.angle - axis) / FRAC_PI_2;
        if (q - q.round()).abs() < 0.035 {
            votes[(q.round() as i32).rem_euclid(4) as usize] +=
                text.value.chars().count().clamp(1, 36);
        }
    }
    let mut k = 0;
    for i in 1..4 {
        if votes[i] > votes[k] {
            k = i;
        }
    }
    (axis + k as f64 * FRAC_PI_2 + PI).rem_euclid(TAU) - PI
}
fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i]
    }
    i
}
fn unite(p: &mut [usize], a: usize, b: usize) {
    let i = root(p, a);
    let j = root(p, b);
    p[i] = j;
}
pub fn extract_table(scene: &Scene, reg: &Region) -> Res<Report> {
    let ids = scene.range(reg.bounds);
    let eps = (reg.bounds.span() * 0.00001).max(1e-8);
    let (mut h, mut v, mut labels) = (vec![], vec![], vec![]);
    let mut segments = vec![];
    for &i in &ids {
        let s = &scene.items[i];
        if !reg.covers(s) {
            continue;
        }
        if let Some(l) = &s.label {
            if !l.value.trim().is_empty() {
                labels.push(i)
            }
            continue;
        }
        if s.kind == "HATCH" || s.picture_frame() || s.approx {
            continue;
        }
        for (k, end) in s.paths.iter().flat_map(|t| edges(&t.knots, t.closed)) {
            if k.bulge.abs() > 1e-10 || k.pt.dist(end) < eps * 5. {
                continue;
            }
            if segments.len() >= 60_000 {
                return Err("表格选区包含超过 6 万条线段，请缩小范围。".into());
            }
            segments.push((k.pt, end));
        }
    }
    let angle = grid_angle(&segments, scene, &labels);
    let origin = reg.bounds.center();
    let local = |q: Pt| (q - origin).rotate(-angle);
    let world = |q: Pt| origin + q.rotate(angle);
    for (a, b) in segments {
        let (a, b) = (local(a), local(b));
        if (a.x - b.x).abs() <= eps {
            v.push(Stroke {
                constant: (a.x + b.x) / 2.,
                lo: a.y.min(b.y),
                hi: a.y.max(b.y),
            });
        }
        if (a.y - b.y).abs() <= eps {
            h.push(Stroke {
                constant: (a.y + b.y) / 2.,
                lo: a.x.min(b.x),
                hi: a.x.max(b.x),
            });
        }
    }
    if labels.is_empty() {
        return Err("框内没有实体文字，不能从轮廓字或图片提取单元格。".into());
    }
    if v.len() + h.len() > 20_000 {
        return Err("框选中包含过多图线，请紧贴一张表的外边框框选。".into());
    }
    let vertical = rails(v, eps);
    let mut horizontal = rails(h, eps);
    horizontal.reverse();
    let xs = vertical.iter().map(|l| l.axis).collect::<Vec<_>>();
    let ys = horizontal.iter().map(|l| l.axis).collect::<Vec<_>>();
    if xs.len() < 2 || ys.len() < 2 {
        return Err("缺少水平或垂直网格线。请完整框住正交表格。".into());
    }
    let (cols, rows) = (xs.len() - 1, ys.len() - 1);
    if cols > 256 || rows > 5000 || cols * rows > 100_000 {
        return Err("识别到的网格过多，请按单张表格或分区提取。".into());
    }
    let mut parent = (0..cols * rows).collect::<Vec<_>>();
    let mut unsealed = 0;
    for row in 0..rows {
        for col in 0..cols {
            let i = row * cols + col;
            if !vertical[col].covers(ys[row + 1], ys[row], eps) {
                if col > 0 {
                    unite(&mut parent, i, i - 1)
                } else {
                    unsealed += 1
                }
            }
            if !horizontal[row].covers(xs[col], xs[col + 1], eps) {
                if row > 0 {
                    unite(&mut parent, i, i - cols)
                } else {
                    unsealed += 1
                }
            }
            if row + 1 == rows && !horizontal[rows].covers(xs[col], xs[col + 1], eps) {
                unsealed += 1
            }
            if col + 1 == cols && !vertical[cols].covers(ys[row + 1], ys[row], eps) {
                unsealed += 1
            }
        }
    }
    if unsealed > 0 {
        return Err(format!(
            "外框有 {unsealed} 处未闭合，请缩小范围并完整框住表格外沿。"
        ));
    }
    let mut components = BTreeMap::<usize, Vec<(usize, usize)>>::new();
    for i in 0..cols * rows {
        let x = root(&mut parent, i);
        components.entry(x).or_default().push((i / cols, i % cols));
    }
    let mut table = Sheet::new("提取表格", &[]);
    table.rows = vec![vec![Cell::Empty; cols]; rows];
    let mut topleft = (0..cols * rows).collect::<Vec<_>>();
    let mut warnings = 0;
    for cells in components.values().filter(|v| v.len() > 1) {
        let r0 = cells.iter().map(|c| c.0).min().unwrap();
        let r1 = cells.iter().map(|c| c.0).max().unwrap();
        let c0 = cells.iter().map(|c| c.1).min().unwrap();
        let c1 = cells.iter().map(|c| c.1).max().unwrap();
        if (r1 - r0 + 1) * (c1 - c0 + 1) != cells.len() {
            warnings += 1;
            continue;
        }
        table.merges.push((r0, c0, r1, c1));
        for &(r, c) in cells {
            topleft[r * cols + c] = r0 * cols + c0
        }
    }
    let mut trace = Sheet::new(
        "文字来源",
        &[
            "目标行",
            "目标列",
            "文字",
            "图层",
            "路径",
            "原始 X",
            "原始 Y",
        ],
    );
    labels.sort_by(|&i, &j| {
        let a = local(scene.items[i].label.as_ref().unwrap().origin);
        let b = local(scene.items[j].label.as_ref().unwrap().origin);
        (b.y / eps)
            .round()
            .total_cmp(&(a.y / eps).round())
            .then_with(|| a.x.total_cmp(&b.x))
            .then(i.cmp(&j))
    });
    let mut assigned = 0;
    for i in labels {
        let shape = &scene.items[i];
        let label = shape.label.as_ref().unwrap();
        let locate = |q: Pt| {
            let col = xs.partition_point(|x| *x <= q.x).checked_sub(1)?;
            let row = ys.partition_point(|y| *y >= q.y).checked_sub(1)?;
            (col < cols && row < rows).then_some(row * cols + col)
        };
        let pos = locate(local(label.origin)).or_else(|| locate(local(shape.bounds.center())));
        let Some(pos) = pos else {
            warnings += 1;
            trace.push(vec![
                Cell::Empty,
                Cell::Empty,
                (&label.value).into(),
                (&scene.layers[shape.meta.layer].name).into(),
                (&shape.meta.id).into(),
                label.origin.x.into(),
                label.origin.y.into(),
            ]);
            continue;
        };
        let dst = topleft[pos];
        let (r, c) = (dst / cols, dst % cols);
        let cell = &mut table.rows[r][c];
        let mut val = cell.string();
        if !val.is_empty() {
            val.push('\n')
        }
        val.push_str(&label.value);
        *cell = Cell::Text(val);
        assigned += 1;
        trace.push(vec![
            (r + 1).into(),
            (c + 1).into(),
            (&label.value).into(),
            (&scene.layers[shape.meta.layer].name).into(),
            (&shape.meta.id).into(),
            label.origin.x.into(),
            label.origin.y.into(),
        ]);
    }
    if assigned == 0 {
        return Err("没有文字落在识别出的格子里。".into());
    }
    let mut result = Report::new(
        "表格提取",
        format!(
            "{rows} 行 × {cols} 列 · {:.2}° · {assigned} 段 · {warnings} 待核",
            angle.to_degrees()
        ),
    );
    for (i, r) in table.rows.iter().enumerate() {
        result.row(
            format!("第 {} 行", i + 1),
            r.iter().map(Cell::string).collect::<Vec<_>>().join("  |  "),
            Jump::Focus({
                let mut b = Bounds::default();
                for x in [xs[0], xs[cols]] {
                    for y in [ys[i], ys[i + 1]] {
                        b.extend(world(p(x, y)));
                    }
                }
                b
            }),
        );
    }
    result.table(table);
    result.table(trace);
    let mut info = Sheet::new(
        "网格定位",
        &[
            "网格方向 °",
            "原点 X",
            "原点 Y",
            "列数",
            "行数",
            "待核数",
            "归入文字数",
            "边界容差",
        ],
    );
    info.push(vec![
        angle.to_degrees().into(),
        origin.x.into(),
        origin.y.into(),
        cols.into(),
        rows.into(),
        (warnings as usize).into(),
        (assigned as usize).into(),
        eps.into(),
    ]);
    result.table(info);
    Ok(result)
}

impl Page {
    /// Stitch only unambiguous end-to-end guide chains. At a junction every branch
    /// remains an independent length. Crossings never become an invented closed face.
    pub fn measure_guides(&mut self) -> Res<()> {
        let mut points: Vec<Pt> = vec![];
        let mut lines: Vec<(usize, usize)> = vec![];
        let eps = self.scale().mm.map_or(1e-8, |k| 0.001 / k);
        for m in &self.journal.doc.marks {
            if !self.shown_mark(m) || !matches!(m.tool, Tool::Line | Tool::Sketch) {
                continue;
            }
            for w in m.nodes.windows(2) {
                let (a, b) = (w[0].pt, w[1].pt);
                if self
                    .studio
                    .region
                    .as_ref()
                    .is_some_and(|r| !r.contains(a) || !r.contains(b))
                {
                    continue;
                }
                if lines.len() >= 4096 {
                    return Err("辅助线超过 4096 段，请分区量取。".into());
                }
                let mut node = |pt: Pt| {
                    if let Some(i) = points.iter().position(|p| pt.dist(*p) <= eps) {
                        i
                    } else {
                        points.push(pt);
                        points.len() - 1
                    }
                };
                let (i, j) = (node(a), node(b));
                if i != j {
                    lines.push((i, j))
                }
            }
        }
        if lines.is_empty() {
            return Err("没有可量取的辅助线或任意线。请先在批注中画线。".into());
        }
        let mut map = vec![vec![]; points.len()];
        for (i, &(a, b)) in lines.iter().enumerate() {
            map[a].push(i);
            map[b].push(i)
        }
        let mut seen = vec![false; lines.len()];
        let mut marks = vec![];
        for closed_pass in [false, true] {
            for start in 0..points.len() {
                if (map[start].len() == 2) != closed_pass {
                    continue;
                }
                for &first in &map[start] {
                    if seen[first] {
                        continue;
                    }
                    let mut at = start;
                    let mut edge = first;
                    let mut path = vec![Knot::from(points[at])];
                    loop {
                        if seen[edge] {
                            break;
                        }
                        seen[edge] = true;
                        let (a, b) = lines[edge];
                        at = if a == at { b } else { a };
                        if at == start {
                            break;
                        }
                        path.push(points[at].into());
                        if map[at].len() != 2 {
                            break;
                        }
                        let Some(&n) = map[at].iter().find(|&&i| !seen[i]) else {
                            break;
                        };
                        edge = n;
                    }
                    let looped = at == start;
                    if looped && path.len() < 3 {
                        return Err("辅助线存在来回重叠段，请修正后量取。".into());
                    }
                    let mut m = Mark::new(
                        if looped { Tool::Area } else { Tool::Length },
                        path,
                        self.color,
                    );
                    m.text = "辅助线".into();
                    m.check()?;
                    marks.push(m)
                }
            }
        }
        self.add_marks(marks)
    }
}
