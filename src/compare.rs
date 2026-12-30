//! Geometric comparison of visible 2D snapshots. Handles are provenance, never matching keys.
use crate::{edit::Transform, geo::*, measure::num, page::Page, reader::Res, scene::*, studio::*};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Diff {
    pub report: std::sync::Arc<Report>,
    pub added: HashSet<usize>,
    pub removed: Vec<Shape>,
    pub mode: u8,
    pub reference: String,
}
impl Diff {
    pub fn legend(&self) -> String {
        let mode = match self.mode {
            0 => "叠加",
            1 => "只看差异",
            2 => "只看新增",
            _ => "只看移除",
        };
        format!(
            "{}   +{}  −{}   ·   {}",
            mode,
            self.added.len(),
            self.removed.len(),
            self.reference
        )
    }
}
#[derive(PartialEq, Eq, Hash)]
struct Key {
    layer: String,
    kind: String,
    pen: u32,
    stroke: i64,
    fill: (bool, u8, bool, Option<[i64; 3]>),
    text: Option<(String, [i64; 6])>,
    edges: Vec<[i64; 6]>,
}
fn key(s: &Shape, layer: &str, step: f64) -> Res<Key> {
    let tick = |x: f64| (x / step).round() as i64;
    if s.bounds
        .lo
        .x
        .abs()
        .max(s.bounds.lo.y.abs())
        .max(s.bounds.hi.x.abs())
        .max(s.bounds.hi.y.abs())
        / step
        > 8e18
    {
        return Err("坐标过大，无法按当前精度进行匹配。".into());
    }
    let text = s.label.as_ref().map(|l| {
        (
            l.value.clone(),
            [
                tick(l.origin.x),
                tick(l.origin.y),
                tick(l.size),
                (l.angle.cos() * 1e7).round() as i64,
                (l.angle.sin() * 1e7).round() as i64,
                (l.width * 1e6).round() as i64,
            ],
        )
    });
    let mut path = vec![];
    for t in &s.paths {
        if t.knots.len() == 1 {
            let a = t.knots[0].pt;
            path.push([tick(a.x), tick(a.y), 0, 0, 0, 2]);
        }
        for (a, b) in edges(&t.knots, t.closed) {
            let (mut left, mut right, mut bulge) = (
                (tick(a.pt.x), tick(a.pt.y)),
                (tick(b.x), tick(b.y)),
                a.bulge,
            );
            if right < left {
                std::mem::swap(&mut left, &mut right);
                bulge = -bulge;
            }
            path.push([
                left.0,
                left.1,
                right.0,
                right.1,
                (bulge * 1e9).round() as i64,
                i64::from(t.closed),
            ])
        }
    }
    path.sort_unstable();
    Ok(Key {
        layer: layer.to_lowercase(),
        kind: s.kind.clone(),
        pen: s.meta.color,
        stroke: tick(s.stroke),
        fill: (
            s.filled,
            s.hatch_style,
            s.hatch_uncertain,
            s.hatch.map(|(angle, pitch)| {
                [
                    ((angle * 2.).cos() * 1e7).round() as i64,
                    ((angle * 2.).sin() * 1e7).round() as i64,
                    tick(pitch),
                ]
            }),
        ),
        text,
        edges: path,
    })
}
fn alignment(current: &Page, prev: &Page) -> Res<(Transform, String, f64)> {
    let (a, b) = (&current.studio.registration, &prev.studio.registration);
    let mm = current.scale().mm;
    let unit = match (mm, prev.scale().mm) {
        (Some(x), Some(y)) => Some(y / x),
        (None, None) if a.is_empty() && b.is_empty() => Some(1.),
        _ => None,
    };
    let step = mm.map_or(0.001, |k| 0.05 / k);
    if a.is_empty() && b.is_empty() {
        let scale = unit.ok_or("两图单位不一致，请校准或在两张图上分别指定基准点。")?;
        let label = if mm.is_some() {
            "按原点和图纸单位对齐"
        } else {
            "单位未知，按等比例原坐标对齐"
        };
        return Ok((
            Transform::new(p(0., 0.), p(0., 0.), scale, 0., false),
            label.into(),
            step,
        ));
    }
    if a.len() != 2 || b.len() != 2 {
        return Err("两张图需分别指定相同的两个基准点，或都清除基准。".into());
    }
    let (u, v) = (a[1] - a[0], b[1] - b[0]);
    if u.len() < 1e-9 || v.len() < 1e-9 {
        return Err("基准点距离过小。".into());
    }
    let factor = unit.unwrap_or(u.len() / v.len());
    let residual = (u.len() - v.len() * factor).abs();
    let rotation = u.angle() - v.angle();
    Ok((
        Transform::new(b[0], a[0], factor, rotation, false),
        format!(
            "两点对齐 · 次点偏差 {} {}",
            num(residual * mm.unwrap_or(1.)),
            if mm.is_some() { "mm" } else { "图纸单位" }
        ),
        step,
    ))
}
pub fn compare(now: &Page, prev: &Page) -> Res<Diff> {
    let (transform, alignment, step) = alignment(now, prev)?;
    let mut map = HashMap::<Key, Vec<usize>>::new();
    for (i, s) in now.s.items.iter().enumerate() {
        if s.visible(&now.s.layers) && now.within(s) {
            map.entry(key(s, &now.s.layers[s.meta.layer].name, step)?)
                .or_default()
                .push(i);
        }
    }
    let mut removed = Vec::new();
    let mut old_layers = vec![];
    let mut unchanged = 0usize;
    for s in prev.s.items.iter().filter(|s| s.visible(&prev.s.layers)) {
        let mut shape = s.clone();
        transform.shape(&mut shape)?;
        if !now.within(&shape) {
            continue;
        }
        let layer = &prev.s.layers[shape.meta.layer].name;
        let fingerprint = key(&shape, layer, step)?;
        if map.get_mut(&fingerprint).and_then(Vec::pop).is_some() {
            unchanged += 1;
            continue;
        }
        removed.push(shape);
        old_layers.push(layer.clone());
    }
    let mut added = map.into_values().flatten().collect::<Vec<_>>();
    added.sort_unstable();
    let mut report = Report::new(
        "图纸对比",
        format!(
            "新增 {}   移除 {}   一致 {unchanged}",
            added.len(),
            removed.len()
        ),
    );
    let mut summary = Sheet::new("对比条件", &["项目", "值"]);
    for (k, v) in [
        ("当前图", now.s.name.clone()),
        ("当前图指纹", now.s.hash.clone()),
        ("参照图", prev.s.name.clone()),
        ("参照图指纹", prev.s.hash.clone()),
        ("对齐", alignment.clone()),
        ("坐标量化步长（原图单位）", step.to_string()),
        (
            "范围",
            if now.studio.region.is_some() {
                "当前选区"
            } else {
                "两图可见图元"
            }
            .into(),
        ),
        ("一致", unchanged.to_string()),
        ("新增", added.len().to_string()),
        ("移除", removed.len().to_string()),
        ("当前图待核代理", now.s.missing.to_string()),
        ("参照图待核代理", prev.s.missing.to_string()),
    ] {
        summary.push(vec![k.into(), v.into()])
    }
    report.row(
        alignment,
        "坐标归入网格。移位对象可能同时产生增减项。",
        Jump::Command(Cmd::DiffMode),
    );
    report.row(
        "切换叠加或单看差异",
        "绿色为当前图新增，红色为参照图移除",
        Jump::Command(Cmd::DiffMode),
    );
    report.row("结束对比", &prev.s.name, Jump::Command(Cmd::StopDiff));
    let mut rows = Sheet::new(
        "差异明细",
        &[
            "变化",
            "图元路径",
            "图层",
            "类型",
            "中心 X",
            "中心 Y",
            "文字",
            "近似",
            "代理",
        ],
    );
    let mut by_layer = BTreeMap::<String, (usize, usize)>::new();
    for (is_new, shape, layer, idx) in added
        .iter()
        .map(|&i| {
            let s = &now.s.items[i];
            (true, s, &now.s.layers[s.meta.layer].name, Some(i))
        })
        .chain(
            removed
                .iter()
                .zip(old_layers.iter())
                .map(|(s, l)| (false, s, l, None)),
        )
    {
        let kind = if is_new { "新增" } else { "移除" };
        let pt = shape.bounds.center();
        let n = by_layer.entry(layer.clone()).or_default();
        if is_new {
            n.0 += 1
        } else {
            n.1 += 1
        }
        if report.rows.len() < 50_003 {
            report.row(
                format!("{}  {}   #{}", kind, shape.name(), shape.short_id()),
                layer,
                idx.map_or(Jump::Focus(shape.bounds), Jump::Shape),
            );
            report.color(if is_new { 0x18ab7c } else { 0xd85b4d });
        }
        rows.push(vec![
            kind.into(),
            (&shape.meta.id).into(),
            layer.into(),
            (&shape.kind).into(),
            pt.x.into(),
            pt.y.into(),
            shape
                .label
                .as_ref()
                .map_or(Cell::Empty, |l| (&l.value).into()),
            (if shape.approx { "是" } else { "否" }).into(),
            (&shape.meta.proxy).into(),
        ]);
    }
    let mut layer_sheet = Sheet::new("按图层", &["图层", "新增", "移除"]);
    for (name, (n, o)) in by_layer {
        layer_sheet.push(vec![name.into(), n.into(), o.into()]);
    }
    if rows.rows.len() > 50_000 {
        report.row(
            "仅展示前 50,000 条差异",
            "全部差异可导出到工作簿",
            Jump::None,
        );
    }
    report.table(summary);
    report.table(layer_sheet);
    report.table(rows);
    Ok(Diff {
        report: std::sync::Arc::new(report),
        added: added.into_iter().collect(),
        removed,
        mode: 0,
        reference: prev.s.name.clone(),
    })
}
