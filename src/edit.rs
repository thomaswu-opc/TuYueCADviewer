//! Editing works on expanded XY shapes. Source DWG/DXF bytes are never opened for writing.
use crate::{
    geo::*,
    page::{Page, Pane},
    reader::Res,
    scene::*,
    studio::{Cmd, value},
};
use std::f64::consts::TAU;

#[derive(Clone, Copy)]
pub struct Transform {
    from: Pt,
    to: Pt,
    k: f64,
    angle: f64,
    mirror: bool,
}
impl Transform {
    pub fn new(from: Pt, to: Pt, k: f64, angle: f64, mirror: bool) -> Self {
        Self {
            from,
            to,
            k,
            angle,
            mirror,
        }
    }
    pub fn apply(self, q: Pt) -> Pt {
        let mut v = q - self.from;
        if self.mirror {
            v.y = -v.y
        }
        self.to + v.rotate(self.angle) * self.k
    }
    fn direction(self, a: f64) -> f64 {
        self.angle + if self.mirror { -a } else { a }
    }
    pub fn shape(self, s: &mut Shape) -> Res<()> {
        if !self.k.is_finite() || self.k <= 0. || !self.angle.is_finite() {
            return Err("无效的图元变换。".into());
        }
        for t in &mut s.paths {
            for node in &mut t.knots {
                node.pt = self.apply(node.pt);
                if self.mirror {
                    node.bulge = -node.bulge;
                }
            }
        }
        for (_, pt) in &mut s.anchors {
            *pt = self.apply(*pt)
        }
        s.stroke *= self.k;
        s.radius = s.radius.map(|r| r * self.k);
        s.hatch = s
            .hatch
            .map(|(theta, gap)| (self.direction(theta), gap * self.k));
        s.bounds = Bounds::default();
        if let Some(l) = &mut s.label {
            l.origin = self.apply(l.origin);
            l.size *= self.k;
            l.angle = self.direction(l.angle);
            if self.mirror {
                l.valign = 2 - l.valign
            }
            s.bounds = Shape::text(&s.meta, &s.kind, l.clone()).bounds;
        }
        if !s.finish() {
            return Err("变换后坐标无效，已取消本次修改。".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Clip {
    pub shape: Shape,
    pub layer: String,
}
struct Delta {
    swap: Vec<(usize, Shape)>,
    extra: Vec<Shape>,
    count: usize,
    before: u64,
    after: u64,
}
impl Delta {
    fn apply(&mut self, scene: &mut Scene, forward: bool) {
        for (i, s) in &mut self.swap {
            std::mem::swap(&mut scene.items[*i], s)
        }
        if forward {
            scene.items.append(&mut self.extra)
        } else {
            self.extra = scene.items.split_off(scene.items.len() - self.count)
        }
    }
}
#[derive(Default)]
pub struct Editor {
    undo: Vec<Delta>,
    redo: Vec<Delta>,
    serial: u64,
    current: u64,
    saved: u64,
    pub next_handle: u64,
}
impl Editor {
    pub fn dirty(&self) -> bool {
        self.current != self.saved
    }
    pub fn changed(&self) -> bool {
        self.current != 0
    }
    pub fn exported(&mut self) {
        self.saved = self.current;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
impl Scene {
    pub fn reindex(&mut self) {
        self.centers.clear();
        self.points = 0;
        for l in &mut self.layers {
            l.count = 0
        }
        for (i, it) in self.items.iter().enumerate() {
            if it.suppressed {
                continue;
            }
            self.layers[it.meta.layer].count += 1;
            self.points += it.paths.iter().map(|t| t.knots.len()).sum::<usize>();
            for (kind, pt) in &it.anchors {
                if kind == "圆心" && !it.bounds.contains(*pt) {
                    self.centers.push((i, *pt))
                }
            }
        }
        self.finish();
    }
}
pub fn bounds_of<'a>(shapes: impl Iterator<Item = &'a Shape>) -> Bounds {
    let mut b = Bounds::default();
    for item in shapes {
        b.union(item.bounds)
    }
    b
}
impl Page {
    fn new_id(&mut self) -> String {
        self.studio.editor.next_handle += 1;
        format!("TY-{:X}", self.studio.editor.next_handle)
    }
    fn meta_new(&mut self) -> Meta {
        let layer = self.s.layer("TY-EDIT", 0xffc04d, true);
        Meta {
            id: self.new_id(),
            layer,
            color: self.color,
            ..Meta::default()
        }
    }
    pub fn uneditable(&self, it: &Shape) -> bool {
        self.studio.locked.contains(&it.meta.layer)
            || it
                .meta
                .parents
                .iter()
                .any(|n| self.studio.locked.contains(n))
    }
    fn edit_targets(&self) -> Res<Vec<usize>> {
        let ids = self.selection()?;
        if ids.iter().any(|&i| self.uneditable(&self.s.items[i])) {
            return Err("选区包含锁定图层，未执行任何修改。".into());
        }
        Ok(ids)
    }
    fn changed_geometry(&mut self) {
        for r in &mut self.s.references {
            r.loaded = None;
        }
        for shape in &self.s.items {
            if !shape.suppressed
                && let Some((i, src)) = &shape.meta.reference
                && let Some(r) = self.s.references.get_mut(*i)
                && r.loaded.is_none()
            {
                r.loaded = Some(src.clone());
            }
        }
        self.s.reindex();
        self.sel = None;
        self.highlighted = None;
        self.studio.region = None;
        self.studio.registration.clear();
        self.studio.report = Default::default();
        self.studio.frames.clear();
        self.studio.frame_sources.clear();
        self.results.clear();
        self.layer_change();
        self.pane(Pane::Properties);
    }
    pub fn apply_edit(
        &mut self,
        mut swapped: Vec<(usize, Shape)>,
        mut extra: Vec<Shape>,
    ) -> Res<()> {
        if swapped.is_empty() && extra.is_empty() {
            return Err("没有可修改的图元。".into());
        }
        if self.s.items.len() + extra.len() > 1_500_000 {
            return Err("编辑后图元数超出限制。".into());
        }
        if self.s.points
            + extra
                .iter()
                .flat_map(|s| s.paths.iter())
                .map(|t| t.knots.len())
                .sum::<usize>()
            > 7_000_000
        {
            return Err("新增几何过多，请分区操作。".into());
        }
        swapped.sort_unstable_by_key(|s| s.0);
        if swapped.windows(2).any(|a| a[0].0 == a[1].0)
            || swapped.iter().any(|(i, _)| *i >= self.s.items.len())
        {
            return Err("操作中有重复或失效的图元引用。".into());
        }
        for s in swapped
            .iter_mut()
            .map(|it| &mut it.1)
            .chain(extra.iter_mut())
        {
            if !s.suppressed && (s.meta.layer >= self.s.layers.len() || !s.finish()) {
                return Err("包含无效几何，取消整个操作。".into());
            }
        }
        let e = &mut self.studio.editor;
        e.serial += 1;
        let mut d = Delta {
            swap: swapped,
            count: extra.len(),
            extra,
            before: e.current,
            after: e.serial,
        };
        d.apply(&mut self.s, true);
        e.current = e.serial;
        e.undo.push(d);
        e.redo.clear();
        if e.undo.len() > 60 {
            e.undo.remove(0);
        }
        self.changed_geometry();
        Ok(())
    }
    pub fn edit_history(&mut self, redo: bool) -> Res<()> {
        let e = &mut self.studio.editor;
        let mut change =
            (if redo { e.redo.pop() } else { e.undo.pop() }).ok_or("没有可恢复的图元编辑。")?;
        change.apply(&mut self.s, redo);
        if redo {
            e.current = change.after;
            e.undo.push(change)
        } else {
            e.current = change.before;
            e.redo.push(change)
        }
        self.changed_geometry();
        Ok(())
    }
    pub fn collect_clip(&self) -> Res<Vec<Clip>> {
        let ids = self.selection()?;
        Ok(ids
            .into_iter()
            .map(|i| {
                let s = &self.s.items[i];
                Clip {
                    shape: s.clone(),
                    layer: self.s.layers[s.meta.layer].name.clone(),
                }
            })
            .collect())
    }
    pub fn paste_clip(&mut self, at: Pt) -> Res<()> {
        let b = bounds_of(self.studio.shapes.iter().map(|s| &s.shape));
        if !b.valid() {
            return Err("请先复制图元。".into());
        }
        let tr = Transform::new(b.lo, at, 1., 0., false);
        let mut extra = vec![];
        for entry in std::mem::take(&mut self.studio.shapes) {
            let mut s = entry.shape;
            tr.shape(&mut s)?;
            s.meta.layer = self.s.layer(&entry.layer, s.meta.color, true);
            s.meta.parents.clear();
            s.meta.block.clear();
            s.meta.id = self.new_id();
            s.meta.reference = None;
            if self.uneditable(&s) {
                return Err("粘贴目标图层已锁定。".into());
            }
            extra.push(s)
        }
        self.apply_edit(vec![], extra)
    }
    pub fn simple_edit(&mut self, c: Cmd) -> Res<()> {
        let mut ids = self.edit_targets()?;
        if c == Cmd::Explode {
            let blocks: std::collections::HashSet<String> = ids
                .iter()
                .filter_map(|&i| {
                    self.s.items[i]
                        .meta
                        .id
                        .split_once('/')
                        .map(|(s, _)| s.to_string())
                })
                .collect();
            if blocks.is_empty() {
                return Err("请选择块实例中的图元。".into());
            }
            ids = self
                .s
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    (!s.suppressed
                        && s.meta
                            .id
                            .split_once('/')
                            .is_some_and(|(k, _)| blocks.contains(k)))
                    .then_some(i)
                })
                .collect();
            if ids.iter().any(|&i| self.uneditable(&self.s.items[i])) {
                return Err("块含锁定图层，请先解锁。".into());
            }
        }
        let mut swap = vec![];
        for i in ids {
            let mut s = self.s.items[i].clone();
            if c == Cmd::Delete {
                s.suppressed = true
            } else {
                s.meta.id = self.new_id();
                s.meta.reference = None;
                s.meta.block.clear();
                s.meta.parents.clear();
            }
            swap.push((i, s))
        }
        self.apply_edit(swap, vec![])
    }
    fn transform_edit(&mut self, c: Cmd, tr: Transform) -> Res<()> {
        let ids = self.edit_targets()?;
        let mut changed = vec![];
        let mut added = vec![];
        for i in ids {
            let mut s = self.s.items[i].clone();
            tr.shape(&mut s)?;
            if c == Cmd::Copy {
                s.meta.id = self.new_id();
                s.meta.reference = None;
                s.meta.block.clear();
                s.meta.parents.clear();
                added.push(s)
            } else {
                changed.push((i, s))
            }
        }
        self.apply_edit(changed, added)
    }
    pub fn edit_input(&mut self, c: Cmd, text: &str) -> Res<()> {
        use Cmd::*;
        if matches!(c, Scale | Rotate) {
            let ids = self.edit_targets()?;
            let center = self
                .studio
                .origin
                .unwrap_or_else(|| bounds_of(ids.iter().map(|&i| &self.s.items[i])).center());
            let x = value(text)?;
            let t = if c == Scale {
                if !(1e-8..=1e8).contains(&x) {
                    return Err("请输入有效的正比例因子。".into());
                }
                Transform::new(center, center, x, 0., false)
            } else {
                Transform::new(center, center, 1., x.to_radians(), false)
            };
            return self.transform_edit(c, t);
        }
        let mut swap = vec![];
        if c == NumberText {
            if self.studio.region.is_none() {
                return Err("请先确定文字编号范围。".into());
            }
            let mut fields = text.split('|');
            let prefix = fields.next().unwrap_or_default();
            let seed = fields.next().unwrap_or_default().trim();
            let suffix = fields.next().unwrap_or_default();
            if seed.is_empty()
                || seed.len() > 12
                || !seed.bytes().all(|c| c.is_ascii_digit())
                || fields.next().is_some()
            {
                return Err("格式为 前缀|首号|后缀。示例 D-|001|，首号可含前导零。".into());
            }
            let first = seed.parse::<u64>().map_err(|_| "起始号无效。")?;
            let mut ids = self
                .scope()
                .into_iter()
                .filter(|&i| self.s.items[i].label.is_some())
                .collect::<Vec<_>>();
            if ids.is_empty() || ids.len() > 50000 {
                return Err("请框选 1 至 50000 段 CAD 文字。".into());
            }
            crate::analyze::sort_text(&self.s, &mut ids);
            for (n, i) in ids.into_iter().enumerate() {
                let s = &self.s.items[i];
                if self.uneditable(s) {
                    return Err("选区包含已锁定的文字，未修改任何编号。".into());
                }
                let mut label = s.label.clone().ok_or("文字内容已变化。")?;
                label.value = format!(
                    "{prefix}{:0width$}{suffix}",
                    first + n as u64,
                    width = seed.len()
                );
                let mut it = Shape::text(&s.meta, &s.kind, label);
                it.approx = s.approx;
                swap.push((i, it))
            }
            return self.apply_edit(swap, vec![]);
        }
        if c == EditText {
            if text.trim().is_empty() {
                return Err("文字不能为空。".into());
            }
            let i = self.sel.ok_or("先点选一段文字。")?;
            let orig = &self.s.items[i];
            if self.uneditable(orig) {
                return Err("文字所在图层已锁定。".into());
            }
            let mut l = orig.label.clone().ok_or("该图元没有可编辑的文字。")?;
            l.value = text.to_string();
            swap.push((i, Shape::text(&orig.meta, &orig.kind, l)))
        } else {
            let (before, after) = text.split_once('|').ok_or("输入格式为 旧文字|新文字。")?;
            if before.is_empty() {
                return Err("查找内容不能为空。".into());
            }
            for i in self.scope() {
                let s = &self.s.items[i];
                if self.uneditable(s) {
                    continue;
                }
                if let Some(mut l) = s.label.clone()
                    && l.value.contains(before)
                {
                    let n = l.value.matches(before).count();
                    if n.saturating_mul(after.len()) + l.value.len() > 256 * 1024 {
                        return Err("替换后的文字太长。".into());
                    }
                    l.value = l.value.replace(before, after);
                    if l.value.trim().is_empty() {
                        return Err("替换将产生空文字，请使用删除命令。".into());
                    }
                    swap.push((i, Shape::text(&s.meta, &s.kind, l)));
                }
            }
        }
        self.apply_edit(swap, vec![])
    }
    pub fn insert_text(&mut self, at: Pt, text: &str) -> Res<()> {
        if text.trim().is_empty() {
            return Err("文字不能为空。".into());
        }
        let item = Shape::text(
            &self.meta_new(),
            "TEXT",
            Label {
                family: String::new(),
                origin: at,
                value: text.into(),
                size: 15. / self.cam.scale,
                width: 1.,
                angle: -self.cam.angle,
                align: 0,
                valign: 0,
            },
        );
        if self.uneditable(&item) {
            return Err("TY-EDIT 图层已锁定。".into());
        }
        self.apply_edit(vec![], vec![item])
    }
    fn break_curve(&mut self, q: Pt) -> Res<()> {
        let i = self.sel.ok_or("请先单击要打断的直线或圆弧。")?;
        let s = &self.s.items[i];
        if self.uneditable(s)
            || s.approx
            || s.paths.len() != 1
            || s.paths[0].closed
            || s.paths[0].knots.len() != 2
        {
            return Err("只能打断未锁定的单段直线或圆弧。".into());
        }
        let t = &s.paths[0];
        let a = t.knots[0];
        let b = t.knots[1].pt;
        let (pt, k1, k2) = if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
            let foot = arc.nearest(q);
            let d = ((foot - arc.c).angle() - arc.start) * arc.sweep.signum();
            let theta = d.rem_euclid(TAU) * arc.sweep.signum();
            (foot, (theta / 4.).tan(), ((arc.sweep - theta) / 4.).tan())
        } else {
            (project(a.pt, b, q, true), 0., 0.)
        };
        if q.dist(pt) > 10. / self.cam.scale || pt.dist(a.pt) < 1e-9 || pt.dist(b) < 1e-9 {
            return Err("请选取线段内部的打断点。".into());
        }
        let make = |p0: Pt, p1: Pt, k: f64| {
            let mut it = Shape::path(
                &s.meta,
                if k == 0. { "LINE" } else { "ARC" },
                Track {
                    knots: vec![Knot { pt: p0, bulge: k }, p1.into()],
                    closed: false,
                },
            );
            it.radius = Arc2::between(p0, p1, k).map(|a| a.r);
            it.stroke = s.stroke;
            it
        };
        let one = make(a.pt, pt, k1);
        let mut two = make(pt, b, k2);
        two.meta.id = self.new_id();
        self.apply_edit(vec![(i, one)], vec![two])
    }
    pub fn complete_draw(&mut self, c: Cmd, ps: &[Pt]) -> Res<()> {
        use Cmd::*;
        if c == Break {
            return self.break_curve(ps[0]);
        }
        if c == PasteGeometry {
            return self.paste_clip(ps[0]);
        }
        if ps.len() < 2 {
            return Err("至少需要两个点。".into());
        }
        let (a, b) = (ps[0], ps[1]);
        if a.dist(b) < 1e-10 {
            return Err("两点不可重合。".into());
        }
        match c {
            Move | Copy => return self.transform_edit(c, Transform::new(a, b, 1., 0., false)),
            Mirror => {
                return self
                    .transform_edit(c, Transform::new(a, a, 1., 2. * (b - a).angle(), true));
            }
            _ => {}
        }
        let meta = self.meta_new();
        let it = match c {
            DrawLine => Shape::path(&meta, "LINE", Track::line(a, b)),
            DrawRect => {
                if (a.x - b.x).abs() < 1e-9 || (a.y - b.y).abs() < 1e-9 {
                    return Err("矩形必须有宽度和高度。".into());
                }
                Shape::path(
                    &meta,
                    "LWPOLYLINE",
                    Track::new(vec![a, p(b.x, a.y), b, p(a.x, b.y)], true),
                )
            }
            DrawPoly => {
                let closed = ps.len() > 3 && ps.last().unwrap().dist(a) < 1e-9;
                Shape::path(
                    &meta,
                    "LWPOLYLINE",
                    Track::new(ps[..ps.len() - usize::from(closed)].to_vec(), closed),
                )
            }
            DrawCircle => {
                let radius = a.dist(b);
                Shape::ellipse(&meta, "CIRCLE", a, p(radius, 0.), p(0., radius), 0., TAU)
            }
            DrawArc => {
                let end = ps.get(2).copied().ok_or("请取第三个点。")?;
                let arc = Arc2::three(a, b, end).ok_or("三点共线，无法绘制圆弧。")?;
                Shape::ellipse(
                    &meta,
                    "ARC",
                    arc.c,
                    p(arc.r, 0.),
                    p(0., arc.r),
                    arc.start,
                    arc.sweep,
                )
            }
            _ => return Err("不支持的取点操作。".into()),
        };
        if self.uneditable(&it) {
            return Err("TY-EDIT 图层已锁定。".into());
        }
        self.apply_edit(vec![], vec![it])
    }
}
