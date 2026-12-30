//! Conservative, repeatable cleanup of the 2D working copy. Geometry only.
//! No repair is attempted on the byte structure of a damaged DWG.
use crate::{geo::*, page::Page, reader::Res, scene::*, studio::*};
use std::collections::HashMap;

#[derive(PartialEq, Eq, Hash)]
struct Primitive {
    layer: usize,
    color: u32,
    width: u64,
    kind: u8,
    ends: [[u64; 2]; 2],
    curve: u64,
}
fn bits(v: f64) -> u64 {
    if v == 0. { 0 } else { v.to_bits() }
}
fn xy_key(v: Pt) -> [u64; 2] {
    [bits(v.x), bits(v.y)]
}
fn simple_key(s: &Shape) -> Option<Primitive> {
    if s.paths.len() != 1
        || s.filled
        || s.approx
        || s.label.is_some()
        || s.meta.reference.is_some()
        || !s.meta.block.is_empty()
        || !s.meta.proxy.is_empty()
        || !s.meta.parents.is_empty()
        || s.meta.id.contains('/')
    {
        return None;
    }
    let path = &s.paths[0];
    let (ty, ends, bend) = match s.kind.as_str() {
        "LINE" | "ARC" if path.knots.len() == 2 && !path.closed => {
            let mut k = [xy_key(path.knots[0].pt), xy_key(path.knots[1].pt)];
            let mut bulge = path.knots[0].bulge;
            if k[1] < k[0] {
                k.swap(0, 1);
                bulge = -bulge
            }
            (if s.kind == "LINE" { 0 } else { 1 }, k, bits(bulge))
        }
        "CIRCLE" if path.closed => (
            2,
            [xy_key(s.bounds.lo), xy_key(s.bounds.hi)],
            bits(s.radius?),
        ),
        _ => return None,
    };
    Some(Primitive {
        layer: s.meta.layer,
        color: s.meta.color,
        width: bits(s.stroke),
        kind: ty,
        ends,
        curve: bend,
    })
}
impl Page {
    pub fn audit_candidates(&self) -> Vec<(usize, Option<usize>)> {
        let mut known = HashMap::new();
        let mut out = vec![];
        for i in self.scope() {
            let it = &self.s.items[i];
            if self.uneditable(it) {
                continue;
            }
            let Some(key) = simple_key(it) else { continue };
            if key.ends[0] == key.ends[1] {
                out.push((i, None))
            } else if let Some(&old) = known.get(&key) {
                out.push((i, Some(old)))
            } else {
                known.insert(key, i);
            }
        }
        out
    }
    pub fn audit_report(&mut self) -> Res<()> {
        let issues = self.audit_candidates();
        if issues.len() > 300_000 {
            return Err("需清理的图形过多，请按选区缩小范围。".into());
        }
        let mut rep = Report::new(
            "图纸检查",
            format!("可清理 {} 项 · 仅处理二维工作副本", issues.len()),
        );
        let mut sheet = Sheet::new(
            "清理候选",
            &[
                "问题",
                "句柄",
                "保留句柄",
                "图层",
                "类型",
                "中心 X",
                "中心 Y",
            ],
        );
        let mut diag = Sheet::new("读取风险", &["项目", "数量"]);
        if !issues.is_empty() {
            rep.row(
                "清理可见范围内的重复和零长图元",
                "保留第一条，执行前会再次确认",
                Jump::Command(Cmd::CleanGeometry),
            );
        }
        for (name, &n) in &self.s.issues {
            rep.row(
                format!("读图提示 · {name}"),
                format!("{n} 项，仅报告，不参与自动清理"),
                Jump::None,
            );
            diag.push(vec![name.into(), n.into()]);
        }
        if self.scale().mm.is_none() {
            rep.row("测量比例未校准", "请用一段已知距离校准", Jump::None);
            diag.push(vec!["无可用毫米比例".into(), 1usize.into()]);
        }
        for &(i, old) in &issues {
            let item = &self.s.items[i];
            let reason = if old.is_some() {
                "重合图元"
            } else {
                "零长图元"
            };
            let keep = old.map(|j| self.s.items[j].meta.id.as_str()).unwrap_or("");
            let layer = &self.s.layers[item.meta.layer].name;
            if rep.rows.len() < 50000 {
                rep.row(
                    format!("{reason}  ·  #{}", item.meta.id),
                    format!(
                        "{layer}  {}",
                        if keep.is_empty() {
                            String::new()
                        } else {
                            format!("保留 #{keep}")
                        }
                    ),
                    Jump::Shape(i),
                );
            }
            let p = item.bounds.center();
            sheet.push(vec![
                reason.into(),
                (&item.meta.id).into(),
                keep.into(),
                layer.into(),
                (&item.kind).into(),
                p.x.into(),
                p.y.into(),
            ]);
        }
        if rep.rows.is_empty() {
            rep.row(
                "未发现符合清理条件的可见图元",
                "仅查同层同色同线宽的独立直线、弧和圆",
                Jump::None,
            )
        }
        rep.table(sheet);
        rep.table(diag);
        self.studio.matches = issues.into_iter().map(|(i, _)| i).collect();
        self.report(rep);
        Ok(())
    }
    pub fn clean_geometry(&mut self, ids: Vec<(usize, Option<usize>)>) -> Res<usize> {
        if ids.is_empty() || ids.len() > 300_000 {
            return Err("没有可清理项或数量过多，请重新检查范围。".into());
        }
        let n = ids.len();
        let changes = ids
            .into_iter()
            .map(|(i, _)| {
                let mut s = self.s.items[i].clone();
                s.suppressed = true;
                (i, s)
            })
            .collect();
        self.apply_edit(changes, vec![])?;
        Ok(n)
    }
}
