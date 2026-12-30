use crate::{
    geo::*,
    measure::*,
    page::{Page, Pane},
    reader::Res,
    studio::*,
};
use std::collections::BTreeMap;
pub fn prompt(c: Cmd) -> (&'static str, &'static str) {
    use Cmd::*;
    match c {
        FontOverride => (
            "指定本图字体",
            "输入本机字体家族名，如 宋体 或 Arial。留空恢复按原图选择。",
        ),
        RotateBy => ("旋转视图", "输入逆时针角度，负数为顺时针。"),
        SaveView => ("保存视点", "输入名称。同名视点会更新到当前视图。"),
        FindInRegion => (
            "在选区中查找",
            "按文字、块名或句柄查找。未划定范围时搜索全图。",
        ),
        FindNotes => ("查找标注", "输入文字、编号或分类。留空列出全部标注。"),
        Side => (
            "计算侧面积",
            "输入高度 mm，或依分段顺序逐边填，逗号分隔。0 跳过该边。",
        ),
        Offset => (
            "偏移面积轮廓",
            "输入毫米数，正数外扩，负数内缩。结果标为近似。",
        ),
        Group => (
            "添加或切换分类",
            "输入分类名，新标注将归入该分类。留空使用未分类。",
        ),
        ChangeGroup => ("更改标注分类", "输入选中记录的新分类名。留空恢复为未分类。"),
        EditNote => ("修改标注文字", "修改文字、编号或测量记录的备注。"),
        NoteSize => (
            "标注字号",
            "输入 0.5 到 4 倍。应用于所选标注及以后新建的标注。",
        ),
        RecordFactor => (
            "测量比例倍率",
            "相对本图比例的长度倍率，净面积按平方换算，填 1 恢复。",
        ),
        GroupFactor => (
            "批量设置测量比例",
            "改变当前分类已有记录的长度倍率。侧面积的高度保持毫米值。",
        ),
        NoteColor => ("修改选中标注颜色", "输入六位十六进制颜色，例如 FF695E。"),
        GroupStyle => (
            "批量修改颜色",
            "输入六位十六进制颜色，例如 FF695E。只改当前分类。",
        ),
        GroupSize => ("批量修改字号", "输入 0.5 到 4 倍。只修改当前分类。"),
        GroupMove => (
            "批量修改分类",
            "将当前分类全部移入指定分类。留空移入未分类。",
        ),
        NumberText => (
            "选区文字编号",
            "前缀|起始号|后缀。按先上后下、同高从左至右替换。",
        ),
        EditText => ("修改 CAD 文字", "修改所选文字，导出二维副本后保留。"),
        ReplaceText => (
            "查找替换 CAD 文字",
            "用旧文字|新文字指定替换。只改可见、未锁定的范围内文字。",
        ),
        Scale => (
            "缩放图元",
            "输入正比例因子。未指定基点时按所选内容中心缩放。",
        ),
        Rotate => (
            "旋转图元",
            "输入逆时针角度。未指定基点时按所选内容中心旋转。",
        ),
        Shortcuts => (
            "快捷键设置",
            "例如 J=测距 或 Ctrl+J=图纸对比。留空恢复默认。",
        ),
        _ => ("输入参数", "输入后按 Enter 确认。"),
    }
}

fn group_name(value: &str) -> Res<String> {
    if value.len() > 256 || value.contains(['\n', '\r', '\0']) {
        return Err("分类名太长或含有换行符。".into());
    }
    Ok(if value == "未分类" {
        String::new()
    } else {
        value.into()
    })
}
fn add_group(doc: &mut Review, name: &str) {
    if !name.is_empty() && !doc.groups.iter().any(|g| g == name) {
        doc.groups.push(name.into())
    }
}
fn size_factor(s: &str) -> Res<f64> {
    let f = value(s)?;
    if !(0.5..=4.).contains(&f) {
        return Err("请输入 0.5 至 4 的倍率。".into());
    }
    Ok(f)
}
impl Page {
    pub fn snap_with_guides(&self, raw: Pt, tol: f64) -> Option<(String, Pt)> {
        let mut result = self.s.snap(raw, tol);
        let mut best = result.as_ref().map_or(tol, |(_, q)| q.dist(raw));
        let mut consider = |title: &str, q: Pt| {
            let distance = q.dist(raw);
            if distance < best {
                best = distance;
                result = Some((title.into(), q))
            }
        };
        let mut guides = Vec::new();
        for m in &self.journal.doc.marks {
            if !matches!(m.tool, Tool::Line | Tool::Sketch) || !self.shown_mark(m) {
                continue;
            }
            for pair in m.nodes.windows(2) {
                let (a, b) = (pair[0].pt, pair[1].pt);
                if !Bounds::new(a, b).grow(tol).contains(raw) {
                    continue;
                }
                consider("辅助端点", a);
                consider("辅助端点", b);
                consider("辅助中点", (a + b) * 0.5);
                if guides.len() < 64 && project(a, b, raw, true).dist(raw) < tol {
                    guides.push((a, b));
                }
            }
        }
        if !guides.is_empty() {
            let ids = self.s.range(Bounds::new(raw, raw).grow(tol));
            for (j, &(a, b)) in guides.iter().enumerate() {
                for &(c, d) in &guides[j + 1..] {
                    if let Some(pt) = intersect(a, b, c, d) {
                        consider("辅助交点", pt)
                    }
                }
                for &idx in ids.iter().take(128) {
                    let s = &self.s.items[idx];
                    if s.approx {
                        continue;
                    }
                    for (k, q) in s
                        .paths
                        .iter()
                        .flat_map(|t| edges(&t.knots, t.closed))
                        .take(2048)
                    {
                        Segment2::from_knot(a.into(), b)
                            .intersections(Segment2::from_knot(k, q), |pt| {
                                consider("辅助交点", pt)
                            });
                    }
                }
            }
        }
        result
    }
    pub fn categories(&self) -> Vec<String> {
        let mut groups = vec![String::new()];
        for s in self
            .journal
            .doc
            .groups
            .iter()
            .chain(self.journal.doc.marks.iter().map(|m| &m.group))
        {
            if !groups.contains(s) {
                groups.push(s.clone())
            }
        }
        groups
    }
    pub fn groups_report(&mut self) {
        let mut report = Report::new("标注分类", "点击名称切换分类，点击下方开关控制显示");
        for (i, name) in self.categories().iter().enumerate() {
            let visible_name = if name.is_empty() {
                "未分类"
            } else {
                name.as_str()
            };
            let count = self
                .journal
                .doc
                .marks
                .iter()
                .filter(|m| &m.group == name)
                .count();
            report.row(
                format!(
                    "{}{}",
                    if self.studio.group == *name {
                        "✓  "
                    } else {
                        ""
                    },
                    visible_name
                ),
                format!("{count} 条标注 · 设为当前分类"),
                Jump::Command(Cmd::SetGroup(i)),
            );
            let off = self.studio.hidden.contains(visible_name);
            report.row(
                if off {
                    "显示本分类"
                } else {
                    "隐藏本分类"
                },
                visible_name,
                Jump::Command(Cmd::HideGroup(i)),
            );
        }
        self.report(report);
    }
    pub fn views_report(&mut self) {
        let mut report = Report::new("命名视点", "视点保存在标注文件中，可随图纸分享");
        for (i, (name, cam)) in self.journal.doc.views.iter().enumerate() {
            report.row(
                name,
                format!(
                    "{}°  ·  {} / {}",
                    num(cam.angle.to_degrees()),
                    num(cam.center.x),
                    num(cam.center.y)
                ),
                Jump::Command(Cmd::View(i)),
            );
            report.row("移除此视点", name, Jump::Command(Cmd::DeleteView(i)));
        }
        self.report(report)
    }
    pub fn accept_extra(&mut self, c: Cmd, s: &str, sz: Pt) -> Res<()> {
        use Cmd::*;
        match c {
            FontOverride => {
                if !s.is_empty() && !crate::draw::installed(s) {
                    return Err("本机没有此字体，输入字体家族名或留空。".into());
                }
                self.studio.font = s.to_owned();
                self.revision += 1;
                self.font_report();
            }
            RotateBy => {
                let deg = value(s)?;
                self.remember();
                self.cam.angle =
                    (self.cam.angle + deg.to_radians()).rem_euclid(std::f64::consts::TAU);
            }
            SaveView => {
                if s.is_empty() || s.len() > 256 {
                    return Err("请填写简短的视点名称。".into());
                }
                let cam = self.cam;
                self.journal.update(|doc| {
                    if let Some((_, before)) = doc.views.iter_mut().find(|(v, _)| v == s) {
                        *before = cam
                    } else {
                        doc.views.push((s.into(), cam))
                    }
                    Ok(())
                })?;
                self.views_report()
            }
            FindInRegion => {
                let ids = if s.is_empty() {
                    self.scope()
                } else {
                    self.s
                        .search(s)
                        .into_iter()
                        .filter(|&i| self.within(&self.s.items[i]))
                        .collect()
                };
                self.items_report("范围查找", ids)?;
            }
            FindNotes => {
                let key = s.to_lowercase();
                let mut r = crate::studio::Report::new("标注查找", "点击一项定位到图纸上的记录");
                let mut sh = Sheet::new(
                    "标注查找",
                    &["序号", "分类", "类型", "结果", "文字", "原图句柄"],
                );
                for (i, m) in self.journal.doc.marks.iter().enumerate() {
                    if self
                        .studio
                        .region
                        .as_ref()
                        .is_some_and(|area| !area.contains(m.nodes[0].pt))
                    {
                        continue;
                    }
                    let title = m.result(self.scale());
                    if !format!("{} {} {} {}", m.category(), m.text, m.source, title)
                        .to_lowercase()
                        .contains(&key)
                    {
                        continue;
                    }
                    r.row(
                        format!("{}  {}", m.tool.title(), title),
                        format!("{}  {}", m.category(), m.text),
                        Jump::Record(i),
                    );
                    sh.push(vec![
                        (i + 1).into(),
                        m.category().into(),
                        m.tool.title().into(),
                        title.into(),
                        (&m.text).into(),
                        (&m.source).into(),
                    ]);
                }
                r.table(sh);
                self.report(r)
            }
            Side | Offset => {
                let m = &self.journal.doc.marks[self.mark_index()?];
                let added = if c == Side {
                    vec![crate::quantity::side_area(m, s, self.scale())?]
                } else {
                    crate::quantity::offset(m, value(s)?, self.scale())?
                };
                self.journal.add_many(added)?;
                self.after_mark();
            }
            Group | ChangeGroup | GroupMove => {
                let name = group_name(s)?;
                let old = self.studio.group.clone();
                let single = if c == ChangeGroup {
                    Some(self.mark_index()?)
                } else {
                    None
                };
                self.journal.update(|doc| {
                    add_group(doc, &name);
                    if let Some(i) = single {
                        doc.marks[i].group = name.clone();
                    }
                    if c == GroupMove && old != name {
                        for m in &mut doc.marks {
                            if m.group == old {
                                m.group = name.clone()
                            }
                        }
                        doc.groups.retain(|g| g != &old)
                    }
                    Ok(())
                })?;
                if c != ChangeGroup {
                    self.studio.group = name;
                }
                self.groups_report()
            }
            EditNote => {
                let i = self.mark_index()?;
                self.journal.update(|doc| {
                    doc.marks[i].text = s.to_string();
                    Ok(())
                })?;
                self.pane(Pane::History)
            }
            NoteSize => {
                let f = size_factor(s)?;
                if let Ok(i) = self.mark_index() {
                    self.journal.update(|doc| {
                        doc.marks[i].size = f;
                        Ok(())
                    })?
                }
                self.studio.note_size = f;
            }
            RecordFactor | GroupFactor => {
                let f = value(s)?;
                if !(1e-8..=1e8).contains(&f) {
                    return Err("比例应为大于零的有效倍率。".into());
                }
                let single = if c == RecordFactor {
                    Some(self.mark_index()?)
                } else {
                    None
                };
                let group = self.studio.group.clone();
                self.journal.update(|doc| {
                    let mut any = false;
                    for (i, m) in doc.marks.iter_mut().enumerate() {
                        if m.measurable() && single.map_or(m.group == group, |idx| idx == i) {
                            m.factor = f;
                            any = true;
                        }
                    }
                    if !any {
                        return Err("所选范围没有长度、面积或侧面积记录。".into());
                    }
                    Ok(())
                })?;
                self.pane(Pane::History)
            }
            GroupSize | GroupStyle | NoteColor => {
                let single = if c == NoteColor {
                    Some(self.mark_index()?)
                } else {
                    None
                };
                let name = self.studio.group.clone();
                let (size, color) = if c != GroupSize {
                    let text = s.trim_start_matches('#');
                    if text.len() != 6 {
                        return Err("颜色应为六位十六进制。".into());
                    }
                    (
                        None,
                        Some(u32::from_str_radix(text, 16).map_err(|_| "颜色格式有误。")?),
                    )
                } else {
                    (Some(size_factor(s)?), None)
                };
                self.journal.update(|doc| {
                    for (i, m) in doc.marks.iter_mut().enumerate() {
                        if !single.map_or(m.group == name, |j| i == j) {
                            continue;
                        }
                        if let Some(f) = size {
                            m.size = f
                        }
                        if let Some(x) = color {
                            m.color = x
                        }
                    }
                    Ok(())
                })?;
                if let Some(x) = color
                    && single.is_none()
                {
                    self.color = x
                }
                if let Some(f) = size {
                    self.studio.note_size = f
                }
            }
            EditText | ReplaceText | NumberText | Scale | Rotate => self.edit_input(c, s)?,
            _ => return Err("当前操作不能接受该输入。".into()),
        }
        let _ = sz;
        Ok(())
    }
    pub fn place_mark(&mut self, cmd: Cmd, at: Pt) -> Res<()> {
        if cmd == Cmd::LabelPoint {
            let index = self.mark_index()?;
            self.journal.update(|doc| {
                let m = &mut doc.marks[index];
                if !m.measurable() && m.tool != Tool::Angle {
                    return Err("请选择测量或角度记录。".into());
                }
                m.result_at = Some(at);
                Ok(())
            })?;
            return Ok(());
        }
        if cmd == Cmd::PasteNote {
            if self.studio.movable.is_empty() {
                return Err("没有待粘贴的标注。".into());
            }
            let mut marks = self.studio.movable.clone();
            for m in &mut marks {
                for k in m.nodes.iter_mut().chain(m.holes.iter_mut().flatten()) {
                    k.pt = k.pt + at
                }
                m.result_at = m.result_at.map(|q| q + at);
            }
            self.journal.update(move |doc| {
                for m in &marks {
                    add_group(doc, &m.group)
                }
                doc.marks.append(&mut marks);
                Ok(())
            })?;
            self.studio.movable.clear();
            self.after_mark();
            return Ok(());
        }
        let mut m = self.journal.doc.marks[self.mark_index()?].clone();
        let delta = at - m.nodes[0].pt;
        for k in m.nodes.iter_mut().chain(m.holes.iter_mut().flatten()) {
            k.pt = k.pt + delta;
        }
        m.result_at = m.result_at.map(|pt| pt + delta);
        if delta.len() > 1e-12 {
            m.source.clear();
        }
        if cmd == Cmd::MoveNote {
            let i = self.mark_index()?;
            self.journal.update(|doc| {
                doc.marks[i] = m;
                Ok(())
            })?;
        } else {
            self.journal.add(m)?;
            self.after_mark()
        }
        self.studio.movable.clear();
        Ok(())
    }
    pub fn segment_report(&mut self) -> Res<()> {
        let index = self.mark_index()?;
        let m = &self.journal.doc.marks[index];
        let u = self.scale();
        if !matches!(
            m.tool,
            Tool::Area
                | Tool::Side
                | Tool::Length
                | Tool::Distance
                | Tool::Perpendicular
                | Tool::Sketch
                | Tool::Line
        ) {
            return Err("请选择一条可分解的长度或轮廓记录。".into());
        }
        let mut rep = Report::new(
            "分段长度",
            format!("总长 {}   ·   {}", u.length(m.values().0), m.category()),
        );
        let mut sheet = Sheet::new(
            "分段长度",
            &[
                "边界",
                "序号",
                "类型",
                "长度",
                "单位",
                "起点 X",
                "起点 Y",
                "终点 X",
                "终点 Y",
                "来源",
                "边高 mm",
                "侧面积 m²",
            ],
        );
        for (flat, (ring, i, a, b, len, arc)) in crate::quantity::segments(m).enumerate() {
            let len = len * m.factor;
            let height = (m.tool == Tool::Side)
                .then(|| m.heights_mm.get(flat).copied().unwrap_or(m.height_mm));
            let side = height.zip(u.mm).map(|(h, k)| h * len * k / 1e6);
            let boundary = if ring == 0 {
                "外边界".to_string()
            } else {
                format!("洞口 {ring}")
            };
            let kind = if arc { "圆弧" } else { "直线" };
            rep.row(
                format!("{} · {}  {}", boundary, i + 1, u.length(len)),
                if let Some(h) = height {
                    format!(
                        "{kind}  ·  高 {} mm  ·  {}",
                        num(h),
                        side.map_or_else(|| "需校准".into(), |ar| format!("{} m²", num(ar)))
                    )
                } else {
                    kind.to_owned()
                },
                Jump::Focus(Bounds::new(a, b)),
            );
            sheet.push(vec![
                boundary.into(),
                (i + 1).into(),
                kind.into(),
                (len * u.factor()).into(),
                u.unit().into(),
                a.x.into(),
                a.y.into(),
                b.x.into(),
                b.y.into(),
                (&m.source).into(),
                height.into(),
                side.into(),
            ]);
        }
        rep.table(sheet);
        self.report(rep);
        Ok(())
    }
    pub fn stats_report(&mut self, mode: Cmd) {
        let u = self.scale();
        let mut map = BTreeMap::<String, (f64, f64, usize, f64, usize)>::new();
        let mut detail = Sheet::new(
            "测量明细",
            &[
                "序号",
                "分类",
                "颜色",
                "类型",
                "长度或周长",
                "单位",
                "净面积",
                "面积单位",
                "侧面积 m²",
                "角度 °",
                "说明",
                "句柄",
                "内环数",
                "近似",
                "长度倍率",
                "已知毫米/原图单位",
            ],
        );
        for (i, m) in self.journal.doc.marks.iter().enumerate() {
            if self
                .studio
                .region
                .as_ref()
                .is_some_and(|r| !r.contains(m.nodes[0].pt))
            {
                continue;
            }
            let color = format!("#{:06X}", m.color & 0xffffff);
            let key = match mode {
                Cmd::StatsColor => color.clone(),
                Cmd::StatsGroup => m.category().to_string(),
                _ => m.tool.title().to_string(),
            };
            let acc = map.entry(key).or_default();
            let (l, ar) = m.values();
            let length = matches!(m.tool, Tool::Distance | Tool::Length | Tool::Perpendicular);
            if length {
                acc.0 += l
            }
            if m.tool == Tool::Area {
                acc.1 += ar
            }
            if m.tool == Tool::Count {
                acc.2 += 1
            }
            acc.3 += m.side_m2(u).unwrap_or(0.);
            acc.4 += 1;
            detail.push(vec![
                (i + 1).into(),
                m.category().into(),
                color.into(),
                m.tool.title().into(),
                (length || m.tool == Tool::Area)
                    .then_some(l * u.factor())
                    .into(),
                u.unit().into(),
                (m.tool == Tool::Area)
                    .then_some(ar * u.area_factor())
                    .into(),
                u.area_unit().into(),
                m.side_m2(u).into(),
                (m.tool == Tool::Angle).then(|| m.angle()).into(),
                (&m.text).into(),
                (&m.source).into(),
                m.holes.len().into(),
                if m.approx { "是" } else { "否" }.into(),
                m.factor.into(),
                u.mm.map(|v| v * m.factor).into(),
            ]);
        }
        let mut rep = Report::new(
            "测量统计",
            if self.studio.region.is_some() {
                "按首点落入选区统计，含隐藏标注"
            } else {
                "全图记录，含隐藏标注。周长不重复计长"
            },
        );
        let mut sheet = Sheet::new(
            "汇总",
            &[
                "分组",
                "记录数",
                "长度合计",
                "长度单位",
                "净面积",
                "面积单位",
                "计数",
                "侧面积 m²",
            ],
        );
        for (name, (l, area, count, side, n)) in map {
            rep.row(
                format!("{name}  ·  {n} 条"),
                format!("{}   {}   {count} 个", u.length(l), u.area(area)),
                Jump::None,
            );
            if mode == Cmd::StatsColor
                && let Ok(color) = u32::from_str_radix(name.trim_start_matches('#'), 16)
            {
                rep.color(color)
            }
            if side > 0. {
                rep.row(format!("侧面积 {} m²", num(side)), &name, Jump::None)
            }
            sheet.push(vec![
                name.into(),
                n.into(),
                (l * u.factor()).into(),
                u.unit().into(),
                (area * u.area_factor()).into(),
                u.area_unit().into(),
                count.into(),
                u.mm.map(|_| side).into(),
            ]);
        }
        rep.table(sheet);
        rep.table(detail);
        self.report(rep)
    }
}

impl Page {
    pub fn freeze_panel(&mut self) {
        let mut report = Report::new("冻结与解冻图层", "单击切换冻结。解冻保留原有开关状态");
        let mut sh = Sheet::new(
            "冻结状态",
            &["图层", "开关", "冻结", "实际可见", "原始冻结"],
        );
        for (i, l) in self.s.layers.iter().enumerate() {
            let label = if l.frozen { "冻结" } else { "解冻" };
            let switch = if l.on { "开" } else { "关" };
            let shown = if l.active() { "可见" } else { "隐藏" };
            report.row(
                format!("[{label}]  {}", l.name),
                format!("开关 {switch}  ·  {shown}  ·  {} 个图元", l.count),
                Jump::Command(Cmd::ToggleFreeze(i)),
            );
            report.color(l.color);
            sh.push(vec![
                (&l.name).into(),
                switch.into(),
                label.into(),
                shown.into(),
                if l.source_frozen { "是" } else { "否" }.into(),
            ]);
        }
        report.table(sh);
        self.report(report)
    }
    pub fn layer_states(&mut self) {
        let mut report = Report::new(
            "原图状态与编辑锁",
            "单击图层可切换编辑锁，导出可保留当前清单",
        );
        let mut sheet = Sheet::new(
            "图层",
            &[
                "图层名",
                "图元数",
                "原始关闭",
                "原始冻结",
                "原始锁定",
                "当前显示",
                "当前锁定",
                "颜色",
            ],
        );
        let yn = |v: bool| if v { "是" } else { "否" };
        for (i, l) in self.s.layers.iter().enumerate() {
            let locked = self.studio.locked.contains(&i);
            report.row(
                format!("{}  {}", if locked { "[锁]" } else { "[可编辑]" }, l.name),
                format!(
                    "{}  原图 关闭 {}  冻结 {}  锁定 {}",
                    if l.active() { "显示" } else { "隐藏" },
                    yn(l.source_off),
                    yn(l.source_frozen),
                    yn(l.source_locked)
                ),
                Jump::Command(Cmd::ToggleLock(i)),
            );
            report.color(l.color);
            sheet.push(vec![
                (&l.name).into(),
                l.count.into(),
                yn(l.source_off).into(),
                yn(l.source_frozen).into(),
                yn(l.source_locked).into(),
                yn(l.active()).into(),
                yn(locked).into(),
                format!("#{:06X}", l.color & 0xffffff).into(),
            ]);
        }
        report.table(sheet);
        self.report(report);
    }
    pub fn font_report(&mut self) {
        let override_name = &self.studio.font;
        let policy = if override_name.is_empty() {
            "按图纸样式选用已安装的字体".into()
        } else {
            format!("当前使用 {override_name}")
        };
        let mut rep = Report::new("文字样式", policy);
        rep.row(
            "为本图指定显示字体",
            "留空恢复默认。字体替代可能改变排版。",
            Jump::Command(Cmd::FontOverride),
        );
        let mut sh = Sheet::new(
            "字体清单",
            &[
                "样式",
                "主字体文件",
                "大字体文件",
                "请求的字体族",
                "显示方式",
            ],
        );
        for (style, main, big, family) in &self.s.fonts {
            let display = if !override_name.is_empty() {
                format!("指定 {override_name}")
            } else if !family.is_empty() && crate::draw::installed(family) {
                format!("系统字体 {family}")
            } else {
                "使用替代字体".into()
            };
            let note = if !big.is_empty() || main.to_ascii_lowercase().ends_with(".shx") {
                "，未渲染 SHX 字形"
            } else {
                ""
            };
            let status = format!("{display}{note}");
            rep.row(format!("{style}  {main}"), &status, Jump::None);
            sh.push(vec![
                style.into(),
                main.into(),
                big.into(),
                family.into(),
                status.into(),
            ]);
        }
        rep.table(sh);
        self.report(rep)
    }
}
