use crate::{geo::*, reader::Res, scene::*};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};
pub fn num(x: f64) -> String {
    let s = format!("{:.3}", if x.abs() < 0.0005 { 0. } else { x });
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
pub fn pretty(n: usize) -> String {
    let mut v = n.to_string();
    for k in (1..=(v.len() - 1) / 3).rev() {
        v.insert(v.len() - k * 3, ',')
    }
    v
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    #[default]
    Select,
    Pan,
    Window,
    Distance,
    Length,
    Area,
    Angle,
    Perpendicular,
    Trace,
    Calibrate,
    Note,
    Rect,
    Arrow,
    Count,
    Line,
    Ellipse,
    Cloud,
    Leader,
    Sketch,
    Photo,
    Side,
    Pick,
}
impl Tool {
    pub fn title(self) -> &'static str {
        match self {
            Self::Select => "选择",
            Self::Pan => "平移",
            Self::Window => "框选放大",
            Self::Distance => "测距",
            Self::Length => "连续长度",
            Self::Area => "面积",
            Self::Angle => "角度",
            Self::Perpendicular => "点到直线",
            Self::Trace => "量图元",
            Self::Calibrate => "比例校准",
            Self::Note => "文字",
            Self::Rect => "矩形",
            Self::Arrow => "箭头",
            Self::Count => "计数",
            Self::Line => "辅助线",
            Self::Ellipse => "椭圆",
            Self::Cloud => "云线",
            Self::Leader => "引线",
            Self::Sketch => "任意线",
            Self::Photo => "照片",
            Self::Side => "侧面积",
            Self::Pick => "指定位置",
        }
    }

    pub fn fixed(self) -> usize {
        match self {
            Self::Note | Self::Count | Self::Photo => 1,
            Self::Ellipse | Self::Cloud | Self::Leader => 2,
            Self::Distance | Self::Calibrate | Self::Rect | Self::Arrow | Self::Line => 2,
            Self::Angle => 3,
            _ => 0,
        }
    }
    pub fn tips(self, n: usize) -> &'static str {
        match self {
            Self::Select => "单击查看属性    拖动平移    滚轮缩放    双击全图",
            Self::Pan => "按住鼠标拖动图纸    双击全图    Esc 返回选择",
            Self::Window => "拖出矩形放大    Esc 取消",
            Self::Distance => {
                if n == 0 {
                    "选择测量起点    Shift 正交    Alt 暂停吸附"
                } else {
                    "选择测量终点    退格撤回    Esc 取消"
                }
            }
            Self::Length | Self::Area => {
                "单击加点    Ctrl+单击沿圆弧    右键或 Enter 完成    退格撤点"
            }
            Self::Angle => match n {
                0 => "点第一条边上的点",
                1 => "点夹角的顶点",
                _ => "点第二条边上的点",
            },
            Self::Perpendicular => {
                if n == 0 {
                    "选择起点，再单击一条直线测垂距"
                } else {
                    "选择目标直线，可延长到垂足"
                }
            }
            Self::Trace => "点选线或圆弧测长度，点选闭合轮廓测周长和面积",
            Self::Calibrate => {
                if n == 0 {
                    "点选已知长度的起点"
                } else {
                    "点选终点，再输入两点间的实际毫米数"
                }
            }
            Self::Note => "点选位置后输入文字，按 Enter 放置",
            Self::Rect => "单击矩形的两个对角点    Esc 退出",
            Self::Arrow => "先点箭头尖端，再点箭尾    Esc 退出",
            Self::Count => "每点一次增加一个编号    退格撤销    Esc 退出",
            Self::Line => "点选辅助线两个端点    Shift 正交    Esc 退出",
            Self::Ellipse | Self::Cloud => "选择外框的两个对角点    Esc 退出",
            Self::Leader => "先选箭头位置，再选文字位置并输入说明",
            Self::Sketch => "单击加点    右键或 Enter 完成    退格撤点",
            Self::Photo => "点击放置照片    Esc 取消",
            Self::Pick => "单击取点    Esc 取消",
            Self::Side => "选择测量记录计算侧面积",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Scale {
    pub mm: Option<f64>,
    pub metres: bool,
    #[serde(default)]
    pub square_mm: bool,
}
impl Scale {
    pub fn unit(self) -> &'static str {
        match (self.mm, self.metres) {
            (None, _) => "图纸单位",
            (Some(_), true) => "m",
            _ => "mm",
        }
    }
    pub fn factor(self) -> f64 {
        match self.mm {
            None => 1.,
            Some(v) if self.metres => v / 1000.,
            Some(v) => v,
        }
    }
    pub fn length(self, l: f64) -> String {
        let v = l * self.factor();
        let n = if self.metres && v.abs() < 0.001 && v != 0. {
            format!("{v:.6}")
        } else {
            num(v)
        };
        format!("{n} {}", self.unit())
    }
    pub fn area_factor(self) -> f64 {
        self.mm
            .map(|x| {
                if self.square_mm {
                    x * x
                } else {
                    (x / 1000.).powi(2)
                }
            })
            .unwrap_or(1.)
    }
    pub fn area_unit(self) -> &'static str {
        if self.mm.is_some() && self.square_mm {
            "mm²"
        } else if self.mm.is_some() {
            "m²"
        } else {
            "图纸单位²"
        }
    }
    pub fn area(self, a: f64) -> String {
        let v = a * self.area_factor();
        if self.mm.is_some() && !self.square_mm && v > 0. && v < 0.001 {
            return format!("{} mm²", num(v * 1e6));
        }
        format!("{} {}", num(v), self.area_unit())
    }
    pub fn valid(self) -> bool {
        self.mm.is_none_or(|m| (1e-10..=1e12).contains(&m))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub tool: Tool,
    pub nodes: Vec<Knot>,
    #[serde(default)]
    pub text: String,
    pub color: u32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub approx: bool,
    #[serde(default)]
    pub group: String,
    #[serde(default = "style_default")]
    pub size: f64,
    #[serde(default = "style_default")]
    pub factor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_at: Option<Pt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<Knot>>,
    #[serde(default)]
    pub height_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heights_mm: Vec<f64>,
    #[serde(default)]
    pub looped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<std::sync::Arc<str>>,
}
fn style_default() -> f64 {
    1.
}

impl Mark {
    pub fn new(tool: Tool, nodes: Vec<Knot>, color: u32) -> Self {
        Self {
            tool,
            nodes,
            text: String::new(),
            color,
            source: String::new(),
            approx: false,
            group: String::new(),
            size: 1.,
            factor: 1.,
            result_at: None,
            holes: vec![],
            height_mm: 0.,
            heights_mm: vec![],
            looped: false,
            photo: None,
        }
    }
    pub fn category(&self) -> &str {
        if self.group.is_empty() {
            "未分类"
        } else {
            &self.group
        }
    }
    pub fn closed(&self) -> bool {
        self.tool == Tool::Area || self.tool == Tool::Side && self.looped
    }
    pub fn values(&self) -> (f64, f64) {
        let (mut len, mut area) = measures(&self.nodes, self.closed());
        for h in &self.holes {
            let (l, a) = measures(h, true);
            len += l;
            area -= a;
        }
        (len * self.factor, area * self.factor * self.factor)
    }
    pub fn measurable(&self) -> bool {
        matches!(
            self.tool,
            Tool::Distance | Tool::Length | Tool::Area | Tool::Perpendicular | Tool::Side
        )
    }
    pub fn side_m2(&self, scale: Scale) -> Option<f64> {
        if self.tool == Tool::Side {
            scale.mm.map(|k| {
                if self.heights_mm.is_empty() {
                    self.values().0 * k * self.height_mm / 1e6
                } else {
                    crate::quantity::segments(self)
                        .zip(&self.heights_mm)
                        .map(|(seg, h)| seg.4 * h * k * self.factor / 1e6)
                        .sum()
                }
            })
        } else {
            None
        }
    }
    pub fn delta(&self) -> Pt {
        self.nodes.last().unwrap().pt - self.nodes[0].pt
    }
    pub fn angle(&self) -> f64 {
        if self.tool == Tool::Angle && self.nodes.len() == 3 {
            let a = self.nodes[0].pt - self.nodes[1].pt;
            let b = self.nodes[2].pt - self.nodes[1].pt;
            return a.cross(b).abs().atan2(a.dot(b)).to_degrees();
        }
        self.delta().angle().to_degrees()
    }
    pub fn bounds(&self) -> Bounds {
        Track {
            knots: self.nodes.clone(),
            closed: self.closed(),
        }
        .bounds()
    }
    pub fn result(&self, u: Scale) -> String {
        let (l, a) = self.values();
        let mut ret = match self.tool {
            Tool::Area if a > 0. => u.area(a),
            Tool::Angle if self.nodes.len() == 3 => format!("{}°", num(self.angle())),
            Tool::Note | Tool::Count | Tool::Leader | Tool::Photo => self.text.clone(),
            Tool::Side => self
                .side_m2(u)
                .map(|a| {
                    if u.square_mm {
                        format!("{} mm²", num(a * 1e6))
                    } else {
                        format!("{} m²", num(a))
                    }
                })
                .unwrap_or_else(|| "需校准比例".into()),
            Tool::Cloud | Tool::Ellipse | Tool::Sketch => self.tool.title().to_string(),
            Tool::Rect | Tool::Arrow | Tool::Line => self.tool.title().to_string(),
            _ => u.length(l),
        };
        if self.measurable() && self.factor != 1. {
            ret.push_str(&format!("  [倍率 {}]", num(self.factor)));
        }
        if self.approx {
            ret.insert(0, '≈')
        }
        ret
    }
    pub fn description(&self, u: Scale) -> String {
        match self.tool {
            Tool::Distance | Tool::Perpendicular => {
                let d = self.delta() * (u.factor() * self.factor);
                format!(
                    "ΔX {}    ΔY {}    {}°",
                    num(d.x),
                    num(d.y),
                    num(self.angle())
                )
            }
            Tool::Area => format!(
                "周长 {}    {} 个顶点",
                u.length(self.values().0),
                self.nodes.len()
            ),
            Tool::Length => format!(
                "{} 段{}",
                self.nodes.len().saturating_sub(1),
                if self.source.is_empty() {
                    String::new()
                } else {
                    format!("   #{}", self.source)
                }
            ),
            Tool::Side if !self.heights_mm.is_empty() => format!(
                "底边 {}    逐边高度 · {} 段",
                u.length(self.values().0),
                self.heights_mm.len()
            ),
            Tool::Side => format!(
                "底边 {}    高 {} mm",
                u.length(self.values().0),
                num(self.height_mm)
            ),
            Tool::Count => "计数标记".into(),
            Tool::Angle => format!(
                "顶点 {} , {}",
                num(self.nodes[1].pt.x),
                num(self.nodes[1].pt.y)
            ),
            _ => format!(
                "X {}    Y {}",
                num(self.nodes[0].pt.x),
                num(self.nodes[0].pt.y)
            ),
        }
    }
    pub fn check(&self) -> Res<()> {
        let n = self.nodes.len();
        if n == 0
            || n > 8192
            || self
                .nodes
                .iter()
                .any(|k| !k.pt.valid() || !k.bulge.is_finite() || k.bulge.abs() > 1e9)
            || self.group.len() > 256
            || !(0.5..=4.).contains(&self.size)
            || !(1e-8..=1e8).contains(&self.factor)
            || self.result_at.is_some_and(|pt| !pt.valid())
            || self.holes.len() > 512
            || self.holes.iter().map(Vec::len).sum::<usize>() > 50_000
            || !self.height_mm.is_finite()
            || self
                .photo
                .as_ref()
                .is_some_and(|s| s.len() > 3 * 1024 * 1024 || self.tool != Tool::Photo)
            || self.text.len() > 4096
            || self.source.len() > 1024
        {
            return Err("无效的标注数据。".into());
        }
        if !self.heights_mm.is_empty()
            && (self.tool != Tool::Side
                || self.heights_mm.len() != crate::quantity::segments(self).count()
                || self.heights_mm.iter().any(|h| !(0.0..=1e10).contains(h))
                || !self.heights_mm.iter().any(|h| *h > 0.))
        {
            return Err("逐边高度必须与分段数相同，且至少有一段高度大于零。".into());
        }
        if !self.holes.is_empty() {
            if !self.closed() {
                return Err("只有闭合面积可以带内环。".into());
            }
            crate::quantity::validate_holes(self)?;
        }
        if self.tool.fixed() > 0 && n != self.tool.fixed() {
            return Err("请继续选点。".into());
        }
        match self.tool {
            Tool::Select
            | Tool::Pan
            | Tool::Window
            | Tool::Trace
            | Tool::Calibrate
            | Tool::Pick => {
                return Err("无效的标注类型。".into());
            }
            Tool::Length | Tool::Sketch if n < 2 => return Err("请至少选取两个点。".into()),
            Tool::Perpendicular if n != 2 => return Err("请选择目标直线。".into()),
            Tool::Area if n < 3 && (n != 2 || self.nodes.iter().all(|k| k.bulge == 0.)) => {
                return Err("面积需要三个顶点，或一段弧与闭合边。".into());
            }
            Tool::Area if self.values().1 < 1e-16 || !simple(&self.nodes) => {
                return Err("边界自交、过于复杂或面积为零，请退格撤点。".into());
            }
            Tool::Side
                if n < 2
                    || self.heights_mm.is_empty() && !(1e-7..=1e10).contains(&self.height_mm) =>
            {
                return Err("侧面积高度或底边无效。".into());
            }
            Tool::Photo if self.photo.is_none() => return Err("照片内容为空。".into()),
            Tool::Note | Tool::Count | Tool::Leader if self.text.trim().is_empty() => {
                return Err("标注不能为空。".into());
            }
            Tool::Rect | Tool::Ellipse | Tool::Cloud
                if self.delta().x.abs() < 1e-12 || self.delta().y.abs() < 1e-12 =>
            {
                return Err("矩形需要宽度和高度。".into());
            }
            tool if tool.fixed() > 0 && tool.fixed() != n => return Err("请继续选点。".into()),
            _ => {}
        }
        if self.nodes.windows(2).any(|w| w[0].pt.dist(w[1].pt) < 1e-10) {
            return Err("相邻两点不能重合。".into());
        }
        Ok(())
    }
}
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub scale: Scale,
    pub marks: Vec<Mark>,
    #[serde(default)]
    pub views: Vec<(String, Cam)>,
    #[serde(default)]
    pub groups: Vec<String>,
}
#[derive(Clone, Debug)]
enum Change {
    Add(usize, Mark),
    Remove(usize, Mark),
    Clear(Vec<Mark>),
    SetScale(Scale, Scale),
    Batch(Box<Review>, Box<Review>),
}
#[derive(Default)]
pub struct Journal {
    pub doc: Review,
    undo: Vec<Change>,
    redo: Vec<Change>,
    pub saved: Review,
}
impl Journal {
    pub fn for_scene(s: &Scene) -> Self {
        let doc = Review {
            scale: Scale {
                mm: s.unit().1,
                metres: false,
                square_mm: false,
            },
            marks: vec![],
            views: vec![],
            groups: vec![],
        };
        Self {
            saved: doc.clone(),
            doc,
            ..Self::default()
        }
    }
    pub fn dirty(&self) -> bool {
        self.doc != self.saved
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    fn apply(&mut self, c: &Change, forward: bool) {
        match c {
            Change::Add(i, m) | Change::Remove(i, m) => {
                if matches!(c, Change::Add(..)) == forward {
                    self.doc.marks.insert(*i, m.clone());
                } else {
                    self.doc.marks.remove(*i);
                }
            }
            Change::Clear(old) => {
                if forward {
                    self.doc.marks.clear()
                } else {
                    self.doc.marks = old.clone()
                }
            }
            Change::Batch(before, after) => {
                self.doc = if forward {
                    (**after).clone()
                } else {
                    (**before).clone()
                };
            }
            Change::SetScale(before, after) => {
                self.doc.scale = if forward { *after } else { *before }
            }
        }
    }
    fn commit(&mut self, c: Change) {
        self.apply(&c, true);
        self.undo.push(c);
        if self.undo.len() > 200
            || self
                .undo
                .iter()
                .filter(|c| matches!(c, Change::Batch(..)))
                .count()
                > 12
        {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn update(&mut self, edit: impl FnOnce(&mut Review) -> Res<()>) -> Res<()> {
        let mut next = self.doc.clone();
        edit(&mut next)?;
        if next == self.doc {
            return Ok(());
        }
        next.validate()?;
        self.commit(Change::Batch(Box::new(self.doc.clone()), Box::new(next)));
        Ok(())
    }
    pub fn add_many(&mut self, mut marks: Vec<Mark>) -> Res<()> {
        if marks.is_empty() {
            return Err("没有可加入的有效记录。".into());
        }
        self.update(move |d| {
            d.marks.append(&mut marks);
            Ok(())
        })
    }
    pub fn add(&mut self, m: Mark) -> Res<()> {
        if self.doc.marks.len() >= 5000 {
            return Err("记录已达 5000 条，请先导出。".into());
        }
        m.check()?;
        self.commit(Change::Add(self.doc.marks.len(), m));
        Ok(())
    }
    pub fn remove(&mut self, i: usize) {
        if let Some(m) = self.doc.marks.get(i) {
            self.commit(Change::Remove(i, m.clone()));
        }
    }
    pub fn clear(&mut self) {
        if !self.doc.marks.is_empty() {
            self.commit(Change::Clear(self.doc.marks.clone()))
        }
    }
    pub fn toggle_units(&mut self, area: bool) -> Res<()> {
        let mut new = self.doc.scale;
        if new.mm.is_none() {
            return Err("图纸未指定单位，请先使用比例校准。".into());
        }
        if area {
            new.square_mm = !new.square_mm;
        } else {
            new.metres = !new.metres;
        }
        self.commit(Change::SetScale(self.doc.scale, new));
        Ok(())
    }
    pub fn calibrate(&mut self, mm: Option<f64>) -> Res<()> {
        let new = Scale {
            mm,
            metres: self.doc.scale.metres && mm.is_some(),
            square_mm: self.doc.scale.square_mm && mm.is_some(),
        };
        if !new.valid() {
            return Err("请输入有效的已知长度。".into());
        }
        self.commit(Change::SetScale(self.doc.scale, new));
        Ok(())
    }
    pub fn undo(&mut self) {
        if let Some(c) = self.undo.pop() {
            self.apply(&c, false);
            self.redo.push(c);
        }
    }
    pub fn redo(&mut self) {
        if let Some(c) = self.redo.pop() {
            self.apply(&c, true);
            self.undo.push(c);
        }
    }
    pub fn save(&mut self, s: &Scene, path: &Path) -> Res<()> {
        self.doc.validate()?;
        let mut v = serde_json::to_vec(
            &serde_json::json!({"version":2,"source":s.hash,"drawing":s.name,"review":self.doc}),
        )
        .map_err(|e| e.to_string())?;
        if v.len() >= 64 * 1024 * 1024 {
            return Err("标注超过 64 MiB，请减少照片或分批导出。".into());
        }
        v.push(b'\n');
        write_checked(path, &v, "tycad")?;
        self.saved = self.doc.clone();
        Ok(())
    }
    pub fn load(&mut self, s: &Scene, path: &Path) -> Res<()> {
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
            return Err("标注文件过大。".into());
        }
        let f: serde_json::Value =
            serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| format!("无法读取标注。{e}"))?;
        if !matches!(f["version"].as_u64(), Some(1 | 2)) {
            return Err("无法识别此标注格式，请用更新版本的图阅打开。".into());
        }
        if f["source"] != s.hash || s.hash.len() != 64 {
            return Err("文件指纹不一致，已阻止将标注套到其他图纸。".into());
        }
        let doc: Review = serde_json::from_value(f["review"].clone()).map_err(|e| e.to_string())?;
        doc.validate()?;
        *self = Self {
            saved: doc.clone(),
            doc,
            ..Self::default()
        };
        Ok(())
    }
    pub fn csv(&self, s: &Scene, path: &Path) -> Res<()> {
        let u = self.doc.scale;
        let mut out = String::from(
            "\u{feff}图纸,序号,类型,长度或周长,长度单位,面积,面积单位,水平差,垂直差,方向角(度),夹角(度),文字或编号,原图单位,每图纸单位毫米,原图取点(X Y 凸度),关联句柄,近似测量,分类,颜色,长度倍率,洞口数,洞口原图取点,侧面积边高毫米\r\n",
        );
        let txt = |v: &str| {
            let v = v.replace(['\r', '\n', '\t'], " ");
            let prefix = if v.trim_start().starts_with(['=', '+', '-', '@']) {
                "'"
            } else {
                ""
            };
            format!("\"{}{}\"", prefix, v.replace('"', "\"\""))
        };
        for (i, m) in self.doc.marks.iter().enumerate() {
            let (l, a) = m.values();
            let len = matches!(
                m.tool,
                Tool::Distance | Tool::Perpendicular | Tool::Area | Tool::Length
            );
            let dist = matches!(m.tool, Tool::Distance | Tool::Perpendicular);
            let ar = m.tool == Tool::Area || m.tool == Tool::Side && u.mm.is_some();
            let value = |on: bool, n: f64| if on { n.to_string() } else { String::new() };
            let coords = m
                .nodes
                .iter()
                .map(|k| format!("({} {} {})", k.pt.x, k.pt.y, k.bulge))
                .collect::<Vec<_>>()
                .join(" | ");
            out.push_str(
                &[
                    txt(&s.name),
                    (i + 1).to_string(),
                    m.tool.title().into(),
                    value(len, l * u.factor()),
                    if len { u.unit().into() } else { String::new() },
                    value(ar, m.side_m2(u).unwrap_or(a * u.area_factor())),
                    if m.tool == Tool::Side && ar {
                        "m²".into()
                    } else if ar {
                        u.area_unit().into()
                    } else {
                        String::new()
                    },
                    value(dist, m.delta().x * u.factor() * m.factor),
                    value(dist, m.delta().y * u.factor() * m.factor),
                    value(dist, m.angle()),
                    value(m.tool == Tool::Angle, m.angle()),
                    txt(&m.text),
                    s.unit().0.into(),
                    u.mm.map(|x| x.to_string()).unwrap_or_default(),
                    txt(&coords),
                    txt(&m.source),
                    if m.approx { "是".into() } else { "否".into() },
                    txt(m.category()),
                    format!("#{:06X}", m.color & 0xffffff),
                    m.factor.to_string(),
                    m.holes.len().to_string(),
                    txt(&m
                        .holes
                        .iter()
                        .map(|h| {
                            h.iter()
                                .map(|k| format!("({} {} {})", k.pt.x, k.pt.y, k.bulge))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        })
                        .collect::<Vec<_>>()
                        .join(" / ")),
                    if m.tool != Tool::Side {
                        String::new()
                    } else if m.heights_mm.is_empty() {
                        m.height_mm.to_string()
                    } else {
                        txt(&m
                            .heights_mm
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(" | "))
                    },
                ]
                .join(","),
            );
            out.push_str("\r\n");
        }
        write_checked(path, out.as_bytes(), "csv")
    }
}
pub fn write_checked(path: &Path, data: &[u8], extension: &str) -> Res<()> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    {
        return Err(format!("请使用 .{extension} 文件名。"));
    }
    let folder = path.parent().ok_or("无效的保存路径")?;
    let temp = folder.join(format!(
        ".tuyue-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut f = File::create_new(&temp).map_err(|e| e.to_string())?;
    let res = (|| {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    res.map_err(|e: std::io::Error| format!("无法保存，请检查文件是否被占用。{e}"))
}
