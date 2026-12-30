use crate::{
    geo::*,
    reader::{Res, ink, round, text},
    scene::*,
};
use acadrust::{
    Color, Vector3 as V,
    entities::proxy_graphics::{
        CheckedProxyGraphicRecord as R, CheckedProxyGraphics, ProxyGraphicCommand as C,
    },
};
use std::f64::consts::TAU;

pub(crate) fn proxy_matrix(a: [f64; 16]) -> Frame {
    // DWG record 29 uses the final column for translation. A pure
    // rotation has no translation to infer the layout from, so keep the
    // standard convention. Some old writers use the transposed form.
    let col = a[3].abs() + a[7].abs() + a[11].abs() > 1e-10
        || a[12].abs() + a[13].abs() + a[14].abs() <= 1e-10;
    let axis = |i: usize| {
        if col {
            vec3(a[i], a[4 + i], a[8 + i])
        } else {
            vec3(a[i * 4], a[i * 4 + 1], a[i * 4 + 2])
        }
    };
    Frame {
        x: axis(0),
        y: axis(1),
        z: axis(2),
        o: axis(3),
    }
}
impl ProxyAudit {
    fn skipped(&mut self, typ: u32) {
        if self.unapplied.len() < 32 || self.unapplied.contains_key(&typ) {
            *self.unapplied.entry(typ).or_default() += 1;
        } else {
            self.other_unapplied += 1;
        }
    }
    fn ignored(&self) -> usize {
        self.other_unapplied + self.unapplied.values().sum::<usize>()
    }
    fn bounds(&mut self, g: Frame, pair: [V; 2]) {
        let [a, b] = pair;
        let mut bounds = self.extent_hint.unwrap_or_default();
        for x in [a.x, b.x] {
            for y in [a.y, b.y] {
                for z in [a.z, b.z] {
                    let pt = g.pt(vec3(x, y, z));
                    if !pt.valid() {
                        return;
                    }
                    bounds.extend(pt);
                }
            }
        }
        if bounds.valid() {
            self.extent_hint = Some(bounds);
        }
    }
}
pub(crate) fn legacy_text(bytes: &[u8], page: &str) -> (String, bool) {
    use acadrust::io::dxf::code_page::{decode_legacy_escapes_in, try_encoding_from_code_page};
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if let Some(enc) = try_encoding_from_code_page(page.trim()) {
        let (text, errors) = enc.decode_without_bom_handling(bytes);
        return (
            decode_legacy_escapes_in(&text, enc),
            errors || !enc.is_faithful(),
        );
    }
    let declared_utf8 = matches!(
        page.trim().to_ascii_lowercase().as_str(),
        "utf8" | "utf-8" | "unicode"
    );
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.into(), !bytes.is_ascii() && !declared_utf8),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}
pub(crate) fn circle3(meta: &Meta, g: Frame, a: V, b: V, c: V, full: bool) -> Option<Shape> {
    // Solve the original three points in their own plane, then project the axes.
    // A nonuniform block transform or a tilted plane need not remain circular in XY.
    let dot = |x: V, y: V| x.x * y.x + x.y * y.y + x.z * y.z;
    let x = unit(b - a);
    let normal = cross(b - a, c - a);
    if dot(normal, normal) < 1e-28 {
        return None;
    }
    let y = unit(cross(normal, x));
    let flat = |q: V| p(dot(q - a, x), dot(q - a, y));
    let arc = Arc2::three(p(0., 0.), flat(b), flat(c))?;
    Some(Shape::ellipse(
        meta,
        if full { "CIRCLE" } else { "ARC" },
        g.pt(a + x * arc.c.x + y * arc.c.y),
        xy(g.dir(x * arc.r)),
        xy(g.dir(y * arc.r)),
        arc.start,
        if full { TAU } else { arc.sweep },
    ))
}
pub fn display(s: &mut Scene, m: &Meta, f: Frame, raw: Option<&[u8]>) -> Res<()> {
    let first = s.items.len();
    s.proxy_occurrences += 1;
    let mut audit = ProxyAudit {
        cache_bytes: raw.map_or(0, |r| r.len()),
        ..Default::default()
    };
    let log = |s: &mut Scene, status: &'static str, reason: &'static str, details: ProxyAudit| {
        if s.proxy_log.len() >= 50_000 {
            return;
        }
        let count = s.items.len() - first;
        let index = s.proxy_log.len();
        for shape in &mut s.items[first..] {
            shape.proxy_origin = Some(index);
        }
        s.proxy_log.push(ProxyRecord {
            id: m.id.clone(),
            class: m.proxy.clone(),
            layer: s.layers[m.layer].name.clone(),
            status,
            reason,
            first_index: (count > 0).then_some(first),
            shape_count: count,
            ignored_records: details.ignored(),
            details,
        });
    };
    let issue = |s: &mut Scene, reason: &'static str, audit: ProxyAudit| {
        s.missing += 1;
        s.note(reason, format!("#{}  {}  ·  {reason}", m.id, m.proxy));
        log(s, "missing", reason, audit);
    };
    let Some(data) = raw else {
        issue(s, "没有显示缓存", audit);
        return Ok(());
    };
    let decoded = match CheckedProxyGraphics::decode_checked(data) {
        Ok(d) => d,
        Err(e) => {
            audit.framing_error = Some(e.to_string());
            issue(s, "代理缓存不完整", audit);
            if s.details.len() < 160 {
                s.details.push(format!("#{}  {:?}", m.id, e));
            }
            return Ok(());
        }
    };
    let mut stage = crate::spatial::Model::proxy_stage(s.unit().1);
    let mut meta = m.clone();
    let mut frames = vec![f];
    let mut fill = false;
    let mut partial = false;
    audit.record_count = decoded.records.len();
    let mut list = Vec::new();
    for rec in decoded.records {
        let g = *frames.last().unwrap();
        let polygon = matches!(&rec, R::Command(C::Polygon(_)));
        if let R::Command(ref command) = rec {
            if s.space.is_none() {
                crate::spatial_input::proxy_command(&mut stage, &meta, g, command, fill);
            }
            match command {
                C::CircularArc { arc_type, .. } | C::CircularArc3 { arc_type, .. }
                    if *arc_type != 0 =>
                {
                    audit.skipped(command.record_type())
                }
                C::StyledUnicodeText(t)
                    if t.text_flags.iter().any(|v| *v)
                        || t.oblique_angle.abs() > 1e-10
                        || (t.tracking - 1.).abs() > 1e-10
                        || !t.font_file.is_empty()
                        || !t.big_font_file.is_empty() =>
                {
                    audit.skipped(38)
                }
                _ => {}
            }
        }
        let item = match rec {
            R::FillOff => {
                fill = false;
                continue;
            }
            R::UnicodeText(t) => text(
                &meta,
                "TEXT",
                g,
                t.position,
                t.height,
                xy(t.direction).angle(),
                t.width_factor,
                &t.text,
                0,
                0,
            ),
            R::Unknown {
                record_type: typ @ (8 | 9),
                data,
            } => {
                let Some(mesh) = crate::spatial_mesh::Mesh::decode(typ, &data, g) else {
                    partial = true;
                    audit.skipped(typ);
                    continue;
                };
                let (shape, faces) = mesh.emit(&mut stage, &meta);
                if !faces || mesh.traits {
                    audit.skipped(typ);
                }
                if !faces {
                    partial = true;
                }
                shape
            }
            R::Unknown {
                record_type: 34,
                data,
            } if data == [0; 8] => {
                audit.skipped(34);
                if s.details.len() < 150 {
                    s.details
                        .push(format!("#{}  代理记录 34（8 字节全零）未应用", m.id));
                }
                continue;
            }
            R::Unknown { record_type, .. } => {
                partial = true;
                audit.skipped(record_type);
                continue;
            }
            R::Command(cmd) => match cmd {
                C::Extents(pair) => {
                    audit.bounds(g, pair);
                    continue;
                }
                C::EncodedColor(n) => {
                    match n >> 24 {
                        0xC2 => meta.color = n & 0xffffff,
                        0xC3 if n & 0xffff <= 256 => {
                            meta.color = ink(
                                Color::from_index((n & 0xffff) as i16),
                                s.layers[m.layer].color,
                                m.color,
                            )
                        }
                        0xC0 => meta.color = s.layers[m.layer].color,
                        0xC1 => meta.color = m.color,
                        _ => audit.skipped(22),
                    }
                    continue;
                }
                C::PushTransform(mat) => {
                    if frames.len() >= 1024 {
                        partial = true;
                        audit.skipped(29);
                        break;
                    }
                    frames.push(g.then(proxy_matrix(mat)));
                    continue;
                }
                C::PopTransform => {
                    if frames.len() > 1 {
                        frames.pop();
                    } else {
                        partial = true;
                    }
                    continue;
                }
                C::ColorIndex(n) => {
                    if n <= 256 {
                        meta.color = ink(
                            Color::from_index(n as i16),
                            s.layers[m.layer].color,
                            m.color,
                        );
                    } else {
                        audit.skipped(14);
                    }
                    continue;
                }
                C::Fill(b) => {
                    fill = b;
                    continue;
                }
                C::Circle {
                    center,
                    radius,
                    normal,
                } => {
                    let mut frame = g.then(Frame::basis(normal));
                    frame.o = g.at(center);
                    round(&meta, "CIRCLE", frame, V::ZERO, radius, 0., TAU)
                }
                C::CircularArc {
                    center,
                    radius,
                    normal,
                    start_direction,
                    sweep_angle,
                    ..
                } => {
                    let u = unit(start_direction) * radius;
                    let v = unit(cross(normal, u)) * radius;
                    Shape::ellipse(
                        &meta,
                        "ARC",
                        g.pt(center),
                        xy(g.dir(u)),
                        xy(g.dir(v)),
                        0.,
                        sweep_angle,
                    )
                }
                C::Circle3([a, b, c])
                | C::CircularArc3 {
                    points: [a, b, c], ..
                } => {
                    let full = matches!(cmd, C::Circle3(_));
                    let Some(sh) = circle3(&meta, g, a, b, c, full) else {
                        partial = true;
                        audit.skipped(if full { 3 } else { 5 });
                        continue;
                    };
                    sh
                }
                C::Polyline(v) | C::Polygon(v) | C::PolylineWithNormal { vertices: v, .. } => {
                    let mut pts = v.into_iter().map(|v| g.pt(v)).collect::<Vec<_>>();
                    if pts.len() < 2 {
                        partial = true;
                        continue;
                    }
                    let repeated = pts[0].dist(*pts.last().unwrap()) < 1e-8;
                    if repeated {
                        pts.pop();
                    }
                    let mut shape =
                        Shape::path(&meta, "LWPOLYLINE", Track::new(pts, repeated || polygon));
                    shape.filled = fill && (polygon || repeated);
                    shape
                }
                C::StyledUnicodeText(t) => text(
                    &meta,
                    "TEXT",
                    g,
                    t.position,
                    t.height,
                    xy(t.direction).angle(),
                    t.width_factor,
                    &t.text,
                    0,
                    0,
                ),
                C::LegacyText(t) => {
                    let (decoded, uncertain) = legacy_text(&t.text, &s.code_page);
                    if uncertain {
                        audit.text_encoding_issues += 1;
                    }
                    if t.styling.is_some() {
                        audit.skipped(11);
                    }
                    text(
                        &meta,
                        "TEXT",
                        g,
                        t.position,
                        t.height,
                        xy(t.direction).angle(),
                        t.width_factor,
                        &decoded,
                        0,
                        0,
                    )
                }
                other => {
                    audit.skipped(other.record_type());
                    continue;
                }
            },
        };
        list.push(item);
    }
    // AEC placeholders contain only their class name and an axis-aligned envelope.
    let name = m.proxy.to_ascii_uppercase().replacen("AEC_", "AECDB", 1);
    let labelled = list.iter().any(|it| {
        it.label.as_ref().is_some_and(|l| {
            let label = l.value.split(" (").next().unwrap_or_default().trim();
            label.eq_ignore_ascii_case(&m.proxy) || label.eq_ignore_ascii_case(&name)
        })
    });
    let boxes = list.iter().filter(|it| !it.paths.is_empty()).all(|it| {
        it.paths.iter().all(|t| {
            t.knots.len() <= 5
                && edges(&t.knots, t.closed)
                    .all(|(a, b)| (a.pt.x - b.x).abs() < 1e-6 || (a.pt.y - b.y).abs() < 1e-6)
        })
    });
    if labelled && boxes {
        if audit.extent_hint.is_none() {
            let mut b = Bounds::default();
            for t in list.iter().flat_map(|it| &it.paths) {
                b.union(t.bounds());
            }
            if b.valid() {
                audit.extent_hint = Some(b);
            }
        }
        issue(s, "仅有类名和占位外框", audit);
        return Ok(());
    }
    if s.space.is_none() {
        s.model.commit_proxy(stage);
    }
    if list.is_empty() {
        issue(s, "没有可用代理几何", audit);
        return Ok(());
    }
    let count = list.len();
    for (i, mut item) in list.into_iter().enumerate() {
        item.meta.id = format!("{}:{}", m.id, i + 1);
        s.push(item)?
    }
    if s.items.len() == first {
        issue(s, "没有有效的代理几何", audit);
        return Ok(());
    }
    s.shown += 1;
    if partial || frames.len() != 1 || s.items.len() - first != count {
        s.missing += 1;
        s.note(
            "代理缓存仅部分解码",
            format!("#{}  {}  ·  代理缓存仅部分解码", m.id, m.proxy),
        );
        log(s, "partial", "代理缓存仅部分解码", audit);
    } else if audit.ignored() > 0 || audit.text_encoding_issues > 0 {
        log(s, "review", "显示属性或文字编码待核对", audit)
    } else {
        log(s, "display", "", audit)
    }
    Ok(())
}

/// The report refers to the loaded source, even when some working-copy shapes have since moved.
impl crate::page::Page {
    pub fn proxy_audit(&mut self, problems: bool) {
        use crate::measure::num;
        use crate::studio::{Jump, Report, Sheet};
        let scene = &self.s;
        let mut rep = Report::new(
            if problems {
                "待核代理"
            } else {
                "代理缓存明细"
            },
            format!(
                "源文件 {} 项 · 展开 {} 次 · 编码 {}",
                scene.proxy,
                scene.proxy_occurrences,
                if scene.code_page.is_empty() {
                    "未知"
                } else {
                    &scene.code_page
                }
            ),
        );
        let mut sheet = Sheet::new(
            "代理实例",
            &[
                "状态",
                "原始类型",
                "来源路径",
                "图层",
                "说明",
                "缓存字节",
                "记录数量",
                "生成图形",
                "未应用记录",
                "未完整应用类型及次数",
                "其他待核记录",
                "文字编码问题",
                "声明编码",
                "首图元序号",
                "缓存结构错误",
                "参考左下 X",
                "参考左下 Y",
                "参考右上 X",
                "参考右上 Y",
            ],
        );
        let mut by_type = std::collections::BTreeMap::<&str, [usize; 5]>::new();
        let mut n = 0;
        for record in &scene.proxy_log {
            let (k, label) = match record.status {
                "display" => (0, "已显示"),
                "review" => (1, "待核对"),
                "partial" => (2, "部分显示"),
                _ => (3, "缺失"),
            };
            let stats = by_type.entry(&record.class).or_default();
            stats[k] += 1;
            stats[4] += record.shape_count;
            if problems && k == 0 {
                continue;
            }
            let audit = &record.details;
            let attrs = audit
                .unapplied
                .iter()
                .map(|(code, n)| format!("{code} × {n}"))
                .collect::<Vec<_>>()
                .join("，");
            let prefix = format!("{}:", record.id);
            let first = record.first_index.and_then(|start| {
                (start
                    ..start
                        .saturating_add(record.shape_count)
                        .min(scene.items.len()))
                    .find(|&i| {
                        !scene.items[i].suppressed && scene.items[i].meta.id.starts_with(&prefix)
                    })
            });
            let hint = first
                .map(Jump::Shape)
                .or_else(|| audit.extent_hint.map(Jump::Focus))
                .unwrap_or(Jump::None);
            let where_to = if first.is_some() {
                "定位图元"
            } else if audit.extent_hint.is_some() {
                "定位包围盒"
            } else {
                "位置未知"
            };
            rep.row(
                format!("{label}  ·  {}  #{}", record.class, record.id),
                format!(
                    "{where_to}  ·  {}  {}",
                    record.layer,
                    if record.reason.is_empty() {
                        "显示缓存"
                    } else {
                        record.reason
                    }
                ),
                hint,
            );
            rep.color([0x15927b, 0x9a6f14, 0xc97c25, 0xbd4234][k]);
            let span = audit.extent_hint;
            sheet.push(vec![
                label.into(),
                (&record.class).into(),
                (&record.id).into(),
                (&record.layer).into(),
                record.reason.into(),
                audit.cache_bytes.into(),
                audit.record_count.into(),
                record.shape_count.into(),
                record.ignored_records.into(),
                attrs.into(),
                audit.other_unapplied.into(),
                audit.text_encoding_issues.into(),
                (&scene.code_page).into(),
                record.first_index.map(|v| v as f64).into(),
                audit.framing_error.as_deref().unwrap_or("").into(),
                span.map(|b| b.lo.x).into(),
                span.map(|b| b.lo.y).into(),
                span.map(|b| b.hi.x).into(),
                span.map(|b| b.hi.y).into(),
            ]);
            n += 1;
        }
        let mut summary = Sheet::new(
            "所有类别汇总",
            &[
                "源文件",
                "SHA-256",
                "原始类型",
                "已显示",
                "待核对",
                "部分显示",
                "缺失",
                "缓存生成图形",
                "收录上限截断",
            ],
        );
        let truncated = scene.proxy_occurrences > scene.proxy_log.len();
        for (name, [a, b, c, d, e]) in by_type {
            summary.push(vec![
                (&scene.name).into(),
                (&scene.hash).into(),
                name.into(),
                a.into(),
                b.into(),
                c.into(),
                d.into(),
                e.into(),
                if truncated { "是" } else { "否" }.into(),
            ]);
        }
        if n == 0 {
            rep.row(
                "没有符合条件的代理实例",
                "请结合图纸读取信息核对源文件和当前空间",
                Jump::None,
            );
        }
        if truncated {
            rep.row(
                "明细达到 50,000 条上限",
                "类别汇总按已收录的实例计算",
                Jump::None,
            );
        }
        if scene.space.is_some() {
            rep.row(
                "当前为布局",
                "投影模型中的代理请在模型空间查看明细",
                Jump::None,
            );
        }
        let mut info = Sheet::new("范围说明", &["项目", "内容"]);
        for (key, v) in [
            ("文件", scene.name.clone()),
            ("SHA-256", scene.hash.clone()),
            ("文件版本", scene.version.clone()),
            ("图纸单位", scene.unit().0.to_owned()),
            (
                "毫米系数",
                self.scale().mm.map(num).unwrap_or_else(|| "未校准".into()),
            ),
            (
                "清单范围",
                if problems {
                    "待核对、部分显示、缺失"
                } else {
                    "所有已记录的实例"
                }
                .to_string(),
            ),
            ("实例总数", scene.proxy_occurrences.to_string()),
            ("清单收录", n.to_string()),
            (
                "图元序号",
                "从 0 开始，指向初次载入时的图形。包围盒只供定位，不作为可量算图形。".into(),
            ),
            (
                "说明",
                "缓存还原用于二维显示。专业对象的参数、关联关系和用途仍需确认。".into(),
            ),
        ] {
            info.push(vec![key.into(), v.into()]);
        }
        rep.table(sheet);
        rep.table(summary);
        rep.table(info);
        self.report(rep);
    }
}
